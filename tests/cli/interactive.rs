//! `axio` with no arguments, run in a pseudo-terminal: typing a prompt,
//! approving and declining a change, stray input, stopping a command and
//! each way out. The test process plays the terminal: it answers the
//! session's device attributes query as a terminal without the kitty
//! keyboard protocol would, tracks the modes the session sets, and
//! checks the terminal's settings and modes after every exit. Nothing
//! here touches the terminal the tests run in: each session runs in its
//! own process group on a new pseudo-terminal, in a private workspace.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::server::{Reply, Server};
use super::{
    ANSWER, ANTHROPIC_ENDPOINT, ANTHROPIC_KEY_VARIABLE, DEV_KEY, ENDPOINT, GO_ENDPOINT,
    GO_KEY_VARIABLE, KEY, KEY_VARIABLE, MODEL, MODELS, READ, SCRIPT, TEXT, Workspace, fixture,
    request_parts, spawning, start,
};

/// Bounds every wait for something the session should already be doing.
const WATCHDOG: Duration = Duration::from_secs(20);
const COLS: u16 = 80;
const ROWS: u16 = 30;
/// Keys typed this long after a prompt appears answer it.
const AFTER_GUARD: Duration = Duration::from_millis(400);

// ---- The terminal ---------------------------------------------------------

/// The modes the session's output sets, and the answers it is owed.
#[derive(Default)]
struct Model {
    bells: usize,
    light: Option<bool>,
    /// Private modes explicitly set (true) or reset (false).
    modes: Vec<(u16, bool)>,
    state: State,
    params: Vec<u8>,
    replies: Vec<u8>,
    capture: Option<Vec<u8>>,
}

#[derive(Default, PartialEq)]
enum State {
    #[default]
    Ground,
    Escape,
    Osc,
    Csi,
}

impl Model {
    fn feed(&mut self, bytes: &[u8]) {
        if let Some(output) = &mut self.capture {
            output.extend_from_slice(bytes);
        }
        for &byte in bytes {
            if byte == 7 && self.state == State::Ground {
                self.bells += 1;
            }
            match (&self.state, byte) {
                (_, 0x18) => self.state = State::Ground,
                (_, 0x1b) => self.state = State::Escape,
                (State::Escape, b']') => self.state = State::Osc,
                (State::Osc, 7) => self.state = State::Ground,
                (State::Osc, _) => {}
                (State::Escape, b'[') => {
                    self.state = State::Csi;
                    self.params.clear();
                }
                (State::Escape, _) => self.state = State::Ground,
                (State::Csi, 0x40..=0x7e) => {
                    self.state = State::Ground;
                    let params = std::mem::take(&mut self.params);
                    self.dispatch(&params, byte);
                }
                (State::Csi, _) => self.params.push(byte),
                (State::Ground, _) => {}
            }
        }
    }

    fn dispatch(&mut self, params: &[u8], last: u8) {
        match (params.first(), last) {
            (Some(b'?'), b'h' | b'l') => {
                let text = std::str::from_utf8(&params[1..]).unwrap_or("");
                if let Ok(mode) = text.split(';').next().unwrap_or("").parse::<u16>() {
                    self.modes.retain(|&(set, _)| set != mode);
                    self.modes.push((mode, last == b'h'));
                }
            }
            (None, b'c') => {
                if self.mode(2031) == Some(true)
                    && let Some(light) = self.light
                {
                    if light {
                        self.replies
                            .extend(b"\x1b]10;rgb:00/00/00\x07\x1b]11;rgb:ffff/ffff/ffff\x1b\\");
                    } else {
                        self.replies
                            .extend(b"\x1b]10;rgb:ff/ff/ff\x07\x1b]11;rgb:0000/0000/0000\x1b\\");
                    }
                    self.replies.extend(b"\x1b]4;6;rgb:00/ff/ff\x07");
                }
                self.replies.extend(b"\x1b[?62;22c");
            }
            _ => {}
        }
    }

    fn mode(&self, mode: u16) -> Option<bool> {
        self.modes
            .iter()
            .find(|&&(set, _)| set == mode)
            .map(|&(_, on)| on)
    }

    /// Bracketed paste and synchronized output off and autowrap on: as
    /// before launch.
    fn assert_restored(&self) {
        assert_ne!(self.mode(2031), Some(true), "colour reports");
        assert_ne!(self.mode(1000), Some(true), "mouse tracking");
        assert_ne!(self.mode(1006), Some(true), "SGR mouse");
        assert_ne!(self.mode(1049), Some(true), "alternate screen");
        assert_eq!(self.mode(1004), Some(false), "focus reports");
        assert_eq!(self.mode(2004), Some(false), "bracketed paste");
        assert_ne!(self.mode(2026), Some(true), "synchronized output");
        assert_ne!(self.mode(7), Some(false), "autowrap");
    }
}

/// A new pseudo-terminal with the system's default settings. Its
/// descriptors close on exec, and are made so under the spawn lock, so
/// no other test's child keeps a copy.
pub(super) fn open() -> (File, OwnedFd) {
    let _spawning = spawning();
    let mut size = libc::winsize {
        ws_row: ROWS,
        ws_col: COLS,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let (mut master, mut slave) = (-1, -1);
    // SAFETY: valid out-pointers; the descriptors are owned below. Some
    // systems declare the size as mutable and others as constant, which a
    // raw mutable pointer satisfies on both.
    let result = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut size,
        )
    };
    assert_eq!(result, 0, "openpty: {}", std::io::Error::last_os_error());
    // SAFETY: openpty returned two new descriptors that nothing else owns.
    let (master, slave) = unsafe { (File::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    // SAFETY: fcntl on owned descriptors.
    unsafe {
        for fd in [master.as_raw_fd(), slave.as_raw_fd()] {
            libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }
        let flags = libc::fcntl(master.as_raw_fd(), libc::F_GETFL);
        libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK);
    }
    (master, slave)
}

/// The settings that raw mode changes, comparable. PENDIN is left out:
/// the kernel sets it when canonical mode returns, to retype input.
fn settings(fd: &OwnedFd) -> ([libc::tcflag_t; 4], Vec<libc::cc_t>) {
    let mut termios = std::mem::MaybeUninit::uninit();
    // SAFETY: tcgetattr fills the struct when it succeeds.
    let termios = unsafe {
        assert_eq!(libc::tcgetattr(fd.as_raw_fd(), termios.as_mut_ptr()), 0);
        termios.assume_init()
    };
    let flags = [
        termios.c_iflag,
        termios.c_oflag,
        termios.c_cflag,
        termios.c_lflag & !libc::PENDIN,
    ];
    (flags, termios.c_cc.to_vec())
}

// ---- The session ----------------------------------------------------------

/// `axio` with no arguments in a pseudo-terminal. Dropping it kills the
/// session and its process group if it still runs.
struct Session {
    master: File,
    /// Kept open so the settings can be read after the session exits.
    slave: OwnedFd,
    child: Child,
    screen: vt100::Parser,
    model: Model,
    /// The settings before the session started.
    before: ([libc::tcflag_t; 4], Vec<libc::cc_t>),
    status: Option<ExitStatus>,
}

impl Session {
    fn start(workspace: &Workspace, script: Option<&Path>) -> Session {
        Session::launch(workspace, script, &[], &[])
    }

    /// A session whose model is served by the loopback server, with a
    /// synthetic key, the test catalogue's prices and these arguments.
    fn responses(workspace: &Workspace, server: &Server, args: &[&str]) -> Session {
        let url = server.url();
        let models = super::usage::catalogue();
        let vars = [
            (MODEL, "fixture-model"),
            (DEV_KEY, KEY),
            (ENDPOINT, url.as_str()),
            (MODELS, models.to_str().unwrap()),
        ];
        Session::launch(workspace, None, args, &vars)
    }

    /// `axio` with these arguments and extra variables.
    fn launch(
        workspace: &Workspace,
        script: Option<&Path>,
        args: &[&str],
        vars: &[(&str, &str)],
    ) -> Session {
        Self::launch_as("axio", workspace, script, args, vars)
    }

