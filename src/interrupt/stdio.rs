use super::{Headless, Reap, WATCHDOG, isolated_command};
use std::io::{self, Write};
use std::process::{self, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const CASE: &str = "AXIO_STDIO_CHILD";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Input(usize),
    #[cfg(windows)]
    Console,
    Output,
    Error,
}

// Only the isolated child arms this rendezvous. stdin remains exclusively data.
static TRIGGER: OnceLock<(Phase, mpsc::Sender<()>)> = OnceLock::new();

static PRE_ENTRY: OnceLock<AtomicUsize> = OnceLock::new();

pub(crate) fn simulate_missed_wake() -> bool {
    PRE_ENTRY
        .get()
        .is_some_and(|count| count.fetch_add(1, Ordering::AcqRel) == 0)
}

pub(crate) fn enter(phase: Phase) {
    if let Some((expected, sender)) = TRIGGER.get()
        && *expected == phase
    {
        let _ = sender.send(()); // A native interruption may retry the read.
        if let Some(first) = PRE_ENTRY.get() {
            // Deliberately let the first wake miss the syscall.
            let deadline = Instant::now() + WATCHDOG;
            while first.load(Ordering::Acquire) == 0 {
                assert!(Instant::now() < deadline);
                thread::yield_now();
            }
        }
    }
}

#[cfg(unix)]
fn full_pipe(stderr: bool) -> (io::PipeReader, io::PipeWriter) {
    use std::os::fd::AsRawFd;

    let (reader, mut writer) = io::pipe().unwrap();
    let fd = writer.as_raw_fd();
    // Only the private fixture writer changes mode, before it becomes stdio.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        assert!(flags >= 0);
        assert_eq!(libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK), 0);
        for size in [4096, 1] {
            loop {
                match writer.write(&[0; 4096][..size]) {
                    Ok(n) => assert_ne!(n, 0),
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(error) => panic!("{error}"),
                }
            }
        }
        assert_eq!(libc::fcntl(fd, libc::F_SETFL, flags), 0);
        let target = if stderr { 2 } else { 1 };
        assert_eq!(libc::dup2(fd, target), target);
    }
    (reader, writer)
}

#[cfg(windows)]
fn full_pipe(stderr: bool) -> (io::PipeReader, io::PipeWriter) {
    let (reader, mut writer) = io::pipe().unwrap();
    super::windows::fill(&reader, &mut writer);
    super::windows::redirect(&writer, stderr);
    (reader, writer)
}

#[cfg(unix)]
fn interrupt(phase: Phase) {
    let (fd, events) = match phase {
        Phase::Input(_) => (0, libc::POLLIN),
        Phase::Output => (1, libc::POLLOUT),
        Phase::Error => (2, libc::POLLOUT),
    };
    let mut probe = libc::pollfd {
        fd,
        events,
        revents: 0,
    };
    let pid = libc::pid_t::try_from(process::id()).unwrap();
    assert!(pid > 0);
    // Prove the pipe cannot make progress. Only signal this child.
    unsafe {
        assert_eq!(libc::poll(&mut probe, 1, 0), 0);
        assert_eq!(libc::kill(pid, libc::SIGINT), 0);
    }
}

#[cfg(unix)]
fn available(reader: &io::PipeReader) -> u32 {
    use std::os::fd::AsRawFd;

    let mut bytes: libc::c_int = 0;
    let result = unsafe { libc::ioctl(reader.as_raw_fd(), libc::FIONREAD, &mut bytes) };
    assert_eq!(result, 0);
    u32::try_from(bytes).unwrap()
}

#[cfg(windows)]
use super::windows::available;

fn child(case: &str) -> ! {
    // Darwin records FWASWRITTEN on the first write. Prime stderr just as
    // libtest primes stdout, then compare every flag across the operation.
    eprintln!("begin");
    let phase = match case {
        "empty" | "both" | "early" => Phase::Input(0),
        #[cfg(unix)]
        "terminal" => Phase::Input(0),
        #[cfg(windows)]
        "terminal" => Phase::Console,
        "partial" => Phase::Input(3),
        "boundary" => Phase::Input(crate::MAX_PROMPT + 1),
        "stdout" | "nonblocking" => Phase::Output,
        "stderr" => Phase::Error,
        _ => unreachable!(),
    };
    let peers = match case {
        "stdout" | "nonblocking" => Some(full_pipe(false)),
        "stderr" | "both" => Some(full_pipe(true)),
        _ => None,
    };
    let queued = || peers.as_ref().map(|(reader, _)| available(reader));
    let initial = queued();
    assert_ne!(initial, Some(0));
    let verify_terminal = (case == "terminal").then(terminal);
    #[cfg(unix)]
    let flags = || [0, 1, 2].map(|fd| unsafe { libc::fcntl(fd, libc::F_GETFL) });
    #[cfg(unix)]
    if case == "nonblocking" {
        let mode = flags()[1] | libc::O_NONBLOCK;
        assert_eq!(unsafe { libc::fcntl(1, libc::F_SETFL, mode) }, 0);
    }
    #[cfg(unix)]
    let before = flags();
    if case == "early" {
        PRE_ENTRY.set(AtomicUsize::new(0)).unwrap();
    }
    let (sender, receiver) = mpsc::channel();
    TRIGGER.set((phase, sender)).unwrap();
    #[cfg(windows)]
    let interrupt = super::windows::monitor(case == "terminal");
    let trigger = thread::spawn(move || {
        receiver.recv_timeout(WATCHDOG).unwrap();
        #[cfg(unix)]
        interrupt(phase);
        #[cfg(windows)]
        if PRE_ENTRY.get().is_some() {
            super::generate_interrupt();
        } else {
            interrupt();
        }
    });
    let code = if case == "terminal" {
        read_terminal()
    } else {
        crate::ask::main(std::iter::empty(), false)
    };
    trigger.join().unwrap();
    // A FIFO that has never been drained must contain exactly its original fill.
    assert_eq!(queued(), initial);
    if let Some(attempts) = PRE_ENTRY.get() {
        assert!(attempts.load(Ordering::Acquire) >= 2);
    }
    #[cfg(unix)]
    assert_eq!(flags(), before);
    if let Some(verify) = verify_terminal {
        verify();
        #[cfg(windows)]
        super::windows::verify_console_output();
    }
    process::exit(i32::from(code));
}

