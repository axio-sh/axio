//! Commands outlive nothing that started them (Unix): when the host of a
//! runtime dies, however it dies, the groups of the commands it started
//! still end. Each test runs a host of its own, a copy of this binary that
//! starts one command through the door, then kills it or lets it exit.

use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use axio_runtime::Cancel;
use axio_runtime::process::GRACE;

use crate::common::{PIDS, REAPED, Scratch, WATCHDOG, alive, helper, runtime, script};

/// The host's private directory and the command it runs there.
const HOST: &str = "AXIO_TEST_HOST";
const COMMAND: &str = "AXIO_TEST_COMMAND";
/// Set when the host starts its command in the background.
const BACKGROUND: &str = "AXIO_TEST_BACKGROUND";

/// A host running one command, leading a process group as Axio does in a
/// terminal. Dropping it kills the host, any watcher, and the command's
/// group unless the test saw it end.
struct Host {
    child: Child,
    /// A test filter that matches nothing, so the host's command line,
    /// which a watcher forked from it shares, names this host alone.
    token: String,
    group: Option<libc::pid_t>,
    watcher: Option<u32>,
}

impl Host {
    fn start(scratch: &Scratch, command: &str) -> Host {
        Host::launch(scratch, command, false)
    }

    /// A host that starts its command in the background and keeps the
    /// handle.
    fn background(scratch: &Scratch, command: &str) -> Host {
        Host::launch(scratch, command, true)
    }