    fn launch_as(
        name: &str,
        workspace: &Workspace,
        script: Option<&Path>,
        args: &[&str],
        vars: &[(&str, &str)],
    ) -> Session {
        let (master, slave) = open();
        let before = settings(&slave);
        let io = || Stdio::from(slave.try_clone().unwrap());
        let mut command = Command::new(env!("CARGO_BIN_EXE_axio"));
        command
            .arg0(name)
            .args(args)
            .current_dir(workspace.work())
            .env("AXIO_DIR", workspace.data())
            .envs(workspace.home())
            // A developer's own key, model or endpoint must never reach a test.
            .env_remove(SCRIPT)
            .env_remove(MODEL)
            .env_remove(ENDPOINT)
            .env_remove(KEY_VARIABLE)
            .env_remove(ANTHROPIC_ENDPOINT)
            .env_remove(ANTHROPIC_KEY_VARIABLE)
            .env_remove(GO_ENDPOINT)
            .env_remove(GO_KEY_VARIABLE)
            // The file fixture is available only in debug builds.
            .env("AXIO_DEV_AUTH_FIXTURE", "1")
            .env_remove(DEV_KEY)
            .env_remove(MODELS)
            .env("TERM", "xterm-256color")
            .env_remove("NO_COLOR")
            .stdin(io())
            .stdout(io())
            .stderr(io());
        if let Some(script) = script {
            command.env(SCRIPT, script);
        }
        command.envs(vars.iter().copied());
        // SAFETY: setpgid is async-signal-safe.
        unsafe {
            command.pre_exec(|| {
                if libc::setpgid(0, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = start(&mut command);
        drop(command);
        let mut session = Session {
            master,
            slave,
            child,
            screen: vt100::Parser::new(
                NonZeroU16::new(ROWS).unwrap(),
                NonZeroU16::new(COLS).unwrap(),
                1_000,
            ),
            model: Model::default(),
            before,
            status: None,
        };
        session.until("the editor or initial trust review", |screen| {
            screen.contains("Ask Axio")
                || screen.contains("Trust the settings in this folder?")
                || screen.contains("in this folder?")
        });
        assert_ne!(settings(&session.slave), session.before, "raw mode");
        assert_eq!(session.model.mode(1004), Some(true), "focus reports");
        assert_eq!(session.model.mode(2004), Some(true), "bracketed paste");
        session
    }

    /// Reads what the session wrote, answering its queries.
    fn pump(&mut self) {
        let mut buffer = [0; 4096];
        loop {
            match self.master.read(&mut buffer) {
                Ok(0) => return,
                Ok(count) => {
                    let bytes = &buffer[..count];
                    self.screen.process(bytes);
                    self.model.feed(bytes);
                    let replies = std::mem::take(&mut self.model.replies);
                    if !replies.is_empty() {
                        self.send(&replies);
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return,
                // Linux reports EIO once no process holds the other side.
                Err(error) if error.raw_os_error() == Some(libc::EIO) => return,
                Err(error) => panic!("reading the terminal: {error}"),
            }
        }
    }

    /// Writes input, reading output whenever the input queue is full.
    fn send(&mut self, mut bytes: &[u8]) {
        let deadline = Instant::now() + WATCHDOG;
        while !bytes.is_empty() {
            match self.master.write(bytes) {
                Ok(count) => bytes = &bytes[count..],
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "the session stopped reading");
                    self.pump();
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(error) => panic!("writing to the terminal: {error}"),
            }
        }
    }

    /// The visible screen and the scrollback above it.
    fn contents(&mut self) -> String {
        let screen = self.screen.screen_mut();
        let cols = screen.size().1.get();
        screen.set_scrollback(usize::MAX);
        let back = screen.scrollback();
        let mut rows = Vec::new();
        for offset in (1..=back).rev() {
            screen.set_scrollback(offset);
            rows.extend(screen.rows(0, cols).next());
        }
        screen.set_scrollback(0);
        rows.extend(screen.rows(0, cols));
        rows.join("\n")
    }

    /// Waits until `done` holds for the contents, reading output meanwhile.
    fn until(&mut self, what: &str, done: impl Fn(&str) -> bool) {
        let deadline = Instant::now() + WATCHDOG;
        loop {
            self.pump();
            let contents = self.contents();
            if done(&contents) {
                return;
            }
            if let Some(status) = self.child.try_wait().unwrap() {
                self.status = Some(status);
                self.pump();
                let contents = self.contents();
                if done(&contents) {
                    return;
                }
                panic!("the session exited ({status}) before {what}:\n{contents}");
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}:\n{contents}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The visible screen only, without the scrollback above it.
    fn visible(&self) -> String {
        self.screen.screen().contents()
    }

    /// Changes the window size, which the session notices within its tick.
    fn resize(&mut self, cols: u16, rows: u16) {
        self.pump();
        self.screen.screen_mut().set_size(
            NonZeroU16::new(rows).unwrap(),
            NonZeroU16::new(cols).unwrap(),
        );
        let size = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: sets the size of the pseudo-terminal this session owns.
        let result = unsafe { libc::ioctl(self.master.as_raw_fd(), libc::TIOCSWINSZ, &size) };
        assert_eq!(result, 0, "TIOCSWINSZ: {}", std::io::Error::last_os_error());
    }

    fn shows(&mut self, text: &str) {
        self.until(text, |contents| contents.contains(text));
    }

    /// Waits for the turn to end: the footer's stop hint goes away.
    fn idle(&mut self) {
        self.until("the turn to end", |contents| {
            !contents.contains("Esc stops")
        });
    }

    fn type_until(&mut self, bytes: &[u8], expect: &str) {
        self.send(bytes);
        self.shows(expect);
    }

    /// Waits for the session to exit, then checks that the terminal's
    /// settings and modes are back as they were.
    fn exit(&mut self) -> ExitStatus {
        let deadline = Instant::now() + WATCHDOG;
        let status = loop {
            self.pump();
            if let Some(status) = self.status.or(self.child.try_wait().unwrap()) {
                self.pump();
                break status;
            }
            assert!(Instant::now() < deadline, "the session did not exit");
            std::thread::sleep(Duration::from_millis(5));
        };
        self.status = Some(status);
        assert_eq!(settings(&self.slave), self.before, "terminal settings");
        self.model.assert_restored();
        status
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.status.is_none() && self.child.try_wait().ok().flatten().is_none() {
            let group = -(self.child.id() as libc::pid_t);
            // SAFETY: signals the process group this session started.
            unsafe { libc::kill(group, libc::SIGKILL) };
            let _ = self.child.wait();
        }
    }
}

/// The records of the one session log in the workspace's data folder.
fn session_log(workspace: &Workspace) -> Vec<Value> {
    let dir = workspace.data().join("sessions");
    let logs: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "jsonl")
        })
        .collect();
    let [log] = &logs[..] else {
        panic!("expected one session log: {logs:?}");
    };
    fs::read_to_string(log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// A script that reads notes.txt, edits it, then answers.
fn edit_script(workspace: &Workspace) -> PathBuf {
    workspace.put("work/notes.txt", "a draft\n");
    workspace.put(
        "edit.json",
        r#"{"replies": [
            [{"tool_call": {"id": "read-1", "name": "read_file", "arguments": {"path": "notes.txt"}}}],
            [{"tool_call": {"id": "edit-1", "name": "edit_file", "arguments": {"path": "notes.txt", "old_text": "draft", "new_text": "final"}}}],
            [{"text": "Done.\n"}]
        ]}"#,
    );
    workspace.0.join("edit.json")
}

/// The proposed edit, as the approval shows it.
const PROPOSAL: &str = "Edit notes.txt · +1 −1";

// ---- Tests ----------------------------------------------------------------

#[path = "interactive/background.rs"]
mod background;
#[path = "interactive/commands.rs"]
mod commands;
#[path = "interactive/environment.rs"]
mod environment;
#[path = "interactive/find.rs"]
mod find;
#[path = "interactive/markdown.rs"]
mod markdown;
#[path = "interactive/mentions.rs"]
mod mentions;
#[path = "interactive/outputs.rs"]
mod outputs;
#[path = "interactive/permissions.rs"]
mod permissions;
#[path = "interactive/resume.rs"]
mod resume;
#[path = "interactive/scenario.rs"]
mod scenario;
#[path = "interactive/search.rs"]
mod search;
#[path = "interactive/trust.rs"]
mod trust;
#[path = "interactive/undo.rs"]
mod undo;
#[path = "interactive/withheld.rs"]
mod withheld;

#[test]
fn no_arguments_open_a_session_only_when_stdin_and_stdout_are_terminals() {
    let workspace = Workspace::new();
    let (mut master, slave) = open();
    let before = settings(&slave);
    let terminal = || Stdio::from(slave.try_clone().unwrap());
    let run = |stdin: Stdio, stdout: Stdio| {
        start(
            Command::new(env!("CARGO_BIN_EXE_axio"))
                .current_dir(workspace.work())
                .env("AXIO_DIR", workspace.data())
                .envs(workspace.home())
                .env_remove(MODEL)
                .env_remove(ENDPOINT)
                .env_remove(KEY_VARIABLE)
                .env_remove(ANTHROPIC_ENDPOINT)
                .env_remove(ANTHROPIC_KEY_VARIABLE)
                .env_remove(GO_ENDPOINT)
                .env_remove(GO_KEY_VARIABLE)
                // The file fixture is available only in debug builds.
                .env("AXIO_DEV_AUTH_FIXTURE", "1")
                .env_remove(DEV_KEY)
                .env_remove(MODELS)
                .env(SCRIPT, fixture("answer.json"))
                .stdin(stdin)
                .stdout(stdout)
                .stderr(Stdio::piped()),
        )
    };

    let output = run(terminal(), Stdio::piped()).wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).starts_with("Axio\n\nUsage: axio"));
    assert_eq!(settings(&slave), before, "no raw mode");

    // The usage is longer than some systems' terminal buffers, so it is
    // read while the child runs.
    let mut child = run(Stdio::null(), terminal());
    let mut shown = Vec::new();
    let deadline = Instant::now() + WATCHDOG;
    let status = loop {
        let mut buffer = [0; 4096];
        match master.read(&mut buffer) {
            Ok(count) => shown.extend_from_slice(&buffer[..count]),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if let Some(status) = child.try_wait().unwrap() {
                    break status;
                }
                assert!(Instant::now() < deadline, "the usage did not finish");
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("reading the terminal: {error}"),
        }
    };
    let _ = master.read_to_end(&mut shown);
    assert!(status.success());
    let mut stderr = Vec::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_end(&mut stderr)
        .unwrap();
    assert!(stderr.is_empty());
    assert!(
        String::from_utf8_lossy(&shown).contains("Usage: axio"),
        "{shown:?}"
    );
    assert_eq!(settings(&slave), before, "no raw mode");
    assert!(!workspace.data().exists());
}

#[test]
fn a_prompt_gets_the_scripted_answer_and_the_session_is_recorded() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"Say hello", "› Say hello");
    session.type_until(b"\r", "Hello from the script.");
    session.shows("Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());

    let records = session_log(&workspace);
    let kinds: Vec<&str> = records
        .iter()
        .map(|record| record["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["session", "prompt", "commit", "item", "commit"]);
    assert_eq!(records[1]["body"]["text"], "Say hello");
    assert_eq!(records[3]["body"]["type"], "message");
    assert_eq!(records[3]["body"]["text"], "Hello from the script.\n");
}

#[test]
fn the_step_limit_setting_ends_an_interactive_turn_too() {
    let workspace = Workspace::new();
    let script = super::looping(&workspace, 4);
    workspace.put("data/user-settings.json", r#"{"turn": {"max_steps": 2}}"#);
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Loop", "› Loop");
    session.type_until(
        b"\r",
        "Reached the step limit of 2 requests; the last reply still called tools.",
    );
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn proposal_toggles_whitespace_without_approving() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    let original = "keep\r\n\ta draft  \r\nlast";
    workspace.put("work/notes.txt", original);
    let mut session = Session::launch(&workspace, Some(&script), &[], &[("NO_COLOR", "1")]);
    session.type_until(b"Finish the notes\r", "d full diff");
    session.type_until(b"d", "Proposed diff");
    session.type_until(b"w", "→···a·draft··␍␊");
    session.shows("2 + →···a·final··␍␊");
    session.shows("1   keep␍␊");
    session.shows("3   last∅");
    session.type_until(b"yw", "a final");
    assert!(!session.contents().contains("␊"));
    session.type_until(b"q", "d full diff");
    session.type_until(b"n", "Done.");
    assert_eq!(workspace.get("work/notes.txt"), original);
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn proposal_highlights_only_changed_words_without_colour() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    let mut session = Session::launch(&workspace, Some(&script), &[], &[("NO_COLOR", "1")]);
    session.type_until(b"Finish the notes\r", "d full diff");
    session.type_until(b"d", "Proposed diff");
    let screen = session.screen.screen();
    for row in [1, 2] {
        assert!(!screen.cell(row, 7).unwrap().inverse());
        assert!(screen.cell(row, 9).unwrap().inverse());
        assert!(screen.cell(row, 13).unwrap().inverse());
        assert!(!screen.cell(row, 14).unwrap().inverse());
    }
    session.type_until(b"q", "d full diff");
    session.type_until(b"n", "Done.");
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn an_approval_rings_once_unless_the_terminal_reports_focus() {
    for (focus, expected) in [("\x1b[I", 0), ("\x1b[I\x1b[O", 1), ("", 1)] {
        let workspace = Workspace::new();
        let script = edit_script(&workspace);
        let mut session = Session::start(&workspace, Some(&script));
        session.type_until(
            format!("{focus}Finish the notes\r").as_bytes(),
            "y yes · n no · Esc declines",
        );
        session.type_until(b"y", "Done.");
        session.idle();
        session.send(b"\x04");
        assert!(session.exit().success());
        assert_eq!(session.model.bells, expected, "{focus:?}");
    }
}

#[test]
fn an_edit_waits_for_approval_with_its_diff_and_yes_applies_it() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Finish the notes\r", PROPOSAL);
    let contents = session.contents();
    assert!(contents.contains("1 - a draft"), "{contents}");
    assert!(contents.contains("1 + a final"), "{contents}");
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");

    session.shows("y yes · n no · Esc declines");
    session.type_until(b"y", "Done.");
    assert_eq!(workspace.get("work/notes.txt"), "a final\n");
    session.shows("Edited notes.txt");
    session.idle();
    // Ctrl+C on an empty idle draft warns, and a second press exits.
    session.type_until(b"\x03", "Press Ctrl+C again to exit");
    session.send(b"\x03");
    assert!(session.exit().success());

    let records = session_log(&workspace);
    let result = records
        .iter()
        .find(|record| record["body"]["call_id"] == "edit-1" && record["body"]["status"] == "done")
        .expect("the edit's result");
    assert_eq!(
        result["body"]["output"],
        "Edited notes.txt: +1 -1, first changed line 1."
    );
}

#[test]
fn declining_an_edit_changes_nothing_and_tells_the_model() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    let notes = workspace.work().join("notes.txt");
    let before = fs::metadata(&notes).unwrap();
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Finish the notes\r", PROPOSAL);
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"n", "Done.");
    session.shows("Declined: edit notes.txt");
    session.send(b"\x04");
    assert!(session.exit().success());

    let after = fs::metadata(&notes).unwrap();
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());
    assert_eq!(after.ino(), before.ino());
    let names: Vec<_> = fs::read_dir(workspace.work())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["notes.txt"], "no temporary file is left");
    let records = session_log(&workspace);
    let result = records
        .iter()
        .find(|record| {
            record["body"]["call_id"] == "edit-1" && record["body"]["type"] == "tool_result"
        })
        .expect("the edit's result");
    assert_eq!(result["body"]["status"], "not_run");
    assert!(
        result["body"]["output"]
            .as_str()
            .unwrap()
            .starts_with("Declined"),
        "{result}"
    );
}

