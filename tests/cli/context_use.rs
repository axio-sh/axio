//! Context use against the model's window in `axio ask`: the latest
//! reply's reported input and output, or an estimate, marked as one,
//! before any reply or without a count. The stderr line and the JSON
//! events say the same. The test catalogue gives `fixture-model` a window
//! of 2,000 tokens and `unpriced-model` none.

use serde_json::{Value, json};

use super::compaction::{notes, of_type, requests, run, user_settings};
use super::server::{Reply, Server};
use super::{ANSWER, MODELS, READ, Workspace, ask_command, responses_command, result, text};

const CHAT_READ: &[u8] =
    include_bytes!("../../crates/axio-openai/tests/fixtures/chat/read-call.sse");
const CHAT_ANSWER: &[u8] =
    include_bytes!("../../crates/axio-openai/tests/fixtures/chat/answer.sse");
const CHAT_TEXT: &[u8] = include_bytes!("../../crates/axio-openai/tests/fixtures/chat/text.sse");

fn ask(workspace: &Workspace, server: &Server, args: &[&str]) -> std::process::Output {
    run(responses_command(workspace, server, args).env(MODELS, super::usage::catalogue()))
}

/// `tokens` with a comma between each group of three digits.
fn grouped(tokens: u64) -> String {
    let digits = tokens.to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// The stderr line with the turn's usage.
fn usage_line(stderr: &[u8]) -> String {
    text(stderr)
        .lines()
        .find(|line| line.contains("context "))
        .unwrap_or_else(|| panic!("no context in {}", text(stderr)))
        .to_owned()
}

#[test]
fn context_use_is_the_latest_reply_against_the_window_in_the_line_and_the_events() {
    let workspace = Workspace::new();
    notes(&workspace, 1);
    let server = Server::start(vec![Reply::stream(READ), Reply::stream(ANSWER)]);
    let output = ask(
        &workspace,
        &server,
        &["--json", "--model", "fixture-model", "Go"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let events = super::events(&output);
    let used: Vec<&Value> = of_type(&events, "step.usage")
        .into_iter()
        .map(|event| &event["context"])
        .collect();
    // Each reply's own input and output, not the turn's sum.
    assert_eq!(
        used,
        [
            &json!({"tokens": 350, "window": 2000, "percent": 17, "estimated": false}),
            &json!({"tokens": 529, "window": 2000, "percent": 26, "estimated": false}),
        ]
    );
    let result = result(&events);
    assert_eq!(result["usage"]["input_tokens"], 830);
    assert_eq!(
        result["context"],
        json!({"tokens": 529, "window": 2000, "percent": 26, "estimated": false})
    );
    requests(server, 2);

    // The line on stderr says the same.
    let workspace = Workspace::new();
    notes(&workspace, 1);
    let server = Server::start(vec![Reply::stream(READ), Reply::stream(ANSWER)]);
    let output = ask(&workspace, &server, &["--model", "fixture-model", "Go"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let line = usage_line(&output.stderr);
    assert!(
        line.starts_with("830 tokens in (420 cached) · 49 out · "),
        "{line}"
    );
    assert!(
        line.ends_with(" · context 529 of 2,000 tokens (26%)"),
        "{line}"
    );
    requests(server, 2);
}

#[test]
fn context_use_is_estimated_before_any_reply_or_without_a_count_and_an_unknown_window_says_so() {
    let refused = || {
        Reply::status(
            401,
            "application/json",
            r#"{"error":{"message":"synthetic","type":"invalid_request_error","code":"invalid_api_key"}}"#,
        )
    };
    // No reply, so the whole first request is estimated.
    let workspace = Workspace::new();
    let server = Server::start(vec![refused()]);
    let output = ask(
        &workspace,
        &server,
        &["--json", "--model", "fixture-model", "Go"],
    );
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    let events = super::events(&output);
    let context = &result(&events)["context"];
    let tokens = context["tokens"].as_u64().unwrap();
    assert!(tokens > 0, "{context}");
    assert_eq!(context["window"], 2000);
    assert_eq!(context["percent"], tokens * 100 / 2000);
    assert_eq!(context["estimated"], true);
    requests(server, 1);

    // On stderr the failure stays one line.
    let workspace = Workspace::new();
    let server = Server::start(vec![refused()]);
    let output = ask(&workspace, &server, &["--model", "fixture-model", "Go"]);
    assert_eq!(
        text(&output.stderr).lines().count(),
        1,
        "{}",
        text(&output.stderr)
    );
    requests(server, 1);

    // A model without a known window shows its use and no share of it.
    let workspace = Workspace::new();
    let server = Server::start(vec![refused()]);
    let output = ask(
        &workspace,
        &server,
        &["--json", "--model", "unpriced-model", "Go"],
    );
    let events = super::events(&output);
    let context = &result(&events)["context"];
    assert_eq!(context["window"], Value::Null);
    assert_eq!(context["percent"], Value::Null);
    assert_eq!(context["estimated"], true);
    requests(server, 1);
    // When the latest reply reported no count, its use is estimated, and
    // the line and the events say so.
    let uncounted = text(ANSWER).replace(
        r#""usage":{"input_tokens":520,"input_tokens_details":{"cached_tokens":420},"output_tokens":9,"output_tokens_details":{"reasoning_tokens":0},"total_tokens":529}"#,
        r#""usage":null"#,
    );
    assert!(!uncounted.contains("\"output_tokens\":9"));
    let workspace = Workspace::new();
    notes(&workspace, 1);
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(uncounted.as_bytes()),
    ]);
    let output = ask(
        &workspace,
        &server,
        &["--json", "--model", "unpriced-model", "Go"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let events = super::events(&output);
    let context = result(&events)["context"].clone();
    let tokens = context["tokens"].as_u64().unwrap();
    // More than the read's 350, by an estimate for its result and the answer.
    assert!(tokens > 350, "{context}");
    assert_eq!(
        context,
        json!({"tokens": tokens, "window": null, "percent": null, "estimated": true})
    );
    assert_eq!(
        of_type(&events, "step.usage")[1]["context"]["estimated"],
        true
    );
    requests(server, 2);
    let workspace = Workspace::new();
    notes(&workspace, 1);
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(uncounted.as_bytes()),
    ]);
    let output = ask(&workspace, &server, &["--model", "unpriced-model", "Go"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(
        usage_line(&output.stderr),
        format!(
            "310 tokens in · 40 out · cost unknown · context ~{} tokens (estimated, window \
             unknown)",
            grouped(tokens)
        )
    );
    requests(server, 2);
}

#[test]
fn an_endpoint_window_gives_its_model_a_threshold_and_a_share_and_an_override_still_wins() {
    let endpoint = |server: &Server| {
        json!({"local": {
            "base_url": server.base(),
            "models": ["fixture-model"],
            "local": true,
            "context_windows": {"fixture-model": 8000},
        }})
    };
    // The window less a quarter of it for the reply, at most 32,768, and
    // nine tenths of that: (8,000 − 2,000) × 0.9.
    let workspace = Workspace::new();
    notes(&workspace, 1_200);
    let server = Server::start(vec![
        Reply::stream(CHAT_READ),
        Reply::stream(CHAT_TEXT),
        Reply::stream(CHAT_ANSWER),
    ]);
    user_settings(&workspace, json!({"endpoints": endpoint(&server)}));
    let output = run(&mut ask_command(
        &workspace,
        None,
        &["--json", "--model", "local:fixture-model", "Go"],
    ));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let events = super::events(&output);
    let started = of_type(&events, "compaction.started");
    assert_eq!(started.len(), 1, "{events:?}");
    assert_eq!(started[0]["threshold"], 5_400);
    assert_eq!(started[0]["trigger"], "threshold");
    assert_eq!(
        result(&events)["context"],
        json!({"tokens": 529, "window": 8000, "percent": 6, "estimated": false})
    );
    requests(server, 3);

    // The user's threshold for the model wins over the window's.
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
    let overridden = super::events(&output);
    let started = of_type(&overridden, "compaction.started");
    assert_eq!(started.len(), 1, "{overridden:?}");
    assert_eq!(started[0]["threshold"], 6_000);
    assert_eq!(result(&overridden)["context"]["window"], 8000);
    requests(server, 3);
}
