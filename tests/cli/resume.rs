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
    let shell: libc::pid_t = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // SAFETY: getpgid only reads the group of the command's shell.
    let group = unsafe { libc::getpgid(shell) };
    assert!(group > 0);
    child.kill().unwrap();
    child.wait().unwrap();
    // Axio's watcher ends the command's group, so nothing counts again.
    super::scenario::wait_gone(-group);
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

/// Each tool call of a `--json` run with its status.
fn statuses(output: &Output) -> Vec<(String, String)> {
    result(&events(output))["tool_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| {
            (
                call["call_id"].as_str().unwrap().to_owned(),
                call["status"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// The output a session log records for a call.
pub(super) fn recorded_output(records: &[Value], call_id: &str) -> String {
    records
        .iter()
        .find(|record| {
            record["body"]["type"] == "tool_result" && record["body"]["call_id"] == call_id
        })
        .and_then(|record| record["body"]["output"].as_str())
        .unwrap_or_else(|| panic!("no result for {call_id}"))
        .to_owned()
}

/// A scripted reply that edits `notes.txt`.
pub(super) fn edit_notes(id: &str, old: &str, new: &str) -> Value {
    json!([{"tool_call": {"id": id, "name": "edit_file", "arguments": {
        "path": "notes.txt", "old_text": old, "new_text": new
    }}}])
}

/// A continued session keeps what the model read and changed: an edit of
/// a file still as the model last saw it applies without another read,
/// and an edit of one changed since fails as stale and writes nothing.
#[test]
fn a_continued_session_edits_what_the_model_saw_unless_it_changed() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "a draft\n");
    let run = |name: &str, replies: Value, args: &[&str]| {
        workspace.put(name, &json!({ "replies": replies }).to_string());
        let script = workspace.0.join(name);
        let model = ["--json", "--allow", "edit_file"];
        ask(&workspace, Some(&script), &[&model[..], args].concat())
    };
    let read = json!([
        [{"tool_call": {"id": "read-1", "name": "read_file", "arguments": {"path": "notes.txt"}}}],
        [{"text": "Read.\n"}]
    ]);
    let first = run(
        "read.json",
        read,
        &["--new-session", "notes", "Read the notes"],
    );
    assert_eq!(session(&first), "notes");

    let finish = json!([edit_notes("edit-1", "draft", "final"), [{"text": "Edited.\n"}]]);
    let edited = run("finish.json", finish, &["--continue", "Finish them"]);
    assert_eq!(session(&edited), "notes");
    assert_eq!(statuses(&edited), [("edit-1".into(), "done".into())]);
    assert_eq!(workspace.get("work/notes.txt"), "a final\n");

    // Someone else changes the file the model last saw as its own edit
    // left it.
    workspace.put("work/notes.txt", "a final, checked\n");
    let done = json!([edit_notes("edit-2", "final", "done"), [{"text": "Stale.\n"}]]);
    let stale = run("done.json", done, &["--continue", "Mark them done"]);
    assert_eq!(session(&stale), "notes");
    assert_eq!(statuses(&stale), [("edit-2".into(), "failed".into())]);
    assert_eq!(workspace.get("work/notes.txt"), "a final, checked\n");
    let output = recorded_output(&records(&workspace, "notes"), "edit-2");
    assert!(output.starts_with("stale: "), "{output}");
}

/// A log an earlier Axio wrote records no file versions. It continues as
/// before: the model must read a file again before changing it.
#[test]
fn an_older_log_continues_with_nothing_read() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "a draft\n");
    let work = fs::canonicalize(workspace.work()).unwrap();
    let header = json!({"format": 1, "id": "older", "created": 0, "workspace": work});
    let call = json!({
        "type": "tool_call", "call_id": "read-1", "name": "read_file",
        "arguments": r#"{"path":"notes.txt"}"#
    });
    let output = "     1\ta draft\n[Lines 1-1 of 1, the end of the file.]";
    let done =
        json!({"type": "tool_result", "call_id": "read-1", "status": "done", "output": output});
    let log = [
        line(0, "session", &header.to_string()),
        line(1, "prompt", r#"{"text":"Read the notes"}"#),
        line(2, "item", &call.to_string()),
        line(3, "commit", "{}"),
        line(4, "item", &done.to_string()),
        line(5, "item", r#"{"type":"message","text":"Read."}"#),
        line(6, "commit", "{}"),
    ]
    .concat();
    workspace.put("data/sessions/older.jsonl", &log);
    let finish =
        json!({"replies": [edit_notes("edit-1", "draft", "final"), [{"text": "Unread.\n"}]]});
    workspace.put("finish.json", &finish.to_string());

    let output = ask(
        &workspace,
        Some(&workspace.0.join("finish.json")),
        &[
            "--json",
            "--allow",
            "edit_file",
            "--session",
            "older",
            "Finish them",
        ],
    );
    assert_eq!(session(&output), "older");
    assert_eq!(statuses(&output), [("edit-1".into(), "failed".into())]);
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
    let records = records(&workspace, "older");
    let output = recorded_output(&records, "edit-1");
    assert!(output.starts_with("unread: "), "{output}");
    assert_eq!(prompts(&records), ["Read the notes", "Finish them"]);
    assert!(workspace.get("data/sessions/older.jsonl").starts_with(&log));
}

#[test]
fn continuing_interactively_needs_a_terminal() {
    for args in [
        &["--continue"][..],
        &["--session", "x"],
        &["--new-session=x"],
        &["--model", "fixture-model"],
        &["--model=fixture-model", "--continue"],
    ] {
        refused(&super::axio(args), 2, "axio ask");
    }
    refused(&super::axio(&["--model"]), 2, "--model needs a model id");
    refused(
        &super::axio(&["--model", "a", "--model", "b"]),
        2,
        "Give --model once",
    );
    refused(&super::axio(&["--continue", "now"]), 2, "--help");
    refused(&super::axio(&["--session"]), 2, "needs a session id");
}

#[test]
fn batch_edit_applies_three_replacements_in_one_call() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "one two three");
    workspace.put("batch.json",&json!({"replies":[
 [{"tool_call":{"id":"read","name":"read_file","arguments":{"path":"notes.txt"}}}],
 [{"tool_call":{"id":"batch","name":"edit_file","arguments":{"path":"notes.txt","edits":[
 {"old_text":"one","new_text":"two"},{"old_text":"two","new_text":"three"},{"old_text":"three","new_text":"one"}
 ]}}}],
 [{"text":"Done."}]
 ]}).to_string());
    let output = ask(
        &workspace,
        Some(&workspace.0.join("batch.json")),
        &["--json", "--allow", "edit_file", "Rotate"],
    );
    assert!(statuses(&output).contains(&("batch".into(), "done".into())));
    assert_eq!(workspace.get("work/notes.txt"), "two three one");
}

