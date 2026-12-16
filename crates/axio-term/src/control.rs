//! What keys mean in an interactive session: sending, steering, stopping
//! and backing out.
//!
//! [`Control`] owns the prompt editor and turns each key and paste into
//! [`Command`]s for the host, given what the host is doing ([`Work`]) and
//! what is open over the editor. It is pure: the host passes the time
//! with every event, and decides what each command does. Keys typed while
//! the host is busy stay in the draft, in order, so type-ahead is never
//! lost.
//!
//! | State | Esc | Ctrl+C |
//! | --- | --- | --- |
//! | Picker open | Close it | Close it and stop any work |
//! | Prompt open | Decline | Decline and stop the turn |
//! | A tool is running | Stop that tool | Stop the turn |
//! | The model is responding | Stop the turn | Stop the turn |
//! | Idle with a draft | Nothing | Clear the draft; Up restores it |
//! | Idle with an empty draft | Nothing | Warn; a second press within 2 s exits |
//!
//! A second Esc within a second of stopping a tool stops the turn. Ctrl+D
//! exits when the draft is empty, Ctrl+O asks for an activity row's
//! details, keeping the draft, Ctrl+R asks to search earlier prompts and
//! Ctrl+Z suspends. Up and Down past the draft's first or last row ask
//! for an older or newer prompt. While the host
//! shows a menu beside the draft ([`Control::set_menu`]), Up, Down, Tab,
//! Enter and Esc are the menu's, after any picker or prompt.
//!
//! A prompt, such as an approval, cannot be answered by stray input: a
//! paste always goes to the draft, and so does every key in the 300 ms
//! after the prompt opens. Enter does nothing in that window. Only keys
//! after it become [`Command::Answer`].

use std::time::{Duration, Instant};

use crate::editor::Editor;
use crate::input::{Event, Key, KeyCode, Modifiers};

#[cfg(test)]
mod tests;

/// After a prompt opens, keys go to the draft for this long.
const GUARD: Duration = Duration::from_millis(300);
/// A second Ctrl+C on an empty idle draft within this time exits.
const EXIT_WINDOW: Duration = Duration::from_secs(2);
/// A second Esc within this time of stopping a tool stops the turn.
const ESCAPE_WINDOW: Duration = Duration::from_secs(1);

const ENTER: Key = Key::plain(KeyCode::Enter);
const ALT_ENTER: Key = Key::new(KeyCode::Enter, Modifiers::ALT);
const SHIFT_ENTER: Key = Key::new(KeyCode::Enter, Modifiers::SHIFT);
const ESC: Key = Key::plain(KeyCode::Escape);
const CTRL_C: Key = Key::ctrl('c');
const CTRL_D: Key = Key::ctrl('d');
const CTRL_J: Key = Key::ctrl('j');
const CTRL_O: Key = Key::ctrl('o');
const CTRL_R: Key = Key::ctrl('r');
const CTRL_Z: Key = Key::ctrl('z');

/// What the host is doing.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Work {
    /// Waiting for a prompt, including while the session starts.
    #[default]
    Idle,
    /// The model is responding.
    Responding,
    /// A tool call is running.
    Tool,
}

/// What the host should do after a key or paste.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command {
    /// The draft or its cursor changed.
    Redraw,
    /// Send the draft as a new prompt. Sent during startup, it waits until
    /// the session is ready.
    Submit(String),
    /// Deliver the draft to the running turn after the current step.
    Steer(String),
    /// Hold the draft as a follow-up for when the turn ends.
    Queue(String),
    /// Stop the running tool call; the turn goes on.
    StopTool,
    /// Stop the turn: the model, every tool and every delegated agent.
    StopTurn,
    /// The picker closed.
    ClosePicker,
    /// A key for the open picker.
    PickerKey(Key),
    /// Up, Down, Tab, Enter or Esc for the menu open beside the draft.
    MenuKey(Key),
    /// The prompt closed, declined.
    Decline,
    /// A key for the open prompt, typed after its guard window.
    Answer(Key),
    /// Ctrl+C on an empty idle draft: say that a second press exits.
    Warn,
    Exit,
    /// Up with no row above the cursor and nothing to restore: the host
    /// may put the latest queued message back with [`Editor::set_text`],
    /// or an older prompt.
    Recall,
    /// Down with no row below the cursor: the host may show a newer
    /// prompt, or the draft kept while browsing.
    Newer,
    /// Ctrl+R: search earlier prompts.
    Search,
    /// Suspend, as Ctrl+Z asks.
    Suspend,
    /// Ctrl+O: open the details of an activity row. The draft is kept.
    Details,
}

/// What is open over the editor.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Layer {
    #[default]
    None,
    Picker,
    Prompt {
        opened: Instant,
    },
}

/// The control state machine. See the [module](self) documentation.
#[derive(Debug, Default)]
pub struct Control {
    editor: Editor,
    work: Work,
    layer: Layer,
    /// When Ctrl+C last warned.
    warned: Option<Instant>,
    /// When Esc last stopped a tool.
    escaped: Option<Instant>,
    /// When a key last went to a draft that is still in the editor.
    typed: Option<Instant>,
    /// Whether keys typed around the open prompt went to the draft.
    guarded: bool,
    /// Whether the host shows a menu beside the draft, such as commands
    /// for a draft that starts with `/`.
    menu: bool,
}

