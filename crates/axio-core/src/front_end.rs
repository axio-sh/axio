//! Blocking front-end callbacks for one session. Events borrow their payloads
//! for the duration of the call. A GUI can construct its adapter on a worker,
//! or move a `FrontEnd + Send` there, and forward owned updates to its UI thread.

use crate::cost::Spend;
use crate::message::Block;
use crate::provider::{Stop, Usage};
use crate::workspace::{self, Opened, Options, Resume, SetupHost};
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The prompt ended because its front end interrupted it.
pub use crate::agent::ABORTED;

/// The caller owns the adapter and invokes it on the thread running the turn.
/// A blocking question should return on cancellation or connection closure.
pub trait FrontEnd {
    /// Receives an update at the point it occurs, in turn order.
    fn event(&mut self, event: Event<'_>);

    /// Whether the caller should stop the turn. Polled while work is in flight.
    fn interrupted(&mut self) -> bool {
        false
    }

    /// Installs a callback to call after making input available to `interrupted`.
    /// Adapters can clone it for each input producer. `None` ends the
    /// registration, and polling still works without one.
    fn set_input_waker(&mut self, _: Option<InputWake>) {}

    /// Takes queued messages to include with the next tool results.
    fn take_steered(&mut self) -> Vec<String> {
        Vec::new()
    }

    /// Whether a permission question can reach a person.
    fn can_ask_permission(&self) -> bool {
        false
    }

    /// Chooses a zero-based option. Closing the question returns `None`.
    fn permission(&mut self, _: Permission<'_>) -> Option<usize> {
        None
    }

    /// Asks a yes/no question. The default answer is no.
    fn confirm(&mut self, _: &str) -> bool {
        false
    }

    /// Runs a tool the front end owns. Returns `None` to use the local runner.
    fn remote_tool(&mut self, _: &str, _: &Value) -> Option<ToolReply> {
        None
    }
}

/// Wakes the turn thread from an input-producing thread.
pub type InputWake = Arc<dyn Fn() + Send + Sync>;

/// A tool result and any image blocks to send to the model.
pub type ToolReply = (Result<String, String>, Vec<Block>);

/// An ordered permission picker. The core interprets the selected index.
#[derive(Clone, Copy, Debug)]
pub struct Permission<'a> {
    pub prompt: &'a str,
    pub options: &'a [String],
    /// The tool and input for a local call. Relayed child questions omit them.
    pub tool: Option<(&'a str, &'a Value)>,
}

