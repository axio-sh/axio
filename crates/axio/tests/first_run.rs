//! With no sign-in, only a terminal asks the first-run questions: `-p`,
//! pipes, `work` and `CI` print one line naming the command to run and exit
//! non-zero, without asking, reading a key or making a network call.
//! `CI` at a terminal is checked in e2e/setup.py.

use std::fs;
use std::io::Write;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

const HINT: &str = "axio: not signed in; run ax setup or set ANTHROPIC_API_KEY\n";

struct Fixture {
    root: PathBuf,
    /// Stands in as the proxy: a connection to it is a network call.
    proxy: TcpListener,
}

impl Fixture {
    fn new(name: &str) -> Fixture {
        let root =
            std::env::temp_dir().join(format!("axio-first-run-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for dir in ["home", "work/.git", "tmp"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        proxy.set_nonblocking(true).unwrap();
        Fixture { root, proxy }
    }

    fn run(&self, args: &[&str], env: &[(&str, &str)], stdin: Option<&str>) -> Output {
        let proxy = format!("http://{}", self.proxy.local_addr().unwrap());
        let mut axio = Command::new(env!("CARGO_BIN_EXE_axio"));
        axio.args(args)
            .current_dir(self.root.join("work"))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.root.join("home"))
            .env("USERPROFILE", self.root.join("home"))
            .env("TMPDIR", self.root.join("tmp"))
            .env("TEMP", self.root.join("tmp"))
            .env("TMP", self.root.join("tmp"))
            .env("NO_COLOR", "1")
            .env("LC_ALL", "C")
            .envs(env.iter().copied())
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
            axio.env(name, &proxy);
        }
        for name in ["SystemRoot", "WINDIR"] {
            if let Some(value) = std::env::var_os(name) {
                axio.env(name, value);
            }
        }
        let mut child = axio.spawn().unwrap();
        if let (Some(text), Some(mut input)) = (stdin, child.stdin.take()) {
            // axio may exit before it reads its input.
            let _ = input.write_all(text.as_bytes());
        }
        child.wait_with_output().unwrap()
    }

    /// The run printed the hint alone on stderr, asked nothing and exited
    /// non-zero.
    fn hinted(&self, what: &str, out: &Output) {
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{what} succeeded");
        assert!(stderr.ends_with(HINT), "{what}: {stderr:?}");
        assert_eq!(stderr.lines().count(), 1, "{what}: {stderr:?}");
        assert!(out.stdout.is_empty(), "{what}: {:?}", out.stdout);
        assert!(
            !self.root.join("home/.axio/agent/auth.json").exists(),
            "{what} saved a sign-in"
        );
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        assert!(self.proxy.accept().is_err(), "a network call was made");
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn print_mode_with_no_sign_in_names_ax_setup_and_never_asks() {
    let f = Fixture::new("print");
    f.hinted("-p", &f.run(&["-p", "hello"], &[], None));
    // The prompt from stdin is not read either: the hint comes first.
    f.hinted("-p on stdin", &f.run(&["-p"], &[], Some("hello")));
}

#[test]
fn pipes_and_work_with_no_sign_in_name_ax_setup() {
    let f = Fixture::new("pipes");
    f.hinted("a pipe", &f.run(&[], &[], Some("hello")));
    let out = f.run(&["work", "say hello"], &[], None);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "work succeeded");
    assert!(
        stderr.contains("not signed in; run ax setup or set ANTHROPIC_API_KEY"),
        "{stderr}"
    );
    assert!(stderr.trim().lines().count() == 1, "{stderr:?}");
}

#[test]
fn setup_asks_only_at_a_terminal() {
    let f = Fixture::new("setup");
    let out = f.run(&["setup"], &[], Some(""));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(stderr.contains("ax setup asks at a terminal"), "{stderr}");
    let out = f.run(&["setup", "colours"], &[], None);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(stderr.contains("no setup step colours"), "{stderr}");
    assert!(stderr.contains("theme"), "names the steps: {stderr}");
}
