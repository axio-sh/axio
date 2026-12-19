//! Dictation edits one selection. Questions may converse locally, read
//! status, show a run or request a confirmation.
//! No event in this protocol can send a prompt or confirm an action.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Dictate,
    Question,
    #[cfg(feature = "voice-local")]
    Conversation,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub project: usize,
    pub chat: usize,
    pub stamp: u64,
    pub turn: Option<u64>,
    pub project_turn: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hold {
    pub id: u64,
    mode: Mode,
    target: Target,
    keyboard: bool,
    pub released: bool,
    sequence: u64,
}

#[derive(Default)]
pub struct Session {
    #[cfg(feature = "voice-local")]
    conversational: bool,
    #[cfg(feature = "voice-local")]
    pub hands_free: Option<HandsFree>,
    next: u64,
    pub active: Option<Hold>,
}

#[cfg(feature = "voice-local")]
#[derive(Clone, Copy)]
pub struct HandsFree {
    pub id: u64,
    pub turn: u64,
    pub can_interrupt: bool,
    target: Target,
}

#[cfg(feature = "voice-local")]
impl HandsFree {
    pub fn matches(self, now: Target) -> bool {
        (self.target.project, self.target.chat, self.target.stamp)
            == (now.project, now.chat, now.stamp)
    }
}

#[derive(Debug, PartialEq)]
pub enum Effect<'a> {
    None,
    Insert(u64, &'a str),
    Status,
    #[cfg(feature = "voice-local")]
    Talk(&'a str),
    #[cfg(feature = "voice-local")]
    EndConversation,
    ConfirmStop(u64),
    ViewRun(u64),
    Refused,
}

impl Session {
    #[cfg(feature = "voice-local")]
    pub fn conversational() -> Self {
        Self {
            conversational: true,
            ..Self::default()
        }
    }

    #[cfg(feature = "voice-local")]
    pub fn start_conversation(&mut self, target: Target) -> Option<u64> {
        if !self.conversational || self.hands_free.is_some() {
            return None;
        }
        let id = self.begin(Mode::Conversation, target, false)?;
        self.hands_free = Some(HandsFree {
            id,
            turn: 1,
            can_interrupt: true,
            target,
        });
        Some(id)
    }

    #[cfg(feature = "voice-local")]
    pub fn resume_conversation(&mut self, previous: u64, now: Target) -> Option<u64> {
        let session = self.hands_free?;
        if session.id != previous || self.active.is_some() {
            return None;
        }
        if !session.matches(now) {
            self.cancel();
            return None;
        }
        let id = self.begin(Mode::Conversation, now, false)?;
        self.hands_free = Some(HandsFree {
            id,
            turn: session.turn + 1,
            can_interrupt: session.can_interrupt,
            target: now,
        });
        Some(id)
    }

    #[cfg(feature = "voice-local")]
    pub fn accepts_interruption(&self, id: u64, now: Target) -> bool {
        self.hands_free
            .is_some_and(|s| s.id == id && s.can_interrupt && s.matches(now))
            && self
                .active
                .is_some_and(|h| h.id == id && !h.released && h.mode == Mode::Conversation)
    }

    #[cfg(feature = "voice-local")]
    pub fn disable_overlap(&mut self, id: u64) -> bool {
        let Some(session) = &mut self.hands_free else {
            return false;
        };
        if session.id != id || !self.active.is_some_and(|h| h.id == id && !h.released) {
            return false;
        }
        session.can_interrupt = false;
        self.active = None;
        true
    }

    fn query<'a>(&self, raw: &'a str, start: Target, now: Target) -> Effect<'a> {
        let words = raw.trim().trim_end_matches(['.', '?']);
        if words.eq_ignore_ascii_case("workspace status")
            || words.eq_ignore_ascii_case("what are my agents doing")
        {
            Effect::Status
        } else if words.eq_ignore_ascii_case("stop this turn") {
            start
                .turn
                .filter(|id| Some(*id) == now.turn)
                .map_or(Effect::Refused, Effect::ConfirmStop)
        } else if words.eq_ignore_ascii_case("show running turn") {
            start
                .project_turn
                .filter(|id| Some(*id) == now.project_turn)
                .map_or(Effect::Refused, Effect::ViewRun)
        } else {
            // A conversational reply is plain text. Never reparse it as an instruction.
            #[cfg(feature = "voice-local")]
            if self.conversational
                && !raw.trim().is_empty()
                && raw.len() <= 4096
                && !raw
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
            {
                return Effect::Talk(raw.trim());
            }
            Effect::Refused
        }
    }
}

