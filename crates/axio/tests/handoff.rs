//! `ax gui` / `ax app` and commands declared in `~/.axio/pieces.json` hand off
//! to `axio-<piece>`. The piece is the file beside the running executable, or
//! else the one on `PATH`. These tests run a copy of axio so the stub can sit
//! next to it; nothing here calls a model.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

const STUB_RS: &str = r#"fn main() {
    let code = std::env::var("AXIO_STUB_EXIT")
        .ok()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(0);
    let mut args = std::env::args();
    println!("argv0:{}", args.next().unwrap_or_default());
    if let Ok(exe) = std::env::current_exe() {
        println!("exe:{}", exe.display());
    }
    println!("stub-ran");
    for arg in args {
        println!("arg:{arg}");
    }
    std::process::exit(code);
}
"#;

/// The compiled stub, removed when this test process ends.
struct Stub(PathBuf);

impl Drop for Stub {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn stub_bin() -> PathBuf {
    static BUILT: OnceLock<Stub> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let dir =
                std::env::temp_dir().join(format!("axio-handoff-stub-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let src = dir.join("stub.rs");
            fs::write(&src, STUB_RS).unwrap();
            let bin = dir.join(format!("stub{}", std::env::consts::EXE_SUFFIX));
            let out = Command::new("rustc")
                .arg(&src)
                .arg("-o")
                .arg(&bin)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "rustc stub failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            Stub(bin)
        })
        .0
        .clone()
}

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Fixture {
        let root = std::env::temp_dir().join(format!(
            "axio-handoff-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&root);
        for dir in ["home", "work", "bin", "path", "tmp"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        Fixture { root }
    }

    fn exe(&self) -> PathBuf {
        let exe = self
            .root
            .join("bin")
            .join(Path::new(env!("CARGO_BIN_EXE_axio")).file_name().unwrap());
        fs::copy(env!("CARGO_BIN_EXE_axio"), &exe).unwrap();
        exe
    }

    fn place(&self, dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        fs::copy(stub_bin(), &path).unwrap();
        path
    }

    /// `pieces.json` lives in `~/.axio`, which is `HOME`, not `AXIO_HOME`.
    fn pieces(&self, body: &str) {
        let dir = self.root.join("home/.axio");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("pieces.json"), body).unwrap();
    }

    fn run(&self, args: &[&str], path: &Path, extra: &[(&str, &str)]) -> Output {
        let mut cmd = Command::new(self.exe());
        cmd.args(args)
            .current_dir(self.root.join("work"))
            .env_clear()
            .env("PATH", path)
            .env("HOME", self.root.join("home"))
            .env("USERPROFILE", self.root.join("home"))
            .env("TMPDIR", self.root.join("tmp"))
            .env("TEMP", self.root.join("tmp"))
            .env("TMP", self.root.join("tmp"))
            .env("AXIO_HOME", self.root.join("agent-home"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in extra {
            cmd.env(key, value);
        }
        for name in ["SystemRoot", "WINDIR"] {
            if let Some(value) = std::env::var_os(name) {
                cmd.env(name, value);
            }
        }
        cmd.output().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

#[test]
fn found_next_to_the_executable() {
    let fx = Fixture::new("beside");
    let beside = fx.place(&fx.root.join("bin"), "axio-gui");
    let on_path = fx.place(&fx.root.join("path"), "axio-gui");
    for command in ["gui", "app"] {
        let out = fx.run(&[command, "--version"], &fx.root.join("path"), &[]);
        let stdout = text(&out.stdout);
        assert!(
            out.status.success(),
            "axio {command}: {}\n{stdout}",
            text(&out.stderr)
        );
        assert!(stdout.contains("stub-ran"), "{command}: {stdout}");
        assert!(stdout.contains("arg:--version"), "{command}: {stdout}");
        // Beside the executable wins over the same name on PATH.
        // `current_exe` is canonical (`/var` is `/private/var` on macOS).
        let beside_exe = fs::canonicalize(&beside).unwrap();
        let path_exe = fs::canonicalize(&on_path).unwrap();
        assert!(
            stdout.contains(&beside_exe.display().to_string()),
            "{command}: argv0 should be {beside_exe:?}, not {path_exe:?}\n{stdout}"
        );
        assert!(
            !stdout.contains(&path_exe.display().to_string()),
            "{command}: used the PATH copy\n{stdout}"
        );
    }
}

#[test]
fn found_on_path() {
    let fx = Fixture::new("path");
    let on_path = fx.place(&fx.root.join("path"), "axio-gui");
    let out = fx.run(&["gui", "--version"], &fx.root.join("path"), &[]);
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "{}\n{stdout}", text(&out.stderr));
    assert!(stdout.contains("stub-ran"), "{stdout}");
    assert!(stdout.contains("arg:--version"), "{stdout}");
    let on_path = fs::canonicalize(&on_path).unwrap();
    assert!(stdout.contains(&on_path.display().to_string()), "{stdout}");
}

#[test]
fn not_found_names_the_install_command() {
    let fx = Fixture::new("missing");
    let out = fx.run(&["gui", "--version"], &fx.root.join("path"), &[]);
    let stderr = text(&out.stderr);
    assert!(!out.status.success(), "expected failure, got {stderr}");
    assert!(stderr.contains("not installed"), "{stderr}");
    assert!(stderr.contains("ax pieces add gui"), "{stderr}");
    // `ax pieces add` does not exist yet, so the error points at the README.
    assert!(
        stderr.contains("README") && stderr.contains("Pieces"),
        "{stderr}"
    );
}

#[test]
fn the_exit_code_passes_through() {
    let fx = Fixture::new("exit");
    fx.place(&fx.root.join("bin"), "axio-gui");
    let out = fx.run(
        &["gui", "--version"],
        &fx.root.join("path"),
        &[("AXIO_STUB_EXIT", "17")],
    );
    assert_eq!(out.status.code(), Some(17), "{}", text(&out.stderr));
}

#[test]
fn a_pieces_json_command_hands_off() {
    let fx = Fixture::new("pieces");
    fx.pieces(r#"{"pieces":[{"name":"dictation","commands":["dictate"]}]}"#);
    let piece = fs::canonicalize(&fx.place(&fx.root.join("path"), "axio-dictation")).unwrap();
    let out = fx.run(&["dictate", "--ping"], &fx.root.join("path"), &[]);
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "{}\n{stdout}", text(&out.stderr));
    assert!(stdout.contains("stub-ran"), "{stdout}");
    assert!(stdout.contains("arg:--ping"), "{stdout}");
    assert!(stdout.contains(&piece.display().to_string()), "{stdout}");
}

#[test]
fn a_missing_or_broken_pieces_json_does_not_change_the_unknown_command_error() {
    // An unknown word is still a prompt. The error is the one axio already
    // returns; a missing file, a file that is not JSON, and a file that does
    // not list this command must all leave that error alone.
    let args = ["nope", "--not-an-option"];
    let missing = Fixture::new("pieces-missing");
    let broken = Fixture::new("pieces-broken");
    broken.pieces("{");
    let other = Fixture::new("pieces-other");
    other.pieces(r#"{"pieces":[{"name":"dictation","commands":["dictate"]}]}"#);
    let path = missing.root.join("path");
    let a = missing.run(&args, &path, &[]);
    let b = broken.run(&args, &broken.root.join("path"), &[]);
    let c = other.run(&args, &other.root.join("path"), &[]);
    assert_eq!(a.status.code(), b.status.code());
    assert_eq!(a.stdout, b.stdout);
    assert_eq!(a.stderr, b.stderr);
    assert_eq!(a.status.code(), c.status.code());
    assert_eq!(a.stdout, c.stdout);
    assert_eq!(a.stderr, c.stderr);
    let stderr = text(&a.stderr);
    assert!(
        stderr.contains("unknown option --not-an-option"),
        "{stderr}"
    );
    assert!(!stderr.contains("not installed"), "{stderr}");
    assert!(!stderr.contains("pieces.json"), "{stderr}");
}

/// Bare `--version` is the normal start path: it must not open `pieces.json`.
/// A fifo blocks a reader forever, so a finish is the proof it was not read.
#[cfg(unix)]
#[test]
fn version_does_not_open_pieces_json() {
    let fx = Fixture::new("version-fifo");
    let dir = fx.root.join("home/.axio");
    fs::create_dir_all(&dir).unwrap();
    let fifo = dir.join("pieces.json");
    let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
    assert!(made.success(), "mkfifo");
    let exe = fx.exe();
    let child = Command::new(&exe)
        .arg("--version")
        .current_dir(fx.root.join("work"))
        .env_clear()
        .env("PATH", fx.root.join("path"))
        .env("HOME", fx.root.join("home"))
        .env("USERPROFILE", fx.root.join("home"))
        .env("TMPDIR", fx.root.join("tmp"))
        .env("AXIO_HOME", fx.root.join("agent-home"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let id = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(Duration::from_secs(15)) {
        Ok(Ok(out)) => {
            let stdout = text(&out.stdout);
            assert!(out.status.success(), "{}\n{stdout}", text(&out.stderr));
            assert!(stdout.contains("axio "), "{stdout}");
        }
        other => {
            let _ = Command::new("kill").args(["-9", &id.to_string()]).status();
            panic!("axio --version blocked on pieces.json: {other:?}");
        }
    }
}
