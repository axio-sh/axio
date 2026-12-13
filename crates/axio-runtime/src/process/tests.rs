//! Process door tests. Each starts real children in a private temporary
//! directory, and the ones that build a process tree use this test binary
//! itself as the grandchildren: [`sleeper`] records its process id and
//! waits, so a test can check afterwards that cleanup ended it.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::capture::Capture;
use super::*;
use crate::Config;

/// Bounds waits for something that should already be under way.
pub(crate) const WATCHDOG: Duration = Duration::from_secs(20);
/// From cancellation to the caller's return, as for the transport.
pub(crate) const BUDGET: Duration = Duration::from_millis(100);
/// From an interrupt to every cooperating process gone (TOOL-015).
pub(crate) const REAPED: Duration = Duration::from_millis(500);
/// Where a sleeper records its process id.
const PIDS: &str = "AXIO_TEST_PIDS";

/// A private directory removed on drop.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new() -> Scratch {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "axio-process-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir(&path).unwrap();
        fs::create_dir(path.join("pids")).unwrap();
        Scratch(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    /// The variable that tells a sleeper where to record its process id.
    pub(crate) fn env(&self) -> (OsString, OsString) {
        (PIDS.into(), self.0.join("pids").into())
    }

    /// Waits for `count` sleepers to record their process ids.
    pub(crate) fn sleepers(&self, count: usize) -> Vec<u32> {
        let deadline = Instant::now() + WATCHDOG;
        loop {
            let pids: Vec<u32> = fs::read_dir(self.0.join("pids"))
                .unwrap()
                .filter_map(|entry| entry.unwrap().file_name().into_string().ok())
                .filter_map(|name| name.parse().ok())
                .collect();
            if pids.len() >= count {
                return pids;
            }
            assert!(Instant::now() < deadline, "only {pids:?} started");
            thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Windows refuses to remove a directory while a process that has
        // just been ended still holds it.
        for _ in 0..100 {
            if fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

/// The variables every test child needs to start on its platform.
pub(crate) fn base_env() -> Vec<(OsString, OsString)> {
    let keep: &[&str] = if cfg!(windows) {
        &[
            "PATH",
            "PATHEXT",
            "SystemDrive",
            "SystemRoot",
            "TEMP",
            "TMP",
            "windir",
        ]
    } else {
        &["PATH", "TMPDIR"]
    };
    std::env::vars_os()
        .filter(|(name, _)| keep.iter().any(|keep| name.eq_ignore_ascii_case(keep)))
        .collect()
}

#[cfg(windows)]
fn cmd() -> OsString {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    PathBuf::from(root).join("System32").join("cmd.exe").into()
}

/// A script for the platform's shell, run by the door.
pub(crate) fn script(dir: &Path, unix: &str, windows: &str) -> Spec {
    #[cfg(unix)]
    let spec = {
        let _ = windows;
        Spec::new("/bin/sh", dir).arg("-c").arg(unix)
    };
    #[cfg(windows)]
    let spec = {
        let _ = unix;
        Spec::new(cmd(), dir).raw_arg(format!("/d /s /c \"{windows}\""))
    };
    spec.envs(base_env())
}

/// A command line that runs one of this binary's helpers. The child needs
/// [`Scratch::env`] to find where to record its process id.
pub(crate) fn helper(name: &str) -> String {
    let exe = std::env::current_exe().unwrap();
    let exe = exe.to_str().unwrap();
    let test = format!("--exact process::tests::{name} --ignored --quiet");
    if cfg!(windows) {
        format!("\"{exe}\" {test}")
    } else {
        format!("'{}' {test}", exe.replace('\'', r"'\''"))
    }
}

/// Two sleepers: one in the background and one the shell waits for.
pub(crate) fn tree() -> (String, String) {
    let sleeper = helper("sleeper");
    (
        format!("{sleeper} & {sleeper}"),
        format!("start /b \"\" {sleeper} & {sleeper}"),
    )
}

#[cfg(unix)]
pub(crate) fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    let found = unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
    found || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
pub(crate) fn alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    // SAFETY: the handle is checked and closed, and waiting on it does
    // not block.
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if process.is_null() {
            return false;
        }
        let running = WaitForSingleObject(process, 0) == WAIT_TIMEOUT;
        CloseHandle(process);
        running
    }
}

/// How long it took every process to be gone, or None if one outlived `limit`.
pub(crate) fn gone_within(pids: &[u32], limit: Duration) -> Option<Duration> {
    let start = Instant::now();
    while pids.iter().any(|&pid| alive(pid)) {
        if start.elapsed() > limit {
            return None;
        }
        thread::sleep(Duration::from_millis(2));
    }
    Some(start.elapsed())
}

pub(crate) fn finish(runtime: Runtime) {
    runtime
        .shutdown(Duration::from_secs(5))
        .expect("nothing outlives shutdown");
}

fn runtime() -> Runtime {
    Runtime::start(Config::default()).unwrap()
}

fn text(output: &Output) -> String {
    String::from_utf8_lossy(output.head()).replace("\r\n", "\n")
}

/// Not a test: a grandchild that the tests start. It records its process
/// id and waits, and does nothing when run without a directory to record in.
#[test]
#[ignore = "a helper that other tests start as a child process"]
fn sleeper() {
    let Some(pids) = std::env::var_os(PIDS) else {
        return;
    };
    let pids = PathBuf::from(pids);
    let id = std::process::id().to_string();
    // Record under a temporary name first so a reader never sees a part.
    let temporary = pids.join(format!("{id}.tmp"));
    fs::write(&temporary, "").unwrap();
    fs::rename(&temporary, pids.join(id)).unwrap();
    thread::sleep(Duration::from_secs(60));
}

/// Not a test: exits once a sleeper has recorded its process id.
#[test]
#[ignore = "a helper that other tests start as a child process"]
fn waiter() {
    let Some(pids) = std::env::var_os(PIDS) else {
        return;
    };
    let deadline = Instant::now() + WATCHDOG;
    while fs::read_dir(&pids)
        .unwrap()
        .filter_map(|entry| entry.unwrap().file_name().into_string().ok())
        .all(|name| name.ends_with(".tmp"))
    {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_child_runs_in_its_directory_with_only_the_variables_given() {
    let scratch = Scratch::new();
    fs::write(scratch.path().join("marker.txt"), "inside").unwrap();
    let parent_only = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    assert!(std::env::var_os(parent_only).is_some());
    let runtime = runtime();
    let spec = script(
        scratch.path(),
        "cat marker.txt; echo; env",
        "type marker.txt& echo.& set",
    )
    .env("AXIO_TEST_GIVEN", "given");
    let outcome = runtime.run_process(spec, &Cancel::new()).unwrap();
    assert_eq!(outcome.end, End::Exited(0));
    assert_eq!(outcome.cleanup, Cleanup::Done);
    let text = text(&outcome.output);
    assert!(text.starts_with("inside\n"), "{text}");
    assert!(text.contains("\nAXIO_TEST_GIVEN=given\n"), "{text}");
    let leaked = format!("\n{parent_only}=").to_lowercase();
    assert!(!text.to_lowercase().contains(&leaked), "{text}");
    finish(runtime);
}

#[test]
fn exit_codes_are_reported() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let spec = script(
        scratch.path(),
        "echo out; echo err >&2; exit 3",
        "echo out& echo err 1>&2& exit /b 3",
    );
    let outcome = runtime.run_process(spec, &Cancel::new()).unwrap();
    assert_eq!(outcome.end, End::Exited(3));
    let text = text(&outcome.output);
    assert!(text.contains("out\n") && text.contains("err"), "{text}");
    finish(runtime);
}

#[test]
fn output_past_the_limits_keeps_its_start_and_its_end() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let spec = script(
        scratch.path(),
        "i=1; while [ $i -le 2000 ]; do echo line $i; i=$((i+1)); done",
        "for /L %i in (1,1,2000) do @echo line %i",
    )
    .limits(Limits {
        bytes: 1 << 20,
        lines: 20,
    });
    let outcome = runtime.run_process(spec, &Cancel::new()).unwrap();
    assert_eq!(outcome.end, End::Exited(0));
    let lines = |range: std::ops::RangeInclusive<u32>| -> String {
        range.map(|n| format!("line {n}\n")).collect()
    };
    let normal = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    assert_eq!(normal(outcome.output.head()), lines(1..=10));
    assert_eq!(normal(outcome.output.tail()), lines(1991..=2000));
    assert_eq!(outcome.output.omitted_lines(), 1980);
    finish(runtime);
}

#[test]
fn a_timeout_stops_the_whole_tree_and_says_so() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let (unix, windows) = tree();
    let timeout = Duration::from_secs(3);
    let spec = script(scratch.path(), &unix, &windows)
        .envs([scratch.env()])
        .timeout(timeout);
    let started = Instant::now();
    let outcome = runtime.run_process(spec, &Cancel::new()).unwrap();
    let returned = started.elapsed();
    let pids = scratch.sleepers(2);
    assert_eq!(outcome.end, End::TimedOut);
    assert_eq!(outcome.cleanup, Cleanup::Done);
    assert!(outcome.elapsed >= timeout, "{outcome:?}");
    assert!(returned < timeout + Duration::from_secs(2), "{returned:?}");
    // Grandchildren are reaped by the system once their parent is gone.
    gone_within(&pids, REAPED).expect("the tree outlived its timeout");
    finish(runtime);
}

#[test]
fn cancelling_returns_at_once_and_ends_the_whole_tree() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let (unix, windows) = tree();
    let cancel = Cancel::new();
    thread::scope(|scope| {
        let spec = script(scratch.path(), &unix, &windows).envs([scratch.env()]);
        let worker = scope.spawn(|| runtime.run_process(spec, &cancel));
        let pids = scratch.sleepers(2);
        let interrupted = Instant::now();
        cancel.cancel();
        let outcome = worker.join().unwrap().unwrap();
        assert!(
            interrupted.elapsed() < BUDGET,
            "{:?}",
            interrupted.elapsed()
        );
        assert_eq!(outcome.end, End::Cancelled);
        assert_eq!(outcome.cleanup, Cleanup::Pending);
        let gone = gone_within(&pids, Duration::from_secs(3))
            .expect("a process of the tree is alive 3 seconds later");
        assert!(gone < REAPED, "cooperating children took {gone:?}");
    });
    finish(runtime);
}

