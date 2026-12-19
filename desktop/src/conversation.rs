//! In-memory conversations, deliberately separate from the project engine.
//! Model output can only update a transcript and the local speaker.
use super::*;
use std::{
    ffi::CString,
    time::{Duration, Instant},
};

#[cfg(axio_apple_voice)]
mod backend {
    use std::ffi::{CStr, c_char, c_void};
    unsafe extern "C" {
        fn axio_reply_start(id: u64, history: *const c_void, len: usize, question: *const c_char);
        fn axio_reply_cancel(id: u64);
        fn axio_reply_poll(id: u64, bytes: *mut u8, capacity: usize) -> i32;
        fn axio_speak(text: *const c_char) -> bool;
        fn axio_silence();
        fn axio_speaking() -> bool;
    }

    // These functions run on the UI thread. The native adapter copies inputs
    // synchronously and never retains a borrowed buffer.
    pub fn reply(id: u64, history: &[u8], question: &CStr) {
        unsafe {
            axio_reply_start(
                id,
                history.as_ptr().cast(),
                history.len(),
                question.as_ptr(),
            )
        }
    }
    pub fn reply_poll(id: u64, bytes: &mut [u8]) -> i32 {
        unsafe { axio_reply_poll(id, bytes.as_mut_ptr(), bytes.len()) }
    }
    pub fn cancel(id: u64) {
        unsafe { axio_reply_cancel(id) }
    }
    pub fn speak(words: &CStr) -> bool {
        unsafe { axio_speak(words.as_ptr()) }
    }
    pub fn silence() {
        unsafe { axio_silence() }
    }
    pub fn speaking() -> bool {
        unsafe { axio_speaking() }
    }
}
#[cfg(not(axio_apple_voice))]
use crate::local as backend;

#[derive(Clone, Copy, PartialEq)]
pub enum State {
    Thinking,
    Streaming,
    Complete,
    Stopped,
    Failed,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Thinking => "Thinking…",
            Self::Streaming => "Replying…",
            Self::Complete => "On this device",
            Self::Stopped => "Stopped",
            Self::Failed => "No local reply",
        }
    }

    fn speak(self, muted: bool) -> bool {
        self == Self::Complete && !muted
    }
}

pub struct Turn {
    id: u64,
    pub question: String,
    pub answer: String,
    pub state: State,
    pub after: usize,
}

#[derive(Default)]
pub struct Dialogue {
    pub turns: Vec<Turn>,
    pub revision: u64,
}

impl Dialogue {
    pub fn begin(&mut self, id: u64, question: &str, after: usize) {
        if self.turns.len() >= 100 {
            self.turns.remove(0);
        }
        self.turns.push(Turn {
            id,
            question: question.into(),
            answer: String::new(),
            state: State::Thinking,
            after,
        });
        self.revision += 1;
    }

    pub fn update(&mut self, id: u64, answer: &str, state: State) -> bool {
        let Some(turn) = self.turns.last_mut() else {
            return false;
        };
        if turn.id != id || !matches!(turn.state, State::Thinking | State::Streaming) {
            return false;
        }
        if state != State::Stopped {
            turn.answer = answer.to_owned();
        }
        turn.state = state;
        self.revision += 1;
        true
    }

    fn context(&self) -> Vec<(&str, &str)> {
        let mut remaining = 6000usize;
        let mut history = Vec::new();
        for turn in self
            .turns
            .iter()
            .rev()
            .filter(|t| t.state == State::Complete)
            .take(6)
        {
            let Some(left) = remaining.checked_sub(turn.question.len() + turn.answer.len()) else {
                break;
            };
            remaining = left;
            history.push((turn.question.as_str(), turn.answer.as_str()));
        }
        history.reverse();
        history
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Request {
    id: u64,
    project: usize,
    chat: usize,
}

#[derive(Default)]
pub struct Replies {
    serial: u64,
    pending: Option<Request>,
    pub queued: Option<CString>,
    pub speaking: bool,
    pub paused: bool,
    pub muted: bool,
}

impl Replies {
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.queued.is_some() || self.speaking
    }
    pub fn quiet(&mut self) {
        self.queued = None;
        if self.speaking {
            self.speaking = false;
            self.paused = false;

            backend::silence()
        }
    }
}

impl Axio {
    pub fn interrupt_reply(&mut self) {
        self.replies.quiet();
        if let Some(r) = self.replies.pending.take() {
            backend::cancel(r.id);
            if let Some(chat) = self
                .projects
                .get_mut(r.project)
                .and_then(|p| p.work.chats.get_mut(r.chat))
            {
                chat.dialogue.update(r.id, "", State::Stopped);
            }
        }
    }

    pub fn read_aloud(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.replies.muted || !self.voice_allowed(window) || self.voice.active.is_some() {
            return;
        }
        let Ok(words) = CString::new(text) else {
            return;
        };
        self.replies.queued = Some(words);
        // Start the echo-cancelled input before the first syllable of the reply.
        if !self.voice.hands_free.is_some_and(speech::overlap_enabled) {
            self.play_queued(window, cx);
        }
    }