#[test]
fn a_file_that_changes_while_its_edit_waits_withdraws_the_approval() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Finish the notes\r", PROPOSAL);
    workspace.put("work/notes.txt", "a draft\nmore\n");
    std::thread::sleep(AFTER_GUARD);
    session.type_until(
        b"y",
        "notes.txt changed since this edit was proposed. Nothing was written.",
    );
    session.shows("Done.");
    assert_eq!(workspace.get("work/notes.txt"), "a draft\nmore\n");
    session.send(b"\x04");
    assert!(session.exit().success());

    let records = session_log(&workspace);
    let result = records
        .iter()
        .find(|record| {
            record["body"]["call_id"] == "edit-1" && record["body"]["type"] == "tool_result"
        })
        .expect("the edit's result");
    assert_eq!(result["body"]["status"], "failed");
}

#[test]
fn rebound_enter_cannot_answer_an_approval() {
    let workspace = Workspace::new();
    workspace.put("data/keybindings.conf", "Enter = F8\n");
    let script = edit_script(&workspace);
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Finish the notes\x1b[19~", PROPOSAL);
    session.shows("y yes · n no · Esc declines");
    session.type_until(b"\x1b[19~n", "Done.");
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn stray_input_never_answers_an_approval() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Finish the notes\r", PROPOSAL);
    // A key typed as the prompt appears goes to the draft, and the
    // prompt says so.
    session.type_until(b"y", "went to the draft");
    session.shows("› y");
    // So does a paste, whenever it comes.
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"\x1b[200~y\r\x1b[201~", "› yy");
    let contents = session.contents();
    assert!(contents.contains(PROPOSAL), "still open:\n{contents}");
    assert!(!contents.contains("Done."), "{contents}");
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");

    session.type_until(b"n", "Done.");
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
    // The draft survived the prompt.
    session.shows("› yy");
    session.idle();
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn escape_stops_a_running_command_and_the_turn_goes_on() {
    // Nested so the folder never fits one row, wherever the temporary
    // folder is.
    let outer = Workspace::new();
    let workspace = Workspace(outer.0.join("nested-".repeat(12)));
    fs::create_dir_all(workspace.work()).unwrap();
    workspace.put(
        "work/tree.sh",
        "sleep 30 &\necho $! > child.tmp\nmv child.tmp child.pid\nwait\n",
    );
    workspace.put(
        "stop.json",
        r#"{"replies": [
            [{"tool_call": {"id": "tree", "name": "shell", "arguments": {"command": "sh tree.sh"}}}],
            [{"text": "Carried on.\n"}]
        ]}"#,
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("stop.json")));
    session.type_until(b"Wait\r", "Run sh tree.sh");
    // The approval names the folder the command runs in, shortened from
    // the start to fit, and says that no sandbox contains it.
    session.shows("no sandbox");
    session.shows("…");
    session.shows("/work");
    std::thread::sleep(AFTER_GUARD);
    session.send(b"y");
    let pid_file = workspace.work().join("child.pid");
    let deadline = Instant::now() + WATCHDOG;
    while !pid_file.exists() {
        assert!(Instant::now() < deadline, "the command did not start");
        session.pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    let sleeper: libc::pid_t = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    session.shows("Running sh tree.sh");

    session.send(b"\x1b");
    session.shows("Carried on.");
    session.shows("stopped by you");
    let deadline = Instant::now() + Duration::from_secs(5);
    // SAFETY: probes a process id without signalling it.
    while unsafe { libc::kill(sleeper, 0) } == 0 {
        assert!(Instant::now() < deadline, "the command's child survived");
        std::thread::sleep(Duration::from_millis(10));
    }
    session.send(b"\x04");
    assert!(session.exit().success());

    let records = session_log(&workspace);
    let result = records
        .iter()
        .find(|record| {
            record["body"]["call_id"] == "tree" && record["body"]["type"] == "tool_result"
        })
        .expect("the command's result");
    assert_eq!(result["body"]["status"], "failed");
    assert!(
        result["body"]["output"]
            .as_str()
            .unwrap()
            .starts_with("Stopped by the user"),
        "{result}"
    );
}

#[test]
fn a_running_command_shows_its_latest_lines_and_time_and_its_details_open_later() {
    let workspace = Workspace::new();
    workspace.put(
        "work/live.sh",
        "i=1\nwhile [ $i -le 8 ]; do echo line-$i; i=$((i+1)); done\n\
         while [ ! -f go ]; do sleep 0.05; done\necho finished\n",
    );
    workspace.put(
        "live.json",
        r#"{"replies": [
            [{"tool_call": {"id": "live", "name": "shell", "arguments": {"command": "sh live.sh"}}}],
            [{"text": "All done.\n"}]
        ]}"#,
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("live.json")));
    session.type_until(b"Go\r", "Run sh live.sh");
    std::thread::sleep(AFTER_GUARD);
    session.send(b"y");
    // While it runs, the command shows its last five lines and its time.
    session.until("the latest lines", |contents| {
        contents.contains("line-4") && contents.contains("line-8")
    });
    assert!(
        !session.contents().contains("line-3"),
        "{}",
        session.contents()
    );
    session.shows("Running sh live.sh · 1 s");
    workspace.put("work/go", "");
    session.shows("All done.");
    session.shows("Ran sh live.sh · done in ");
    // A command that succeeds folds its output away.
    assert!(
        !session.contents().contains("line-8"),
        "{}",
        session.contents()
    );

    // Ctrl+O lists the activity rows, and Enter shows one's details.
    session.type_until(b"\x0f", "Enter shows its details");
    session.send(b"\r");
    session.until("the details", |contents| {
        contents.contains("$ sh live.sh")
            && contents.contains("line-1")
            && contents.contains("finished")
    });
    session.send(b"\x04");
    assert!(session.exit().success());
}

const MESSAGES_TEXT: &[u8] = include_bytes!("../../crates/axio-anthropic/tests/fixtures/text.sse");