#[cfg(unix)]
#[test]
fn a_tree_that_ignores_the_request_to_stop_is_killed_after_the_grace() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let (unix, _) = tree();
    let grace = Duration::from_secs(1);
    let cancel = Cancel::new();
    thread::scope(|scope| {
        let spec = script(scratch.path(), &format!("trap '' TERM; {unix}"), "")
            .envs([scratch.env()])
            .grace(grace);
        let worker = scope.spawn(|| runtime.run_process(spec, &cancel));
        let pids = scratch.sleepers(2);
        let interrupted = Instant::now();
        cancel.cancel();
        assert_eq!(worker.join().unwrap().unwrap().end, End::Cancelled);
        assert!(interrupted.elapsed() < BUDGET);
        thread::sleep(grace / 2);
        assert!(
            pids.iter().all(|&pid| alive(pid)),
            "killed before the grace"
        );
        gone_within(&pids, grace + Duration::from_secs(3)).expect("never killed");
        assert!(interrupted.elapsed() >= grace);
    });
    finish(runtime);
}

#[test]
fn processes_left_in_the_background_end_with_the_command() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let sleeper = helper("sleeper");
    let waiter = helper("waiter");
    let spec = script(
        scratch.path(),
        &format!("{sleeper} & {waiter}"),
        &format!("start /b \"\" {sleeper} & {waiter}"),
    )
    .envs([scratch.env()]);
    let outcome = runtime.run_process(spec, &Cancel::new()).unwrap();
    assert_eq!(outcome.end, End::Exited(0), "{outcome:?}");
    assert_eq!(outcome.cleanup, Cleanup::Done);
    let pids = scratch.sleepers(1);
    gone_within(&pids, REAPED).expect("a background process outlived its command");
    finish(runtime);
}

