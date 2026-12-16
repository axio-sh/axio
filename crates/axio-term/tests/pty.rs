//! Runs the `prompt` example in a pseudo-terminal, types and pastes into
//! it, ends it in each way it can end, and checks that the terminal's
//! settings and modes are back as they were. The test process plays the
//! terminal: it answers the program's queries, as a terminal with or
//! without the kitty keyboard protocol would, and tracks the modes the
//! program sets. Nothing here touches the terminal the tests run in.
//!
//! The program is this test binary itself, started with an ignored test
//! as its filter, in its own process group so that stopping it with
//! SIGTSTP works and no key in the developer's terminal reaches it.

#![cfg(unix)]

#[path = "../examples/prompt.rs"]
#[allow(dead_code)]
mod prompt;

use std::fs::File;
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// Set in the child's environment to run the program.
const PROGRAM: &str = "AXIO_TEST_PROMPT";
/// Set in the child's environment to run the blocked restore.
const RESTORER: &str = "AXIO_TEST_RESTORE";
/// Bounds every wait for something the program should already be doing.
const WATCHDOG: Duration = Duration::from_secs(20);
const COLS: u16 = 60;
const ROWS: u16 = 20;

/// Not a test: the program the tests start in a pseudo-terminal.
#[test]
#[ignore = "a helper that the other tests start in a pseudo-terminal"]
fn program() {
    if std::env::var_os(PROGRAM).is_some() {
        prompt::run().unwrap();
    }
}

/// Not a test: enters raw mode, fills the terminal's output queue so the
/// restore's first write waits for the test to read, says so on standard
/// error and restores.
#[test]
#[ignore = "a helper that a test starts in a pseudo-terminal"]
fn blocked_restore() {
    if std::env::var_os(RESTORER).is_none() {
        return;
    }
    let terminal = axio_term::Terminal::enter().unwrap();
    let output = libc::STDOUT_FILENO;
    // SAFETY: reads and sets the flags of standard output, a terminal,
    // and writes from a valid buffer.
    unsafe {
        let flags = libc::fcntl(output, libc::F_GETFL);
        libc::fcntl(output, libc::F_SETFL, flags | libc::O_NONBLOCK);
        let fill = [b'x'; 1024];
        // Linux hands a pseudo-terminal's output to the reading side on a
        // work queue, so room can reappear just after a write would block,
        // and the restore would then finish. Fill until a pause frees none.
        let mut wrote = true;
        while wrote {
            wrote = false;
            while libc::write(output, fill.as_ptr().cast(), fill.len()) > 0 {
                wrote = true;
            }
            let error = std::io::Error::last_os_error();
            assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock, "{error}");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        libc::fcntl(output, libc::F_SETFL, flags);
    }
    eprintln!("restoring");
    terminal.restore().unwrap();
}

// ---- The terminal ---------------------------------------------------------

/// What the test's terminal answers.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Answers only device attributes.
    Plain,
    /// Also supports the kitty keyboard protocol.
    Kitty,
}

/// The modes the program's output sets, and the answers it is owed.
struct Model {
    kind: Kind,
    /// Private modes explicitly set (true) or reset (false).
    modes: Vec<(u16, bool)>,
    /// The kitty keyboard flags stack; the last entry is current.
    keyboard: Vec<u16>,
    state: State,
    params: Vec<u8>,
    replies: Vec<u8>,
}

#[derive(PartialEq)]
enum State {
    Ground,
    Escape,
    Csi,
}

