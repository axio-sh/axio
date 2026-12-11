//! Ending the processes the tools and the hooks start.

use std::process::Child;
use std::process::{Command, Stdio};
#[cfg(unix)]
use std::time::{Duration, Instant};

/// SIGTERM to the whole process group, then SIGKILL after a second, so
/// programs get a chance to clean up.
pub fn kill(child: &mut Child) {
    #[cfg(unix)]
    {
        let group = format!("-{}", child.id());
        let signal = |sig: &str| {
            let _ = Command::new("kill")
                .args([sig, "--", &group])
                .stderr(Stdio::null())
                .status();
        };
        signal("-TERM");
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline && !matches!(child.try_wait(), Ok(Some(_))) {
            std::thread::sleep(Duration::from_millis(20));
        }
        // Children that ignored TERM, or outlived the shell, still hold the group.
        signal("-KILL");
    }
    #[cfg(windows)]
    kill_tree(child.id());
    let _ = child.kill();
}

/// Windows: ends a process and everything it started.
#[cfg(windows)]
pub(crate) fn kill_tree(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}
