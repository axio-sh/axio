//! Resuming and branching in the interactive session: the exit line,
//! `--continue`, `--session`, `/branch`, compaction across both and a log
//! in a newer format.

use std::fs;

use serde_json::{Value, json};

use super::super::resume::{edit_notes, line, newer_log, recorded_output, records};
use super::super::server::{Reply, Server};
use super::super::{
    ANSWER, ENDPOINT, KEY, KEY_VARIABLE, MODEL, READ, TEXT, Workspace, ask_responses, fixture,
    request_parts,
};
use super::{Session, session_log};

/// The id in the exit line, which names the command that resumes.
pub(super) fn exit_line(session: &mut Session) -> String {
    let contents = session.contents();
    let line = contents
        .lines()
        .find(|line| line.contains("axio --session "))
        .unwrap_or_else(|| panic!("no exit line:\n{contents}"));
    let command = line.split(": ").nth(1).expect("a command after the colon");
    let args: Vec<&str> = command.split_whitespace().collect();
    assert_eq!(args[..2], ["axio", "--session"], "{line}");
    args[2].to_owned()
}

fn prompts(records: &[Value]) -> Vec<&str> {
    records
        .iter()
        .filter(|record| record["kind"] == "prompt")
        .map(|record| record["body"]["text"].as_str().unwrap())
        .collect()
}

