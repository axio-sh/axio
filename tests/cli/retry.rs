//! `axio ask` when a provider limits, overloads or drops a request: each
//! wait on stderr and in the events, a turn that completes once, the
//! count when the attempts run out, and Ctrl+C during a wait.

use serde_json::{Value, json};

use super::server::{Reply, Server};
use super::{
    ANSWER, EDIT, READ, TEXT, Workspace, ask_responses, events, messages_command, request_parts,
    result, start, text,
};

pub(super) fn limited(retry_after: &str) -> Reply {
    Reply::status(
        429,
        "application/json",
        r#"{"error":{"message":"synthetic","type":"requests","code":"rate_limit_exceeded"}}"#,
    )
    .header("retry-after", retry_after)
}

fn overloaded() -> Reply {
    Reply::status(
        529,
        "application/json",
        r#"{"type":"error","error":{"type":"overloaded_error","message":"synthetic"}}"#,
    )
    .header("retry-after", "0")
}

/// The session log's records for the run's session.
fn records(workspace: &Workspace, events: &[Value]) -> Vec<Value> {
    let id = result(events)["session"].as_str().unwrap().to_owned();
    workspace
        .get(&format!("data/sessions/{id}.jsonl"))
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn a_rate_limited_request_is_sent_again_and_the_turn_is_recorded_once() {
    let workspace = Workspace::new();
    let server = Server::start(vec![limited("0"), Reply::stream(TEXT)]);
    let output = ask_responses(
        &workspace,
        &server,
        &["--json", "--model", "fixture-model", "Say hello"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stderr),
        "Rate limited by openai (status 429) · retrying now (attempt 2 of 4)\n"
    );
    let events = events(&output);
    let types: Vec<&str> = events
        .iter()
        .map(|event| event["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types[..4],
        [
            "turn.started",
            "step.started",
            "step.retrying",
            "item.started"
        ]
    );
    assert_eq!(
        events[2],
        json!({"type": "step.retrying", "step": 1, "purpose": "turn", "attempt": 2,
               "attempts": 4, "delay_ms": 0, "reason": "rate_limit", "status": 429,
               "sent": true})
    );
    let result = result(&events);
    assert_eq!(result["outcome"], "completed");
    assert_eq!(result["steps"], 1);
    assert!(
        result["text"]
            .as_str()
            .unwrap()
            .starts_with("Hello, world.")
    );
    // The failed attempt reported no usage, so only the reply counts.
    let used: Vec<&Value> = events
        .iter()
        .filter(|event| event["type"] == "step.usage")
        .collect();
    assert_eq!(used.len(), 1);
    assert_eq!(result["usage"], used[0]["usage"]);

    let records = records(&workspace, &events);
    let count = |kind: &str| records.iter().filter(|r| r["kind"] == kind).count();
    assert_eq!(count("prompt"), 1);
    assert_eq!(count("usage"), 1);
    let items: Vec<&str> = records
        .iter()
        .filter(|record| record["kind"] == "item")
        .map(|record| record["body"]["type"].as_str().unwrap())
        .collect();
    assert_eq!(items, ["message"]);

    let (_, first) = request_parts(&server.request());
    server.closed();
    let (_, second) = request_parts(&server.request());
    assert_eq!(first, second);
    server.closed();
    assert!(server.finish().is_empty());
}

#[test]
fn server_and_gateway_errors_are_sent_again() {
    let workspace = Workspace::new();
    let server = Server::start(vec![
        Reply::status(
            500,
            "application/json",
            r#"{"error":{"message":"synthetic","type":"server_error","code":null}}"#,
        )
        .header("retry-after", "0"),
        Reply::status(502, "text/html", "<html>Bad gateway</html>").header("retry-after", "0"),
        Reply::status(504, "text/plain", "").header("retry-after", "0"),
        Reply::stream(TEXT),
    ]);
    let output = ask_responses(
        &workspace,
        &server,
        &["--json", "--model", "fixture-model", "Say hello"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stderr),
        "openai had a server error (status 500) · retrying now (attempt 2 of 4)\n\
         openai had a server error (status 502) · retrying now (attempt 3 of 4)\n\
         openai had a server error (status 504) · retrying now (attempt 4 of 4)\n"
    );
    let events = events(&output);
    let retrying: Vec<Value> = events
        .iter()
        .filter(|event| event["type"] == "step.retrying")
        .map(|event| json!([event["reason"], event["status"], event["sent"]]))
        .collect();
    assert_eq!(
        retrying,
        [500, 502, 504].map(|status| json!(["server_error", status, true]))
    );
    assert_eq!(result(&events)["outcome"], "completed");
    let bodies: Vec<Value> = (0..4)
        .map(|_| {
            let (_, body) = request_parts(&server.request());
            server.closed();
            body
        })
        .collect();
    assert!(bodies.iter().all(|body| *body == bodies[0]));
    assert!(server.finish().is_empty());
}

#[test]
fn a_request_sent_again_after_tool_calls_runs_no_tool_again() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "one\n");
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(EDIT),
        limited("0"),
        Reply::stream(ANSWER),
    ]);
    let output = ask_responses(
        &workspace,
        &server,
        &[
            "--json",
            "--model",
            "fixture-model",
            "--allow",
            "edit_file",
            "Change one to two",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    // A second edit would have found no `one` to change and failed.
    assert_eq!(workspace.get("work/notes.txt"), "two\n");
    let events = events(&output);
    let retrying: Vec<&Value> = events
        .iter()
        .filter(|event| event["type"] == "step.retrying")
        .collect();
    assert_eq!(retrying.len(), 1);
    assert_eq!(retrying[0]["step"], 3);
    let result = result(&events);
    assert_eq!(result["steps"], 3);
    assert_eq!(
        result["tool_calls"],
        json!([
            {"call_id": "call_read", "name": "read_file", "status": "done"},
            {"call_id": "call_edit", "name": "edit_file", "status": "done"},
        ])
    );
    let mut bodies = Vec::new();
    for _ in 0..4 {
        bodies.push(request_parts(&server.request()).1);
        server.closed();
    }
    // The third request went again as it was, with each result once.
    assert_eq!(bodies[2], bodies[3]);
    assert_eq!(bodies[3]["input"].as_array().unwrap().len(), 8);
    assert!(server.finish().is_empty());
}

#[test]
fn when_the_attempts_run_out_the_failure_says_how_many() {
    let workspace = Workspace::new();
    let server = Server::start((0..4).map(|_| overloaded()).collect());
    let output = start(&mut messages_command(
        &workspace,
        &server,
        &["--model", "anthropic:fixture-model", "Say hello"],
    ))
    .wait_with_output()
    .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(
        text(&output.stderr),
        "anthropic is overloaded (status 529) · retrying now (attempt 2 of 4)\n\
         anthropic is overloaded (status 529) · retrying now (attempt 3 of 4)\n\
         anthropic is overloaded (status 529) · retrying now (attempt 4 of 4)\n\
         The provider is overloaded (status 529) after 4 attempts. Try again later.\n"
    );
    for _ in 0..4 {
        server.request();
        server.closed();
    }
    assert!(server.finish().is_empty(), "no fifth attempt");
}

#[test]
fn a_rejected_request_is_not_sent_again() {
    let workspace = Workspace::new();
    let server = Server::start(vec![Reply::status(
        400,
        "application/json",
        r#"{"error":{"message":"synthetic","type":"invalid_request_error","code":null}}"#,
    )]);
    let output = ask_responses(
        &workspace,
        &server,
        &["--json", "--model", "fixture-model", "Say hello"],
    );
    assert_eq!(output.status.code(), Some(1));
    let events = events(&output);
    assert!(events.iter().all(|event| event["type"] != "step.retrying"));
    let message = result(&events)["error"].as_str().unwrap().to_owned();
    assert!(!message.contains("attempts"), "{message}");
    assert_eq!(text(&output.stderr), format!("{message}\n"));
    server.request();
    server.closed();
    assert!(server.finish().is_empty());
}

#[cfg(unix)]
#[test]
fn ctrl_c_during_a_wait_ends_the_run_at_once() {
    use std::io::{BufRead, BufReader, Read};
    use std::time::{Duration, Instant};

    let workspace = Workspace::new();
    let server = Server::start(vec![limited("30")]);
    let mut child = super::Interrupt(Some(start(&mut super::responses_command(
        &workspace,
        &server,
        &["--json", "--model", "fixture-model", "Say hello"],
    ))));
    let mut stderr = BufReader::new(child.0.as_mut().unwrap().stderr.take().unwrap());
    let mut line = String::new();
    stderr.read_line(&mut line).unwrap();
    assert_eq!(
        line,
        "Rate limited by openai (status 429) · retrying in 30 s (attempt 2 of 4)\n"
    );
    let signalled = Instant::now();
    child.signal();
    let mut rest = String::new();
    stderr.read_to_string(&mut rest).unwrap();
    let output = child.0.take().unwrap().wait_with_output().unwrap();
    assert!(
        signalled.elapsed() < Duration::from_secs(2),
        "{:?}",
        signalled.elapsed()
    );
    assert_eq!(output.status.code(), Some(130));
    assert_eq!(rest, "Interrupted.\n");
    let events = events(&output);
    let retrying: Vec<&Value> = events
        .iter()
        .filter(|event| event["type"] == "step.retrying")
        .collect();
    assert_eq!(retrying.len(), 1);
    assert_eq!(retrying[0]["delay_ms"], 30_000);
    let result = result(&events);
    assert_eq!(result["outcome"], "interrupted");
    assert_eq!(result["stop"], "cancelled");
    assert_eq!(result["exit_code"], 130);
    server.request();
    server.closed();
    assert!(server.finish().is_empty(), "nothing is sent after Ctrl+C");
}
