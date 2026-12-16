//! `axio auth`: saving, listing and removing provider keys. Every key is
//! synthetic and none may appear in any output or argument. Storage is
//! the development file fixture inside the test's data folder, so no
//! test reaches a real credential store.

#![cfg(debug_assertions)]

use std::io::Write;
use std::process::{Command, Output, Stdio};

use super::{ANTHROPIC_KEY_VARIABLE, KEY_VARIABLE, Workspace, start, text};

const OPENAI_SECRET: &str = "sk-synthetic-auth-openai-0123456789";
const ANTHROPIC_SECRET: &str = "sk-ant-synthetic-auth-0123456789";
const FIXTURE: &str = "AXIO_DEV_AUTH_FIXTURE";

fn command(workspace: &Workspace, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_axio"));
    command
        .arg("auth")
        .args(args)
        .current_dir(workspace.work())
        .env("AXIO_DIR", workspace.data())
        .envs(workspace.home())
        .env(FIXTURE, "1")
        .env_remove("OPENCODE_GO_API_KEY")
        .env_remove(KEY_VARIABLE)
        .env_remove(ANTHROPIC_KEY_VARIABLE)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn checked(output: Output) -> Output {
    for secret in [OPENAI_SECRET, ANTHROPIC_SECRET] {
        assert!(!text(&output.stdout).contains(secret), "stdout shows a key");
        assert!(!text(&output.stderr).contains(secret), "stderr shows a key");
    }
    output
}

/// `axio auth ARGS` with `input` piped to stdin.
fn piped(workspace: &Workspace, args: &[&str], input: &[u8]) -> Output {
    let mut child = start(command(workspace, args).stdin(Stdio::piped()));
    let mut stdin = child.stdin.take().unwrap();
    // The command may refuse before reading, which closes the pipe.
    let _ = stdin.write_all(input);
    drop(stdin);
    checked(child.wait_with_output().unwrap())
}

fn run(workspace: &Workspace, args: &[&str]) -> Output {
    checked(
        start(command(workspace, args).stdin(Stdio::null()))
            .wait_with_output()
            .unwrap(),
    )
}

/// The line of `auth list` for `provider`.
fn listed(workspace: &Workspace, provider: &str) -> String {
    let output = run(workspace, &["list"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    text(&output.stdout)
        .lines()
        .find(|line| line.split_whitespace().next() == Some(provider))
        .unwrap_or_else(|| panic!("no line for {provider}"))
        .to_owned()
}

#[test]
fn a_piped_key_is_saved_listed_by_source_and_removed() {
    let workspace = Workspace::new();
    assert!(listed(&workspace, "openai").contains("not set"));
    assert!(listed(&workspace, "anthropic").contains("not set"));

    let saved = piped(
        &workspace,
        &["set", "openai", "--stdin"],
        format!("{OPENAI_SECRET}\n").as_bytes(),
    );
    assert_eq!(saved.status.code(), Some(0), "{}", text(&saved.stderr));
    let openai = listed(&workspace, "openai");
    assert!(openai.contains("saved"), "{openai}");
    assert!(!openai.contains("not set"), "{openai}");
    assert!(listed(&workspace, "anthropic").contains("not set"));

    let removed = run(&workspace, &["remove", "openai"]);
    assert_eq!(removed.status.code(), Some(0));
    assert!(text(&removed.stdout).contains("Removed"));
    assert!(listed(&workspace, "openai").contains("not set"));

    let again = run(&workspace, &["remove", "openai"]);
    assert_eq!(again.status.code(), Some(0));
    assert!(text(&again.stdout).contains("No saved"));
}

#[test]
fn list_names_the_variable_that_supplies_a_key_without_showing_it() {
    let workspace = Workspace::new();
    let output = checked(
        start(
            command(&workspace, &["list"])
                .stdin(Stdio::null())
                .env(ANTHROPIC_KEY_VARIABLE, ANTHROPIC_SECRET),
        )
        .wait_with_output()
        .unwrap(),
    );
    assert_eq!(output.status.code(), Some(0));
    let anthropic = text(&output.stdout)
        .lines()
        .find(|line| line.starts_with("anthropic"))
        .unwrap()
        .to_owned();
    assert!(anthropic.contains(ANTHROPIC_KEY_VARIABLE), "{anthropic}");
    assert!(!anthropic.contains("not set"), "{anthropic}");
}

#[test]
fn a_key_is_never_taken_from_the_arguments() {
    let workspace = Workspace::new();
    for args in [
        &["set", "openai", OPENAI_SECRET][..],
        &["set", "openai", "--stdin", OPENAI_SECRET],
        &["set", OPENAI_SECRET],
        &["remove", OPENAI_SECRET],
    ] {
        let output = run(&workspace, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
    assert!(listed(&workspace, "openai").contains("not set"));
}

#[test]
fn bad_piped_keys_are_refused_and_nothing_is_saved() {
    let workspace = Workspace::new();
    let long = "k".repeat(4097);
    for input in [
        &b""[..],
        b"\n",
        b"   \n",
        long.as_bytes(),
        b"sk-synthetic with-space\n",
        b"sk-synthetic\nsecond-line\n",
        b"sk-synthetic-\xff\n",
    ] {
        let output = piped(&workspace, &["set", "anthropic", "--stdin"], input);
        assert_eq!(output.status.code(), Some(2), "{input:?}");
        assert!(output.stdout.is_empty());
    }
    assert!(listed(&workspace, "anthropic").contains("not set"));

    // The limit itself is accepted, with a CRLF ending.
    let limit = format!("{}\r\n", "k".repeat(4096));
    let output = piped(
        &workspace,
        &["set", "anthropic", "--stdin"],
        limit.as_bytes(),
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(listed(&workspace, "anthropic").contains("saved"));
}

#[test]
fn set_without_a_terminal_or_stdin_points_to_the_flag() {
    let workspace = Workspace::new();
    let output = run(&workspace, &["set", "openai"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stderr).contains("--stdin"));
}

#[test]
fn unknown_providers_and_commands_are_usage_errors() {
    let workspace = Workspace::new();
    for args in [
        &["set", "other", "--stdin"][..],
        &["remove", "other"],
        &["list", "extra"],
        &["remove"],
        &["set"],
        &["rotate"],
        &[],
    ] {
        let output = run(&workspace, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn a_relative_data_folder_is_refused() {
    let workspace = Workspace::new();
    let output = checked(
        start(
            command(&workspace, &["list"])
                .stdin(Stdio::null())
                .env("AXIO_DIR", "relative"),
        )
        .wait_with_output()
        .unwrap(),
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stderr).contains("AXIO_DIR"));
}

#[cfg(unix)]
mod terminal {
    //! `axio auth set` in a pseudo-terminal: the key is typed hidden, and
    //! every way out leaves the terminal's settings as they were.

    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;
    use std::process::{Child, ExitStatus, Stdio};
    use std::time::{Duration, Instant};

    use super::super::interactive::open;
    use super::super::{Workspace, start};
    use super::{OPENAI_SECRET, command, listed};

    const WATCHDOG: Duration = Duration::from_secs(20);
    const PROMPT: &str = "OpenAI API key";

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

    struct Prompt {
        master: File,
        slave: OwnedFd,
        child: Child,
        before: ([libc::tcflag_t; 4], Vec<libc::cc_t>),
        output: Vec<u8>,
    }

    impl Prompt {
        fn launch(workspace: &Workspace, args: &[&str], vars: &[(&str, &str)]) -> Prompt {
            let (master, slave) = open();
            let before = settings(&slave);
            let io = || Stdio::from(slave.try_clone().unwrap());
            let mut command = command(workspace, args);
            command
                .env("TERM", "xterm-256color")
                .envs(vars.iter().copied())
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
            let child = start(&mut command);
            drop(command);
            Prompt {
                master,
                slave,
                child,
                before,
                output: Vec::new(),
            }
        }

        fn pump(&mut self) {
            let mut buffer = [0; 4096];
            loop {
                match self.master.read(&mut buffer) {
                    Ok(0) => return,
                    Ok(count) => {
                        let bytes = &buffer[..count];
                        self.output.extend_from_slice(bytes);
                        // Answer the device attributes query as a terminal
                        // without the kitty keyboard protocol would.
                        if bytes.windows(3).any(|window| window == b"\x1b[c") {
                            self.master.write_all(b"\x1b[?62;22c").unwrap();
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return,
                    Err(error) if error.raw_os_error() == Some(libc::EIO) => return,
                    Err(error) => panic!("reading the terminal: {error}"),
                }
            }
        }

        fn shown(&self) -> String {
            String::from_utf8_lossy(&self.output).into_owned()
        }

        fn wait_for_prompt(&mut self) {
            let deadline = Instant::now() + WATCHDOG;
            while !self.shown().contains(PROMPT) {
                assert!(self.child.try_wait().unwrap().is_none(), "{}", self.shown());
                assert!(Instant::now() < deadline, "no prompt: {}", self.shown());
                self.pump();
                std::thread::sleep(Duration::from_millis(5));
            }
            // Let raw mode settle before typing, as a person would.
            std::thread::sleep(Duration::from_millis(100));
            self.pump();
        }

        /// Writes input, reading output whenever the input queue is full,
        /// until it is written or the child exits.
        fn send(&mut self, mut bytes: &[u8]) {
            let deadline = Instant::now() + WATCHDOG;
            while !bytes.is_empty() {
                match self.master.write(bytes) {
                    Ok(count) => bytes = &bytes[count..],
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if self.child.try_wait().unwrap().is_some() {
                            return;
                        }
                        assert!(Instant::now() < deadline, "the prompt stopped reading");
                        self.pump();
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(error) => panic!("writing to the terminal: {error}"),
                }
            }
        }

        /// Waits for the exit and checks the terminal is as it was.
        fn exit(&mut self) -> ExitStatus {
            let deadline = Instant::now() + WATCHDOG;
            let status = loop {
                self.pump();
                if let Some(status) = self.child.try_wait().unwrap() {
                    self.pump();
                    break status;
                }
                assert!(Instant::now() < deadline, "no exit: {}", self.shown());
                std::thread::sleep(Duration::from_millis(5));
            };
            assert_eq!(settings(&self.slave), self.before, "terminal settings");
            let shown = self.shown();
            assert!(!shown.contains(OPENAI_SECRET), "the key was shown");
            if shown.contains("\x1b[?2004h") {
                assert!(
                    shown.rfind("\x1b[?2004l") > shown.rfind("\x1b[?2004h"),
                    "bracketed paste left on"
                );
            }
            status
        }
    }

    impl Drop for Prompt {
        fn drop(&mut self) {
            if self.child.try_wait().ok().flatten().is_none() {
                // SAFETY: signals the process group this test started.
                unsafe { libc::kill(-(self.child.id() as libc::pid_t), libc::SIGKILL) };
                let _ = self.child.wait();
            }
        }
    }

    #[test]
    fn a_typed_key_is_hidden_and_saved() {
        let workspace = Workspace::new();
        let mut prompt = Prompt::launch(&workspace, &["set", "openai"], &[]);
        prompt.wait_for_prompt();
        // A typo corrected with Backspace before Enter.
        prompt.send(format!("{OPENAI_SECRET}x\x7f\r").as_bytes());
        let status = prompt.exit();
        assert_eq!(status.code(), Some(0), "{}", prompt.shown());
        assert!(listed(&workspace, "openai").contains("saved"));
    }

    #[test]
    fn a_pasted_key_is_saved() {
        let workspace = Workspace::new();
        let mut prompt = Prompt::launch(&workspace, &["set", "openai"], &[]);
        prompt.wait_for_prompt();
        prompt.send(format!("\x1b[200~{OPENAI_SECRET}\n\x1b[201~\r").as_bytes());
        assert_eq!(prompt.exit().code(), Some(0), "{}", prompt.shown());
        assert!(listed(&workspace, "openai").contains("saved"));
    }

    #[test]
    fn ctrl_c_cancels_and_restores_the_terminal() {
        let workspace = Workspace::new();
        let mut prompt = Prompt::launch(&workspace, &["set", "openai"], &[]);
        prompt.wait_for_prompt();
        prompt.send(b"sk-partial\x03");
        assert_eq!(prompt.exit().code(), Some(130), "{}", prompt.shown());
        assert!(listed(&workspace, "openai").contains("not set"));
    }

    #[test]
    fn an_interrupt_signal_restores_the_terminal() {
        let workspace = Workspace::new();
        let mut prompt = Prompt::launch(&workspace, &["set", "openai"], &[]);
        prompt.wait_for_prompt();
        prompt.send(b"sk-partial");
        // SAFETY: signals the child this test started.
        unsafe { libc::kill(prompt.child.id() as libc::pid_t, libc::SIGINT) };
        let status = prompt.exit();
        assert!(!status.success());
        assert!(listed(&workspace, "openai").contains("not set"));
    }

    #[test]
    fn an_empty_entry_and_a_timeout_save_nothing() {
        let workspace = Workspace::new();
        let mut prompt = Prompt::launch(&workspace, &["set", "openai"], &[]);
        prompt.wait_for_prompt();
        prompt.send(b"\r");
        assert_eq!(prompt.exit().code(), Some(2), "{}", prompt.shown());

        let mut prompt = Prompt::launch(
            &workspace,
            &["set", "openai"],
            &[("AXIO_DEV_AUTH_TIMEOUT_MS", "300")],
        );
        prompt.wait_for_prompt();
        prompt.send(b"sk-partial");
        assert_eq!(prompt.exit().code(), Some(1), "{}", prompt.shown());
        assert!(prompt.shown().contains("No key"), "{}", prompt.shown());
        assert!(listed(&workspace, "openai").contains("not set"));
    }

    #[test]
    fn an_overlong_typed_key_is_refused() {
        let workspace = Workspace::new();
        let mut prompt = Prompt::launch(&workspace, &["set", "openai"], &[]);
        prompt.wait_for_prompt();
        // No Enter: the prompt stops reading once the key is too long.
        prompt.send(format!("\x1b[200~{}\x1b[201~", "k".repeat(5000)).as_bytes());
        assert_eq!(prompt.exit().code(), Some(2), "{}", prompt.shown());
        assert!(listed(&workspace, "openai").contains("not set"));
    }

    #[test]
    fn stdin_refuses_a_terminal() {
        let workspace = Workspace::new();
        let mut prompt = Prompt::launch(&workspace, &["set", "openai", "--stdin"], &[]);
        assert_eq!(prompt.exit().code(), Some(2));
        assert!(prompt.shown().contains("--stdin"), "{}", prompt.shown());
        assert!(!prompt.shown().contains(PROMPT));
    }
}

#[test]
fn shared_cli_isolates_provider_credentials() {
    let workspace = Workspace::new();
    let command = super::axio_in(&workspace, &[]);
    let env: std::collections::HashMap<_, _> = command.get_envs().collect();
    assert_eq!(
        env.get(std::ffi::OsStr::new(FIXTURE)),
        Some(&Some("1".as_ref()))
    );
    assert_eq!(
        env.get(std::ffi::OsStr::new("OPENCODE_GO_API_KEY")),
        Some(&None)
    );
}

#[test]
fn non_ascii_keys_are_usage_errors() {
    let workspace = Workspace::new();
    let output = piped(&workspace, &["set", "openai", "--stdin"], "clé".as_bytes());
    assert_eq!(output.status.code(), Some(2));
    assert!(!text(&output.stderr).contains("clé"));
}

#[test]
fn an_empty_saved_key_does_not_make_a_provider_ready() {
    let workspace = Workspace::new();
    workspace.put("data/credentials/keys.json", r#"{"openai":""}"#);
    assert!(listed(&workspace, "openai").contains("not set"));
    let out = checked(
        super::axio_in(&workspace, &["providers"])
            .env(FIXTURE, "1")
            .output()
            .unwrap(),
    );
    assert!(out.status.success());
    assert!(
        text(&out.stdout)
            .lines()
            .any(|line| line.starts_with("openai ") && line.contains("needs key"))
    );
}