#[test]
fn ctrl_c_stops_a_streaming_messages_reply_and_the_session_goes_on() {
    // Stall after the first text delta, until the client goes away.
    let second = MESSAGES_TEXT
        .windows(7)
        .position(|window| window == b"\", wor\"")
        .unwrap();
    let stall = MESSAGES_TEXT[..second]
        .windows(6)
        .rposition(|window| window == b"event:")
        .unwrap();
    let workspace = Workspace::new();
    let server = Server::start(vec![
        Reply::stream(MESSAGES_TEXT).stall_after(stall),
        Reply::stream(MESSAGES_TEXT),
    ]);
    let url = server.url().replace("/v1/responses", "/v1/messages");
    let vars = [
        (MODEL, "anthropic:fixture-model"),
        (DEV_KEY, KEY),
        (ANTHROPIC_ENDPOINT, url.as_str()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    session.type_until(b"Say hello\r", "› Say hello");
    let (head, _) = request_parts(&server.request());
    assert!(head.starts_with("post /v1/messages http/1.1\r\n"), "{head}");
    match server.next() {
        super::server::Event::Prefix => {}
        event => panic!("expected the stalled prefix, got {event:?}"),
    }
    session.shows("Hello");
    session.type_until(b"\x03", "Stopped.");
    // The connection is closed rather than read to its end, and the
    // editor is ready for the next prompt, which runs.
    server.closed();
    session.idle();
    session.type_until(b"Again\r", "Hello, world. 雪🌱");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    server.request();
    server.closed();
    assert!(server.finish().is_empty());

    let records = session_log(&workspace);
    let kinds: Vec<&str> = records
        .iter()
        .map(|record| record["kind"].as_str().unwrap())
        .collect();
    let stopped = records
        .iter()
        .find(|record| record["kind"] == "interrupted")
        .expect("the stopped turn is recorded");
    assert_eq!(stopped["body"]["stop"], "cancelled", "{kinds:?}");
    assert_eq!(kinds.iter().filter(|kind| **kind == "prompt").count(), 2);
    let contents = session.contents();
    assert!(!contents.contains(KEY));
    for record in &records {
        assert!(!record.to_string().contains(KEY));
    }
}

#[test]
fn hidden_reasoning_keeps_activity_available() {
    let workspace = Workspace::new();
    let reply = include_bytes!("../../crates/axio-openai/tests/fixtures/reasoning.sse");
    let server = Server::start(vec![Reply::stream(reply)]);
    let mut session = Session::responses(&workspace, &server, &[]);
    session.type_until(b"/settings\r", "Settings · default");
    session.type_until(b"\x1b[F\x1b[A\x1b[C", "hidden");
    session.type_until(b"\r", "Settings saved to default");
    session.type_until(b"First\r", "Short answer.");
    session.idle();
    session.type_until(b"\x14", "Activity · 0 calls");
    assert!(!session.contents().contains("Weighing the question."));
    session.send(b"\x04");
    assert!(session.exit().success());
    server.request();
    server.closed();
}

#[test]
fn summary_fold_preserves_the_draft_and_only_shows_provider_summaries() {
    let workspace = Workspace::new();
    let reply = include_bytes!("../../crates/axio-openai/tests/fixtures/reasoning.sse");
    let server = Server::start(vec![Reply::stream(reply), Reply::stream(reply)]);
    let mut session = Session::responses(&workspace, &server, &[]);
    session.type_until(b"First\r", "Short answer.");
    session.idle();
    assert!(!session.contents().contains("Weighing the question."));
    session.shows("Thought ·");
    session.type_until(b"draft\x14", "Weighing the question.");
    session.shows("Answering briefly.");
    session.shows("› draft");
    session.send(b"\x14");
    session.until("fold summary", |s| !s.contains("Weighing the question."));
    session.type_until(b"\x14", "Answering briefly.");
    session.type_until(b"\x15Second\r", "› Second");
    session.idle();
    session.shows("Weighing the question.");
    session.send(b"\x04");
    assert!(session.exit().success());
    server.request();
    server.closed();
    server.request();
}

#[test]
fn activity_fold_excludes_unlabelled_reasoning() {
    let workspace = Workspace::new();
    workspace.put("work/note", "line\n");
    workspace.put("activity.json", r#"{"replies":[
        [{"reasoning":"private marker"},{"tool_call":{"id":"r","name":"read_file","arguments":{"path":"note"}}}],
        [{"text":"Ready."}]
    ]}"#);
    let mut session = Session::start(&workspace, Some(&workspace.0.join("activity.json")));
    session.model.capture = Some(Vec::new());
    session.type_until(b"Read\r", "Ready.");
    session.idle();
    session.type_until(b"\x14", "Activity · 1 call");
    session.shows("Read note");
    session.send(b"\x14");
    session.until("fold activity", |s| !s.contains("Activity · 1 call"));
    assert!(
        !String::from_utf8_lossy(session.model.capture.as_ref().unwrap())
            .contains("private marker")
    );
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn a_retry_wait_counts_down_and_escape_stops_the_turn() {
    let workspace = Workspace::new();
    let limited = Reply::status(
        429,
        "application/json",
        r#"{"error":{"message":"synthetic","type":"requests","code":"rate_limit_exceeded"}}"#,
    )
    .header("retry-after", "30");
    let server = Server::start(vec![limited, Reply::stream(TEXT)]);
    let mut session = Session::responses(&workspace, &server, &[]);
    session.type_until(b"Say hello\r", "› Say hello");
    session.shows("Rate limited by openai · retrying in 30 s (attempt 2 of 4) · Esc stops");
    // The row counts down once a second.
    session.shows("Rate limited by openai · retrying in 28 s (attempt 2 of 4)");
    session.type_until(b"\x1b", "Stopped.");
    session.idle();
    assert!(!session.contents().contains("Rate limited"));
    server.request();
    server.closed();
    // The next prompt is the next request: nothing was sent again.
    session.type_until(b"Again\r", "Hello, world. 雪🌱");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    let (_, body) = request_parts(&server.request());
    assert_eq!(
        body["input"].as_array().unwrap().last().unwrap()["content"],
        "Again"
    );
    server.closed();
    assert!(server.finish().is_empty());

    let records = session_log(&workspace);
    let stopped = records
        .iter()
        .find(|record| record["kind"] == "interrupted")
        .expect("the stopped turn is recorded");
    assert_eq!(stopped["body"]["stop"], "cancelled");
}

#[test]
fn a_reply_that_breaks_off_is_marked_discarded_and_its_open_line_dropped() {
    let workspace = Workspace::new();
    // A reply that streams one finished line and part of another, then
    // ends before it completes.
    let error = std::str::from_utf8(include_bytes!(
        "../../crates/axio-openai/tests/fixtures/error.sse"
    ))
    .unwrap();
    let cut = error[..error.find("event: error").unwrap()].replace(
        r#""delta":"Partial ""#,
        r#""delta":"Abandoned line\nAnd unfin""#,
    );
    let server = Server::start(vec![Reply::stream(cut.as_bytes()), Reply::stream(TEXT)]);
    let mut session = Session::responses(&workspace, &server, &[]);
    session.type_until(b"Say hello\r", "› Say hello");
    session.shows("Hello, world. 雪🌱");
    session.idle();
    // The finished line may have reached scrollback before the reply
    // broke off, depending on when the screen was last drawn. Either way
    // it stays above the notice, which says it is not part of the answer,
    // and the open line is gone.
    shows_wrapped(
        &mut session,
        "The reply broke off. Axio discarded the partial reply and is trying again.",
    );
    assert!(!session.contents().contains("the text above"));
    let contents = session.contents();
    let notice = contents.find("The reply broke off").unwrap();
    assert!(!contents[notice..].contains("Abandoned line"), "{contents}");
    assert!(
        contents[notice..].contains("Hello, world. 雪🌱"),
        "{contents}"
    );
    assert!(!contents.contains("And unfin"), "{contents}");
    session.send(b"\x04");
    assert!(session.exit().success());
    for _ in 0..2 {
        server.request();
        server.closed();
    }
    assert!(server.finish().is_empty());

    let records = session_log(&workspace);
    let items: Vec<&Value> = records
        .iter()
        .filter(|record| record["kind"] == "item")
        .map(|record| &record["body"])
        .collect();
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["text"], "Hello, world. 雪🌱");
}

#[test]
fn setup_uses_the_alpha_launcher_in_the_terminal() {
    let workspace = Workspace::new();
    let mut session = Session::launch_as("/example/bin/axio-alpha", &workspace, None, &[], &[]);
    let compact = |text: &str| text.split_whitespace().collect::<String>();
    session.until("alpha setup", |text| {
        compact(text).contains("axio-alphaauthsetPROVIDER")
    });
    session.send(b"/help\r");
    session.until("alpha help", |text| {
        compact(text).contains("axio-alphaauthsetopenai")
    });
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn without_a_model_the_session_says_so_and_keeps_the_draft() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, None);
    session.shows("No model is configured");
    session.type_until(b"/help\r", "OPENCODE_GO_API_KEY");
    // Help names how to choose a model, the providers' keys and user
    // endpoints. Rows wrap
    // anywhere, so whitespace is left out of the comparison.
    let squeeze = |text: &str| text.split_whitespace().collect::<String>();
    let notice = squeeze(&session.contents());
    for part in [
        "Set AXIO_MODEL or the model setting",
        "anthropic:ID runs on Anthropic with the key in ANTHROPIC_API_KEY",
        "NAME:ID on the endpoint NAME in your user settings",
        "on OpenAI with the key in OPENAI_API_KEY",
    ] {
        assert!(notice.contains(&squeeze(part)), "{part}: {notice}");
    }
    session.send(b"Say hello\r");
    session.until("the notice again", |contents| {
        contents.matches("No model is configured").count() == 2
    });
    session.shows("› Say hello");
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(!workspace.data().exists(), "no session without a model");
}