/// Notifications sent to the front end. Each streamed piece is delivered
/// separately, with its original boundaries.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum Event<'a> {
    Text(&'a str),
    Thinking,
    ThinkingText(&'a str),
    ToolCallDelta(&'a str),
    ToolInputDelta(&'a str),
    /// Sent before the corresponding local permission question.
    PermissionPreview {
        name: &'a str,
        input: &'a Value,
    },
    ToolStart {
        name: &'a str,
        input: &'a Value,
    },
    ToolEnd(&'a Result<String, String>),
    /// Bash progress, between its `ToolStart` and `ToolEnd`. `Some` carries
    /// the newest non-blank line the command has printed, cleaned, each time
    /// it changes. `None` comes once, after the command ends, and only if a
    /// `Some` came before it.
    CommandLine(Option<&'a str>),
    /// Usage reported by a model reply.
    Usage(Usage),
    /// Cumulative session spend after a model reply or child result is counted.
    Cost(Spend),
    Stopped(&'a Stop),
    Waiting(&'a str),
    Notice(&'a str),
    /// The prompt returned this error.
    TurnError(&'a str),
    /// The tool just started will finish through `SubagentDone`.
    SubagentPlanned {
        call: &'a str,
        label: &'a str,
    },
    SubagentsRunning(&'a str),
    SubagentStep {
        call: &'a str,
        title: &'a str,
    },
    SubagentDone {
        call: &'a str,
        label: &'a str,
        result: &'a Result<String, String>,
        summary: &'a str,
    },
}

/// Startup policy for a front end that continues a saved session.
pub trait SessionHost: SetupHost {
    /// Whether startup may ask this host about project trust and imports.
    fn interactive_setup(&self) -> bool {
        false
    }
}

/// The identity and working directory of a saved session.
#[derive(Debug, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: String,
    pub path: PathBuf,
    pub cwd: PathBuf,
}

/// A saved session continued by a blocking front end. Keep it on the turn
/// thread and call its methods in order.
pub struct Session {
    info: SessionInfo,
    agent: crate::agent::Agent,
}

impl Session {
    /// Reads the identity and working directory from a resolved session file.
    pub fn directory(path: &Path) -> Result<SessionInfo, String> {
        let err = |e: String| format!("{}: {e}", path.display());
        let file = std::fs::File::open(path).map_err(|e| err(e.to_string()))?;
        let cwd = saved_directory(BufReader::new(file)).map_err(err)?;
        Ok(SessionInfo {
            id: path
                .file_stem()
                .map(|id| id.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: path.to_path_buf(),
            cwd,
        })
    }

    /// Opens the resolved session file using the supplied host's startup policy.
    pub fn resume(
        home: &Path,
        path: &Path,
        host: &mut dyn SessionHost,
        ui: &mut dyn FrontEnd,
    ) -> Result<Self, String> {
        let info = Self::directory(path)?;
        if !info.cwd.is_dir() {
            return Err(format!("{} is not a directory", info.cwd.display()));
        }
        let interactive = host.interactive_setup();
        let options = Options {
            interactive,
            no_import: !interactive,
            resume: Resume::Named(info.path.clone()),
            ..Options::default()
        };
        let Opened::Ready(prepared) = workspace::prepare(home, &info.cwd, &options, host)? else {
            unreachable!("resuming a saved session does not inspect the workspace")
        };
        let mut agent = prepared.agent;
        agent.start(prepared.source, ui)?;
        Ok(Self { info, agent })
    }

    pub fn info(&self) -> &SessionInfo {
        &self.info
    }

    /// Runs a text-only turn, reporting errors through the callback and result.
    pub fn prompt(&mut self, text: &str, ui: &mut dyn FrontEnd) -> Result<(), String> {
        self.agent.prompt_with(text, Vec::new(), ui)
    }

    pub fn end(self, ui: &mut dyn FrontEnd) {
        self.agent.end("prompt_input_exit", ui);
        crate::background::stop_all();
    }
}

fn saved_directory(mut reader: impl BufRead) -> Result<PathBuf, String> {
    let mut header = String::new();
    reader.read_line(&mut header).map_err(|e| e.to_string())?;
    let header: Value =
        serde_json::from_str(&header).map_err(|e| format!("invalid session header: {e}"))?;
    if header["type"] == "session"
        && header["version"] == 1
        && let Some(cwd) = header["cwd"].as_str().map(PathBuf::from)
        && cwd.is_absolute()
    {
        return Ok(cwd);
    }
    Err("the session header has no supported working directory".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{ImportDecision, ImportReview, Notice};

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    struct Host {
        trust_asked_for: Option<PathBuf>,
    }

    impl SetupHost for Host {
        fn notice(&mut self, _: Notice<'_>) {}

        fn trust_project(&mut self, root: &Path, _: &[PathBuf]) -> Result<bool, String> {
            self.trust_asked_for = Some(root.to_path_buf());
            Ok(true)
        }

        fn pick_session(&mut self, _: &[crate::session::Summary]) -> Result<usize, String> {
            panic!("a named session does not ask for a picker")
        }

        fn review_imports(&mut self, _: ImportReview<'_>) -> Result<ImportDecision, String> {
            panic!("the fixture has no configured imports")
        }

        fn choose_import(&mut self, _: &crate::import::Item) -> Result<bool, String> {
            panic!("the fixture has no configured imports")
        }

        fn executable(&mut self) -> Result<PathBuf, String> {
            std::env::current_exe().map_err(|e| e.to_string())
        }
    }

    impl SessionHost for Host {
        fn interactive_setup(&self) -> bool {
            true
        }
    }

    struct Events(Vec<String>);

    impl FrontEnd for Events {
        fn event(&mut self, event: Event<'_>) {
            if let Event::TurnError(error) = event {
                self.0.push(error.to_owned());
            }
        }
    }

    #[test]
    fn resume_uses_the_supplied_host_and_returns_the_saved_identity() {
        let root =
            Scratch(std::env::temp_dir().join(format!("axio-resume-test-{}", std::process::id())));
        let cwd = root.0.join("project");
        std::fs::create_dir_all(cwd.join(".axio")).unwrap();
        std::fs::write(cwd.join(".axio/settings.json"), "{}").unwrap();
        let home = root.0.join("home");
        std::fs::create_dir(&home).unwrap();
        let path = crate::session::Session::create(&root.0.join("sessions"), &cwd)
            .unwrap()
            .path;
        let expected_id = path.file_stem().unwrap().to_str().unwrap();
        let info = Session::directory(&path).unwrap();
        assert_eq!(info.path, path);
        assert_eq!(info.id, expected_id);
        assert_eq!(info.cwd, cwd);

        let mut host = Host {
            trust_asked_for: None,
        };
        let mut events = Events(Vec::new());
        let session = Session::resume(&home, &path, &mut host, &mut events).unwrap();
        assert_eq!(host.trust_asked_for, Some(cwd));
        assert_eq!(session.info(), &info);
        assert!(events.0.is_empty());
    }

    #[test]
    fn saved_workspace_comes_from_the_session_header() {
        use std::io::Cursor;

        let cwd = std::env::temp_dir();
        let valid = serde_json::json!({"type":"session", "version":1, "cwd":cwd}).to_string();
        assert_eq!(saved_directory(Cursor::new(valid.as_bytes())).unwrap(), cwd);
        for bad in [
            r#"{"type":"message","cwd":"/another/project"}"#,
            r#"{"type":"session","version":1,"cwd":"relative/project"}"#,
            "not JSON",
        ] {
            assert!(saved_directory(Cursor::new(bad)).is_err(), "{bad}");
        }
    }
}
