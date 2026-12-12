use super::{Reap, WATCHDOG, isolated_command};
use std::io::{self, Read, Write};
use std::process::{self, Stdio};
use std::sync::{OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const CASE: &str = "AXIO_STDIO_CHILD";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Input(usize),
    Output,
    Error,
}

// Only the isolated child arms this rendezvous. stdin remains exclusively data.
static TRIGGER: OnceLock<(Phase, mpsc::Sender<()>)> = OnceLock::new();

pub(crate) fn enter(phase: Phase) {
    if let Some((expected, sender)) = TRIGGER.get()
        && *expected == phase
    {
        sender.send(()).unwrap();
    }
}

pub(crate) struct Probe<R>(pub R, pub usize);

impl<R: Read> Read for Probe<R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        enter(Phase::Input(self.1));
        let n = self.0.read(bytes)?;
        self.1 += n;
        Ok(n)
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

fn child(case: &str) -> ! {
    let phase = match case {
        "empty" | "both" => Phase::Input(0),
        "partial" => Phase::Input(3),
        "boundary" => Phase::Input(crate::MAX_PROMPT + 1),
        "stdout" => Phase::Output,
        "stderr" => Phase::Error,
        _ => unreachable!(),
    };
    let _peers = match case {
        "stdout" => Some(full_pipe(false)),
        "stderr" | "both" => Some(full_pipe(true)),
        _ => None,
    };
    let (sender, receiver) = mpsc::channel();
    TRIGGER.set((phase, sender)).unwrap();
    #[cfg(windows)]
    let interrupt = super::windows::monitor();
    let trigger = thread::spawn(move || {
        receiver.recv_timeout(WATCHDOG).unwrap();
        #[cfg(unix)]
        interrupt(phase);
        #[cfg(windows)]
        interrupt();
    });
    let code = crate::run_demo();
    trigger.join().unwrap();
    process::exit(i32::from(code));
}

#[test]
fn isolated_stdio() {
    if let Ok(case) = std::env::var(CASE) {
        child(&case);
    }
}

fn check(case: &str, input: &[u8], expected: i32) {
    let mut command = isolated_command();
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
            assert!(Instant::now() < deadline, "watchdog reaped {case}");
            thread::sleep(Duration::from_millis(10));
        };
        drop(sent.join().unwrap());
        let out = io::read_to_string(child.stdout.take().unwrap()).unwrap();
        let err = io::read_to_string(child.stderr.take().unwrap()).unwrap();
        assert_eq!(status.code(), Some(expected), "{case} {status} {err}");
        assert!(!out.contains("bytes="));
        if matches!(case, "stderr" | "both") {
            assert!(err.is_empty());
        } else {
            assert_eq!(err, "Interrupted.\n");
        }
    });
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