#[test]
fn shutdown_ends_what_a_cancelled_call_left_running() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let (unix, windows) = tree();
    let cancel = Cancel::new();
    let pids = thread::scope(|scope| {
        // The grace is far longer than shutdown waits, and on Unix the tree
        // ignores the request to stop, so only shutdown can end it in time.
        let spec = script(scratch.path(), &format!("trap '' TERM; {unix}"), &windows)
            .envs([scratch.env()])
            .grace(Duration::from_secs(60));
        let worker = scope.spawn(|| runtime.run_process(spec, &cancel));
        let pids = scratch.sleepers(2);
        cancel.cancel();
        assert_eq!(worker.join().unwrap().unwrap().cleanup, Cleanup::Pending);
        pids
    });
    let closing = Instant::now();
    finish(runtime);
    assert!(
        closing.elapsed() < Duration::from_secs(2),
        "{:?}",
        closing.elapsed()
    );
    gone_within(&pids, REAPED).expect("a process outlived shutdown");
}

#[test]
fn a_missing_directory_or_program_is_refused() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let missing = scratch.path().join("missing");
    let spec = script(&missing, "exit 0", "exit /b 0");
    match runtime.run_process(spec, &Cancel::new()) {
        Err(StartError::Os(error)) => assert_eq!(error.kind(), io::ErrorKind::NotFound),
        other => panic!("{other:?}"),
    }
    let spec = Spec::new(scratch.path().join("no-such-program"), scratch.path());
    match runtime.run_process(spec, &Cancel::new()) {
        Err(StartError::Os(error)) => assert_eq!(error.kind(), io::ErrorKind::NotFound),
        other => panic!("{other:?}"),
    }
    finish(runtime);
}