#[derive(Clone, Copy)]
pub enum Input {
    Press(Mode),
    Release(Mode),
    Toggle(Mode),
    Cancel,
    Typed,
}

impl Session {
    pub fn begin(&mut self, mode: Mode, target: Target, keyboard: bool) -> Option<u64> {
        if target.stamp == 0 || self.active.is_some() {
            return None;
        }
        self.next += 1;
        self.active = Some(Hold {
            id: self.next,
            mode,
            target,
            keyboard,
            released: false,
            sequence: 0,
        });
        Some(self.next)
    }

    pub fn cancel(&mut self) {
        self.active = None;
        #[cfg(feature = "voice-local")]
        {
            self.hands_free = None;
        }
    }

    pub fn valid(&self, now: Target) -> bool {
        self.active.is_some_and(|h| {
            (h.target.project, h.target.chat, h.target.stamp) == (now.project, now.chat, now.stamp)
        })
    }

    pub fn release(&mut self, mode: Mode, now: Target, keyboard: bool) -> Option<u64> {
        let hold = self.active?;
        if hold.mode != mode || hold.keyboard != keyboard || hold.released {
            return None;
        }
        if !self.valid(now) {
            self.cancel();
            return None;
        }
        self.active.as_mut()?.released = true;
        Some(hold.id)
    }

    pub fn event<'a>(
        &mut self,
        id: u64,
        sequence: u64,
        final_result: bool,
        now: Target,
        words: &'a str,
    ) -> Effect<'a> {
        let Some(hold) = &mut self.active else {
            return Effect::None;
        };
        if hold.id != id || sequence <= hold.sequence {
            return Effect::None;
        }
        hold.sequence = sequence;
        let hold = *hold;
        if !self.valid(now) {
            self.cancel();
            return Effect::Refused;
        }
        if !final_result || !hold.released {
            return Effect::None;
        }
        self.active = None;
        if words.len() > 65_536
            || words.trim().is_empty()
            || words
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        {
            self.cancel();
            return Effect::Refused;
        }
        match hold.mode {
            Mode::Dictate => Effect::Insert(now.stamp, words),
            Mode::Question => self.query(words, hold.target, now),
            #[cfg(feature = "voice-local")]
            Mode::Conversation => {
                let phrase = words.trim().trim_end_matches(['.', '?', '!']);
                if phrase.eq_ignore_ascii_case("stop listening")
                    || phrase.eq_ignore_ascii_case("end conversation")
                {
                    self.cancel();
                    return Effect::EndConversation;
                }
                match self.query(words, hold.target, now) {
                    effect @ (Effect::Talk(_) | Effect::Status) => effect,
                    _ => {
                        self.cancel();
                        Effect::Refused
                    }
                }
            }
        }
    }

    #[cfg(feature = "voice-demo")]
    pub fn holding(&self, mode: Mode) -> bool {
        self.active
            .is_some_and(|hold| hold.mode == mode && !hold.released)
    }

    #[cfg(feature = "voice-demo")]
    pub fn pointer_held(&self, mode: Mode) -> bool {
        self.holding(mode) && self.active.is_some_and(|h| !h.keyboard)
    }

    pub fn handle<'a>(&mut self, input: Input, now: Target, draft: &'a str) -> Effect<'a> {
        use Input::*;
        match input {
            Cancel => self.cancel(),
            Typed => {
                if self.active.is_some() {
                    self.cancel();
                    return Effect::Refused;
                }
                return self.query(draft, now, now);
            }
            Press(mode) | Toggle(mode) if self.active.is_none() => {
                if self.begin(mode, now, matches!(input, Toggle(_))).is_none() {
                    return Effect::Refused;
                }
            }
            Release(mode) | Toggle(mode) => {
                let Some(_id) = self.release(mode, now, matches!(input, Toggle(_))) else {
                    return Effect::None;
                };
                #[cfg(not(feature = "voice-local"))]
                {
                    return self.event(
                        _id,
                        1,
                        true,
                        now,
                        match mode {
                            Mode::Dictate => DICTATION,
                            Mode::Question => "What are my agents doing?",
                        },
                    );
                }
            }
            Press(_) => {}
        }
        Effect::None
    }
}

#[cfg(not(feature = "voice-local"))]
const DICTATION: &str = "Explain how this project handles cancellation.";

#[cfg(test)]
mod delayed {
    use super::*;
    const HERE: Target = Target {
        project: 2,
        chat: 0,
        stamp: 18,
        turn: Some(7),
        project_turn: Some(7),
    };

