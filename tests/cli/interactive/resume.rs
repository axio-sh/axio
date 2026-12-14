//! Resuming and branching in the interactive session: the exit line,
//! `--continue`, `--session`, `/branch` and a log in a newer format.

use std::fs;

use serde_json::{Value, json};

use super::super::resume::{line, newer_log, records};
use super::super::server::{Reply, Server};
use super::super::{ENDPOINT, KEY, KEY_VARIABLE, MODEL, TEXT, Workspace, fixture, request_parts};
use super::{Session, session_log};

/// The id in the exit line, which names the command that resumes.
fn exit_line(session: &mut Session) -> String {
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
    let script = fixture("answer.json");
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