/// Reads a prompt from a terminal as `axio ask` reads one from a pipe.
/// `axio ask` itself refuses a terminal on stdin without reading it.
fn read_terminal() -> u8 {
    let turn = crate::start_turn().unwrap();
    let token = turn.stop_token();
    match crate::read_prompt(crate::stdio::input(&token)) {
        Ok(_) => 0,
        Err((code, message)) => crate::ask::abandon(turn, code, message),
    }
}

#[test]
fn isolated_stdio() {
    if let Ok(case) = std::env::var(CASE) {
        child(&case);
    }
}

fn check(case: &str, input: &[u8], expected: i32) {
    let headless = Headless::new();
    let mut command = isolated_command();
    headless.apply(&mut command);
    command
        .args(["--exact", "interrupt::stdio::isolated_stdio", "--nocapture"])
        .env(CASE, case)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    thread::scope(|scope| {
        let mut guard = Reap(Some(command.spawn().unwrap()));
        let child = guard.0.as_mut().unwrap();
        let mut writer = child.stdin.take().unwrap();
        let sent = scope.spawn(move || {
            writer.write_all(input).unwrap();
            writer
        });
        // Keep every peer open until the process exits, even at the CR boundary.
        let deadline = Instant::now() + WATCHDOG;
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                child.wait().unwrap();
                let err = io::read_to_string(child.stderr.take().unwrap()).unwrap();
                panic!("watchdog reaped {case} {err}");
            }
            thread::sleep(Duration::from_millis(10));
        };
        drop(sent.join().unwrap());
        let out = io::read_to_string(child.stdout.take().unwrap()).unwrap();
        let err = io::read_to_string(child.stderr.take().unwrap()).unwrap();
        assert_eq!(status.code(), Some(expected), "{case} {status} {err}");
        assert!(!out.contains("bytes="));
        if cfg!(windows) && case == "terminal" {
            assert_eq!(err, "begin\npending\nInterrupted.\n");
        } else if matches!(case, "stderr" | "both") {
            assert_eq!(err, "begin\n");
        } else {
            assert_eq!(err, "begin\nInterrupted.\n");
        }
    });
}

#[test]
fn one_interrupt_before_syscall_entry_is_enough() {
    check("early", b"", 130);
}

#[test]
fn empty_input() {
    check("empty", b"", 130);
}

#[test]
fn partial_input() {
    check("partial", b"one", 130);
}

#[test]
fn crlf_boundary() {
    let mut input = vec![b'x'; crate::MAX_PROMPT];
    input.push(b'\r');
    check("boundary", &input, 130);
}

#[test]
fn full_stdout() {
    check("stdout", b"one two\n", 130);
}

#[test]
fn full_stderr_retains_prior_input_error() {
    check("stderr", b"\n", 2);
}

#[test]
fn interrupted_input_with_full_stderr_needs_only_one_interrupt() {
    check("both", b"", 130);
}

#[cfg(unix)]
fn terminal() -> impl FnOnce() {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::ptr::null_mut;

    // Give this child a private terminal. Keep the master open until return.
    let master = unsafe {
        let (mut master, mut slave) = (-1, -1);
        let result = libc::openpty(&mut master, &mut slave, null_mut(), null_mut(), null_mut());
        assert_eq!(result, 0);
        assert_eq!(libc::dup2(slave, 0), 0);
        libc::close(slave);
        OwnedFd::from_raw_fd(master)
    };
    let mode = || unsafe {
        let mut attrs = std::mem::zeroed();
        assert_eq!(libc::tcgetattr(0, &mut attrs), 0);
        (attrs.c_iflag, attrs.c_oflag, attrs.c_cflag, attrs.c_lflag)
    };
    let before = mode();
    move || {
        assert_eq!(mode(), before);
        drop(master);
    }
}

#[cfg(windows)]
fn terminal() -> impl FnOnce() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Console::{GetConsoleMode, STD_INPUT_HANDLE};

    let console = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("CONIN$")
        .unwrap();
    let handle = console.as_raw_handle();
    let redirect = super::windows::ConsoleRedirect::install(STD_INPUT_HANDLE, console);
    let mode = move || {
        let mut flags = 0;
        assert_ne!(unsafe { GetConsoleMode(handle, &mut flags) }, 0);
        flags
    };
    let before = mode();
    move || {
        assert_eq!(mode(), before);
        drop(redirect);
    }
}

#[test]
fn interrupt_terminal_without_another_key_or_mode_change() {
    check("terminal", b"", 130);
}

#[cfg(unix)]
#[test]
fn inherited_nonblocking_stdout_stays_nonblocking() {
    check("nonblocking", b"one two\n", 130);
}
