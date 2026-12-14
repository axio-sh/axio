//! Continuing sessions with `axio ask`: the latest in a folder, one named
//! by id, prefix or path, a chosen id, a log in a newer format and a run
//! killed while its command ran.

use std::fs;
use std::process::Output;

use serde_json::{Value, json};

use super::server::{Reply, Server};
use super::{
    TEXT, Workspace, ask, ask_responses, events, fixture, request_parts, result, start, text,
};

/// The id of the session a `--json` run used.
fn session(output: &Output) -> String {
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    result(&events(output))["session"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// The records of a session log.
pub(super) fn records(workspace: &Workspace, id: &str) -> Vec<Value> {
    workspace
        .get(&format!("data/sessions/{id}.jsonl"))
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn prompts(records: &[Value]) -> Vec<&str> {
    records
        .iter()
        .filter(|record| record["kind"] == "prompt")
        .map(|record| record["body"]["text"].as_str().unwrap())
        .collect()
}

/// A one-line failure with this exit code that mentions `needle`.
fn refused(output: &Output, code: i32, needle: &str) {
    assert_eq!(output.status.code(), Some(code), "{}", text(&output.stderr));
    assert!(output.stdout.is_empty());
    let error = text(&output.stderr);
    assert_eq!(error.lines().count(), 1, "{error}");
    assert!(error.contains(needle), "{error}");
}

/// CRC-32C, to write synthetic logs by the documented rule.
pub(super) fn crc32c(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0x82f6_3b78
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A log line by the documented rule.
pub(super) fn line(seq: u64, kind: &str, body: &str) -> String {
    let parent = seq
        .checked_sub(1)
        .map_or("null".to_string(), |parent| parent.to_string());
    let content = format!(r#"{{"seq":{seq},"parent":{parent},"kind":"{kind}","body":{body}"#);
    let crc = crc32c(content.as_bytes());
    format!("{content},\"crc\":\"{crc:08x}\"}}\n")
}

/// A log written by a later Axio, in format 2, with one finished turn
/// and a record of a kind this version does not know.
pub(super) fn newer_log(workspace: &Workspace, id: &str) -> String {
    let work = fs::canonicalize(workspace.work()).unwrap();
    let header = json!({"format": 2, "id": id, "created": 0, "workspace": work});
    let log = [
        line(0, "session", &header.to_string()),
        line(1, "prompt", r#"{"text":"From the future"}"#),
        line(2, "label", r#"{"name":"later"}"#),
        line(
            3,
            "item",
            r#"{"type":"message","text":"Hello from later."}"#,
        ),
        line(4, "commit", "{}"),
    ]
    .concat();
    workspace.put(&format!("data/sessions/{id}.jsonl"), &log);
    log
}

#[test]
fn continue_resumes_the_latest_session_in_this_folder_with_its_turns() {
    let workspace = Workspace::new();
    let server = Server::start(vec![
        Reply::stream(TEXT),
        Reply::stream(TEXT),
        Reply::stream(TEXT),
    ]);
    let model = ["--json", "--model", "fixture-model"];
    let first = session(&ask_responses(
        &workspace,
        &server,
        &[&model[..], &["First"]].concat(),
    ));
    // A newer session in another folder is not this folder's.
    fs::create_dir(workspace.0.join("elsewhere")).unwrap();
    let mut command =
        super::responses_command(&workspace, &server, &[&model[..], &["Elsewhere"]].concat());
    let other = session(
        &start(command.current_dir(workspace.0.join("elsewhere")))
            .wait_with_output()
            .unwrap(),
    );
    assert_ne!(first, other);
    let output = ask_responses(
        &workspace,
        &server,
        &[&model[..], &["--continue", "Second"]].concat(),
    );
    assert_eq!(session(&output), first);
    assert_eq!(prompts(&records(&workspace, &first)), ["First", "Second"]);

    let mut bodies = Vec::new();
    for _ in 0..3 {
        bodies.push(request_parts(&server.request()).1);
        server.closed();
    }
    assert_eq!(
        bodies[2]["input"],
        json!([
            {"type":"message", "role":"user", "content":"First"},
            {"type":"message", "role":"assistant", "content":"Hello, world. 雪🌱"},
            {"type":"message", "role":"user", "content":"Second"},
        ])
    );
    // The continued request begins as the first one did.
    assert_eq!(bodies[2]["input"][0], bodies[0]["input"][0]);
    assert_eq!(bodies[2]["prompt_cache_key"], first.as_str());

    let fresh = Workspace::new();
    refused(
        &ask(&fresh, Some(&fixture("answer.json")), &["--continue", "Hi"]),
        2,
        "No session",
    );
    assert!(!fresh.data().exists());
}

#[test]
fn a_session_is_named_by_id_unique_prefix_or_path() {
    let workspace = Workspace::new();
    let script = fixture("answer.json");
    let run = |args: &[&str]| ask(&workspace, Some(&script), &[&["--json"][..], args].concat());
    assert_eq!(
        session(&run(&["--new-session", "alpha-1", "One"])),
        "alpha-1"
    );
    let before = workspace.get("data/sessions/alpha-1.jsonl");
    refused(&run(&["--new-session", "alpha-1", "Again"]), 2, "already");
    assert_eq!(workspace.get("data/sessions/alpha-1.jsonl"), before);
    assert_eq!(
        session(&run(&["--new-session", "alpha-2", "Two"])),
        "alpha-2"
    );

    let ambiguous = run(&["--session", "alpha", "Three"]);
    refused(&ambiguous, 2, "alpha-1, alpha-2");
    assert_eq!(session(&run(&["--session", "alpha-1", "Three"])), "alpha-1");
    assert_eq!(prompts(&records(&workspace, "alpha-1")), ["One", "Three"]);
    let path = workspace.data().join("sessions").join("alpha-2.jsonl");
    let path = path.to_str().unwrap();
    assert_eq!(session(&run(&["--session", path, "Four"])), "alpha-2");
    assert_eq!(prompts(&records(&workspace, "alpha-2")), ["Two", "Four"]);

    refused(&run(&["--session", "beta", "Five"]), 2, "beta");
    refused(&run(&["--session", "no such id", "Five"]), 2, "--session");
    refused(&run(&["--new-session", "../x", "Five"]), 2, "--new-session");
    refused(
        &run(&["--session", "alpha-1", "--continue", "Five"]),
        2,
        "one of",
    );
    let missing = workspace.data().join("sessions").join("gone.jsonl");
    refused(
        &run(&["--session", missing.to_str().unwrap(), "Five"]),
        2,
        "No session",
    );
}

#[test]
fn a_session_in_a_newer_format_is_not_continued_or_changed() {
    let workspace = Workspace::new();
    let log = newer_log(&workspace, "later");
    let output = ask(
        &workspace,
        Some(&fixture("answer.json")),
        &["--session", "later", "Hi"],
    );
    refused(&output, 1, "read-only");
    assert_eq!(workspace.get("data/sessions/later.jsonl"), log);
}

/// Killed while its command ran, a run leaves the call without a result.
/// Continuing reports the call as possibly partly run, never runs it
/// again and loads every completed step.
#[cfg(unix)]
#[test]
fn continuing_after_a_kill_never_runs_the_interrupted_command_again() {
    use std::time::{Duration, Instant};

    use super::ask_command;

    let workspace = Workspace::new();
    workspace.put(
        "work/count.sh",
        "echo 1 >> counter\necho $$ > group.tmp\nmv group.tmp group.pid\nsleep 30\n",
    );
    workspace.put(
        "count.json",
        r#"{"replies": [
            [{"tool_call": {"id": "read-1", "name": "read_file", "arguments": {"path": "count.sh"}}}],
            [{"tool_call": {"id": "count-1", "name": "shell", "arguments": {"command": "sh count.sh"}}}],
            [{"text": "Counted.\n"}]
        ]}"#,
    );
    let script = workspace.0.join("count.json");
    let allow = ["--allow", "shell:sh count.sh"];
    let mut child = start(&mut ask_command(
        &workspace,
        Some(&script),
        &[&allow[..], &["--new-session", "counted", "Count"]].concat(),
    ));
    let pid_file = workspace.work().join("group.pid");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !pid_file.exists() {
        assert!(Instant::now() < deadline, "the command did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    // The command's group outlives a killed Axio; end it here.
    let shell: libc::pid_t = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let group = unsafe { libc::getpgid(shell) };
    assert!(group > 0);
    unsafe { libc::kill(-group, libc::SIGKILL) };
    assert_eq!(workspace.get("work/counter"), "1\n");

    workspace.put("answer.json", r#"{"replies": [[{"text": "Fine.\n"}]]}"#);
    let output = ask(
        &workspace,
        Some(&workspace.0.join("answer.json")),
        &[&allow[..], &["--json", "--continue", "Did it count?"]].concat(),
    );
    assert_eq!(session(&output), "counted");
    let error = text(&output.stderr);
    assert!(error.contains("count-1"), "{error}");
    assert!(error.contains("may have partly run"), "{error}");
    assert_eq!(workspace.get("work/counter"), "1\n", "never run again");

    let records = records(&workspace, "counted");
    assert_eq!(prompts(&records), ["Count", "Did it count?"]);
    let items: Vec<String> = records
        .iter()
        .filter(|record| record["kind"] == "item")
        .map(|record| {
            let body = &record["body"];
            match body["type"].as_str().unwrap() {
                "tool_call" => format!("call {}", body["call_id"].as_str().unwrap()),
                "tool_result" => format!(
                    "{} {}",
                    body["call_id"].as_str().unwrap(),
                    body["status"].as_str().unwrap()
                ),
                kind => kind.to_owned(),
            }
        })
        .collect();
    assert_eq!(
        items,
        [
            "call read-1",
            "read-1 done",
            "call count-1",
            "count-1 interrupted",
            "message"
        ]
    );
}

#[test]
fn continuing_interactively_needs_a_terminal() {
    for args in [
        &["--continue"][..],
        &["--session", "x"],
        &["--new-session=x"],
    ] {
        refused(&super::axio(args), 2, "axio ask");
    }
    refused(&super::axio(&["--continue", "now"]), 2, "--help");
    refused(&super::axio(&["--session"]), 2, "needs a session id");
}