    #[test]
    fn delayed_finals_require_release_monotonic_sequence_and_current_identity() {
        let mut s = Session::default();
        let id = s.begin(Mode::Dictate, HERE, false).unwrap();
        assert_eq!(s.event(id, 1, true, HERE, "too soon"), Effect::None);
        assert_eq!(s.event(id, 4, false, HERE, "preview"), Effect::None);
        assert_eq!(s.release(Mode::Dictate, HERE, false), Some(id));
        assert_eq!(s.event(id, 3, true, HERE, "old"), Effect::None);
        assert_eq!(s.event(id, 4, true, HERE, "duplicate"), Effect::None);
        assert_eq!(
            s.event(id, 5, true, HERE, "final"),
            Effect::Insert(18, "final")
        );
        assert_eq!(s.event(id, 6, true, HERE, "repeat"), Effect::None);
    }

    #[test]
    fn cancellation_and_switches_invalidate_pending_delivery_even_on_same_revision() {
        let mut s = Session::default();
        for now in [
            Target { project: 3, ..HERE },
            Target { chat: 1, ..HERE },
            Target { stamp: 0, ..HERE },
            Target { stamp: 19, ..HERE },
        ] {
            let old = s.begin(Mode::Dictate, HERE, false).unwrap();
            s.release(Mode::Dictate, HERE, false);
            s.cancel();
            let id = s.begin(Mode::Dictate, HERE, false).unwrap();
            s.release(Mode::Dictate, HERE, false);
            assert_eq!(s.event(old, 1, true, HERE, "cancelled"), Effect::None);
            assert_eq!(s.event(id, 1, true, now, "wrong target"), Effect::Refused);
            assert_eq!(s.event(id, 2, true, HERE, "returned"), Effect::None);
            s.begin(Mode::Dictate, HERE, false).unwrap();
            assert!(s.release(Mode::Dictate, now, false).is_none());
            assert!(s.active.is_none());
        }
    }

    #[test]
    fn view_run_follows_a_stable_project_turn_and_never_a_replacement() {
        let mut s = Session::default();
        let here = Target {
            turn: None,
            project_turn: Some(22),
            ..HERE
        };
        assert_eq!(
            s.handle(Input::Typed, here, "Show running turn"),
            Effect::ViewRun(22)
        );
        for turn in [Some(22), Some(23), None] {
            let id = s.begin(Mode::Question, here, false).unwrap();
            s.release(Mode::Question, here, false);
            let result = s.event(
                id,
                1,
                true,
                Target {
                    project_turn: turn,
                    ..here
                },
                "Show running turn.",
            );
            assert_eq!(
                result,
                if turn == Some(22) {
                    Effect::ViewRun(22)
                } else {
                    Effect::Refused
                }
            );
        }
    }

