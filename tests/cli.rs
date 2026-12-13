use std::io::{Write, pipe};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A new child holds copies of this process's descriptors until it runs
/// its program. Tests start children while holding this lock, so a test
/// that closes a pipe's reader under it knows no other child kept a copy.
static SPAWN: Mutex<()> = Mutex::new(());

fn spawning() -> MutexGuard<'static, ()> {
    SPAWN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn start(command: &mut Command) -> Child {
    let _spawning = spawning();
    command.spawn().expect("start axio")
}

fn axio(args: &[&str]) -> Output {
    let child = start(
        Command::new(env!("CARGO_BIN_EXE_axio"))
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    );
    child.wait_with_output().expect("wait for axio")
}

#[test]
fn version_matches_the_package() {
    for flag in ["--version", "-V"] {
        let output = axio(&[flag]);
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap().trim(),
            concat!("axio ", env!("CARGO_PKG_VERSION"))
        );
    }
}

#[test]
fn no_arguments_and_help_show_the_same_usage() {
    let help = axio(&["--help"]);
    assert!(help.status.success());
    assert!(help.stderr.is_empty());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--version"));
    assert_eq!(axio(&[]), help);
    assert_eq!(axio(&["-h"]), help);
}

#[test]
fn unsupported_input_fails_without_echoing_it() {
    for args in [&["sample-prompt"][..], &["--version", "sample-prompt"]] {
        let output = axio(args);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("--help"));
        assert!(!error.contains("sample-prompt"));
    }
}

fn demo(input: &[u8], stdout: Stdio) -> Output {
    let mut child = start(
        Command::new(env!("CARGO_BIN_EXE_axio"))
            .arg("demo")
            .stdin(Stdio::piped())
            .stdout(stdout)
            .stderr(Stdio::piped()),
    );
    let sent = child.stdin.take().unwrap().write_all(input);
    let output = child.wait_with_output().expect("wait for demo");
    sent.expect("send prompt");
    output
}

#[test]
fn demo_streams_counts_for_only_the_first_line() {
    let output = demo(b"one two\r\nignored\n", Stdio::piped());
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"bytes=7 words=2\n");
    assert!(output.stderr.is_empty());
}

#[test]
fn demo_rejects_a_truncated_character_without_echoing_the_prompt() {
    let output = demo(b"sample-prompt\xe2\x82", Stdio::piped());
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("UTF-8"));
    assert!(!error.contains("sample-prompt"));
}

#[test]
fn demo_stops_quietly_on_a_closed_pipe() {
    let writer = {
        let _spawning = spawning();
        let (reader, writer) = pipe().unwrap();
        drop(reader);
        writer
    };
    let output = demo(b"sample\n", writer.into());
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
}

#[test]
fn demo_counts_utf8_bytes_and_words_at_eof() {
    let output = demo("é\u{2003}two".as_bytes(), Stdio::piped());
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"bytes=8 words=2\n");
    assert!(output.stderr.is_empty());
}
