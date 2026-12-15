//! Helpers shared by the tests that start children. Each test owns a
//! private temporary directory, and the trees they build use this test
//! binary itself as the grandchildren: [`sleeper`] records its process id
//! and waits, so a test can check afterwards that cleanup ended it.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use axio_runtime::process::Spec;
use axio_runtime::{Config, Runtime};

/// Bounds waits for something that should already be under way.
pub const WATCHDOG: Duration = Duration::from_secs(20);
/// From cancellation to the caller's return, as for the transport.
pub const BUDGET: Duration = Duration::from_millis(100);
/// From an interrupt to every cooperating process gone (TOOL-015).
pub const REAPED: Duration = Duration::from_millis(500);
/// Where a sleeper records its process id.
pub const PIDS: &str = "AXIO_TEST_PIDS";

/// A private directory removed on drop.
pub struct Scratch(PathBuf);

impl Scratch {
    pub fn new() -> Scratch {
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

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// The variable that tells a sleeper where to record its process id.
    pub fn env(&self) -> (OsString, OsString) {
        (PIDS.into(), self.0.join("pids").into())
    }

    /// Waits for `count` sleepers to record their process ids.
    pub fn sleepers(&self, count: usize) -> Vec<u32> {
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
pub fn base_env() -> Vec<(OsString, OsString)> {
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
pub fn script(dir: &Path, unix: &str, windows: &str) -> Spec {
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
pub fn helper(name: &str) -> String {
    let exe = std::env::current_exe().unwrap();
    let exe = exe.to_str().unwrap();
    let test = format!("--exact common::{name} --ignored --quiet");
    if cfg!(windows) {
        format!("\"{exe}\" {test}")
    } else {
        format!("'{}' {test}", exe.replace('\'', r"'\''"))
    }
}

/// Two sleepers: one in the background and one the shell waits for.
pub fn tree() -> (String, String) {
    let sleeper = helper("sleeper");
    (
        format!("{sleeper} & {sleeper}"),
        format!("start /b \"\" {sleeper} & {sleeper}"),
    )
}

#[cfg(unix)]
pub fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    let found = unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
    found || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
pub fn alive(pid: u32) -> bool {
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
pub fn gone_within(pids: &[u32], limit: Duration) -> Option<Duration> {
    let start = Instant::now();
    while pids.iter().any(|&pid| alive(pid)) {
        if start.elapsed() > limit {
            return None;
        }
        thread::sleep(Duration::from_millis(2));
    }
    Some(start.elapsed())
}

pub fn finish(runtime: Runtime) {
    runtime
        .shutdown(Duration::from_secs(5))
        .expect("nothing outlives shutdown");
}

pub fn runtime() -> Runtime {
    Runtime::start(Config::default()).unwrap()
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

/// Not a test: a child that writes `tick 1` to `tick 10` to standard
/// output, one every 100 ms, and does nothing when run without a
/// directory to record in.
#[test]
#[ignore = "a helper that other tests start as a child process"]
fn ticker() {
    use std::io::Write;
    if std::env::var_os(PIDS).is_none() {
        return;
    }
    // Written directly, since the test harness captures `println!`.
    let mut out = std::io::stdout();
    for tick in 1..=10 {
        out.write_all(format!("tick {tick}\n").as_bytes()).unwrap();
        out.flush().unwrap();
        thread::sleep(Duration::from_millis(100));
    }
}