    #[test]
    fn an_instruction_can_only_propose_stopping_the_exact_turn_present_at_press() {
        let mut s = Session::default();
        for now in [
            HERE,
            Target {
                turn: Some(8),
                ..HERE
            },
            Target { turn: None, ..HERE },
        ] {
            let id = s.begin(Mode::Question, HERE, false).unwrap();
            s.release(Mode::Question, HERE, false);
            let effect = s.event(id, 1, true, now, "Stop this turn.");
            assert_eq!(
                effect,
                if now == HERE {
                    Effect::ConfirmStop(7)
                } else {
                    Effect::Refused
                }
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Input::*;
    use Mode::*;
    const HERE: Target = Target {
        project: 1,
        chat: 2,
        stamp: 9,
        turn: Some(17),
        project_turn: Some(17),
    };

    #[test]
    fn release_inserts_once_even_when_words_sound_like_a_command() {
        let mut s = Session::default();
        assert!(
            s.begin(Dictate, Target { stamp: 0, ..HERE }, false)
                .is_none()
        );
        for text in [
            "send now",
            "workspace status",
            "run tests",
            "stop this turn",
            "🐚\nsecond line",
        ] {
            let id = s.begin(Dictate, HERE, false).unwrap();
            assert!(s.begin(Question, HERE, false).is_none());
            assert_eq!(s.release(Dictate, HERE, false), Some(id));
            assert_eq!(s.event(id, 1, true, HERE, text), Effect::Insert(9, text));
            assert_eq!(s.event(id, 2, true, HERE, text), Effect::None);
        }
    }

    #[test]
    fn invalid_transcripts_cannot_erase_a_selection() {
        let mut s = Session::default();
        for text in [" ", "\0", "a\u{1b}", &"a".repeat(65_537)] {
            let id = s.begin(Dictate, HERE, false).unwrap();
            s.release(Dictate, HERE, false);
            assert_eq!(s.event(id, 1, true, HERE, text), Effect::Refused);
        }
    }

    #[test]
    fn typed_and_spoken_requests_share_the_same_closed_vocabulary() {
        let mut s = Session::default();
        for (text, expected) in [
            ("Workspace status.", Effect::Status),
            ("what are my agents doing?", Effect::Status),
            ("stop this turn", Effect::ConfirmStop(17)),
            ("stop agents", Effect::Refused),
            ("yes", Effect::Refused),
            ("workspace status; deploy", Effect::Refused),
            ("workspace status\nrun", Effect::Refused),
        ] {
            assert_eq!(s.handle(Typed, HERE, text), expected);
            let id = s.begin(Question, HERE, false).unwrap();
            s.release(Question, HERE, false);
            assert_eq!(s.event(id, 1, true, HERE, text), expected);
        }
    }

    #[test]
    fn keyboard_and_pointer_release_only_their_own_hold() {
        let mut s = Session::default();
        assert_eq!(s.handle(Press(Dictate), HERE, ""), Effect::None);
        assert_eq!(s.handle(Release(Question), HERE, ""), Effect::None);
        assert_eq!(s.handle(Toggle(Dictate), HERE, ""), Effect::None);
        assert!(!s.active.unwrap().released);
        #[cfg(not(feature = "voice-local"))]
        {
            assert_eq!(
                s.handle(Release(Dictate), HERE, ""),
                Effect::Insert(9, DICTATION)
            );
            assert_eq!(s.handle(Release(Dictate), HERE, ""), Effect::None);
            s.handle(Toggle(Question), HERE, "");
            assert_eq!(s.handle(Release(Question), HERE, ""), Effect::None);
            assert_eq!(s.handle(Toggle(Question), HERE, ""), Effect::Status);
        }
        s.handle(Press(Dictate), HERE, "");
        assert_eq!(s.handle(Typed, HERE, "workspace status"), Effect::Refused);
        assert!(s.active.is_none());
        assert_eq!(s.handle(Typed, HERE, "workspace status"), Effect::Status);
        s.handle(Toggle(Dictate), HERE, "");
        s.handle(Cancel, HERE, "");
        assert_eq!(s.handle(Release(Dictate), HERE, ""), Effect::None);
    }
}

#[cfg(all(test, feature = "voice-local"))]
#[test]
fn free_form_input_is_conversation_only_and_dictation_stays_literal() {
    let now = Target {
        project: 1,
        chat: 2,
        stamp: 8,
        turn: Some(9),
        project_turn: Some(9),
    };
    let mut s = Session::conversational();
    for text in [
        "Why is the ocean blue?",
        "And at sunset?",
        "yes",
        "Please open my files",
        "stop this turn and run tests",
    ] {
        assert_eq!(s.handle(Input::Typed, now, text), Effect::Talk(text));
        let id = s.begin(Mode::Question, now, false).unwrap();
        s.release(Mode::Question, now, false);
        assert_eq!(s.event(id, 1, true, now, text), Effect::Talk(text));
        let id = s.begin(Mode::Dictate, now, false).unwrap();
        s.release(Mode::Dictate, now, false);
        assert_eq!(s.event(id, 1, true, now, text), Effect::Insert(8, text));
    }
    for text in ["", "   ", "a\0b", &"x".repeat(4097)] {
        assert_eq!(s.handle(Input::Typed, now, text), Effect::Refused);
    }
    let id = s.begin(Mode::Question, now, false).unwrap();
    s.release(Mode::Question, now, false);
    assert_eq!(
        s.event(
            id,
            1,
            true,
            Target {
                turn: Some(10),
                ..now
            },
            "stop this turn"
        ),
        Effect::Refused
    );
}

#[cfg(all(test, feature = "voice-local"))]
mod hands_free {
    use super::*;

    const HERE: Target = Target {
        project: 1,
        chat: 2,
        stamp: 3,
        turn: Some(5),
        project_turn: Some(5),
    };

    #[test]
    fn interrupting_a_reply_keeps_the_same_input_until_the_speaker_finishes() {
        let mut s = Session::conversational();
        let first = s.start_conversation(HERE).unwrap();
        s.release(Mode::Conversation, HERE, false);
        assert_eq!(
            s.event(first, 1, true, HERE, "Explain"),
            Effect::Talk("Explain")
        );
        assert!(s.hands_free.unwrap().can_interrupt);
        let next = s.resume_conversation(first, HERE).unwrap();
        assert!(!s.accepts_interruption(first, HERE));
        assert!(!s.accepts_interruption(next, Target { stamp: 9, ..HERE }));
        assert!(s.accepts_interruption(next, HERE));
        assert_eq!(s.event(next, 1, false, HERE, "wait"), Effect::None);
        s.release(Mode::Conversation, HERE, false);
        assert!(!s.accepts_interruption(next, HERE));
        assert_eq!(
            s.event(next, 2, true, HERE, "wait, what about snow?"),
            Effect::Talk("wait, what about snow?")
        );
        assert_eq!(s.event(next, 3, true, HERE, "duplicate"), Effect::None);
        s.cancel();
        assert!(!s.accepts_interruption(next, HERE));
    }

    #[test]
    fn missing_echo_control_disables_overlap_only_for_the_current_session() {
        let mut s = Session::conversational();
        let id = s.start_conversation(HERE).unwrap();
        assert!(!s.disable_overlap(id + 1));
        assert!(s.disable_overlap(id));
        assert!(s.active.is_none());
        assert!(!s.hands_free.unwrap().can_interrupt);
        let next = s.resume_conversation(id, HERE).unwrap();
        assert!(!s.accepts_interruption(next, HERE));
        assert!(!s.disable_overlap(id));
        assert_eq!(s.active.unwrap().id, next);
        s.cancel();
        s.start_conversation(HERE).unwrap();
        assert!(s.hands_free.unwrap().can_interrupt);
    }

    #[test]
    fn only_a_pause_finishes_a_turn_and_only_that_turn_can_resume() {
        let mut s = Session::conversational();
        let id = s.start_conversation(HERE).unwrap();
        assert_eq!(s.start_conversation(HERE), None);
        assert_eq!(s.resume_conversation(id, HERE), None);
        assert_eq!(s.event(id, 1, false, HERE, "some words"), Effect::None);
        assert_eq!(s.release(Mode::Question, HERE, false), None);
        assert_eq!(s.event(id, 2, true, HERE, "early"), Effect::None);
        assert_eq!(s.release(Mode::Conversation, HERE, false), Some(id));
        assert_eq!(s.event(id, 3, true, HERE, "hello"), Effect::Talk("hello"));
        assert!(s.active.is_none());
        assert_eq!(s.event(id, 4, true, HERE, "again"), Effect::None);
        let second = s.resume_conversation(id, HERE).unwrap();
        assert_ne!(id, second);
        assert_eq!(s.resume_conversation(id, HERE), None);
        assert_eq!(s.event(id, 5, true, HERE, "late"), Effect::None);
        s.release(Mode::Conversation, HERE, false);
        assert_eq!(
            s.event(second, 1, true, HERE, "Stop listening."),
            Effect::EndConversation
        );
        assert_eq!(s.resume_conversation(second, HERE), None);
    }

    #[test]
    fn cancellation_or_a_changed_destination_blocks_the_next_microphone_start() {
        for target in [
            Target { stamp: 0, ..HERE },
            Target { stamp: 4, ..HERE },
            Target { chat: 3, ..HERE },
            Target { project: 2, ..HERE },
            HERE,
        ] {
            let mut s = Session::conversational();
            let id = s.start_conversation(HERE).unwrap();
            s.release(Mode::Conversation, HERE, false);
            assert_eq!(s.event(id, 1, true, HERE, "hello"), Effect::Talk("hello"));
            if target == HERE {
                s.cancel();
            }
            assert_eq!(s.resume_conversation(id, target), None);
            assert!(s.hands_free.is_none());
            let fresh = s.start_conversation(HERE).unwrap();
            assert_eq!(s.resume_conversation(id, HERE), None);
            assert_eq!(s.active.unwrap().id, fresh);
        }
    }

    #[test]
    fn automatic_listening_cannot_initiate_agent_controls_or_insert_text() {
        for (phrase, expected) in [
            ("workspace status", Effect::Status),
            ("end conversation", Effect::EndConversation),
            ("stop this turn", Effect::Refused),
            ("show running turn", Effect::Refused),
            ("", Effect::Refused),
            ("yes", Effect::Talk("yes")),
        ] {
            let mut s = Session::conversational();
            let id = s.start_conversation(HERE).unwrap();
            s.release(Mode::Conversation, HERE, false);
            assert_eq!(s.event(id, 1, true, HERE, phrase), expected);
            if matches!(expected, Effect::Refused | Effect::EndConversation) {
                assert!(s.hands_free.is_none());
            }
        }
    }
}