impl Control {
    pub fn new() -> Control {
        Control::default()
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    pub fn editor_mut(&mut self) -> &mut Editor {
        &mut self.editor
    }

    pub fn work(&self) -> Work {
        self.work
    }

    pub fn set_work(&mut self, work: Work) {
        self.work = work;
        if work == Work::Idle {
            self.escaped = None;
        }
    }

    /// Opens a picker, such as for files or commands, which takes keys
    /// until it closes.
    pub fn open_picker(&mut self) {
        self.layer = Layer::Picker;
    }

    /// Opens a prompt, such as an approval or a question, at `now`.
    pub fn open_prompt(&mut self, now: Instant) {
        self.layer = Layer::Prompt { opened: now };
        self.guarded = self
            .typed
            .is_some_and(|typed| now.saturating_duration_since(typed) < GUARD);
    }

    /// Says whether the host shows a menu beside the draft. While it does,
    /// Up, Down, Page Up, Page Down, Tab, Enter and Esc go to the menu.
    /// Every other key still edits the draft.
    pub fn set_menu(&mut self, open: bool) {
        self.menu = open;
    }

    /// Closes the picker or prompt, as when the host has its answer.
    pub fn close(&mut self) {
        self.layer = Layer::None;
        self.guarded = false;
    }

    /// While a prompt opens, typed answers still belong to the draft.
    pub fn prompt_opening(&self, now: Instant) -> bool {
        matches!(self.layer, Layer::Prompt { opened } if now < opened + GUARD)
    }

    /// Whether keys typed just before or after the open prompt appeared
    /// went to the draft, which the prompt should say.
    pub fn guarded(&self) -> bool {
        self.guarded
    }

    /// Handles a key or paste at `now`, appending what the host should do
    /// to `out`. Resizes and replies are the host's and are ignored here.
    pub fn event(&mut self, event: Event, now: Instant, out: &mut Vec<Command>) {
        match event {
            Event::Key(key) => self.key(key, now, out),
            Event::Paste(text) => {
                self.editor.paste(&text);
                out.push(Command::Redraw);
            }
            Event::Focus(_)
            | Event::Resize(_)
            | Event::Reply(_)
            | Event::WheelUp
            | Event::WheelDown => {}
        }
    }

    fn key(&mut self, key: Key, now: Instant, out: &mut Vec<Command>) {
        if key == CTRL_Z {
            out.push(Command::Suspend);
            return;
        }
        let busy = self.work != Work::Idle;
        match self.layer {
            Layer::Picker => {
                if key == ESC || key == CTRL_C {
                    self.close();
                    out.push(Command::ClosePicker);
                    if key == CTRL_C && busy {
                        out.push(Command::StopTurn);
                    }
                } else {
                    out.push(Command::PickerKey(key));
                }
                return;
            }
            Layer::Prompt { .. } => {
                if key == ESC || key == CTRL_C {
                    self.close();
                    out.push(Command::Decline);
                    if key == CTRL_C {
                        out.push(Command::StopTurn);
                    }
                } else if self.prompt_opening(now) {
                    self.guarded = true;
                    if key != ENTER && key != ALT_ENTER {
                        self.draft_key(key, now, out);
                    }
                } else {
                    out.push(Command::Answer(key));
                }
                return;
            }
            Layer::None => {}
        }
        let menu_keys = [
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::PageUp,
            KeyCode::PageDown,
            KeyCode::Tab,
            KeyCode::Enter,
            KeyCode::Escape,
        ];
        if self.menu && key.mods.is_empty() && menu_keys.contains(&key.code) {
            out.push(Command::MenuKey(key));
            return;
        }

        if key == CTRL_C {
            if busy {
                out.push(Command::StopTurn);
            } else if !self.editor.is_empty() {
                self.editor.clear();
                out.push(Command::Redraw);
            } else if self.warned.is_some_and(|warned| now - warned < EXIT_WINDOW) {
                self.warned = None;
                out.push(Command::Exit);
            } else {
                self.warned = Some(now);
                out.push(Command::Warn);
            }
        } else if key == ESC {
            if busy
                && self
                    .escaped
                    .is_some_and(|escaped| now - escaped < ESCAPE_WINDOW)
            {
                self.escaped = None;
                out.push(Command::StopTurn);
            } else if self.work == Work::Tool {
                self.escaped = Some(now);
                out.push(Command::StopTool);
            } else if self.work == Work::Responding {
                out.push(Command::StopTurn);
            }
        } else if key == CTRL_O {
            out.push(Command::Details);
        } else if key == CTRL_R {
            out.push(Command::Search);
        } else if key == CTRL_D && self.editor.is_empty() {
            out.push(Command::Exit);
        } else if key == ENTER && self.editor.backslash_newline() {
            out.push(Command::Redraw);
        } else if key == ENTER || key == ALT_ENTER {
            if self.editor.is_empty() {
                return;
            }
            let draft = self.editor.take();
            // Keys that went out with the draft are not stray.
            self.typed = None;
            out.push(match (busy, key == ALT_ENTER) {
                (false, _) => Command::Submit(draft),
                (true, false) => Command::Steer(draft),
                (true, true) => Command::Queue(draft),
            });
        } else {
            self.draft_key(key, now, out);
        }
    }

    /// A key for the draft.
    fn draft_key(&mut self, key: Key, now: Instant, out: &mut Vec<Command>) {
        let up = key == Key::plain(KeyCode::Up) || key == Key::ctrl('p');
        let down = key == Key::plain(KeyCode::Down) || key == Key::ctrl('n');
        if key == SHIFT_ENTER || key == CTRL_J {
            self.editor.newline();
        } else if !self.editor.key(key) {
            if self.layer != Layer::None {
                return;
            }
            if down {
                out.push(Command::Newer);
                return;
            }
            if !up {
                return;
            }
            if !self.editor.is_empty() || !self.editor.restore() {
                out.push(Command::Recall);
                return;
            }
        }
        self.typed = Some(now);
        out.push(Command::Redraw);
    }
}
