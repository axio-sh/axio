//! The blocking core stays on one worker thread. Owned updates cross to
//! GPUI, and each permission question carries its own one-shot reply.

#[cfg(test)]
#[path = "turn_tests.rs"]
mod tests;

use crate::transcript::{self, Item};
use axio_core::front_end::{Event, FrontEnd, InputWake, Permission, Session};
use axio_core::text;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

pub(crate) enum Update {
    Row(Item),
    Permission(PermissionRequest),
    Done,
}

pub(crate) struct PermissionRequest {
    pub prompt: String,
    pub detail: Option<String>,
    pub options: Vec<String>,
    pub epoch: u64,
    pub answer: mpsc::Sender<Option<usize>>,
}

impl PermissionRequest {
    pub fn reply(self, answer: Option<usize>) {
        let _ = self.answer.send(answer);
    }
}

pub(crate) struct Worker(mpsc::Sender<Request>);

struct Request {
    prompt: String,
    updates: mpsc::Sender<Update>,
    control: Arc<Control>,
}

#[derive(Default)]
struct Control {
    stopped: AtomicBool,
    wake: Mutex<Option<InputWake>>,
}

pub(crate) struct Running {
    pub updates: mpsc::Receiver<Update>,
    control: Arc<Control>,
}

impl Running {
    pub fn stop(&self) {
        self.control.stopped.store(true, Ordering::Relaxed);
        let wake = self.control.wake.lock().unwrap().clone();
        if let Some(wake) = wake {
            wake();
        }
    }

    pub fn stopping(&self) -> bool {
        self.control.stopped.load(Ordering::Relaxed)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Worker {
    pub fn spawn(
        home: PathBuf,
        path: PathBuf,
        cwd: PathBuf,
        focus_epoch: Arc<AtomicU64>,
    ) -> Result<Self, String> {
        let (commands, requests) = mpsc::channel::<Request>();
        std::thread::Builder::new()
            .name("axio-gui-turn".into())
            .spawn(move || {
                let mut session = None;
                for request in requests {
                    let mut ui = Adapter {
                        updates: &request.updates,
                        control: &request.control,
                        focus_epoch: &focus_epoch,
                        cwd: &cwd,
                    };
                    if session.is_none() && !ui.interrupted() {
                        match Session::resume(&home, &path, &mut ui) {
                            Ok(ready) => session = Some(ready),
                            Err(error) => ui.event(Event::TurnError(&error)),
                        }
                    }
                    if ui.interrupted() {
                        ui.event(Event::TurnError(axio_core::front_end::ABORTED));
                    } else if let Some(session) = &mut session {
                        session.prompt(&request.prompt, &mut ui);
                    }
                    let _ = request.updates.send(Update::Done);
                }
                if let Some(session) = session {
                    session.end(&mut Closed);
                }
            })
            .map_err(|e| format!("could not start the turn worker: {e}"))?;
        Ok(Self(commands))
    }

    pub fn send(&self, prompt: String) -> Result<Running, String> {
        let (updates, receiver) = mpsc::channel();
        let control = Arc::new(Control::default());
        self.0
            .send(Request {
                prompt,
                updates,
                control: control.clone(),
            })
            .map_err(|_| "the turn worker has closed".to_string())?;
        Ok(Running {
            updates: receiver,
            control,
        })
    }
}

struct Closed;

impl FrontEnd for Closed {
    fn event(&mut self, _: Event<'_>) {}
}

struct Adapter<'a> {
    updates: &'a mpsc::Sender<Update>,
    control: &'a Control,
    focus_epoch: &'a AtomicU64,
    cwd: &'a std::path::Path,
}

impl FrontEnd for Adapter<'_> {
    fn event(&mut self, event: Event<'_>) {
        if let Some(row) = transcript::row(event, self.cwd) {
            let _ = self.updates.send(Update::Row(row));
        }
    }

    fn interrupted(&mut self) -> bool {
        self.control.stopped.load(Ordering::Relaxed)
    }

    fn set_input_waker(&mut self, wake: Option<InputWake>) {
        *self.control.wake.lock().unwrap() = wake;
    }

    fn can_ask_permission(&self) -> bool {
        true
    }

    fn permission(&mut self, question: Permission<'_>) -> Option<usize> {
        let epoch = self.focus_epoch.load(Ordering::Acquire);
        let (answer, received) = mpsc::channel();
        let request = PermissionRequest {
            prompt: text::clean(question.prompt),
            detail: question.tool.map(|(name, input)| {
                let mut preview = format!("{}\n", text::clean(name));
                let json = serde_json::to_string_pretty(input).unwrap_or_default();
                for ch in json.chars() {
                    // Show directional controls as escapes so a command
                    // cannot rearrange the text in its own permission prompt.
                    if matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
                        preview.extend(ch.escape_unicode());
                    } else {
                        preview.push(ch);
                    }
                }
                preview
            }),
            options: question
                .options
                .iter()
                .map(|option| text::clean(option))
                .collect(),
            epoch,
            answer,
        };
        if self.interrupted() || self.updates.send(Update::Permission(request)).is_err() {
            return None;
        }
        let answer = received.recv().ok().flatten();
        if self.interrupted() || self.focus_epoch.load(Ordering::Acquire) != epoch {
            return None;
        }
        answer
    }

    fn confirm(&mut self, prompt: &str) -> bool {
        self.permission(Permission {
            prompt,
            options: &["Yes".into(), "No".into()],
            tool: None,
        }) == Some(0)
    }
}