#[test]
fn compaction_keeps_prompts_and_answers_and_the_next_request_carries_it() {
    let workspace = Workspace::new();
    workspace.put("work/AGENTS.md", "Indent with tabs.\n");
    // Long enough that the summary is smaller than the read it replaces.
    workspace.put(
        "work/notes.txt",
        &format!("one\n{}", "filler line\n".repeat(100)),
    );
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(ANSWER),
        Reply::stream(TEXT),
        Reply::stream(TEXT),
    ]);
    let mut session = Session::responses(&workspace, &server, &[]);
    session.shows("Following the instructions in AGENTS.md");
    session.type_until(b"Change one to two\r", "notes.txt now says two.");
    // The turn's two replies at the test prices, per million tokens:
    // 310 × 2 + 40 × 8 = 940, then, over the tier, 100 × 4 + 420 × 0.40
    // + 9 × 12 = 676.
    session.shows("830 tokens in (420 cached) · 49 out · ~$0.0016");
    session.idle();
    session.type_until(b"/compact keep the file names\r", "Compacted 3 items");
    // The done row has the estimates before and after, and the tokens the
    // summary request used and what they cost: 12 × 2 + 6 × 8 = 72.
    session.shows(" tokens · ");
    session.shows("used 18 tokens · ~$0.0001");
    session.idle();
    session.type_until(b"Say hello\r", "Hello, world.");
    // The session's total counts the compaction too.
    session.shows("12 tokens in · 6 out · ~$0.0001 · session ~$0.0018");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    session.shows("This session used 854 tokens in (420 cached) · 61 out · ~$0.0018");
    session.shows("Resume this session with: axio --session ");

    let mut requests = Vec::new();
    for _ in 0..4 {
        requests.push(request_parts(&server.request()).1);
        server.closed();
    }
    // Every turn's request carries the instructions; the earlier turn
    // follows into the second request.
    for n in [0, 1, 3] {
        let instructions = requests[n]["instructions"].as_str().unwrap();
        assert!(instructions.contains("Indent with tabs."), "{instructions}");
    }
    // The summary request asks for the documented sections and holds the
    // turn and the note, without tools.
    let summary = &requests[2];
    assert!(
        summary["instructions"]
            .as_str()
            .unwrap()
            .contains("## Ledger")
    );
    assert!(summary.get("tools").is_none(), "{summary}");
    let asked = summary["input"][0]["content"].as_str().unwrap();
    assert!(asked.contains("Change one to two"), "{asked}");
    assert!(asked.contains("keep the file names"), "{asked}");
    // After compaction the prompt and the final answer are there word for
    // word, the call and its result are replaced by the summary.
    let input = requests[3]["input"].as_array().unwrap();
    let shown: Vec<(&str, &str)> = input
        .iter()
        .map(|item| {
            (
                item["role"]
                    .as_str()
                    .unwrap_or(item["type"].as_str().unwrap()),
                item["content"].as_str().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(shown.len(), 4, "{shown:?}");
    assert_eq!(shown[0], ("user", "Change one to two"));
    assert_eq!(shown[1].0, "user");
    assert!(
        shown[1].1.contains("## Progress\nHello, world."),
        "{shown:?}"
    );
    assert_eq!(shown[2], ("assistant", "notes.txt now says two."));
    assert_eq!(shown[3], ("user", "Say hello"));
    assert!(server.finish().is_empty());

    // The log keeps every record and adds one checkpoint with its boundary.
    let records = session_log(&workspace);
    let kinds: Vec<&str> = records
        .iter()
        .map(|record| record["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds[1], "instructions");
    assert_eq!(
        kinds.iter().filter(|kind| **kind == "compaction").count(),
        1
    );
    assert_eq!(kinds.iter().filter(|kind| **kind == "prompt").count(), 2);
    let purposes: Vec<&str> = records
        .iter()
        .filter(|record| record["kind"] == "usage")
        .map(|record| record["body"]["purpose"].as_str().unwrap())
        .collect();
    assert_eq!(purposes, ["turn", "turn", "compaction", "turn"]);
    let checkpoint = records
        .iter()
        .find(|record| record["kind"] == "compaction")
        .unwrap();
    let boundary = checkpoint["body"]["boundary"].as_u64().unwrap();
    assert_eq!(records[boundary as usize]["body"]["type"], "message");
    // The counts are estimates, and compaction only ever shortens.
    let after = checkpoint["body"]["after"].as_u64().unwrap();
    assert!(after > 0, "{checkpoint}");
    assert!(
        after < checkpoint["body"]["before"].as_u64().unwrap(),
        "{checkpoint}"
    );
    assert!(
        checkpoint["body"]["summary"]
            .as_str()
            .unwrap()
            .contains("## Ledger")
    );
}

#[test]
fn an_overflow_compacts_and_the_request_is_sent_once_more_and_context_use_shows() {
    let workspace = Workspace::new();
    workspace.put(
        "work/notes.txt",
        &format!("one\n{}", "filler line\n".repeat(200)),
    );
    let overflow = || {
        Reply::status(
            400,
            "application/json",
            r#"{"error":{"message":"synthetic","type":"invalid_request_error","code":"context_length_exceeded"}}"#,
        )
    };
    let server = Server::start(vec![
        Reply::stream(READ),
        overflow(),
        Reply::stream(TEXT),
        Reply::stream(ANSWER),
    ]);
    let url = server.url();
    let models = super::usage::catalogue();
    // A model without a window: only the overflow compacts.
    let vars = [
        (MODEL, "unpriced-model"),
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
        (MODELS, models.to_str().unwrap()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    session.type_until(b"Change one to two\r", "notes.txt now says two.");
    session.shows("Compacted 3 items automatically · ~");
    session.idle();
    // The latest reply's 520 in and 9 out, not the turn's sum, and
    // neither the unknown cost nor the unknown window: `/usage` says so.
    shows_wrapped(&mut session, "out · context 529 tokens");
    assert!(!session.contents().contains("window unknown"));
    session.type_until(b"/usage\r", "Usage");
    session.idle();
    let screen = session.contents();
    assert!(
        screen.contains("Turn:") && screen.contains("Session:"),
        "{screen}"
    );
    assert!(
        screen.contains("Context: 529 tokens (window unknown)"),
        "{screen}"
    );
    session.send(b"\x04");
    assert!(session.exit().success());
    let mut requests = Vec::new();
    for _ in 0..4 {
        requests.push(request_parts(&server.request()).1.to_string());
        server.closed();
    }
    assert!(server.finish().is_empty());
    assert!(requests[1].contains("filler line"));
    assert!(requests[3].contains("Summary of earlier work in this session."));
    assert!(!requests[3].contains("filler line"));
}

#[test]
fn the_turn_line_shows_context_use_against_the_window() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "one\n");
    let server = Server::start(vec![Reply::stream(READ), Reply::stream(ANSWER)]);
    let url = server.url();
    let models = super::usage::catalogue();
    let vars = [
        (MODEL, "fixture-model"),
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
        (MODELS, models.to_str().unwrap()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    session.type_until(b"Change one to two\r", "notes.txt now says two.");
    session.idle();
    shows_wrapped(&mut session, "· context 529 of 2,000 tokens (26%)");
    session.type_until(b"/usage\r", "[##--------] 1,471 tokens remaining");
    session.send(b"\x04");
    assert!(session.exit().success());
    let mut resumed = Session::launch(&workspace, None, &["--continue"], &vars);
    resumed.type_until(b"/usage\r", "Usage");
    resumed.idle();
    let totals = resumed.contents();
    assert!(totals.contains("Session: 830 tokens in"), "{totals}");
    resumed.send(b"\x04");
    assert!(resumed.exit().success());
    workspace.put("slow.json", r#"{"replies":[[{"pause_ms":20000}]]}"#);
    let mut busy = Session::launch(
        &workspace,
        Some(&workspace.0.join("slow.json")),
        &["--continue"],
        &[],
    );
    busy.type_until(b"Wait\r", "Waiting for reply");
    busy.type_until(b"/usage\r", "Usage");
    let screen = busy.contents();
    assert!(screen.contains("Session: 830 tokens in"), "{screen}");
    busy.type_until(b"\x03", "Stopped.");
    busy.send(b"\x04");
    assert!(busy.exit().success());
    for _ in 0..2 {
        server.request();
        server.closed();
    }
    assert!(server.finish().is_empty());
}

#[test]
fn a_turn_over_the_threshold_compacts_automatically_and_the_session_goes_on() {
    let workspace = Workspace::new();
    // About 23,000 bytes to read: over the threshold of 6,300 tokens the
    // test catalogue gives small-window-model.
    workspace.put(
        "work/notes.txt",
        &format!("one\n{}", "filler line\n".repeat(1_200)),
    );
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(TEXT),
        Reply::stream(ANSWER),
        Reply::stream(TEXT),
    ]);
    let url = server.url();
    let models = super::usage::catalogue();
    let vars = [
        (MODEL, "small-window-model"),
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
        (MODELS, models.to_str().unwrap()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    session.type_until(b"Change one to two\r", "notes.txt now says two.");
    // The row says it was automatic, and what the summary request used.
    session.shows("Compacted 3 items automatically · ~");
    // The row wraps at the terminal's width.
    session.shows("· used 18 tok");
    // The turn's usage counts the summary request: 310 + 12 + 520 in and
    // 40 + 6 + 9 out.
    session.shows("842 tokens in (420 cached) · 55 out");
    session.idle();
    session.type_until(b"Say hello\r", "Hello, world.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());

    let mut requests = Vec::new();
    for _ in 0..4 {
        requests.push(request_parts(&server.request()).1);
        server.closed();
    }
    assert!(server.finish().is_empty());
    assert!(requests[1].get("tools").is_none(), "{}", requests[1]);
    // The next turn continues the conversation as compacted: the prompt,
    // the summary in place of the call and its result, the answer.
    let shown: Vec<(&str, &str)> = requests[3]["input"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["role"]
                    .as_str()
                    .unwrap_or(item["type"].as_str().unwrap()),
                item["content"].as_str().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(shown.len(), 4, "{shown:?}");
    assert_eq!(shown[0], ("user", "Change one to two"));
    assert_eq!(shown[1].0, "user");
    assert!(
        shown[1]
            .1
            .starts_with("Summary of earlier work in this session."),
        "{shown:?}"
    );
    assert_eq!(shown[2], ("assistant", "notes.txt now says two."));
    assert_eq!(shown[3], ("user", "Say hello"));
    let records = session_log(&workspace);
    assert_eq!(
        records
            .iter()
            .filter(|record| record["kind"] == "compaction")
            .count(),
        1
    );
}

#[test]
fn a_retry_wait_in_an_automatic_compaction_counts_down_and_escape_stops_the_turn() {
    let workspace = Workspace::new();
    workspace.put(
        "work/notes.txt",
        &format!("one\n{}", "filler line\n".repeat(1_200)),
    );
    let limited = Reply::status(
        429,
        "application/json",
        r#"{"error":{"message":"synthetic","type":"requests","code":"rate_limit_exceeded"}}"#,
    )
    .header("retry-after", "30");
    let server = Server::start(vec![Reply::stream(READ), limited]);
    let url = server.url();
    let models = super::usage::catalogue();
    let vars = [
        (MODEL, "small-window-model"),
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
        (MODELS, models.to_str().unwrap()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    session.type_until(b"Change one to two\r", "Compacting automatically");
    // The summary request's wait shows as a turn's request's would.
    session.shows("Rate limited by openai · retrying in 30 s (attempt 2 of 4) · Esc stops");
    session.shows("Rate limited by openai · retrying in 28 s (attempt 2 of 4)");
    session.type_until(b"\x1b", "Stopped.");
    session.idle();
    assert!(!session.contents().contains("Rate limited"));
    session.shows("Did not compact the conversation");
    session.send(b"\x04");
    assert!(session.exit().success());
    // The read and the summary request, which was not sent again.
    for _ in 0..2 {
        server.request();
        server.closed();
    }
    assert!(server.finish().is_empty());
    let records = session_log(&workspace);
    assert!(!records.iter().any(|record| record["kind"] == "compaction"));
    let stopped = records
        .iter()
        .find(|record| record["kind"] == "interrupted")
        .expect("the stopped turn is recorded");
    assert_eq!(stopped["body"]["stop"], "cancelled");
}

#[test]
fn compact_waits_for_something_to_compact_and_is_refused_mid_turn() {
    let workspace = Workspace::new();
    workspace.put(
        "slow.json",
        r#"{"replies": [[{"text": "Working."}, {"pause_ms": 20000}]]}"#,
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("slow.json")));
    session.type_until(b"/compact\r", "Nothing to compact yet");
    session.type_until(b"Wait\r", "Working.");
    session.type_until(b"/compact\r", "Compaction waits for the turn to end");
    // The command stays in the draft to send again.
    session.shows("› /compact");
    session.type_until(b"\x03", "Stopped.");
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    let records = session_log(&workspace);
    assert!(records.iter().all(|record| record["kind"] != "compaction"));
}

/// When the work kept as it is already reaches back past everything
/// compaction could replace, `/compact` asks the model for nothing.
#[test]
fn compact_refuses_when_nothing_older_than_the_recent_work_could_go() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "one\n");
    let story = "Once upon a time. ".repeat(120);
    workspace.put(
        "window.json",
        &format!(
            r#"{{"replies": [
                [{{"text": "{story}"}}],
                [{{"tool_call": {{"id": "read", "name": "read_file", "arguments": {{"path": "notes.txt"}}}}}}],
                [{{"text": "It says one."}}],
                [{{"text": "Still one."}}]
            ]}}"#
        ),
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("window.json")));
    session.type_until(b"Tell a story\r", "Once upon a time.");
    session.idle();
    session.type_until(b"Read the notes\r", "It says one.");
    session.idle();
    session.type_until(
        b"/compact\r",
        "Nothing older than the recent work to compact.",
    );
    session.idle();
    // No summary request took a reply.
    session.type_until(b"And now?\r", "Still one.");
    session.send(b"\x04");
    assert!(session.exit().success());
    let records = session_log(&workspace);
    assert!(records.iter().all(|record| record["kind"] != "compaction"));
}

/// A summary that would not be smaller than what it replaces is thrown
/// away: nothing is recorded and the next request is unchanged.
#[test]
fn compact_refuses_a_summary_no_smaller_than_what_it_replaces() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "one\n");
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(ANSWER),
        Reply::stream(TEXT),
        Reply::stream(TEXT),
    ]);
    let mut session = Session::responses(&workspace, &server, &[]);
    session.type_until(b"Change one to two\r", "notes.txt now says two.");
    session.idle();
    session.type_until(
        b"/compact\r",
        "Not compacted: the summary would not be smaller than what it replaces.",
    );
    session.idle();
    session.type_until(b"Say hello\r", "Hello, world.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());

    let mut requests = Vec::new();
    for _ in 0..4 {
        requests.push(request_parts(&server.request()).1);
        server.closed();
    }
    assert!(requests[2].get("tools").is_none(), "the summary request");
    // The next request carries the turn as it was, with no summary.
    let kinds: Vec<&str> = requests[3]["input"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "message",
            "function_call",
            "function_call_output",
            "message",
            "message"
        ]
    );
    assert_eq!(requests[3]["input"][4]["content"], "Say hello");
    assert!(server.finish().is_empty());
    let records = session_log(&workspace);
    assert!(records.iter().all(|record| record["kind"] != "compaction"));
}