#[test]
fn ask_records_file_and_command_changes_and_continue_summarises_external_edits() {
    let workspace = Workspace::new();
    workspace.put("work/a.txt", "a0\n");
    workspace.put("work/b.txt", "b0\n");
    let shell_cmd = if cfg!(windows) {
        workspace.put("make.cmd", "@echo off\r\necho cmd>cmd.txt\r\n");
        r"..\make.cmd"
    } else {
        workspace.put("make.sh", "printf 'cmd\\n' > cmd.txt\n");
        "sh ../make.sh"
    };
    let first_script = json!({"replies": [
        [
            {"tool_call": {"id": "r1", "name": "read_file", "arguments": {"path": "a.txt"}}},
            {"tool_call": {"id": "r2", "name": "read_file", "arguments": {"path": "b.txt"}}}
        ],
        [
            {"tool_call": {"id": "e1", "name": "edit_file", "arguments": {"path": "a.txt", "old_text": "a0", "new_text": "a1"}}},
            {"tool_call": {"id": "e2", "name": "edit_file", "arguments": {"path": "b.txt", "old_text": "b0", "new_text": "b1"}}},
            {"tool_call": {"id": "s1", "name": "shell", "arguments": {"command": shell_cmd}}}
        ],
        [{"text": "Done.\n"}]
    ]});
    workspace.put("first.json", &first_script.to_string());
    let first = ask(
        &workspace,
        Some(&workspace.0.join("first.json")),
        &[
            "--json",
            "--new-session",
            "changes",
            "--allow",
            "edit_file",
            "--allow",
            "shell",
            "Make changes",
        ],
    );
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr));
    let logged = records(&workspace, "changes");
    assert_eq!(
        logged.iter().filter(|r| r["kind"] == "file_change").count(),
        2,
        "{logged:?}"
    );
    assert_eq!(
        logged
            .iter()
            .filter(|r| r["kind"] == "command_changes")
            .count(),
        1,
        "{logged:?}"
    );
    assert!(workspace.data().join("blobs").is_dir());

    // Edit b.txt outside Axio before continuing.
    workspace.put("work/b.txt", "b_outside\n");
    workspace.put(
        "second.json",
        &json!({"replies": [[{"text": "Continued.\n"}]]}).to_string(),
    );
    let continued = ask(
        &workspace,
        Some(&workspace.0.join("second.json")),
        &["--json", "--continue", "Check state"],
    );
    assert_eq!(
        continued.status.code(),
        Some(0),
        "{}",
        text(&continued.stderr)
    );
    assert!(
        text(&continued.stderr).contains("Changed outside Axio: b.txt"),
        "{}",
        text(&continued.stderr)
    );
    let resume_event = events(&continued)
        .into_iter()
        .find(|event| event["type"] == "resume.files")
        .expect("resume.files event");
    assert_eq!(resume_event["intact"], json!(["a.txt"]));
    assert_eq!(resume_event["changed_outside"], json!(["b.txt"]));
    assert_eq!(resume_event["command_paths"], json!(["cmd.txt"]));
}

