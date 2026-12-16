//! Automatic compaction in `axio ask`: before each request whose context
//! use crosses the model's threshold, Axio compacts first and says so. The
//! loopback server plays the model, and the test catalogue gives
//! `small-window-model` a window of 8,000 tokens with 1,000 for output, so
//! its threshold is 6,300, and `fixture-model` one of 2,000 with 500, so
//! its threshold is 1,350.

use std::process::{Command, Output};

use serde_json::{Value, json};

use super::server::{Reply, Server};
use super::{
    ANSWER, EDIT, MODELS, READ, TEXT, Workspace, ask_command, events, request_parts,
    responses_command, result, start, text,
};

const CHAT_READ: &[u8] =
    include_bytes!("../../crates/axio-openai/tests/fixtures/chat/read-call.sse");
const CHAT_ANSWER: &[u8] =
    include_bytes!("../../crates/axio-openai/tests/fixtures/chat/answer.sse");
const CHAT_TEXT: &[u8] = include_bytes!("../../crates/axio-openai/tests/fixtures/chat/text.sse");

/// A notes file whose read is about `lines` × 19 bytes of tool output.
pub(super) fn notes(workspace: &Workspace, lines: usize) {
    workspace.put(
        "work/notes.txt",
        &format!("one\n{}", "filler line\n".repeat(lines)),
    );
}

pub(super) fn user_settings(workspace: &Workspace, settings: Value) {
    workspace.put("data/user-settings.json", &settings.to_string());
}

pub(super) fn run(command: &mut Command) -> Output {
    start(command).wait_with_output().unwrap()
}

/// `axio ask --json` against the server with the test catalogue.
fn ask(workspace: &Workspace, server: &Server, args: &[&str]) -> Output {
    run(responses_command(workspace, server, args).env(MODELS, super::usage::catalogue()))
}

pub(super) fn of_type<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|event| event["type"] == kind)
        .collect()
}

pub(super) fn position(events: &[Value], kind: &str) -> usize {
    events
        .iter()
        .position(|event| event["type"] == kind)
        .unwrap_or_else(|| panic!("no {kind} in {events:?}"))
}

/// The `count` requests the server received, as JSON bodies, after
/// which it must have received no other.
pub(super) fn requests(server: Server, count: usize) -> Vec<Value> {
    let requests = (0..count)
        .map(|_| {
            let body = request_parts(&server.request()).1;
            server.closed();
            body
        })
        .collect();
    assert!(server.finish().is_empty(), "an unexpected request");
    requests
}

/// The roles or types and the text of a Responses request's input.
pub(super) fn shown(request: &Value) -> Vec<(String, String)> {
    request["input"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            let kind = item["role"].as_str().or(item["type"].as_str()).unwrap();
            let content = item["content"].as_str().unwrap_or("");
            (kind.to_owned(), content.to_owned())
        })
        .collect()
}