#[test]
fn a_scripted_summary_replaces_the_older_items_with_its_ledger() {
    let workspace = Workspace::new();
    // Long enough that the summary is smaller than the read it replaces.
    workspace.put(
        "work/notes.txt",
        &format!("one\n{}", "filler line\n".repeat(100)),
    );
    workspace.put(
        "compact.json",
        r###"{"replies": [
            [{"tool_call": {"id": "read", "name": "read_file", "arguments": {"path": "notes.txt"}}}],
            [{"text": "It says one."}],
            [{"text": "## Goal\nRead the notes.\n\n## Ledger\n- notes.txt holds one line"}],
            [{"text": "Still one."}]
        ]}"###,
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("compact.json")));
    session.type_until(b"Read the notes\r", "It says one.");
    session.idle();
    session.type_until(b"/compact\r", "Compacted 2 items");
    session.idle();
    session.type_until(b"\x1bOR\t", "AXIO / inspector");
    session.type_until(b"/filler line\r", "Session · 1/100");
    session.type_until(b"p", "Session · 100/100");
    session.type_until(b"q", "Ask Axio");
    session.type_until(b"And now?\r", "Still one.");
    session.send(b"\x04");
    assert!(session.exit().success());

    let records = session_log(&workspace);
    let checkpoint = records
        .iter()
        .find(|record| record["kind"] == "compaction")
        .expect("a compaction record");
    let summary = checkpoint["body"]["summary"].as_str().unwrap();
    assert!(summary.contains("## Goal\nRead the notes."), "{summary}");
    assert!(
        summary.contains("## Next steps\nNone recorded."),
        "{summary}"
    );
    assert!(
        summary.ends_with("## Ledger\n- notes.txt holds one line\n"),
        "{summary}"
    );
    // The answer is kept as it was; the call and its result are behind
    // the boundary.
    let boundary = checkpoint["body"]["boundary"].as_u64().unwrap() as usize;
    assert_eq!(records[boundary]["body"]["text"], "It says one.");
    assert!(
        records[..boundary]
            .iter()
            .any(|record| record["body"]["type"] == "tool_result")
    );
}

/// Waits until the contents hold `text`, wherever its rows wrapped.
fn shows_wrapped(session: &mut Session, text: &str) {
    let squeeze = |text: &str| text.split_whitespace().collect::<String>();
    let wanted = squeeze(text);
    session.until(text, |contents| squeeze(contents).contains(&wanted));
}