#[test]
fn the_exit_line_resumes_the_session_without_reprinting_it() {
    let workspace = Workspace::new();
    // Script replies follow the session's requests, one each.
    let reply = r#"[{"text": "Hello from the script.\n"}]"#;
    workspace.put(
        "twice.json",
        &format!(r#"{{"replies": [{reply}, {reply}]}}"#),
    );
    let script = workspace.0.join("twice.json");
    let mut session = Session::launch(&workspace, Some(&script), &["--continue"], &[]);
    session.shows("No earlier session in this folder");
    session.type_until(b"Say hello\r", "Hello from the script.");
    session.idle();
    session.type_until(b"Once more\r", "› Once more");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    let id = exit_line(&mut session);
    assert_eq!(session_log(&workspace)[0]["body"]["id"], id.as_str());

    let mut resumed = Session::launch(&workspace, Some(&script), &["--session", &id], &[]);
    resumed.shows("Resumed session");
    resumed.shows("› Once more");
    resumed.shows("Hello from the script.");
    let contents = resumed.contents();
    assert!(!contents.contains("Say hello"), "{contents}");
    resumed.type_until(b"Third\r", "› Third");
    resumed.idle();
    resumed.send(b"\x04");
    assert!(resumed.exit().success());
    assert_eq!(exit_line(&mut resumed), id);

    let mut continued = Session::launch(&workspace, Some(&script), &["--continue"], &[]);
    continued.shows("› Third");
    continued.send(b"\x04");
    assert!(continued.exit().success());
    assert_eq!(
        prompts(&session_log(&workspace)),
        ["Say hello", "Once more", "Third"]
    );
}

#[test]
fn branching_sends_the_earlier_turns_and_the_revised_prompt() {
    let workspace = Workspace::new();
    let server = Server::start((0..4).map(|_| Reply::stream(TEXT)).collect());
    let url = server.url();
    let vars = [
        (MODEL, "fixture-model"),
        (KEY_VARIABLE, KEY),
        (ENDPOINT, url.as_str()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    for prompt in ["one", "two", "three"] {
        session.send(prompt.as_bytes());
        session.send(b"\r");
        session.shows(&format!("› {prompt}"));
        session.idle();
    }
    let before = session_log(&workspace);
    session.type_until(b"/branch\r", "Branch before which prompt?");
    // Newest first: down once is the second prompt.
    session.send(b"\x1b[B");
    session.type_until(b"\r", "Branched before");
    session.type_until(b" again", "› two again");
    session.send(b"\r");
    session.until("the fourth answer", |contents| {
        contents.matches("Hello, world.").count() == 4
    });
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());

    let mut bodies = Vec::new();
    for _ in 0..4 {
        bodies.push(request_parts(&server.request()).1);
        server.closed();
    }
    let answer = json!({"type":"message", "role":"assistant", "content":"Hello, world. 雪🌱"});
    assert_eq!(
        bodies[2]["input"],
        json!([
            {"type":"message", "role":"user", "content":"one"},
            answer,
            {"type":"message", "role":"user", "content":"two"},
            answer,
            {"type":"message", "role":"user", "content":"three"},
        ])
    );
    assert_eq!(
        bodies[3]["input"],
        json!([
            {"type":"message", "role":"user", "content":"one"},
            answer,
            {"type":"message", "role":"user", "content":"two again"},
        ])
    );

    // The old branch is still in the log, unchanged.
    let after = session_log(&workspace);
    assert_eq!(after[..before.len()], before[..]);
    let id = after[0]["body"]["id"].as_str().unwrap().to_owned();
    let all = records(&workspace, &id);
    assert_eq!(prompts(&all), ["one", "two", "three", "two again"]);
    let parent = |text: &str| {
        all.iter()
            .find(|record| record["body"]["text"] == text)
            .map(|record| record["parent"].clone())
            .unwrap()
    };
    assert_eq!(parent("two again"), parent("two"));
    // No file changed.
    assert_eq!(fs::read_dir(workspace.work()).unwrap().count(), 0);

    // Resuming continues the new branch.
    let mut resumed = Session::launch(&workspace, None, &["--session", &id], &vars);
    resumed.shows("› two again");
    resumed.send(b"\x04");
    assert!(resumed.exit().success());
}

/// A branch keeps what the model had seen at the prompt it starts
/// before: a change the abandoned branch made is news to it, so an edit
/// that assumes that change fails as stale and writes nothing.
#[test]
fn a_branch_keeps_what_the_model_saw_at_its_fork_point() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "a draft\n");
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions": {"allow": ["edit_file"]}}"#,
    );
    let script = json!({"replies": [
        [{"tool_call": {"id": "read-1", "name": "read_file", "arguments": {"path": "notes.txt"}}}],
        [{"text": "Looked at the notes.\n"}],
        edit_notes("edit-1", "draft", "final"),
        [{"text": "Made them final.\n"}],
        edit_notes("edit-2", "final", "done"),
        [{"text": "Tried again.\n"}],
    ]});
    workspace.put("branch.json", &script.to_string());
    let script = workspace.0.join("branch.json");
    let mut session = Session::launch(&workspace, Some(&script), &[], &[]);
    session.type_until(b"Look\r", "Looked at the notes.");
    session.idle();
    session.type_until(b"Finish\r", "Made them final.");
    session.idle();
    assert_eq!(workspace.get("work/notes.txt"), "a final\n");

    // Newest first: Enter branches before the second prompt.
    session.type_until(b"/branch\r", "Branch before which prompt?");
    session.type_until(b"\r", "Branched before");
    session.type_until(b" again", "› Finish again");
    session.type_until(b"\r", "Tried again.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());

    assert_eq!(workspace.get("work/notes.txt"), "a final\n");
    let log = session_log(&workspace);
    let output = recorded_output(&log, "edit-2");
    assert!(output.starts_with("stale: "), "{output}");
}

#[test]
fn a_session_in_a_newer_format_opens_read_only() {
    let workspace = Workspace::new();
    let log = newer_log(&workspace, "later");
    let script = fixture("answer.json");
    let mut session = Session::launch(&workspace, Some(&script), &["--session", "lat"], &[]);
    session.shows("newer version of Axio (format 2)");
    session.shows("› From the future");
    session.shows("Hello from later.");
    session.shows("1 record from a newer version of Axio is not shown.");
    session.send(b"Hi\r");
    session.until("the refusal again", |contents| {
        contents.matches("newer version of Axio").count() == 2
    });
    session.shows("› Hi");
    session.send(b"\x03");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(!session.contents().contains("axio --session"));
    assert_eq!(workspace.get("data/sessions/later.jsonl"), log);
}