pub(super) fn session_log(workspace: &Workspace) -> Vec<Value> {
    let dir = workspace.data().join("sessions");
    let mut logs = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"));
    let log = logs.next().expect("a session log");
    assert!(logs.next().is_none());
    std::fs::read_to_string(log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn crossing_the_threshold_compacts_before_the_next_request_and_reports_it() {
    let workspace = Workspace::new();
    // About 23,000 bytes of output: well over the threshold of 6,300.
    notes(&workspace, 1_200);
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(TEXT),
        Reply::stream(ANSWER),
    ]);
    let output = ask(
        &workspace,
        &server,
        &["--json", "--model", "small-window-model", "Go"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    let events = events(&output);

    // The compaction is reported as its own pair of events, after the
    // second step starts and before its request's items.
    let started = of_type(&events, "compaction.started");
    let completed = of_type(&events, "compaction.completed");
    assert_eq!((started.len(), completed.len()), (1, 1), "{events:?}");
    let (started, completed) = (started[0], completed[0]);
    assert_eq!(started["step"], 2);
    assert_eq!(started["automatic"], true);
    assert_eq!(started["threshold"], 6_300);
    let tokens = started["tokens"].as_u64().unwrap();
    // The read reported 310 in and 40 out; the result is estimated.
    assert!(tokens > 6_300 + 350, "{started}");
    let steps: Vec<usize> = events
        .iter()
        .enumerate()
        .filter(|(_, event)| event["type"] == "step.started")
        .map(|(index, _)| index)
        .collect();
    let at = position(&events, "compaction.started");
    assert_eq!(steps.len(), 2);
    assert_eq!(at, steps[1] + 1, "{events:?}");
    // The summary request's usage follows, labelled by its purpose, then
    // the outcome.
    assert_eq!(events[at + 1]["type"], "step.usage");
    assert_eq!(events[at + 1]["step"], 2);
    assert_eq!(events[at + 1]["purpose"], "compaction");
    assert_eq!(events[at + 1]["usage"]["input_tokens"], 12);
    assert_eq!(events[at + 2], *completed);
    assert_eq!(completed["step"], 2);
    assert_eq!(completed["automatic"], true);
    assert_eq!(completed["outcome"], "compacted");
    assert_eq!(completed["reason"], Value::Null);
    assert_eq!(completed["error"], Value::Null);
    // The reasoning, the call and its result went.
    assert_eq!(completed["items"], 3);
    assert_eq!(completed["before"], tokens);
    let after = completed["after"].as_u64().unwrap();
    assert!(after < 6_300, "{completed}");
    assert_eq!(completed["over"], false);
    assert_eq!(events[at + 3]["type"], "item.started");

    let result = result(&events);
    assert_eq!(result["outcome"], "completed");
    assert_eq!(result["steps"], 2);
    assert_eq!(result["text"], "notes.txt now says two.");
    // The turn's usage counts the summary request: 310 + 12 + 520 in and
    // 40 + 6 + 9 out.
    assert_eq!(result["usage"]["input_tokens"], 842);
    assert_eq!(result["usage"]["output_tokens"], 55);

    let sent = requests(server, 3);
    // The summary request has its own instructions, no tools, and the
    // turn so far, prompt first.
    let summary = &sent[1];
    assert!(
        summary["instructions"]
            .as_str()
            .unwrap()
            .contains("## Ledger")
    );
    assert!(summary.get("tools").is_none(), "{summary}");
    let asked = summary["input"][0]["content"].as_str().unwrap();
    assert!(asked.contains("[user]\nGo"), "{asked}");
    assert!(asked.contains("[tool result]"), "{asked}");
    // The next request carries the prompt and the summary in place of the
    // call and its result, with the tools still declared.
    let next = shown(&sent[2]);
    assert_eq!(next.len(), 2, "{next:?}");
    assert_eq!(next[0], ("user".into(), "Go".into()));
    assert_eq!(next[1].0, "user");
    assert!(
        next[1]
            .1
            .starts_with("Summary of earlier work in this session."),
        "{next:?}"
    );
    assert!(next[1].1.contains("## Progress\nHello, world."), "{next:?}");
    assert!(
        sent[2]["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty())
    );

    // The log keeps every item and one checkpoint. Nothing was kept as it
    // was, so its boundary is its own sequence number.
    let records = session_log(&workspace);
    let kinds: Vec<&str> = records
        .iter()
        .map(|record| record["kind"].as_str().unwrap())
        .collect();
    let checkpoint = kinds.iter().position(|kind| *kind == "compaction").unwrap();
    assert_eq!(
        kinds.iter().filter(|kind| **kind == "compaction").count(),
        1
    );
    assert_eq!(records[checkpoint]["body"]["boundary"], checkpoint);
    let before_it: Vec<&str> = records[..checkpoint]
        .iter()
        .filter(|record| record["kind"] == "item")
        .map(|record| record["body"]["type"].as_str().unwrap())
        .collect();
    assert_eq!(before_it, ["reasoning", "tool_call", "tool_result"]);
    let purposes: Vec<&str> = records
        .iter()
        .filter(|record| record["kind"] == "usage")
        .map(|record| record["body"]["purpose"].as_str().unwrap())
        .collect();
    assert_eq!(purposes, ["turn", "compaction", "turn"]);

    // A continued run rebuilds the conversation the model saw.
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let output = ask(
        &workspace,
        &server,
        &["--continue", "--model", "small-window-model", "Again"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let continued = shown(&requests(server, 1)[0]);
    assert_eq!(
        continued
            .iter()
            .map(|(kind, _)| kind.as_str())
            .collect::<Vec<_>>(),
        ["user", "user", "assistant", "user"]
    );
    assert_eq!(continued[0].1, "Go");
    assert_eq!(continued[1].1, next[1].1);
    assert_eq!(continued[2].1, "notes.txt now says two.");
    assert_eq!(continued[3].1, "Again");
}

#[test]
fn a_per_model_override_changes_the_threshold() {
    // About 2,300 bytes of output: under the default of 1,350 tokens for
    // fixture-model with the read's reported 350, over 900.
    let run = |settings: Option<Value>, replies: Vec<Reply>| {
        let workspace = Workspace::new();
        notes(&workspace, 120);
        if let Some(settings) = settings {
            user_settings(&workspace, settings);
        }
        let count = replies.len();
        let server = Server::start(replies);
        let output = ask(
            &workspace,
            &server,
            &["--json", "--model", "fixture-model", "Go"],
        );
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        (events(&output), requests(server, count))
    };
    let (events, _) = run(None, vec![Reply::stream(READ), Reply::stream(ANSWER)]);
    assert!(of_type(&events, "compaction.started").is_empty());
    // An override for another model changes nothing.
    let (events, _) = run(
        Some(json!({"compaction": {"thresholds": {"small-window-model": 300}}})),
        vec![Reply::stream(READ), Reply::stream(ANSWER)],
    );
    assert!(of_type(&events, "compaction.started").is_empty());
    // Lowered for this model, by its id with or without its provider.
    for model in ["fixture-model", "openai:fixture-model"] {
        let (events, sent) = run(
            Some(json!({"compaction": {"thresholds": {model: 900}}})),
            vec![
                Reply::stream(READ),
                Reply::stream(TEXT),
                Reply::stream(ANSWER),
            ],
        );
        let started = of_type(&events, "compaction.started");
        assert_eq!(started.len(), 1, "{events:?}");
        assert_eq!(started[0]["threshold"], 900);
        assert_eq!(
            of_type(&events, "compaction.completed")[0]["outcome"],
            "compacted"
        );
        assert!(sent[1].get("tools").is_none());
    }
    // Raised, it puts off what the default would do.
    let workspace = Workspace::new();
    notes(&workspace, 1_200);
    user_settings(
        &workspace,
        json!({"compaction": {"thresholds": {"small-window-model": 100_000}}}),
    );
    let server = Server::start(vec![Reply::stream(READ), Reply::stream(ANSWER)]);
    let output = ask(
        &workspace,
        &server,
        &["--json", "--model", "small-window-model", "Go"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(of_type(&super::events(&output), "compaction.started").is_empty());
    requests(server, 2);
}

#[test]
fn a_project_cannot_set_a_threshold() {
    let workspace = Workspace::new();
    notes(&workspace, 120);
    workspace.put(
        "work/.axio/project-settings.json",
        r#"{"compaction": {"thresholds": {"fixture-model": 10}}}"#,
    );
    let server = Server::start(vec![Reply::stream(READ), Reply::stream(ANSWER)]);
    let output = ask(&workspace, &server, &["--model", "fixture-model", "Go"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let error = text(&output.stderr);
    assert!(
        error.contains(
            "Ignored compaction.thresholds in .axio/project-settings.json: only your user \
             settings may set this."
        ),
        "{error}"
    );
    assert!(!error.contains("Compact"), "{error}");
    requests(server, 2);
}

#[test]
fn a_model_without_a_window_compacts_only_with_an_override() {
    let endpoint = |server: &Server| json!({"local": {"base_url": server.base(), "models": ["fixture-model"], "local": true}});
    // An endpoint's model has no registry entry, so no window.
    let workspace = Workspace::new();
    notes(&workspace, 1_200);
    let server = Server::start(vec![Reply::stream(CHAT_READ), Reply::stream(CHAT_ANSWER)]);
    user_settings(&workspace, json!({"endpoints": endpoint(&server)}));
    let output = run(&mut ask_command(
        &workspace,
        None,
        &["--json", "--model", "local:fixture-model", "Go"],
    ));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(of_type(&events(&output), "compaction.started").is_empty());
    requests(server, 2);

    // A threshold for it, named as the model setting names it, turns
    // automatic compaction on.
    let workspace = Workspace::new();
    notes(&workspace, 1_200);
    let server = Server::start(vec![
        Reply::stream(CHAT_READ),
        Reply::stream(CHAT_TEXT),
        Reply::stream(CHAT_ANSWER),
    ]);
    user_settings(
        &workspace,
        json!({
            "endpoints": endpoint(&server),
            "compaction": {"thresholds": {"local:fixture-model": 6_000}},
        }),
    );
    let output = run(&mut ask_command(
        &workspace,
        None,
        &["--json", "--model", "local:fixture-model", "Go"],
    ));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let events = events(&output);
    let started = of_type(&events, "compaction.started");
    assert_eq!(started.len(), 1, "{events:?}");
    assert_eq!(started[0]["threshold"], 6_000);
    assert_eq!(
        of_type(&events, "compaction.completed")[0]["outcome"],
        "compacted"
    );
    let sent = requests(server, 3);
    // The summary request goes to the same endpoint, without tools.
    assert!(sent[1].get("tools").is_none(), "{}", sent[1]);
    assert_eq!(result(&events)["provider"], "local");
}

#[test]
fn a_compaction_that_leaves_the_context_over_the_threshold_is_not_repeated() {
    let workspace = Workspace::new();
    notes(&workspace, 200);
    // So low that the instructions and tools alone pass it. Before the
    // first request nothing could go, so none is made.
    user_settings(
        &workspace,
        json!({"compaction": {"thresholds": {"fixture-model": 900}}}),
    );
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(TEXT),
        Reply::stream(EDIT),
        Reply::stream(ANSWER),
    ]);
    let output = ask(
        &workspace,
        &server,
        &[
            "--json",
            "--model",
            "fixture-model",
            "--allow",
            "edit_file",
            "Go",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let events = events(&output);
    // One compaction before the second request, which says the
    // conversation stays over; none before the third.
    let completed = of_type(&events, "compaction.completed");
    assert_eq!(completed.len(), 1, "{events:?}");
    assert_eq!(completed[0]["outcome"], "compacted", "{}", completed[0]);
    assert_eq!(completed[0]["over"], true);
    assert!(completed[0]["after"].as_u64().unwrap() > 900);
    assert_eq!(result(&events)["steps"], 3);
    assert_eq!(workspace.get("work/notes.txt").lines().next(), Some("two"));
    requests(server, 4);

    // As text, stderr says so.
    let workspace = Workspace::new();
    notes(&workspace, 200);
    user_settings(
        &workspace,
        json!({"compaction": {"thresholds": {"fixture-model": 900}}}),
    );
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(TEXT),
        Reply::stream(ANSWER),
    ]);
    let output = ask(&workspace, &server, &["--model", "fixture-model", "Go"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let error = text(&output.stderr);
    let lines: Vec<&str> = error.lines().collect();
    assert_eq!(lines[0], "Read notes.txt", "{error}");
    assert!(
        lines[1].starts_with("Compacted 3 items automatically · ~"),
        "{error}"
    );
    assert_eq!(
        lines[2],
        "The conversation is still over the threshold of 900 tokens, so Axio will not \
         compact it automatically again in this turn.",
        "{error}"
    );
    assert_eq!(text(&output.stdout), "notes.txt now says two.");
    requests(server, 3);
}

#[test]
fn a_failed_compaction_still_sends_the_request_and_says_why() {
    let workspace = Workspace::new();
    notes(&workspace, 1_200);
    // A server error that is not sent again, as 500, 502 and 504 would be.
    let failure = Reply::status(
        501,
        "application/json",
        r#"{"error":{"message":"synthetic","type":"server_error","code":"server_error"}}"#,
    );
    let server = Server::start(vec![Reply::stream(READ), failure, Reply::stream(ANSWER)]);
    let output = ask(
        &workspace,
        &server,
        &["--model", "small-window-model", "Go"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "notes.txt now says two.");
    let error = text(&output.stderr);
    let lines: Vec<&str> = error.lines().collect();
    assert_eq!(lines[0], "Read notes.txt", "{error}");
    assert_eq!(lines[1], "Did not compact the conversation", "{error}");
    assert_eq!(
        lines[2],
        "The provider had a server error (status 501). Try again later. The request goes \
         ahead without compacting, and Axio will not compact automatically again in this turn.",
        "{error}"
    );
    // The request after the failure is the one compaction would have
    // shortened, whole.
    let sent = requests(server, 3);
    let next = shown(&sent[2]);
    assert!(
        next.iter().any(|(kind, _)| kind == "function_call_output"),
        "{next:?}"
    );
    // Nothing was compacted, and the session continues as it was.
    let records = session_log(&workspace);
    assert!(!records.iter().any(|record| record["kind"] == "compaction"));

    let workspace = Workspace::new();
    notes(&workspace, 1_200);
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::status(501, "application/json", "{}"),
        Reply::stream(ANSWER),
    ]);
    let output = ask(
        &workspace,
        &server,
        &["--json", "--model", "small-window-model", "Go"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let events = events(&output);
    let completed = of_type(&events, "compaction.completed");
    assert_eq!(completed.len(), 1);
    assert_eq!(completed[0]["outcome"], "failed");
    assert_eq!(completed[0]["over"], true);
    assert!(
        completed[0]["error"]
            .as_str()
            .unwrap()
            .contains("status 501"),
        "{}",
        completed[0]
    );
    assert_eq!(result(&events)["outcome"], "completed");
    requests(server, 3);
}

#[test]
fn a_limited_summary_request_is_sent_again_and_its_wait_is_the_compactions() {
    let workspace = Workspace::new();
    notes(&workspace, 1_200);
    let server = Server::start(vec![
        Reply::stream(READ),
        super::retry::limited("0"),
        Reply::stream(TEXT),
        Reply::stream(ANSWER),
    ]);
    let output = ask(
        &workspace,
        &server,
        &["--json", "--model", "small-window-model", "Go"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    // The wait shows on stderr as a turn's request's would.
    assert_eq!(
        text(&output.stderr),
        "Rate limited by openai (status 429) · retrying now (attempt 2 of 4)\n"
    );
    let events = events(&output);
    // Its event comes within the compaction's and names its purpose.
    let at = position(&events, "compaction.started");
    assert_eq!(
        events[at + 1],
        json!({"type": "step.retrying", "step": 2, "purpose": "compaction", "attempt": 2,
               "attempts": 4, "delay_ms": 0, "reason": "rate_limit", "status": 429,
               "sent": true, "broken": false, "discarded": []})
    );
    assert_eq!(events[at + 2]["type"], "step.usage");
    assert_eq!(events[at + 2]["purpose"], "compaction");
    assert_eq!(events[at + 3]["type"], "compaction.completed");
    assert_eq!(events[at + 3]["outcome"], "compacted");
    assert_eq!(of_type(&events, "step.retrying").len(), 1);
    assert_eq!(result(&events)["outcome"], "completed");
    // The same summary request went again, and the next request carried
    // its summary.
    let sent = requests(server, 4);
    assert_eq!(sent[1], sent[2]);
    assert!(sent[1].get("tools").is_none(), "{}", sent[1]);
    let next = shown(&sent[3]);
    assert!(next[1].1.starts_with("Summary of earlier work"), "{next:?}");
    // The refused attempt recorded no usage.
    let purposes: Vec<String> = session_log(&workspace)
        .iter()
        .filter(|record| record["kind"] == "usage")
        .map(|record| record["body"]["purpose"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(purposes, ["turn", "compaction", "turn"]);
}

#[cfg(unix)]
#[test]
fn interrupting_a_compaction_ends_the_run_and_the_session_continues() {
    use std::io::{BufRead, BufReader, Read};

    let workspace = Workspace::new();
    notes(&workspace, 1_200);
    let server = Server::start(vec![Reply::stream(READ), Reply::silent()]);
    let mut child = super::Interrupt(Some(start(
        responses_command(
            &workspace,
            &server,
            &["--json", "--model", "small-window-model", "Go"],
        )
        .env(MODELS, super::usage::catalogue()),
    )));
    let mut stdout = BufReader::new(child.0.as_mut().unwrap().stdout.take().unwrap());
    let mut lines = String::new();
    while !lines.contains("\"compaction.started\"") {
        let read = stdout.read_line(&mut lines).unwrap();
        assert!(read > 0, "the run ended before compacting: {lines}");
    }
    // The summary request is open when the interruption comes.
    server.request();
    server.closed();
    server.request();
    child.signal();
    stdout.read_to_string(&mut lines).unwrap();
    let output = child.0.take().unwrap().wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(130));
    // Events carry the compaction; stderr has only the stop.
    assert_eq!(text(&output.stderr), "Interrupted.\n");
    let events: Vec<Value> = lines
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let completed = of_type(&events, "compaction.completed");
    assert_eq!(completed.len(), 1, "{events:?}");
    assert_eq!(completed[0]["outcome"], "interrupted");
    let result = result(&events);
    assert_eq!(result["outcome"], "interrupted");
    assert_eq!(result["steps"], 2);
    server.closed();
    assert!(server.finish().is_empty());
    let records = session_log(&workspace);
    assert!(!records.iter().any(|record| record["kind"] == "compaction"));

    // The session continues, and compacts before its next request.
    let server = Server::start(vec![Reply::stream(TEXT), Reply::stream(ANSWER)]);
    let output = ask(
        &workspace,
        &server,
        &[
            "--json",
            "--continue",
            "--model",
            "small-window-model",
            "Again",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let events = super::events(&output);
    assert_eq!(
        of_type(&events, "compaction.completed")[0]["outcome"],
        "compacted"
    );
    assert_eq!(of_type(&events, "compaction.started")[0]["step"], 1);
    let sent = requests(server, 2);
    let next = shown(&sent[1]);
    assert_eq!(next[0], ("user".into(), "Go".into()));
    assert!(next[1].1.starts_with("Summary of earlier work"), "{next:?}");
    assert_eq!(next.last().unwrap(), &("user".into(), "Again".into()));
}

/// One Chat Completions reply that reasons, then reads each of `paths` in
/// parallel, and reports `prompt` input tokens.
fn chat_reads(reasoning: &str, paths: &[&str], prompt: u64) -> Vec<u8> {
    let chunk = |delta: Value, finish: Value| {
        json!({
            "id": "chatcmpl-reads",
            "object": "chat.completion.chunk",
            "model": "fixture-model",
            "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
        })
    };
    let mut events = vec![chunk(
        json!({"role": "assistant", "content": null, "reasoning_content": reasoning}),
        Value::Null,
    )];
    for (index, path) in paths.iter().enumerate() {
        events.push(chunk(
            json!({"tool_calls": [{
                "index": index,
                "id": format!("call_{index}_{}", path.replace('.', "_")),
                "type": "function",
                "function": {
                    "name": "read_file",
                    "arguments": json!({"path": path}).to_string(),
                },
            }]}),
            Value::Null,
        ));
    }
    events.push(chunk(json!({}), json!("tool_calls")));
    events.push(json!({
        "id": "chatcmpl-reads",
        "object": "chat.completion.chunk",
        "model": "fixture-model",
        "choices": [],
        "usage": {"prompt_tokens": prompt, "completion_tokens": 400, "total_tokens": prompt + 400},
    }));
    let mut bytes = Vec::new();
    for event in events {
        bytes.extend_from_slice(format!("data: {event}\n\n").as_bytes());
    }
    bytes.extend_from_slice(b"data: [DONE]\n\n");
    bytes
}

#[test]
fn a_long_turn_keeps_its_latest_reads_and_its_plan_across_compaction() {
    // A long turn on a large window, as live runs make them: a step of
    // large reads, then a step that plans in its reasoning and reads three
    // files at once. Together those three reads are over 20,000 estimated
    // tokens, and Chat Completions never sends reasoning back.
    let workspace = Workspace::new();
    let file = |name: &str, lines: usize| {
        let mut text = String::new();
        for line in 0..lines {
            text.push_str(&format!("{name} line {line:04} {}\n", "x".repeat(36)));
        }
        text.push_str(&format!("end of {name}\n"));
        workspace.put(&format!("work/{name}"), &text);
    };
    let old: Vec<String> = (0..6).map(|n| format!("old{n}.txt")).collect();
    let new: Vec<String> = (0..3).map(|n| format!("new{n}.txt")).collect();
    for name in &old {
        file(name, 900);
    }
    for name in &new {
        file(name, 450);
    }
    let plan = format!(
        "{}PLAN: change fn restore in src/ledger.rs to keep each digest, then edit new1.txt.{}",
        "I weigh the design. ".repeat(200),
        " Still weighing.".repeat(250),
    );
    let old: Vec<&str> = old.iter().map(String::as_str).collect();
    let new: Vec<&str> = new.iter().map(String::as_str).collect();
    let server = Server::start(vec![
        Reply::stream(&chat_reads("Read the old files.", &old, 400)),
        Reply::stream(&chat_reads(&plan, &new, 110_000)),
        Reply::stream(CHAT_TEXT),
        Reply::stream(CHAT_ANSWER),
    ]);
    user_settings(
        &workspace,
        json!({
            "endpoints": {"local": {"base_url": server.base(), "models": ["fixture-model"], "local": true}},
            "compaction": {"thresholds": {"local:fixture-model": 130_000}},
        }),
    );
    let output = run(&mut ask_command(
        &workspace,
        None,
        &["--json", "--model", "local:fixture-model", "Go"],
    ));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let events = events(&output);
    let completed = of_type(&events, "compaction.completed");
    assert_eq!(completed.len(), 1, "{events:?}");
    assert_eq!(completed[0]["step"], 3);
    assert_eq!(completed[0]["outcome"], "compacted", "{}", completed[0]);
    // Only the first step went: its reasoning, six calls and six results.
    assert_eq!(completed[0]["items"], 13, "{}", completed[0]);
    assert_eq!(completed[0]["over"], false);

    let sent = requests(server, 4);
    // The summary request carries the plan whole, although the reasoning
    // that holds it stays after the cut.
    let asked = sent[2]["messages"][1]["content"].as_str().unwrap();
    assert!(asked.contains(&plan), "{asked}");
    // The next request keeps the latest step's reads as they were.
    let tools: Vec<&str> = sent[3]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "tool")
        .map(|message| message["content"].as_str().unwrap())
        .collect();
    assert_eq!(tools.len(), 3, "{}", sent[3]);
    for (output, name) in tools.iter().zip(&new) {
        assert!(output.contains(&format!("end of {name}")), "{output}");
    }
}