#[test]
fn reasoning_shows_the_levels_and_a_change_applies_from_the_next_request() {
    let workspace = Workspace::new();
    let server = Server::start(vec![Reply::stream(TEXT), Reply::stream(TEXT)]);
    let url = server.url();
    let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/reasoning.json");
    let vars = [
        (MODEL, "effort-model"),
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
        (MODELS, models.to_str().unwrap()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    session.send(b"/reasoning\r");
    shows_wrapped(
        &mut session,
        "Reasoning: medium, the model's default. effort-model has off, low, medium, high and \
         xhigh.",
    );
    session.type_until(b"Say hello\r", "Hello, world.");
    session.idle();
    let (_, body) = request_parts(&server.request());
    assert_eq!(body.get("reasoning"), None);
    server.closed();
    // A level the model lacks becomes the nearest it has; one that is not
    // a level changes nothing.
    session.send(b"/reasoning max\r");
    shows_wrapped(
        &mut session,
        "effort-model has no reasoning level max, so it uses xhigh, the nearest it has.",
    );
    session.send(b"/reasoning loud\r");
    shows_wrapped(&mut session, "/reasoning takes a level: off, minimal, low");
    // The draft stays to correct, as for other refused commands.
    session.shows("› /reasoning loud");
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"/reasoning\r");
    shows_wrapped(&mut session, "Reasoning: xhigh, the nearest to max.");
    session.send(b"Again\r");
    session.until("the second answer", |contents| {
        contents.matches("Hello, world.").count() == 2
    });
    session.idle();
    let (_, body) = request_parts(&server.request());
    assert_eq!(body["reasoning"]["effort"], "xhigh");
    server.closed();
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(server.finish().is_empty());

    // The change is recorded before the prompt it first applies to.
    let records = session_log(&workspace);
    let shown: Vec<String> = records
        .iter()
        .filter(|record| ["prompt", "reasoning"].contains(&record["kind"].as_str().unwrap()))
        .map(|record| format!("{} {}", record["kind"], record["body"]))
        .collect();
    assert_eq!(
        shown,
        [
            r#""prompt" {"model":"openai:effort-model","text":"Say hello"}"#,
            r#""reasoning" {"level":"xhigh","requested":"max"}"#,
            r#""prompt" {"text":"Again"}"#,
        ]
    );
}

#[test]
fn a_level_chosen_mid_session_moves_the_compaction_threshold() {
    let workspace = Workspace::new();
    // About 23,000 bytes to read. window-model's threshold is 33,508
    // tokens at its default level and 4,017 at max, whose replies may
    // take 65,536 of its 70,000.
    workspace.put(
        "work/notes.txt",
        &format!("one\n{}", "filler line\n".repeat(1_200)),
    );
    let server = Server::start(vec![
        Reply::stream(TEXT),
        Reply::stream(READ),
        Reply::stream(TEXT),
        Reply::stream(ANSWER),
    ]);
    let url = server.url();
    let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/reasoning.json");
    let vars = [
        (MODEL, "window-model"),
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
        (MODELS, models.to_str().unwrap()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    // The first turn starts the worker at the default level.
    session.type_until(b"Say hello\r", "Hello, world.");
    session.idle();
    session.send(b"/reasoning max\r");
    shows_wrapped(&mut session, "Reasoning: max from the next request.");
    // At the default level the read would stay under the threshold.
    session.type_until(b"Change one to two\r", "notes.txt now says two.");
    session.shows("Compacted 3 items automatically");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());

    let mut requests = Vec::new();
    for _ in 0..4 {
        requests.push(request_parts(&server.request()).1);
        server.closed();
    }
    assert!(server.finish().is_empty());
    assert_eq!(requests[0]["max_output_tokens"], 32_768);
    assert_eq!(requests[1]["max_output_tokens"], 65_536);
    // The summary request reasons at high at most, with the usual limit.
    assert!(requests[2].get("tools").is_none(), "{}", requests[2]);
    assert_eq!(requests[2]["reasoning"], json!({"effort": "high"}));
    assert_eq!(requests[2]["max_output_tokens"], 32_768);
    assert_eq!(requests[3]["reasoning"], json!({"effort": "max"}));
}

#[test]
fn reasoning_waits_for_the_turn_to_end() {
    let workspace = Workspace::new();
    workspace.put(
        "slow.json",
        r#"{"replies": [[{"text": "Working."}, {"pause_ms": 20000}]]}"#,
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("slow.json")));
    session.type_until(b"Wait\r", "Working.");
    session.send(b"/reasoning high\r");
    shows_wrapped(
        &mut session,
        "The reasoning level changes once the turn ends. Send /reasoning again when it has.",
    );
    session.shows("› /reasoning high");
    session.type_until(b"\x03", "Stopped.");
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn switching_to_an_endpoint_uses_its_window_and_reestimates_the_conversation() {
    let workspace = Workspace::new();
    // This count would trigger compaction on the new model. Its actual
    // conversation is short, so the new estimate should fit easily.
    let first = std::str::from_utf8(TEXT)
        .unwrap()
        .replace("\"input_tokens\":12", "\"input_tokens\":6000")
        .replace("\"total_tokens\":18", "\"total_tokens\":6006");
    let chat = include_bytes!("../../crates/axio-openai/tests/fixtures/chat/text.sse");
    let server = Server::start(vec![Reply::stream(first.as_bytes()), Reply::stream(chat)]);
    super::compaction::user_settings(
        &workspace,
        json!({"endpoints":{"lab":{
            "base_url": server.base(), "local": true, "models": ["local-text"],
            "context_windows": {"local-text": 7000}
        }}}),
    );
    let mut session = Session::responses(&workspace, &server, &["--model", "small-window-model"]);
    session.type_until(b"First question\r", "Hello, world.");
    session.idle();
    shows_wrapped(&mut session, "context 6,006 of 8,000 tokens (75%)");
    server.request();
    server.closed();
    session.send(b"/model\r");
    session.shows("Choose a model");
    session.type_until(b"local-text", "endpoint · 7K window");
    session.shows("local-text");
    session.send(b"\r");
    session.shows("Model: lab:local-text");
    session.send(b"Second question\r");
    session.until("the second reply", |contents| {
        contents.matches("Hello, world.").count() == 2
    });
    session.idle();
    shows_wrapped(&mut session, "context 18 of 7,000 tokens (0%)");
    let (_, body) = request_parts(&server.request());
    assert_eq!(body["model"], "local-text");
    let history = body["messages"].to_string();
    assert!(history.contains("First question") && history.contains("Second question"));
    server.closed();
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(server.finish().is_empty());
}

#[test]
fn colour_reports_refresh_a_live_draft_and_respect_no_color() {
    for disabled in [false, true] {
        let workspace = Workspace::new();
        let mut session = Session::launch(
            &workspace,
            Some(&fixture("answer.json")),
            &[],
            &[
                ("COLORTERM", "truecolor"),
                ("NO_COLOR", if disabled { "1" } else { "" }),
            ],
        );
        session.type_until(b"/theme lagoon\r", "Theme set to lagoon");
        session.type_until(b"/composer box\r", "╭──");
        session.type_until(b"draft", "› draft");
        assert_eq!(session.model.mode(2031) == Some(true), !disabled);
        for (light, code) in [(true, "2"), (false, "1")] {
            session.model.light = Some(light);
            session.model.capture = Some(Vec::new());
            session.type_until(
                format!("\x1b[?997;{code}n{code}").as_bytes(),
                if light { "draft2" } else { "draft21" },
            );
            session.type_until(b"\x15redraw", "› redraw");
            let raw = session.model.capture.take().unwrap();
            let raw = String::from_utf8_lossy(&raw);
            assert_eq!(raw.contains("\x1b]11;?"), !disabled);
            if !disabled {
                assert!(raw.contains("\x1b]10;?") && raw.contains("\x1b]4;6;?"));
            }
            let screen = session.screen.screen();
            let row = screen.cursor_position().0;
            let border = screen.cell(row, 0).unwrap();
            assert_eq!(border.contents(), "│");
            assert_eq!(
                border.fgcolor(),
                if light || disabled {
                    vt100::Color::Default
                } else {
                    vt100::Color::Rgb(133, 226, 204)
                }
            );
            session.type_until(b"\x15draft2", "› draft2");
        }
        session.send(b"\x15\x04");
        assert!(session.exit().success());
    }
}

#[test]
fn first_frame_shows_active_model_and_folder_without_a_request() {
    let workspace = Workspace::new();
    let mut session = Session::launch(
        &workspace,
        None,
        &["--model", "opencode-go:deepseek-v4.1-flash"],
        &[("OPENCODE_GO_API_KEY", "synthetic-go")],
    );
    let screen = session.contents();
    assert!(
        screen.contains("opencode-go:deepseek-v4.1-flash"),
        "{screen}"
    );
    assert!(
        screen.contains("work") && screen.contains("New session"),
        "{screen}"
    );
    assert!(!screen.contains("synthetic-go"));
    session.type_until(b"draft", "› draft");
    session.shows("opencode-go:deepseek-v4.1-flash");
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(!workspace.data().join("sessions").exists());
}

#[test]
fn first_run_leads_with_model_selection_and_hidden_key_setup() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, None);
    let screen = session.contents();
    assert!(
        screen.lines().next().unwrap().contains("/model"),
        "{screen}"
    );
    assert!(screen.contains("axio auth set"), "{screen}");
    assert!(screen.contains("/provider"), "{screen}");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn slow_turn_shows_elapsed_time_and_returns_to_idle() {
    let workspace = Workspace::new();
    workspace.put("wait.json", r#"{"replies":[[{"pause_ms":20000}]]}"#);
    let mut session = Session::start(&workspace, Some(&workspace.0.join("wait.json")));
    session.type_until(b"Wait\r", "Waiting for reply · 1 s");
    session.type_until(b"\x03", "Stopped.");
    session.idle();
    assert!(!session.contents().contains("Waiting for reply"));
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn approval_focus_is_clear_and_a_guarded_key_can_be_removed() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Finish the notes\r", PROPOSAL);
    session.type_until(b"n", "went to the draft");
    session.shows("› n");
    std::thread::sleep(AFTER_GUARD);
    session.shows("Backspace edits draft");
    session.send(b"\x7f");
    session.until("empty draft with review still open", |s| {
        s.contains(PROPOSAL) && !s.contains("› n")
    });
    session.type_until(b"n", "Done.");
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn focused_reviews_and_pickers_replace_the_empty_composer() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Review\r", PROPOSAL);
    session.until("completed approval frame", |screen| {
        screen.contains(PROPOSAL) && screen.contains("Esc declines") && !screen.contains("Ask Axio")
    });
    session.send(b"\x1b");
    session.shows("Done.");
    session.shows("Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());

    let mut session = Session::launch(
        &workspace,
        None,
        &["--model", "opencode-go:deepseek-v4.1-flash"],
        &[("OPENCODE_GO_API_KEY", "synthetic-go")],
    );
    session.type_until(b"/model\r", "Choose a model");
    session.until("completed picker frame", |screen| {
        screen.contains("Choose a model")
            && screen.contains("kimi-k3")
            && !screen.contains("Ask Axio")
    });
    let screen = session.contents();
    assert!(screen.find("deepseek-v4.1-flash").unwrap() < screen.find("kimi-k3").unwrap());
    session.type_until(b"flash", "Filter › flash");
    let screen = session.screen.screen();
    let (row, column) = screen.cursor_position();
    let filter = screen.rows(0, COLS).nth(usize::from(row)).unwrap();
    assert!(filter.starts_with("Filter › flash"), "{filter}");
    assert_eq!(column, 14);
    assert!(!screen.hide_cursor());
    session.shows("deepseek-v4.1-flash");
    session.type_until(b"\x1b", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn daily_menus_keep_the_workspace_and_prompt_in_view() {
    let workspace = Workspace::new();
    workspace.put("work/example.txt", "file");
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    for (keys, item) in [("/", "List the commands"), ("@ex", "example.txt")] {
        session.type_until(keys.as_bytes(), item);
        let screen = session.contents();
        assert!(
            screen.contains("New session") && screen.contains("work"),
            "{screen}"
        );
        assert!(
            screen.contains("──") && screen.contains(&format!("› {keys}")),
            "{screen}"
        );
        session.send(b"\x1b");
        session.until("menu dismissed", |screen| {
            !screen.contains(item) && screen.contains(&format!("› {keys}"))
        });
        session.type_until(b"\x15", "Ask Axio");
    }
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn daily_status_usage_and_exit_are_local_and_leave_the_session_resumable() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"/status\r", "Workspace:");
    session.shows("Offline script");
    session.shows("/permissions");
    session.type_until(b"/usage\r", "No usage reported");
    session.type_until(b"Say hello\r", "Hello from the script.");
    session.idle();
    session.type_until(b"/status\r", "Resume with");
    session.send(b"/exit\r");
    assert!(session.exit().success());
    let records = session_log(&workspace);
    assert_eq!(records.iter().filter(|r| r["kind"] == "prompt").count(), 1);
    assert_eq!(records[1]["body"]["text"], "Say hello");
}

#[test]
fn daily_home_workspace_is_explicit() {
    let workspace = Workspace::new();
    let dir = fs::canonicalize(workspace.work()).unwrap();
    let mut session = Session::launch(
        &workspace,
        Some(&fixture("answer.json")),
        &[],
        &[("HOME", dir.to_str().unwrap())],
    );
    let screen = session.contents();
    assert!(
        screen.contains("home folder") && screen.contains(" · ~ · "),
        "{screen}"
    );
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn idle_resize_redraws_the_editor_without_a_keystroke() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.shows("New session");
    // The existing screen is narrower than the expanded divider.
    let wide = COLS + 30;
    session.resize(wide, ROWS);
    session.shows(&"─".repeat(usize::from(wide) - 1));
    session.type_until(b"Draft", "› Draft");
    session.send(b"\x15\x04");
    assert!(session.exit().success());
}

#[test]
fn idle_exit_warning_clears_without_a_key() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.shows("New session");
    session.type_until(b"\x03", "Press Ctrl+C again to exit");
    session.until("the warning to clear", |screen| {
        !screen.contains("Press Ctrl+C again to exit") && screen.contains("Ask Axio")
    });
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn narrow_status_keeps_the_setup_command_next_to_the_policy() {
    let workspace = Workspace::new();
    let mut session = Session::launch_as("axio-dev", &workspace, None, &[], &[]);
    session.resize(40, 24);
    session.type_until(b"draft", "› draft");
    session.shows("default · no sandbox · /provider");
    session.send(b"\x15\x04");
    assert!(session.exit().success());
}

#[test]
fn unconfigured_status_gives_a_next_step_instead_of_naming_a_model() {
    let workspace = Workspace::new();
    let mut session = Session::launch_as("axio-dev", &workspace, None, &[], &[]);
    session.shows("Ask Axio");
    let screen = session.visible();
    assert!(
        screen.contains("No model · /provider") && screen.contains("axio-dev auth set"),
        "{screen}"
    );
    session.type_until(b"/status\r", "Workspace:");
    let status = session.contents();
    assert!(status.contains("Model: No model · /provider"), "{status}");
    assert!(
        !status.contains("send a prompt to start recording"),
        "{status}"
    );
    session.type_until(b"my draft", "› my draft");
    session.type_until(b"\x07", "Choose a model");
    session.send(b"\x1b");
    session.until("setup closed with draft intact", |s| {
        !s.contains("Choose a model") && s.contains("› my draft")
    });
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(!workspace.data().exists());
}

#[test]
fn steering_follows_the_running_tool_and_survives_into_the_next_turn() {
    let workspace = Workspace::new();
    workspace.put("work/watch.sh", "echo started\ni=0; while [ ! -f done ] && [ $i -lt 160 ]; do sleep 0.05; i=$((i+1)); done\necho finished-tool\n");
    use super::scenario::{Part, bodies, log_shape, output, shape, stream};
    let call = Part::Call {
        id: "watch",
        name: "shell",
        arguments: json!({"command":"sh watch.sh"}).to_string(),
    };
    let server = Server::start(vec![
        Reply::stream(&stream(1, &[call])),
        Reply::stream(ANSWER),
        Reply::stream(TEXT),
        Reply::stream(ANSWER),
    ]);
    let mut session = Session::responses(&workspace, &server, &["--model", "window-model"]);
    session.type_until(b"Watch\r", "Run sh watch.sh");
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"y", "started");
    session.type_until(b"Withdraw me\r/queue drop 1\r", "Removed queued prompt 1.");
    session.type_until(b"Correct course\rRecall me\r", "queued  Recall me");
    session.type_until(b"\x1b[A", "› Recall me");
    session.type_until(b"\x15Later\x1b\r", "queued  Later");
    workspace.put("work/done", "");
    session.shows("notes.txt now says two.");
    session.shows("Hello, world.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    let mut resumed = Session::responses(
        &workspace,
        &server,
        &["--model", "window-model", "--continue"],
    );
    resumed.type_until(b"Continue please\r", "notes.txt now says two.");
    resumed.idle();
    resumed.send(b"\x04");
    assert!(resumed.exit().success());
    let requests = bodies(&server, 4);
    assert_eq!(requests[3]["input"][3]["content"], "Correct course");
    assert_eq!(
        shape(&requests[1]),
        [
            "user",
            "function_call watch",
            "function_call_output watch",
            "user"
        ]
    );
    assert!(output(&requests[1], "watch").contains("finished-tool"));
    assert_eq!(requests[1]["input"][3]["content"], "Correct course");
    assert_eq!(
        shape(&requests[2]),
        [
            "user",
            "function_call watch",
            "function_call_output watch",
            "user",
            "assistant",
            "user"
        ]
    );
    assert_eq!(requests[2]["input"][3]["content"], "Correct course");
    assert_eq!(requests[2]["input"][5]["content"], "Later");
    assert!(server.finish().is_empty());
    assert_eq!(
        log_shape(&session_log(&workspace)),
        [
            "prompt",
            "call watch",
            "watch done",
            "steer",
            "message",
            "prompt",
            "message",
            "prompt",
            "message"
        ]
    );
}

#[test]
fn a_decline_reason_reaches_the_tool_result_without_touching_the_file_or_draft() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    let notes = workspace.work().join("notes.txt");
    let before = fs::metadata(&notes).unwrap();
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Finish the notes\r", PROPOSAL);
    session.shows("y yes · n no · Esc declines");
    assert!(
        session
            .visible()
            .contains("changing files needs approval by default"),
        "{}",
        session.visible()
    );
    session.type_until(b"\x1b[200~my draft\x1b[201~", "› my draft");
    session.type_until(b"r", "Decline with reason");
    session.type_until(b"\x1b[200~Keep draft\ry\x1b[201~", "Keep draft");
    assert!(!session.visible().contains("Done."));
    session.type_until(b"\x7f\x7f please\r", "Done.");
    session.idle();
    session.shows("› my draft");
    session.send(b"\x15\x04");
    assert!(session.exit().success());
    let after = fs::metadata(&notes).unwrap();
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());
    assert_eq!(after.ino(), before.ino());
    let log = session_log(&workspace);
    let output = super::resume::recorded_output(&log, "edit-1");
    assert!(
        output.starts_with("Declined") && output.ends_with("Keep draft please"),
        "{output}"
    );
    assert!(!output.contains("my draft"));
}

#[test]
fn escaping_a_reason_returns_to_review_without_approving() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Finish the notes\r", "Esc declines");
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"rskip this", "skip this");
    session.type_until(b"\x1b", "Review first");
    session.send(b"y\r");
    session.shows("went to the draft");
    session.shows("y yes · n no · Esc declines");
    session.type_until(b"n", "Done.");
    session.idle();
    session.send(b"\x15\x04");
    assert!(session.exit().success());
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
    assert!(
        !super::resume::recorded_output(&session_log(&workspace), "edit-1").contains("skip this")
    );
}

