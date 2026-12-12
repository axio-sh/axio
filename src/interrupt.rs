use std::io::{self, BufRead, BufReader, Read};
use std::process::{self, Child, Command, Stdio};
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
    let code = super::run_turn(
        "one two",
        |_, stream| {
            let _provider = Provider;
            stream.text("bytes=7")?;
            eprintln!("waiting");
            stream.wait_until(None)?;
            stream.text(" words=2\n")
        },
        io::stdout().lock(),
    );

    #[cfg(windows)]
    trigger.join().unwrap();
    process::exit(i32::from(code));
}

#[cfg(windows)]
fn console_interrupt() {
    use windows_sys::Win32::System::Console::{
        CTRL_C_EVENT, GenerateConsoleCtrlEvent, GetConsoleProcessList, SetConsoleCtrlHandler,
    };

    io::stdin().read_exact(&mut [0]).unwrap();
    let mut pid = 0;
    // CTRL_C_EVENT targets the entire console. Refuse to signal any other process.
    unsafe {
        assert_eq!(GetConsoleProcessList(&mut pid, 1), 1);
        assert_eq!(pid, process::id());
        assert_ne!(SetConsoleCtrlHandler(None, 0), 0);
        assert_ne!(GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0), 0);
    }
}

struct Reap(Child);

impl Drop for Reap {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn interrupt_after_first_fragment() {
    if std::env::var_os(CHILD).is_some() {
        run_child();
    }

    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .arg("--exact")
        .arg("interrupt::interrupt_after_first_fragment")
        .arg("--nocapture")
        .env(CHILD, "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NEW_CONSOLE;

        command.creation_flags(CREATE_NEW_CONSOLE);
        command.stdin(Stdio::piped());
    }

    thread::scope(|scope| {
        // On panic, reap the child before the scope joins the pipe reader.
        let mut child = Reap(command.spawn().unwrap());
        let mut out = BufReader::new(child.0.stdout.take().unwrap());
        let mut err = BufReader::new(child.0.stderr.take().unwrap());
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
            let pid = libc::pid_t::try_from(child.0.id()).unwrap();
            assert!(pid > 0);
            // The unreaped child owns this positive PID.
            assert_eq!(unsafe { libc::kill(pid, libc::SIGINT) }, 0);
        }
        #[cfg(windows)]
        {
            use std::io::Write;
            child.0.stdin.take().unwrap().write_all(b"!").unwrap();
        }

        let deadline = Instant::now() + WATCHDOG;
        loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                assert_eq!(status.code(), Some(130));
                break;
            }
            assert!(Instant::now() < deadline, "interrupt did not stop the turn");
            thread::sleep(Duration::from_millis(10));
        }
    });
}

mod performance;