#[test]
fn a_cancelled_caller_starts_nothing() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let cancel = Cancel::new();
    cancel.cancel();
    let spec = script(
        scratch.path(),
        "echo started > started",
        "echo started> started",
    );
    let outcome = runtime.run_process(spec, &cancel).unwrap();
    assert_eq!(outcome.end, End::Cancelled);
    assert_eq!(outcome.cleanup, Cleanup::Done);
    finish(runtime);
    assert!(!scratch.path().join("started").exists());
}

fn captured(limits: Limits, pieces: &[&[u8]]) -> Output {
    let mut capture = Capture::new(limits);
    for piece in pieces {
        capture.push(piece);
    }
    capture.output()
}

#[test]
fn output_within_the_limits_is_kept_whole() {
    let limits = Limits { bytes: 8, lines: 4 };
    let output = captured(limits, &[b"a\nb", b"\nc\nd\n"]);
    assert_eq!(output.head(), b"a\nb\nc\nd\n");
    assert_eq!(output.tail(), b"");
    assert!(!output.is_cut());
    assert!(captured(limits, &[]).is_empty());
}

#[test]
fn the_line_cap_keeps_whole_lines_from_each_end() {
    let lines: Vec<String> = (1..=10).map(|n| format!("{n}\n")).collect();
    let pieces: Vec<&[u8]> = lines.iter().map(|line| line.as_bytes()).collect();
    let output = captured(
        Limits {
            bytes: 1000,
            lines: 4,
        },
        &pieces,
    );
    assert_eq!(output.head(), b"1\n2\n");
    assert_eq!(output.tail(), b"9\n10\n");
    assert_eq!(output.omitted_lines(), 6);
    assert_eq!(output.omitted_bytes(), 12);
    // A last line without a line break counts as a line.
    let output = captured(
        Limits {
            bytes: 1000,
            lines: 2,
        },
        &[b"1\n2\n3\n4"],
    );
    assert_eq!((output.head(), output.tail()), (&b"1\n"[..], &b"4"[..]));
}

#[test]
fn the_byte_cap_bounds_memory_however_much_is_written() {
    let limits = Limits {
        bytes: 1024,
        lines: usize::MAX,
    };
    let mut capture = Capture::new(limits);
    let chunk: Vec<u8> = (0..=255u8).cycle().take(4096).collect();
    for _ in 0..1024 {
        capture.push(&chunk);
        assert!(capture.retained() <= limits.bytes);
    }
    let output = capture.output();
    assert_eq!(output.head(), &chunk[..512]);
    assert_eq!(output.tail(), &chunk[chunk.len() - 512..]);
    assert_eq!(output.omitted_bytes(), 4096 * 1024 - 1024);
}

#[test]
fn a_cut_never_splits_a_character() {
    let text = "é".repeat(100);
    let output = captured(
        Limits {
            bytes: 7,
            lines: 10,
        },
        &[text.as_bytes()],
    );
    assert_eq!(output.head(), "é".as_bytes());
    assert_eq!(output.tail(), "éé".as_bytes());
    assert_eq!(output.omitted_bytes(), 200 - 6);
}