#[test]
fn a_long_reason_never_sends_silently_and_ctrl_c_still_stops() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Finish the notes\r", "r reason");
    session.type_until(b"r\r", "Decline with reason");
    session.type_until(
        format!("\x1b[200~{}\x1b[201~\r", "x".repeat(2049)).as_bytes(),
        "Shorten to 2048 bytes",
    );
    session.type_until(b"\x03", "Stopped.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
    assert!(
        !super::resume::recorded_output(&session_log(&workspace), "edit-1").contains("User reason")
    );
}

#[test]
fn a_command_decline_sends_the_reason_in_the_next_request_only_as_tool_output() {
    use super::scenario::{Part, bodies, output, shape, stream};
    let workspace = Workspace::new();
    let call = Part::Call {
        id: "create",
        name: "shell",
        arguments: json!({"command":"echo unsafe > marker"}).to_string(),
    };
    let server = Server::start(vec![
        Reply::stream(&stream(1, &[call])),
        Reply::stream(TEXT),
    ]);
    let mut session = Session::responses(&workspace, &server, &["--model", "window-model"]);
    session.type_until(b"Make a marker\r", "r reason");
    session.shows("Why · the command uses a redirection to a file");
    session.type_until(b"rKeep the directory clean\r", "Hello, world.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(!workspace.work().join("marker").exists());
    let requests = bodies(&server, 2);
    assert_eq!(
        shape(&requests[1]),
        [
            "user",
            "function_call create",
            "function_call_output create"
        ]
    );
    assert!(output(&requests[1], "create").ends_with("User reason: Keep the directory clean"));
    assert!(server.finish().is_empty());
}

#[test]
fn reduced_motion_keeps_wait_reasons_and_stop_keys_after_restart() {
    let workspace = Workspace::new();
    workspace.put("wait.json", r#"{"replies":[[{"pause_ms":20000}]]}"#);
    let script = workspace.0.join("wait.json");
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"/appearance\r", "Appearance");
    session.type_until(b"\x1b[F\x1b[D", "▸ Motion");
    assert!(
        session.visible().contains("reduced"),
        "{}",
        session.visible()
    );
    session.type_until(b"\r", "Appearance applied");
    session.type_until(b"/appearance save calm\r", "Saved appearance calm");
    session.send(b"\x04");
    assert!(session.exit().success());

    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Wait\r", "Waiting for reply · Esc stops");
    session.model.capture = Some(Vec::new());
    std::thread::sleep(Duration::from_millis(1200));
    session.pump();
    assert!(session.visible().contains("Waiting for reply · Esc stops"));
    assert!(!String::from_utf8_lossy(session.model.capture.as_ref().unwrap()).contains("1 s"));
    session.type_until(b"/inspect\r", "Waiting for reply · Esc close · Ctrl+C stop");
    session.type_until(b"q", "Waiting for reply · Esc stops");
    session.type_until(b"\x1b", "Stopped.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn reduced_motion_retries_keep_the_cause_attempt_and_cancellation() {
    let workspace = Workspace::new();
    let limited = Reply::status(
        429,
        "application/json",
        r#"{"error":{"message":"synthetic","type":"requests","code":"rate_limit_exceeded"}}"#,
    )
    .header("retry-after", "30");
    let server = Server::start(vec![limited]);
    let mut session = Session::responses(&workspace, &server, &[]);
    session.type_until(b"/appearance\r", "Appearance");
    session.type_until(b"\x1b[F\x1b[D", "reduced");
    session.type_until(b"\r", "Appearance applied");
    session.type_until(
        b"Say hello\r",
        "Rate limited by openai · waiting to retry (attempt 2 of 4) · Esc stops",
    );
    session.type_until(b"\x1b", "Stopped.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    server.request();
    server.closed();
    assert!(server.finish().is_empty());
}
