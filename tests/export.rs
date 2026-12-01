//! `axio export` as a real process, on session files written by hand.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// A home with one saved session for `work`, and the session's file.
fn home(name: &str, lines: &[&str]) -> (PathBuf, PathBuf) {
    let home = std::env::temp_dir().join(format!("axio-export-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let work = home.join("work");
    std::fs::create_dir_all(&work).unwrap();
    // The folder as the program will name it: macOS reaches its temporary
    // folder through a link, and Windows would add a prefix here.
    #[cfg(unix)]
    let work = work.canonicalize().unwrap();
    let slug: String = work
        .display()
        .to_string()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let dir = home.join("sessions").join(format!("-{slug}-"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("0000000000001-1.jsonl");
    let header = serde_json::json!({"type": "session", "version": 1,
        "cwd": work.display().to_string(), "created_ms": 1_796_083_200_000u64});
    std::fs::write(&file, format!("{header}\n{}\n", lines.join("\n"))).unwrap();
    (home, file)
}

fn export(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_axio"))
        .arg("export")
        .args(args)
        .current_dir(home.join("work"))
        .env("AXIO_HOME", home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

const ASKED: &str = r#"{"type":"message","message":{"role":"user","content":[{"type":"text","text":"Run the tests"}]}}"#;
const CALLED: &str = r#"{"type":"message","message":{"role":"assistant","content":[{"type":"text","text":"Running them."},{"type":"tool_call","id":"c1","name":"Bash","input":{"command":"cargo test"}}]}}"#;
const RESULT: &str = r#"{"type":"message","message":{"role":"user","content":[{"type":"tool_result","id":"c1","output":"TOKEN=hunter2\nok","is_error":false}]}}"#;
const ANSWERED: &str = r#"{"type":"message","message":{"role":"assistant","content":[{"type":"text","text":"They pass."}]}}"#;

#[test]
fn export_prints_the_latest_session_as_markdown() {
    let (home, _) = home("latest", &[ASKED, CALLED, RESULT, ANSWERED]);
    let out = export(&home, &[]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.starts_with("# axio session\n"), "{text}");
    assert!(text.contains("2026-12-01"), "{text}");
    let you = text.find("## You\n\nRun the tests").expect(&text);
    let axio = text.find("## axio\n\nRunning them.").expect(&text);
    let call = text.find("- **Bash** `cargo test`").expect(&text);
    let end = text.find("They pass.").expect(&text);
    assert!(you < axio && axio < call && call < end, "{text}");
    // One heading for the agent's whole turn, and none for a tool's result.
    assert_eq!(text.matches("## axio").count(), 1, "{text}");
    assert_eq!(text.matches("## You").count(), 1, "{text}");
}

#[test]
fn export_leaves_tool_output_out_unless_asked() {
    let (home, _) = home("full", &[ASKED, CALLED, RESULT, ANSWERED]);
    let plain = export(&home, &[]);
    assert!(!String::from_utf8_lossy(&plain.stdout).contains("hunter2"));
    let full = export(&home, &["--full"]);
    let text = String::from_utf8_lossy(&full.stdout);
    assert!(text.contains("TOKEN=hunter2\nok"), "{text}");
    assert!(text.contains("\"command\": \"cargo test\""), "{text}");
}

#[test]
fn export_writes_a_named_session_to_a_file() {
    let (home, file) = home("named", &[ASKED, ANSWERED]);
    let to = home.join("out.md");
    let out = export(
        &home,
        &["-s", file.to_str().unwrap(), "-o", to.to_str().unwrap()],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.is_empty());
    assert!(std::fs::read_to_string(&to).unwrap().contains("They pass."));
}

#[test]
fn export_keeps_what_was_said_before_a_compaction() {
    let compaction = r#"{"type":"compaction","summary":"they ran the tests"}"#;
    let later = r#"{"type":"message","message":{"role":"user","content":[{"type":"text","text":"Now lint"}]}}"#;
    let (home, _) = home("compacted", &[ASKED, ANSWERED, compaction, later]);
    let text = String::from_utf8_lossy(&export(&home, &[]).stdout).to_string();
    let before = text.find("Run the tests").expect(&text);
    let mark = text.find("was compacted here").expect(&text);
    assert!(!text.contains("## \n"), "{text}");
    let after = text.find("Now lint").expect(&text);
    assert!(before < mark && mark < after, "{text}");
}

#[test]
fn export_drops_what_a_rewind_took_back() {
    let undone = r#"{"type":"message","message":{"role":"user","content":[{"type":"text","text":"Delete everything"}]}}"#;
    let rewind = r#"{"type":"rewind","keep":2}"#;
    let (home, _) = home("rewound", &[ASKED, ANSWERED, undone, rewind]);
    let text = String::from_utf8_lossy(&export(&home, &[]).stdout).to_string();
    assert!(text.contains("They pass."), "{text}");
    assert!(!text.contains("Delete everything"), "{text}");
}

#[test]
fn export_says_when_there_is_no_session() {
    let (home, file) = home("none", &[]);
    std::fs::remove_file(file).unwrap();
    let out = export(&home, &[]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("no saved sessions in this directory"), "{err}");
}
