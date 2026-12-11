//! The blocking core stays on one worker thread. Owned updates cross to
//! GPUI, and each permission question carries its own one-shot reply.

#[cfg(test)]
#[path = "turn_tests.rs"]
mod tests;

use crate::transcript::{self, Item};
use axio_core::front_end::{ABORTED, Event, FrontEnd, InputWake, Permission, Session, SessionHost};
use axio_core::text;
use axio_core::workspace::{ImportDecision, ImportReview, Notice, SetupHost};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

pub(crate) enum Update {
    Row(Item),
    Permission(PermissionRequest),
    Done(Result<(), String>),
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
                    let result = (|| {
                        if ui.interrupted() {
                            return Err(ABORTED.into());
                        }
                        if session.is_none() {
                            let mut host = GuiSetupHost(&request.updates);
                            session = Some(host.resume(&home, &path, &mut ui)?);
                        }
                        if ui.interrupted() {
                            return Err(ABORTED.into());
                        }
                        session.as_mut().unwrap().prompt(&request.prompt, &mut ui)
                    })();
                    let _ = request.updates.send(Update::Done(result));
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

struct GuiSetupHost<'a>(&'a mpsc::Sender<Update>);

impl GuiSetupHost<'_> {
    fn resume(
        &mut self,
        home: &Path,
        path: &Path,
        ui: &mut dyn FrontEnd,
    ) -> Result<Session, String> {
        axio_core::private::dir(home).map_err(|e| format!("{}: {e}", home.display()))?;
        axio_core::auth::set_home(home);
        axio_core::private::set_logs(home.join("logs"));
        axio_core::authlog::set_launch("gui");
        Session::resume(home, path, self, ui)
    }
}

impl SessionHost for GuiSetupHost<'_> {}

impl SetupHost for GuiSetupHost<'_> {
    fn notice(&mut self, notice: Notice<'_>) {
        let message = match notice {
            Notice::Untrusted => {
                "Project configuration was left out because it is untrusted.".into()
            }
            Notice::Duplicate(what) => format!("Ignored duplicate {what}."),
            Notice::InvalidRule(rule) => format!("Ignored invalid permission rule {rule}."),
            Notice::SkippedHook(why) => format!("Skipped hook: {why}"),
            Notice::SkippedMcp(why) => format!("Skipped MCP server: {why}"),
            Notice::McpFailed(why) => format!("MCP server failed to start: {why}"),
            Notice::McpPending(line) => line.into(),
            Notice::SkippedRole(why) => format!("Skipped role file: {why}"),
            Notice::ImportLater => return,
        };
        let _ = self.0.send(Update::Row(Item::Notice {
            text: text::clean(&message),
            error: false,
        }));
    }

    fn trust_project(&mut self, _: &Path, _: &[PathBuf]) -> Result<bool, String> {
        Ok(false)
    }

    fn pick_session(&mut self, _: &[axio_core::session::Summary]) -> Result<usize, String> {
        Err("no saved session was selected".into())
    }

    fn review_imports(&mut self, _: ImportReview<'_>) -> Result<ImportDecision, String> {
        Ok(ImportDecision::Later)
    }

    fn choose_import(&mut self, _: &axio_core::import::Item) -> Result<bool, String> {
        Ok(false)
    }

    fn executable(&mut self) -> Result<PathBuf, String> {
        std::env::current_exe().map_err(|e| e.to_string())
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
    cwd: &'a Path,
}

impl FrontEnd for Adapter<'_> {
    fn event(&mut self, event: Event<'_>) {
        // The completion message carries the error once, including failures to resume.
        if matches!(event, Event::TurnError(_)) {
            return;
        }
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