    fn launch(scratch: &Scratch, command: &str, background: bool) -> Host {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let token = format!(
            "axio-test-host-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        );
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "watcher::host", &token, "--ignored", "--quiet"])
            .env(HOST, scratch.path())
            .env(COMMAND, command)
            .env(BACKGROUND, if background { "1" } else { "" })
            .envs([scratch.env()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        Host {
            child,
            token,
            group: None,
            watcher: None,
        }
    }

    /// Notes the group of a process the command started.
    fn track(&mut self, pid: u32) {
        // SAFETY: getpgid only reads the process's group.
        let group = unsafe { libc::getpgid(pid as libc::pid_t) };
        assert!(group > 0, "{pid} has no group");
        self.group = Some(group);
    }

    /// Waits for the watcher: the one other process with this command line.
    fn find_watcher(&mut self) -> u32 {
        let deadline = Instant::now() + WATCHDOG;
        loop {
            let found = processes_with(&self.token, self.child.id());
            if let [watcher] = found[..] {
                self.watcher = Some(watcher);
                return watcher;
            }
            assert!(Instant::now() < deadline, "no single watcher: {found:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Kills the host outright and reaps it.
    fn kill(&mut self) -> Instant {
        self.child.kill().unwrap();
        let killed = Instant::now();
        self.child.wait().unwrap();
        killed
    }

    /// Lets the host exit on its own while its command still runs.
    fn exit(&mut self, dir: &Path) {
        fs::write(dir.join("exit"), "").unwrap();
        let status = self.child.wait().unwrap();
        assert!(status.success(), "{status}");
    }

    /// How long until no process of the command's group was left.
    fn group_ends_within(&mut self, limit: Duration) -> Duration {
        let group = self.group.expect("a tracked group");
        let start = Instant::now();
        // Signal 0 only checks, and stops once the group is empty.
        // SAFETY: killpg with signal 0 sends nothing.
        while unsafe { libc::killpg(group, 0) } == 0
            || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
        {
            assert!(
                start.elapsed() < limit,
                "the command's group outlived its host"
            );
            thread::sleep(Duration::from_millis(2));
        }
        self.group = None;
        start.elapsed()
    }

    fn watcher_ends_within(&mut self, limit: Duration) {
        let watcher = self.watcher.expect("a watcher");
        crate::common::gone_within(&[watcher], limit).expect("the watcher stayed");
        self.watcher = None;
    }

    /// Checks that nothing with the host's command line is left.
    fn assert_alone(&self) {
        let deadline = Instant::now() + REAPED;
        loop {
            let left = processes_with(&self.token, self.child.id());
            if left.is_empty() {
                return;
            }
            assert!(Instant::now() < deadline, "left running: {left:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // A failed test may not have found the watcher, so look again, and
        // without panicking, which would abort a test already unwinding.
        let watchers = listing(&self.token, self.child.id()).unwrap_or_default();
        // SAFETY: these only send signals to what this test started.
        unsafe {
            if let Some(group) = self.group {
                libc::killpg(group, libc::SIGKILL);
            }
            for watcher in self.watcher.into_iter().chain(watchers) {
                libc::kill(watcher as libc::pid_t, libc::SIGKILL);
            }
        }
    }
}

/// The processes other than `except` whose command line contains `token`.
fn processes_with(token: &str, except: u32) -> Vec<u32> {
    listing(token, except).expect("run ps")
}

fn listing(token: &str, except: u32) -> Option<Vec<u32>> {
    let listing = Command::new("ps")
        .args(["-A", "-ww", "-o", "pid=", "-o", "command="])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|listing| listing.status.success())?;
    let found = String::from_utf8_lossy(&listing.stdout)
        .lines()
        .filter(|line| line.contains(token))
        .filter_map(|line| line.split_whitespace().next()?.parse().ok())
        .filter(|&pid| pid != except)
        .collect();
    Some(found)
}

fn wait_for(path: &Path, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while !path.exists() {
        if Instant::now() > deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
    true
}

/// A background sleeper, which records its process id, and a foreground
/// `sleep`.
fn tree() -> String {
    format!("{} & sleep 60", helper("sleeper"))
}

#[test]
fn killing_the_host_ends_the_commands_it_started() {
    let scratch = Scratch::new();
    let mut host = Host::start(&scratch, &tree());
    host.track(scratch.sleepers(1)[0]);
    host.kill();
    let ended = host.group_ends_within(REAPED);
    eprintln!("the group ended {ended:?} after its host was killed");
    host.assert_alone();
}

#[test]
fn killing_the_host_ends_its_background_commands() {
    let scratch = Scratch::new();
    let mut host = Host::background(&scratch, &tree());
    host.track(scratch.sleepers(1)[0]);
    host.kill();
    host.group_ends_within(REAPED);
    host.assert_alone();
}

#[test]
fn a_tree_that_ignores_the_request_to_stop_is_killed_after_the_grace() {
    let scratch = Scratch::new();
    let mut host = Host::start(&scratch, &format!("trap '' TERM; {}", tree()));
    let sleeper = scratch.sleepers(1)[0];
    host.track(sleeper);
    let killed = host.kill();
    thread::sleep(GRACE / 2);
    assert!(alive(sleeper), "killed before the grace");
    host.group_ends_within(GRACE + Duration::from_secs(3));
    let ended = killed.elapsed();
    eprintln!("the group ended {ended:?} after its host was killed");
    assert!(ended >= GRACE, "{ended:?}");
    host.assert_alone();
}

#[test]
fn the_watcher_outlasts_the_signals_that_end_its_host() {
    let scratch = Scratch::new();
    let mut host = Host::start(&scratch, &tree());
    host.track(scratch.sleepers(1)[0]);
    let watcher = host.find_watcher() as libc::pid_t;
    // What a terminal sends the foreground group, sent to the watcher.
    for signal in [libc::SIGHUP, libc::SIGINT, libc::SIGTERM, libc::SIGTSTP] {
        // SAFETY: kill only sends a signal to the watcher this test found.
        assert_eq!(unsafe { libc::kill(watcher, signal) }, 0);
    }
    // Killing the host's whole group leaves the watcher, in a session of
    // its own, to end the command.
    let group = host.child.id() as libc::pid_t;
    // SAFETY: killpg only sends a signal to the host's own group.
    assert_eq!(unsafe { libc::killpg(group, libc::SIGKILL) }, 0);
    host.child.wait().unwrap();
    host.group_ends_within(REAPED);
    host.watcher_ends_within(REAPED);
    host.assert_alone();
}

#[test]
fn a_host_that_exits_without_shutting_down_leaves_nothing_running() {
    let scratch = Scratch::new();
    let mut host = Host::start(&scratch, &tree());
    host.track(scratch.sleepers(1)[0]);
    host.exit(scratch.path());
    host.group_ends_within(REAPED);
    host.assert_alone();
}

#[test]
fn the_watcher_leaves_once_the_commands_end() {
    let scratch = Scratch::new();
    // The command lists any socket it holds, such as a watcher's.
    let mut host = Host::start(
        &scratch,
        "for fd in /dev/fd/*; do [ -S \"$fd\" ] && echo \"$fd\"; done > sockets; \
         echo $$ > shell; mv shell started; while [ ! -e release ]; do sleep 0.01; done",
    );
    assert!(wait_for(&scratch.path().join("started"), WATCHDOG));
    let shell = fs::read_to_string(scratch.path().join("started")).unwrap();
    host.track(shell.trim().parse().unwrap());
    let sockets = fs::read_to_string(scratch.path().join("sockets")).unwrap();
    assert_eq!(sockets, "", "the command holds a socket");
    host.find_watcher();
    fs::write(scratch.path().join("release"), "").unwrap();
    assert!(wait_for(&scratch.path().join("returned"), WATCHDOG));
    host.group_ends_within(REAPED);
    host.watcher_ends_within(REAPED);
    assert!(host.child.try_wait().unwrap().is_none(), "the host left");
    host.exit(scratch.path());
    host.assert_alone();
}

/// Not a test: a host that runs one command through the door and says in
/// `returned` when it has ended. Once `exit` appears it exits at once,
/// without shutting the runtime down or waiting for the command.
#[test]
#[ignore = "a helper that other tests start as a child process"]
fn host() {
    let Some(dir) = std::env::var_os(HOST).map(PathBuf::from) else {
        return;
    };
    let command = std::env::var(COMMAND).unwrap();
    let pids = std::env::var_os(PIDS).unwrap();
    let runtime = runtime();
    let background = std::env::var_os(BACKGROUND).is_some_and(|value| value == "1");
    thread::scope(|scope| {
        scope.spawn(|| {
            let spec = script(&dir, &command, "").env(PIDS, &pids);
            if background {
                let handle = runtime.start_process(spec, None).unwrap();
                handle.wait(WATCHDOG * 3, false, &Cancel::new());
            } else {
                runtime.run_process(spec, &Cancel::new()).unwrap();
            }
            fs::write(dir.join("returned"), "").unwrap();
        });
        // A test that died without ending the host leaves it this long.
        wait_for(&dir.join("exit"), WATCHDOG * 3);
        std::process::exit(0);
    });
}