    pub fn play_queued(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(words) = self.replies.queued.take() else {
            return;
        };
        if self.replies.muted || !self.voice_allowed(window) {
            return;
        }

        if !backend::speak(&words) {
            self.voice_message("No installed voice available. Read the reply above.".into());
            return;
        }
        self.replies.speaking = true;
        self.replies.serial += 1;
        let serial = self.replies.serial;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let more = this.update_in(cx, |app, window, cx| {
                    if !app.replies.speaking || app.replies.serial != serial {
                        return false;
                    }
                    if !app.voice_allowed(window) || !backend::speaking() {
                        app.replies.quiet();
                        cx.notify();
                        return false;
                    }
                    true
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn converse(
        &mut self,
        question: &str,
        typed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.voice_allowed(window) || self.voice.active.is_some() {
            return;
        }
        let Ok(prompt) = CString::new(question) else {
            return;
        };
        self.interrupt_reply();
        self.voice_message = None;
        self.replies.serial += 1;
        let request = Request {
            id: self.replies.serial,
            project: self.index,
            chat: self.project().selected,
        };
        let chat = self.project_mut().chat_mut();
        let history = serde_json::to_vec(&chat.dialogue.context()).expect("string pairs serialize");
        chat.dialogue
            .begin(request.id, question, chat.agent.history.len());
        if typed {
            chat.note.clear();
            chat.cursor = 0;
            self.display_chat(window, cx);
        } else {
            self.editor.set_prompts(&self.project().chat().prompts());
        }
        self.replies.pending = Some(request);
        self.transcript.follow();

        backend::reply(request.id, &history, &prompt);
        cx.spawn_in(window, async move |this, cx| {
            let start = Instant::now();
            let mut bytes = vec![0u8; 16384];
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(45))
                    .await;
                let more = this.update_in(cx, |app, window, cx| {
                    if app.replies.pending != Some(request) {
                        return false;
                    }
                    if (app.index, app.project().selected) != (request.project, request.chat)
                        || !app.voice_allowed(window)
                    {
                        app.interrupt_reply();
                        cx.notify();
                        return false;
                    }
                    let Some((state, answer)) = request.poll(start, &mut bytes) else {
                        return true;
                    };
                    let accepted = app
                        .project_mut()
                        .chat_mut()
                        .dialogue
                        .update(request.id, &answer, state);
                    cx.notify();
                    if state == State::Streaming && accepted {
                        return true;
                    }
                    app.replies.pending = None;
                    if (!accepted || state == State::Failed) && app.voice.hands_free.is_some() {
                        app.cancel_voice();
                    }
                    if accepted && state.speak(app.replies.muted) {
                        app.read_aloud(&answer, window, cx);
                    }
                    false
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }
}

impl Request {
    fn poll(self, start: Instant, bytes: &mut [u8]) -> Option<(State, String)> {
        if start.elapsed() >= Duration::from_secs(45) {
            backend::cancel(self.id);
            return Some((
                State::Failed,
                "The local model timed out. Try a shorter question.".into(),
            ));
        }

        let code = backend::reply_poll(self.id, bytes);
        Some(match code {
            0 => return None,
            1 | 2 => {
                let len = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
                let text = markdown::clean(&String::from_utf8_lossy(&bytes[..len]));
                (
                    if code == 1 {
                        State::Streaming
                    } else {
                        State::Complete
                    },
                    text,
                )
            }
            #[cfg(not(axio_apple_voice))]
            -2 => (State::Failed,"Set a local model and completion executable to use conversation. No question was sent online.".into()),
            #[cfg(not(axio_apple_voice))]
            -3 => (State::Failed,"The local model stopped before finishing. Try a shorter question or check the completion program.".into()),
            #[cfg(axio_apple_voice)]
            -2 => (
                State::Failed,
                "The on-device model isn't available. Check Apple Intelligence in System Settings."
                    .into(),
            ),
            _ => (
                State::Failed,
                "I couldn't answer that on this device. Try rephrasing or start a new chat.".into(),
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelling_during_audio_setup_cannot_restart_the_speaker() {
        let mut replies = Replies {
            queued: Some(CString::new("earlier answer").unwrap()),
            ..Replies::default()
        };
        assert!(replies.busy());
        assert!(!replies.speaking);
        replies.quiet();
        assert!(!replies.busy());
        assert!(replies.queued.is_none());
    }

    #[test]
    fn context_only_contains_complete_recent_turns_in_this_chat() {
        let mut d = Dialogue::default();
        for id in 1..=12 {
            d.begin(id, &format!("q{id}"), 0);
            assert!(d.update(id, "answer", State::Complete));
        }
        d.begin(13, "private unfinished turn", 0);
        d.update(13, "partial", State::Stopped);
        d.begin(14, "current", 0);
        assert_eq!(d.context().len(), 6);
        assert_eq!(d.context().first(), Some(&("q7", "answer")));
        assert_eq!(d.context().last(), Some(&("q12", "answer")));
        assert!(Dialogue::default().context().is_empty());
        assert!(!d.update(13, "late", State::Complete));
        assert!(d.update(14, "ok", State::Complete));
        assert!(!d.update(14, "second final", State::Complete));
        assert_eq!(d.turns.last().unwrap().answer, "ok");
    }

    #[test]
    fn partial_or_cancelled_replies_are_never_spoken() {
        for state in [
            State::Thinking,
            State::Streaming,
            State::Stopped,
            State::Failed,
        ] {
            assert!(!state.speak(false));
        }
        assert!(State::Complete.speak(false));
        assert!(!State::Complete.speak(true));
    }
}

#[cfg(all(test, feature = "audio-fixtures"))]
#[path = "local/model_trial.rs"]
mod model_trial;