impl Model {
    fn new(kind: Kind) -> Model {
        Model {
            kind,
            modes: Vec::new(),
            keyboard: vec![0],
            state: State::Ground,
            params: Vec::new(),
            replies: Vec::new(),
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            match (&self.state, byte) {
                (_, 0x18) => self.state = State::Ground,
                (_, 0x1b) => self.state = State::Escape,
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
        let text = std::str::from_utf8(params).unwrap_or("");
        let number = |text: &str| text.split(';').next().unwrap_or("").parse::<u16>().ok();
        match (params.first(), last) {
            (Some(b'?'), b'h' | b'l') => {
                if let Some(mode) = number(&text[1..]) {
                    self.modes.retain(|&(set, _)| set != mode);
                    self.modes.push((mode, last == b'h'));
                }
            }
            (Some(b'?'), b'u') if self.kind == Kind::Kitty => {
                let flags = self.flags();
                self.replies.extend(format!("\x1b[?{flags}u").bytes());
            }
            (None, b'c') => self.replies.extend(b"\x1b[?62;22c"),
            (Some(b'>'), b'u') if self.kind == Kind::Kitty => {
                self.keyboard.push(number(&text[1..]).unwrap_or(0));
            }
            (Some(b'<'), b'u') if self.kind == Kind::Kitty => {
                for _ in 0..number(&text[1..]).unwrap_or(1) {
                    if self.keyboard.len() > 1 {
                        self.keyboard.pop();
                    } else {
                        self.keyboard[0] = 0;
                    }
                }
            }
            (Some(b'='), b'u') if self.kind == Kind::Kitty => {
                *self.keyboard.last_mut().unwrap() = number(&text[1..]).unwrap_or(0);
            }
            _ => {}
        }
    }

    fn flags(&self) -> u16 {
        *self.keyboard.last().unwrap()
    }

    fn mode(&self, mode: u16) -> Option<bool> {
        self.modes
            .iter()
            .find(|&&(set, _)| set == mode)
            .map(|&(_, on)| on)
    }

    /// Bracketed paste and synchronized output off, autowrap on, the
    /// cursor shown and no keyboard flags: as before launch.
    fn assert_restored(&self) {
        assert_ne!(self.mode(25), Some(false), "cursor shown");
        assert_eq!(self.mode(1004), Some(false), "focus reports");
        assert_eq!(self.mode(2004), Some(false), "bracketed paste");
        assert_ne!(self.mode(2026), Some(true), "synchronized output");
        assert_ne!(self.mode(7), Some(false), "autowrap");
        assert_eq!(self.flags(), 0, "keyboard flags {:?}", self.keyboard);
    }
}

// ---- The session ----------------------------------------------------------

/// The program running in a pseudo-terminal. Dropping it kills the
/// program if it still runs.
struct Session {
    master: File,
    /// Kept open so the terminal's settings can be read after the
    /// program exits.
    slave: OwnedFd,
    child: Child,
    screen: vt100::Parser,
    model: Model,
    output: Vec<u8>,
    status: Option<ExitStatus>,
}

/// A pseudo-terminal with the system's default settings.
fn open() -> (File, OwnedFd) {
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
    // SAFETY: openpty returned two new descriptors.
    let (master, slave) = unsafe { (File::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    // SAFETY: F_SETFL on an owned descriptor.
    unsafe {
        let flags = libc::fcntl(master.as_raw_fd(), libc::F_GETFL);
        libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK);
    }
    (master, slave)
}

fn settings(fd: &OwnedFd) -> libc::termios {
    let mut termios = std::mem::MaybeUninit::uninit();
    // SAFETY: tcgetattr fills the struct when it succeeds.
    unsafe {
        assert_eq!(libc::tcgetattr(fd.as_raw_fd(), termios.as_mut_ptr()), 0);
        termios.assume_init()
    }
}

fn set_settings(fd: &OwnedFd, termios: &libc::termios) {
    // SAFETY: a valid descriptor and settings read from it earlier.
    assert_eq!(
        unsafe { libc::tcsetattr(fd.as_raw_fd(), libc::TCSANOW, termios) },
        0
    );
}

/// The settings that raw mode changes, comparable. PENDIN is left out:
/// the kernel sets it when canonical mode returns, to retype input.
fn summary(termios: &libc::termios) -> ([libc::tcflag_t; 4], Vec<libc::cc_t>) {
    let flags = [
        termios.c_iflag,
        termios.c_oflag,
        termios.c_cflag,
        termios.c_lflag & !libc::PENDIN,
    ];
    (flags, termios.c_cc.to_vec())
}

impl Session {
    fn start(kind: Kind) -> Session {
        let (master, slave) = open();
        Session::start_in(master, slave, Model::new(kind))
    }

    fn start_in(master: File, slave: OwnedFd, model: Model) -> Session {
        let io = || Stdio::from(slave.try_clone().unwrap());
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "program", "--ignored", "--nocapture", "--quiet"])
            .env(PROGRAM, "1")
            .env("TERM", "xterm-256color")
            .env_remove("NO_COLOR")
            .env_remove("RUST_BACKTRACE")
            .stdin(io())
            .stdout(io())
            .stderr(io());
        // SAFETY: setpgid is async-signal-safe.
        unsafe {
            command.pre_exec(|| {
                if libc::setpgid(0, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command.spawn().unwrap();
        let rows = NonZeroU16::new(ROWS).unwrap();
        let cols = NonZeroU16::new(COLS).unwrap();
        let mut session = Session {
            master,
            slave,
            child,
            screen: vt100::Parser::new(rows, cols, 1_000),
            model,
            output: Vec::new(),
            status: None,
        };
        session.until("the editor", |session| {
            session.contents().contains("Ask Axio")
        });
        session
    }

    fn pid(&self) -> libc::pid_t {
        self.child.id() as libc::pid_t
    }

    /// Reads what the program wrote, answering its queries.
    fn pump(&mut self) {
        let mut buffer = [0; 4096];
        loop {
            match self.master.read(&mut buffer) {
                Ok(0) => return,
                Ok(count) => {
                    let bytes = &buffer[..count];
                    self.output.extend_from_slice(bytes);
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

    /// Writes input, reading output whenever the terminal's input queue
    /// is full so the program can drain it.
    fn send(&mut self, mut bytes: &[u8]) {
        let deadline = Instant::now() + WATCHDOG;
        while !bytes.is_empty() {
            match self.master.write(bytes) {
                Ok(count) => bytes = &bytes[count..],
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "the program stopped reading");
                    self.pump();
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(error) => panic!("writing to the terminal: {error}"),
            }
        }
    }

    fn contents(&self) -> String {
        self.screen.screen().contents()
    }

    /// Waits until `done` holds, reading output meanwhile.
    fn until(&mut self, what: &str, done: impl Fn(&Session) -> bool) {
        let deadline = Instant::now() + WATCHDOG;
        loop {
            self.pump();
            if done(self) {
                return;
            }
            if let Some(status) = self.child.try_wait().unwrap() {
                self.pump();
                if done(self) {
                    return;
                }
                panic!(
                    "the program exited ({status}) before {what}:\n{}",
                    self.contents()
                );
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}:\n{}",
                self.contents()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Types `bytes` and waits until the screen shows `expect`.
    fn type_until(&mut self, bytes: &[u8], expect: &str) {
        self.send(bytes);
        self.until(expect, |session| session.contents().contains(expect));
    }

    /// Waits for the program to exit, reading its output meanwhile.
    fn exit(&mut self) -> ExitStatus {
        let deadline = Instant::now() + WATCHDOG;
        loop {
            self.pump();
            if let Some(status) = self.child.try_wait().unwrap() {
                self.pump();
                self.status = Some(status);
                return status;
            }
            assert!(Instant::now() < deadline, "the program did not exit");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn signal(&self, signal: libc::c_int) {
        // SAFETY: signals a child this session owns.
        assert_eq!(unsafe { libc::kill(self.pid(), signal) }, 0);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.status.is_none() && self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Starts a session, checks the settings it found, runs `end` and checks
/// that settings and modes are back as they were.
fn check_exit(kind: Kind, end: impl FnOnce(&mut Session), expect: impl Fn(ExitStatus) -> bool) {
    let (master, slave) = open();
    let before = summary(&settings(&slave));
    let mut session = Session::start_in(master, slave, Model::new(kind));
    if kind == Kind::Kitty {
        session.until("the keyboard flags", |session| session.model.flags() == 1);
    }
    assert_ne!(summary(&settings(&session.slave)), before, "raw mode");
    session.type_until(b"draft", "draft");
    end(&mut session);
    let status = session.exit();
    assert!(expect(status), "{status}:\n{}", session.contents());
    assert_eq!(
        summary(&settings(&session.slave)),
        before,
        "terminal settings"
    );
    session.model.assert_restored();
}

// ---- Tests ----------------------------------------------------------------

#[test]
fn typing_editing_and_sending_a_prompt() {
    let mut session = Session::start(Kind::Plain);
    session.type_until(b"fix teh build", "fix teh build");
    // Alt+b twice, then Ctrl+d three times deletes the misspelling.
    session.send(b"\x1bb\x1bb\x04\x04\x04");
    session.type_until(b"the", "fix the build");
    session.type_until(b"\r", "Sent 1 lines, 13 bytes: fix the build");
    assert!(
        session.contents().contains("Ask Axio"),
        "a new, empty draft"
    );
    session.send(b"\x04");
    assert!(session.exit().success());
    session.model.assert_restored();
}

#[test]
fn a_terminal_with_the_keyboard_protocol_gets_it_and_shift_enter_is_a_new_line() {
    let mut session = Session::start(Kind::Kitty);
    session.until("the keyboard flags", |session| session.model.flags() == 1);
    session.type_until(b"one\x1b[13;2utwo", "two");
    session.type_until(b"\x1b[13u", "Sent 2 lines, 7 bytes: one");
    // Esc is unambiguous, so it needs no timeout and does nothing idle.
    session.send(b"\x1b[27u");
    session.send(b"\x1b[99;5u");
    session.type_until(b"", "Press Ctrl+C again to exit");
    session.send(b"\x1b[99;5u");
    assert!(session.exit().success());
    session.model.assert_restored();
}

#[test]
fn a_terminal_without_the_keyboard_protocol_is_never_sent_it() {
    let mut session = Session::start(Kind::Plain);
    session.type_until(b"a", "› a");
    session.send(b"\x7f\x04");
    session.exit();
    let pushes = session
        .output
        .windows(4)
        .filter(|window| *window == b"\x1b[>1")
        .count();
    assert_eq!(pushes, 0);
}

#[test]
fn pastes_never_send_and_large_pastes_are_placeholders() {
    let mut session = Session::start(Kind::Plain);
    session.type_until(b"\x1b[200~y\rno\x1b[201~", "  no");
    assert!(session.contents().contains("› y"));
    assert!(!session.contents().contains("Sent"));
    // Ctrl+c clears the draft.
    session.type_until(b"\x03", "Ask Axio");
    let paste: String = (1..=312).map(|n| format!("line {n}\r")).collect();
    let mut bytes = b"\x1b[200~".to_vec();
    bytes.extend(paste.as_bytes());
    bytes.extend(b"\x1b[201~");
    session.type_until(&bytes, "[Pasted text 1 · 312 lines]");
    let sent = paste.replace('\r', "\n");
    let report = format!("Sent 312 lines, {} bytes: line 1", sent.len());
    session.type_until(b"\r", &report);
    session.send(b"\x04");
    assert!(session.exit().success());
    session.model.assert_restored();
}

#[test]
fn ctrl_d_and_ctrl_c_twice_exit_and_restore() {
    check_exit(
        Kind::Kitty,
        |session| session.send(b"\x15\x04"),
        |status| status.success(),
    );
    check_exit(
        Kind::Plain,
        |session| session.send(b"\x15\x03\x03"),
        |status| status.success(),
    );
}

#[test]
fn termination_signals_restore_the_terminal_and_end_the_process() {
    for signal in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
        check_exit(
            Kind::Kitty,
            |session| session.signal(signal),
            |status| status.signal() == Some(signal),
        );
    }
}

#[test]
fn a_signal_while_the_terminal_restores_still_restores_it() {
    let (master, slave) = open();
    let before = summary(&settings(&slave));
    let io = || Stdio::from(slave.try_clone().unwrap());
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "blocked_restore",
            "--ignored",
            "--nocapture",
            "--quiet",
        ])
        .env(RESTORER, "1")
        .env("TERM", "xterm-256color")
        .env_remove("RUST_BACKTRACE")
        .stdin(io())
        .stdout(io())
        .stderr(Stdio::piped());
    // SAFETY: setpgid is async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            if libc::setpgid(0, 0) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn().unwrap();
    let stderr = child.stderr.take().unwrap();
    let mut session = Session {
        master,
        slave,
        child,
        screen: vt100::Parser::new(
            NonZeroU16::new(ROWS).unwrap(),
            NonZeroU16::new(COLS).unwrap(),
            0,
        ),
        model: Model::new(Kind::Plain),
        output: Vec::new(),
        status: None,
    };
    let (said, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::BufRead::read_line(&mut std::io::BufReader::new(stderr), &mut line);
        let _ = said.send(line);
    });
    let line = heard.recv_timeout(WATCHDOG).expect("the helper reports");
    assert_eq!(line, "restoring\n");
    // The restore has claimed the terminal and waits to write.
    std::thread::sleep(Duration::from_millis(200));
    assert_ne!(summary(&settings(&session.slave)), before, "raw mode");
    assert!(session.child.try_wait().unwrap().is_none());

    session.signal(libc::SIGTERM);
    // Read nothing for a while, so the restore that was under way cannot
    // finish before the signal takes effect.
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline && session.child.try_wait().unwrap().is_none() {
        std::thread::sleep(Duration::from_millis(10));
    }
    let status = session.exit();
    assert_eq!(status.signal(), Some(libc::SIGTERM), "{status}");
    assert_eq!(
        summary(&settings(&session.slave)),
        before,
        "terminal settings"
    );
    session.model.assert_restored();
}

#[test]
fn a_panic_restores_the_terminal() {
    check_exit(
        Kind::Kitty,
        |session| session.send(b"\x15panic\r"),
        |status| status.code() == Some(101),
    );
}

#[test]
fn ctrl_z_suspends_with_the_terminal_restored_and_fg_resumes_the_draft() {
    let (master, slave) = open();
    let before = summary(&settings(&slave));
    let mut session = Session::start_in(master, slave, Model::new(Kind::Kitty));
    session.until("the keyboard flags", |session| session.model.flags() == 1);
    session.type_until(b"draft", "› draft");
    session.send(b"\x1a");

    // Wait for the stop, reading output so the program never blocks.
    let deadline = Instant::now() + WATCHDOG;
    loop {
        session.pump();
        let mut status = 0;
        // SAFETY: waits for a stop of this session's child without reaping it.
        let found =
            unsafe { libc::waitpid(session.pid(), &mut status, libc::WUNTRACED | libc::WNOHANG) };
        if found == session.pid() {
            assert!(libc::WIFSTOPPED(status), "{status:#x}");
            break;
        }
        assert!(Instant::now() < deadline, "the program did not stop");
        std::thread::sleep(Duration::from_millis(5));
    }
    session.pump();
    assert_eq!(
        summary(&settings(&session.slave)),
        before,
        "settings while stopped"
    );
    session.model.assert_restored();
    assert!(
        !session.contents().contains("› draft"),
        "the live region is erased"
    );

    session.signal(libc::SIGCONT);
    session.until("the redraw", |session| {
        session.model.mode(2004) == Some(true) && session.contents().contains("› draft")
    });
    assert_eq!(session.model.mode(1004), Some(true));
    assert_eq!(session.model.flags(), 1, "keyboard flags pushed again");
    session.type_until(b"!\r", "Sent 1 lines, 6 bytes: draft!");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(summary(&settings(&session.slave)), before);
    session.model.assert_restored();
}

#[test]
fn after_sigkill_the_next_launch_resets_the_modes_left_behind() {
    let (master, slave) = open();
    let before = settings(&slave);
    let mut session = Session::start_in(master, slave, Model::new(Kind::Kitty));
    session.until("the keyboard flags", |session| session.model.flags() == 1);
    session.signal(libc::SIGKILL);
    assert_eq!(session.exit().signal(), Some(libc::SIGKILL));
    // Nothing could clean up.
    assert_eq!(session.model.mode(2004), Some(true));
    assert_eq!(session.model.flags(), 1);

    // The shell puts its own settings back; the terminal keeps the modes.
    set_settings(&session.slave, &before);
    let master = session.master.try_clone().unwrap();
    let slave = session.slave.try_clone().unwrap();
    let mut model = Model::new(Kind::Kitty);
    model.modes = std::mem::take(&mut session.model.modes);
    model.keyboard = std::mem::take(&mut session.model.keyboard);
    drop(session);
    let mut next = Session::start_in(master, slave, model);
    next.until("the keyboard flags", |session| session.model.flags() == 1);
    next.send(b"\x04");
    assert!(next.exit().success());
    next.model.assert_restored();
    assert_eq!(
        next.model.keyboard,
        [0, 0],
        "the leftover flags are cleared"
    );
    assert_eq!(summary(&settings(&next.slave)), summary(&before));
}