/// A finished one-turn session recorded in `folder`, ending in a torn
/// record that opening it to write would remove.
pub(super) fn bound_log(workspace: &Workspace, id: &str, folder: &std::path::Path) -> String {
    let header = json!({"format": 1, "id": id, "created": 0, "workspace": folder});
    let log = [
        line(0, "session", &header.to_string()),
        line(1, "prompt", r#"{"text":"Edit notes.txt"}"#),
        line(2, "item", r#"{"type":"message","text":"Done."}"#),
        line(3, "commit", "{}"),
        r#"{"seq":4,"parent":3,"kind":"prompt","bo"#.to_string(),
    ]
    .concat();
    workspace.put(&format!("data/sessions/{id}.jsonl"), &log);
    log
}

#[test]
fn a_session_from_another_folder_is_refused_without_changing_anything() {
    let workspace = Workspace::new();
    // Two projects with the same file names; the session belongs to `one`.
    workspace.put("one/notes.txt", "one's notes");
    workspace.put("work/notes.txt", "this folder's notes");
    let one = fs::canonicalize(workspace.0.join("one")).unwrap();
    let here = fs::canonicalize(workspace.work()).unwrap();
    let log = bound_log(&workspace, "bound-1", &one);
    workspace.put(
        "edit.json",
        &json!({"replies": [[{"tool_call": {"id": "w", "name": "edit_file",
            "arguments": {"path": "notes.txt", "old_text": "notes", "new_text": "edits"}}}], [{"text": "Done."}]]})
        .to_string(),
    );
    let script = workspace.0.join("edit.json");
    let path = workspace.data().join("sessions").join("bound-1.jsonl");
    for name in ["bound-1", "bound", path.to_str().unwrap()] {
        let output = ask(
            &workspace,
            Some(&script),
            &["--json", "--allow", "edit_file", "--session", name, "Edit"],
        );
        refused(&output, 2, "bound-1");
        let error = text(&output.stderr);
        assert!(error.contains(one.to_str().unwrap()), "{error}");
        assert!(error.contains(here.to_str().unwrap()), "{error}");
        assert_eq!(workspace.get("data/sessions/bound-1.jsonl"), log);
        assert!(!workspace.data().join("sessions/bound-1.lock").exists());
    }
    assert_eq!(workspace.get("one/notes.txt"), "one's notes");
    assert_eq!(workspace.get("work/notes.txt"), "this folder's notes");

    // The folder it was recorded in has moved away.
    fs::rename(workspace.0.join("one"), workspace.0.join("moved")).unwrap();
    let mut command = super::ask_command(
        &workspace,
        Some(&script),
        &["--json", "--session", "bound-1", "Edit"],
    );
    let output = start(command.current_dir(workspace.0.join("moved")))
        .wait_with_output()
        .unwrap();
    refused(&output, 2, "no longer exists");
    assert_eq!(workspace.get("data/sessions/bound-1.jsonl"), log);
    assert_eq!(workspace.get("moved/notes.txt"), "one's notes");
}
