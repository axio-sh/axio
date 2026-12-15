use axio_core::{Stop, Stream, Turn};
use std::io::{self, BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{self, Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const CHILD: &str = "AXIO_INTERRUPT_TEST_CHILD";
const WATCHDOG: Duration = Duration::from_secs(10);

struct Provider;

impl Drop for Provider {
    fn drop(&mut self) {
        eprintln!("dropped");
    }
}

fn run_child() -> ! {
    #[cfg(windows)]
    let trigger = thread::spawn(console_interrupt);

    // Separate the turn's stdout from libtest's banner.
    println!("\nbegin");
    let turn = crate::start_turn().unwrap();
    let token = turn.stop_token();
    let code = run_turn(
        turn,
        "one two",
        |_, stream| {
            let _provider = Provider;
            stream.text("bytes=7")?;
            eprintln!("waiting");
            stream.wait_until(None)?;
            stream.text(" words=2\n")
        },
        |text| crate::stdio::output(&token, text),
    );

    #[cfg(windows)]
    trigger.join().unwrap();
    process::exit(i32::from(code));
}

#[cfg(windows)]
fn console_interrupt() -> u64 {
    io::stdin().read_exact(&mut [0]).unwrap();
    generate_interrupt()
}

#[cfg(windows)]
fn generate_interrupt() -> u64 {
    use windows_sys::Win32::System::Console::{
        CTRL_C_EVENT, GenerateConsoleCtrlEvent, GetConsoleProcessList, SetConsoleCtrlHandler,
    };

    let mut pid = 0;
    // CTRL_C_EVENT targets the entire console. Refuse to signal any other process.
    unsafe {
        assert_eq!(GetConsoleProcessList(&mut pid, 1), 1);
        assert_eq!(pid, process::id());
        assert_ne!(SetConsoleCtrlHandler(None, 0), 0);
        let requested = performance::system::counter().unwrap();
        assert_ne!(GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0), 0);
        requested
    }
}

/// Runs a turn that writes its text as it streams and reports an
/// interruption as the CLI does.
fn run_turn(
    turn: Turn,
    prompt: &str,
    provider: impl FnOnce(&str, &mut Stream<'_>) -> Result<(), Stop>,
    output: impl FnMut(&str) -> io::Result<()>,
) -> u8 {
    match turn.run(prompt, provider, output) {
        Ok(()) => 0,
        Err(Stop::Cancelled) => crate::report(130, "Interrupted."),
        Err(_) => crate::report(1, "The turn failed."),
    }
}

/// The scripted reply of the `axio ask` fixtures: a prefix, a one-second
/// pause, then the rest of one message.
const REPLY: &str =
    r#"{"replies": [[{"text": "bytes=7"}, {"pause_ms": 1000}, {"text": " words=2\n"}]]}"#;

/// A private folder for one `axio ask` run with the scripted provider,
/// holding its script, working directory, data and home folders. Removed
/// on drop, so nothing reaches a real user's files.
struct Headless(PathBuf);

impl Headless {
    fn new() -> Headless {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "axio-headless-{}-{}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("work")).unwrap();
        std::fs::write(root.join("script.json"), REPLY).unwrap();
        Headless(root)
    }

    /// Points `command` at this folder: `axio ask` there answers with
    /// [`REPLY`], and no other provider, model or user file is in reach.
    fn apply(&self, command: &mut Command) {
        let root = &self.0;
        command
            .current_dir(root.join("work"))
            .env("AXIO_DEV_SCRIPT", root.join("script.json"))
            .env("AXIO_DIR", root.join("data"))
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("XDG_DATA_HOME", root.join("local"))
            .env("APPDATA", root.join("config"))
            .env("LOCALAPPDATA", root.join("local"));
        for variable in [
            "AXIO_MODEL",
            "AXIO_DEV_OPENAI_ENDPOINT",
            "OPENAI_API_KEY",
            "AXIO_DEV_ANTHROPIC_ENDPOINT",
            "ANTHROPIC_API_KEY",
            "AXIO_DEV_OPENCODE_GO_ENDPOINT",
            "OPENCODE_GO_API_KEY",
            "AXIO_DEV_KEY",
        ] {
            command.env_remove(variable);
        }
    }
}

impl Drop for Headless {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Reap(Option<Child>);

impl Drop for Reap {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            child.wait().expect("reap fixture child");
        }
    }
}

fn isolated_command() -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.stdin(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NEW_CONSOLE;

        command.creation_flags(CREATE_NEW_CONSOLE);
    }
    command
}

#[test]
fn interrupt_after_first_fragment() {
    if std::env::var_os(CHILD).is_some() {
        run_child();
    }

    let mut command = isolated_command();
    command
        .arg("--exact")
        .arg("interrupt::interrupt_after_first_fragment")
        .arg("--nocapture")
        .env(CHILD, "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    thread::scope(|scope| {
        // On panic, reap the child before the scope joins the pipe reader.
        let mut guard = Reap(Some(command.spawn().unwrap()));
        let child = guard.0.as_mut().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut err = BufReader::new(child.stderr.take().unwrap());
        let (ready, gated) = mpsc::channel();
        scope.spawn(move || {
            assert!(out.by_ref().lines().any(|line| line.unwrap() == "begin"));
            let mut fragment = [0; 7];
            out.read_exact(&mut fragment).unwrap();
            assert_eq!(&fragment, b"bytes=7");
            let mut line = String::new();
            err.read_line(&mut line).unwrap();
            assert_eq!(line, "waiting\n");
            ready.send(()).unwrap();

            assert_eq!(io::read_to_string(out).unwrap(), "");
            assert_eq!(io::read_to_string(err).unwrap(), "dropped\nInterrupted.\n");
        });

        gated.recv_timeout(WATCHDOG).expect("fragment and gate");
        #[cfg(unix)]
        {
            let pid = libc::pid_t::try_from(child.id()).unwrap();
            assert!(pid > 0);
            // The unreaped child owns this positive PID.
            assert_eq!(unsafe { libc::kill(pid, libc::SIGINT) }, 0);
        }
        #[cfg(windows)]
        {
            use std::io::Write;
            child.stdin.take().unwrap().write_all(b"!").unwrap();
        }

        let deadline = Instant::now() + WATCHDOG;
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert_eq!(status.code(), Some(130));
                break;
            }
            assert!(Instant::now() < deadline, "interrupt did not stop the turn");
            thread::sleep(Duration::from_millis(10));
        }
    });
}

mod performance;
mod stdio;
#[cfg(windows)]
mod windows;

pub(crate) use stdio::{Phase, enter, simulate_missed_wake};