/// The log a run killed while its command ran leaves: the call is
/// durable, its result is not.
#[test]
fn a_resumed_session_names_a_call_that_may_have_partly_run() {
    let workspace = Workspace::new();
    let work = fs::canonicalize(workspace.work()).unwrap();
    let header = json!({"format": 1, "id": "killed", "created": 0, "workspace": work});
    let call = r#"{"type":"tool_call","call_id":"count-1","name":"shell","arguments":"{\"command\":\"sh count.sh\"}"}"#;
    let log = [
        line(0, "session", &header.to_string()),
        line(1, "prompt", r#"{"text":"Count"}"#),
        line(2, "commit", "{}"),
        line(3, "item", call),
        line(4, "commit", "{}"),
    ]
    .concat();
    workspace.put("data/sessions/killed.jsonl", &log);
    let script = fixture("answer.json");
    let mut session = Session::launch(&workspace, Some(&script), &["--continue"], &[]);
    session.shows("› Count");
    session.shows("Axio exited before the last turn ended.");
    session.shows("May have partly run: run sh count.sh. It was not run again.");
    session.send(b"\x04");
    assert!(session.exit().success());
    let records = records(&workspace, "killed");
    let result = &records[5]["body"];
    assert_eq!(result["call_id"], "count-1");
    assert_eq!(result["status"], "interrupted");
    assert_eq!(records[6]["kind"], "commit");
    assert!(!workspace.work().join("counter").exists());
}

/// A file whose read outweighs a summary, so compacting it shortens the
/// conversation.
fn long_notes(workspace: &Workspace) {
    workspace.put(
        "work/notes.txt",
        &format!("one\n{}", "filler line\n".repeat(100)),
    );
}

/// The role or type of each input item, with its text.
fn shown(body: &Value) -> Vec<(String, String)> {
    body["input"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            let kind = item["role"].as_str().or(item["type"].as_str()).unwrap();
            (
                kind.to_owned(),
                item["content"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect()
}

#[test]
fn a_compacted_session_continues_from_its_summary() {
    let workspace = Workspace::new();
    long_notes(&workspace);
    let first = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(ANSWER),
        Reply::stream(TEXT),
    ]);
    let url = first.url();
    let vars = [
        (MODEL, "fixture-model"),
        (KEY_VARIABLE, KEY),
        (ENDPOINT, url.as_str()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    session.type_until(b"Change one to two\r", "notes.txt now says two.");
    session.idle();
    session.type_until(b"/compact\r", "Compacted 3 items");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    for _ in 0..3 {
        first.request();
        first.closed();
    }
    assert!(first.finish().is_empty());

    let second = Server::start(vec![Reply::stream(TEXT)]);
    let url = second.url();
    let vars = [
        (MODEL, "fixture-model"),
        (KEY_VARIABLE, KEY),
        (ENDPOINT, url.as_str()),
    ];
    let mut resumed = Session::launch(&workspace, None, &["--continue"], &vars);
    resumed.shows("Resumed session");
    resumed.shows("notes.txt now says two.");
    resumed.type_until(b"Say hello\r", "Hello, world.");
    resumed.idle();
    resumed.send(b"\x04");
    assert!(resumed.exit().success());
    let body = request_parts(&second.request()).1;
    second.closed();
    assert!(second.finish().is_empty());
    // The prompt and the final answer are there word for word; the read
    // they led to is the summary's.
    let input = shown(&body);
    assert_eq!(input.len(), 4, "{input:?}");
    assert_eq!(input[0], ("user".into(), "Change one to two".into()));
    assert_eq!(input[1].0, "user");
    assert!(
        input[1].1.contains("## Progress\nHello, world."),
        "{input:?}"
    );
    assert_eq!(
        input[2],
        ("assistant".into(), "notes.txt now says two.".into())
    );
    assert_eq!(input[3], ("user".into(), "Say hello".into()));
    assert!(!body.to_string().contains("filler line"));

    // `axio ask` continues the same conversation.
    let third = Server::start(vec![Reply::stream(TEXT)]);
    let output = ask_responses(
        &workspace,
        &third,
        &["--model", "fixture-model", "--continue", "Once more"],
    );
    assert!(output.status.success(), "{output:?}");
    let body = request_parts(&third.request()).1;
    third.closed();
    assert!(third.finish().is_empty());
    let input = shown(&body);
    let kinds: Vec<&str> = input.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(
        kinds,
        ["user", "user", "assistant", "user", "assistant", "user"]
    );
    assert!(
        input[1].1.contains("## Progress\nHello, world."),
        "{input:?}"
    );
    assert_eq!(input[5], ("user".into(), "Once more".into()));
    assert!(!body.to_string().contains("filler line"));
}

#[test]
fn a_resumed_session_compacts_before_its_next_prompt() {
    let workspace = Workspace::new();
    long_notes(&workspace);
    let first = Server::start(vec![Reply::stream(READ), Reply::stream(ANSWER)]);
    let url = first.url();
    let vars = [
        (MODEL, "fixture-model"),
        (KEY_VARIABLE, KEY),
        (ENDPOINT, url.as_str()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    session.type_until(b"Change one to two\r", "notes.txt now says two.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    for _ in 0..2 {
        first.request();
        first.closed();
    }
    assert!(first.finish().is_empty());

    let second = Server::start(vec![Reply::stream(TEXT), Reply::stream(TEXT)]);
    let url = second.url();
    let vars = [
        (MODEL, "fixture-model"),
        (KEY_VARIABLE, KEY),
        (ENDPOINT, url.as_str()),
    ];
    let mut resumed = Session::launch(&workspace, None, &["--continue"], &vars);
    resumed.shows("Resumed session");
    resumed.type_until(b"/compact\r", "Compacted 3 items");
    resumed.idle();
    // The summary is not shown, so this is the answer.
    resumed.type_until(b"Say hello\r", "Hello, world.");
    resumed.idle();
    resumed.send(b"\x04");
    assert!(resumed.exit().success());
    let summary = request_parts(&second.request()).1;
    second.closed();
    let body = request_parts(&second.request()).1;
    second.closed();
    assert!(second.finish().is_empty());
    assert!(summary.get("tools").is_none(), "the summary request");
    assert!(summary.to_string().contains("filler line"));
    let input = shown(&body);
    let kinds: Vec<&str> = input.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(kinds, ["user", "user", "assistant", "user"]);
    assert!(
        input[1].1.contains("## Progress\nHello, world."),
        "{input:?}"
    );
    assert_eq!(input[3], ("user".into(), "Say hello".into()));
    assert!(!body.to_string().contains("filler line"));
    let records = session_log(&workspace);
    assert_eq!(
        records
            .iter()
            .filter(|record| record["kind"] == "compaction")
            .count(),
        1
    );
}

#[test]
fn branching_before_a_compaction_rebuilds_the_conversation_from_the_log() {
    let workspace = Workspace::new();
    long_notes(&workspace);
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(ANSWER),
        Reply::stream(TEXT),
        Reply::stream(TEXT),
        Reply::stream(TEXT),
    ]);
    let url = server.url();
    let vars = [
        (MODEL, "fixture-model"),
        (KEY_VARIABLE, KEY),
        (ENDPOINT, url.as_str()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    session.type_until(b"Change one to two\r", "notes.txt now says two.");
    session.idle();
    session.type_until(b"Say hello\r", "Hello, world.");
    session.idle();
    session.type_until(b"/compact\r", "Compacted 3 items");
    session.idle();
    // The newest prompt was sent before the compaction was recorded.
    session.type_until(b"/branch\r", "Branch before which prompt?");
    session.type_until(b"\r", "Branched before");
    session.type_until(b" again", "› Say hello again");
    session.send(b"\r");
    // The summary is not shown, so this is the second answer on screen.
    session.until("the revised answer", |contents| {
        contents.matches("Hello, world.").count() == 2
    });
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());

    let mut bodies = Vec::new();
    for _ in 0..5 {
        bodies.push(request_parts(&server.request()).1);
        server.closed();
    }
    assert!(server.finish().is_empty());
    assert!(bodies[3].get("tools").is_none(), "the summary request");
    // The branch starts before the checkpoint, so the read is back in
    // full and there is no summary.
    let input = shown(&bodies[4]);
    let kinds: Vec<&str> = input.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "user",
            "function_call",
            "function_call_output",
            "assistant",
            "user"
        ]
    );
    assert_eq!(input[4], ("user".into(), "Say hello again".into()));
    let output = bodies[4]["input"][2]["output"].as_str().unwrap();
    assert!(output.contains("filler line"), "{output}");
    assert!(!bodies[4].to_string().contains("## Ledger"));

    // The checkpoint stays in the log, on the branch it was written on.
    let records = session_log(&workspace);
    assert_eq!(
        records
            .iter()
            .filter(|record| record["kind"] == "compaction")
            .count(),
        1
    );
}
