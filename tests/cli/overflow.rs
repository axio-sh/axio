//! Recovery from a context overflow in `axio ask`: a request the provider
//! refuses as too long, before any of its reply, compacts the
//! conversation once and is sent once more. The loopback server plays
//! each wire format's model. The models have no context window in the
//! test catalogue, so no threshold compacts first.

use std::process::{Command, Output};

use serde_json::{Value, json};

use super::compaction::{notes, of_type, position, requests, run, session_log, user_settings};
use super::server::{Reply, Server};
use super::{
    ANSWER, MESSAGES_ANSWER, MESSAGES_READ, MODELS, READ, TEXT, Workspace, ask_command, events,
    messages_command, responses_command, result, text,
};

const MESSAGES_TEXT: &[u8] = include_bytes!("../../crates/axio-anthropic/tests/fixtures/text.sse");
const CHAT_READ: &[u8] =
    include_bytes!("../../crates/axio-openai/tests/fixtures/chat/read-call.sse");
const CHAT_ANSWER: &[u8] =
    include_bytes!("../../crates/axio-openai/tests/fixtures/chat/answer.sse");
const CHAT_TEXT: &[u8] = include_bytes!("../../crates/axio-openai/tests/fixtures/chat/text.sse");
const ERROR: &[u8] = include_bytes!("../../crates/axio-openai/tests/fixtures/error.sse");

#[derive(Clone, Copy, Debug)]
enum Wire {
    Responses,
    Messages,
    Chat,
}

const WIRES: [Wire; 3] = [Wire::Responses, Wire::Messages, Wire::Chat];

impl Wire {
    /// A reply that calls `read_file`, a summary's text and a final answer.
    fn replies(self) -> (&'static [u8], &'static [u8], &'static [u8]) {
        match self {
            Wire::Responses => (READ, TEXT, ANSWER),
            Wire::Messages => (MESSAGES_READ, MESSAGES_TEXT, MESSAGES_ANSWER),
            Wire::Chat => (CHAT_READ, CHAT_TEXT, CHAT_ANSWER),
        }
    }

    /// The provider's refusal of a request too long for the model: the
    /// OpenAI APIs' structured code, and Anthropic's message, its only
    /// sign.
    fn overflow(self) -> Reply {
        let body = match self {
            Wire::Messages => {
                r#"{"type":"error","error":{"type":"invalid_request_error","message":"prompt is too long: 210000 tokens > 200000 maximum"}}"#
            }
            Wire::Responses | Wire::Chat => {
                r#"{"error":{"message":"synthetic","type":"invalid_request_error","code":"context_length_exceeded"}}"#
            }
        };
        Reply::status(400, "application/json", body)
    }

    fn model(self) -> &'static str {
        match self {
            Wire::Responses => "unpriced-model",
            Wire::Messages => "anthropic:fixture-model",
            Wire::Chat => "local:fixture-model",
        }
    }

    fn provider(self) -> &'static str {
        match self {
            Wire::Responses => "openai",
            Wire::Messages => "anthropic",
            Wire::Chat => "local",
        }
    }

    /// `axio ask` with `args` against `server` in this format.
    fn command(self, workspace: &Workspace, server: &Server, args: &[&str]) -> Command {
        let mut command = match self {
            Wire::Responses => responses_command(workspace, server, args),
            Wire::Messages => messages_command(workspace, server, args),
            Wire::Chat => {
                let endpoint = json!({"local": {"base_url": server.base(), "models": ["fixture-model"], "local": true}});
                user_settings(workspace, json!({"endpoints": endpoint}));
                ask_command(workspace, None, args)
            }
        };
        command.env(MODELS, super::usage::catalogue());
        command
    }

    fn ask(self, workspace: &Workspace, server: &Server, args: &[&str]) -> Output {
        let mut args = args.to_vec();
        args.extend(["--model", self.model(), "Go"]);
        run(&mut self.command(workspace, server, &args))
    }
}

/// The JSON text of the requests the server received.
fn bodies(server: Server, count: usize) -> Vec<String> {
    requests(server, count)
        .iter()
        .map(Value::to_string)
        .collect()
}

#[test]
fn an_overflow_before_output_compacts_once_and_sends_the_request_again() {
    for wire in WIRES {
        let workspace = Workspace::new();
        // Enough to read that a summary is smaller.
        notes(&workspace, 200);
        let (read, summary, answer) = wire.replies();
        let server = Server::start(vec![
            Reply::stream(read),
            wire.overflow(),
            Reply::stream(summary),
            Reply::stream(answer),
        ]);
        let output = wire.ask(&workspace, &server, &["--json"]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{wire:?}: {}",
            text(&output.stderr)
        );
        let events = events(&output);

        // One compaction, triggered by the overflow, then one resend.
        let started = of_type(&events, "compaction.started");
        let completed = of_type(&events, "compaction.completed");
        assert_eq!(
            (started.len(), completed.len()),
            (1, 1),
            "{wire:?} {events:?}"
        );
        assert_eq!(started[0]["step"], 2, "{wire:?}");
        assert_eq!(started[0]["automatic"], true, "{wire:?}");
        assert_eq!(started[0]["trigger"], "overflow", "{wire:?}");
        assert_eq!(started[0]["threshold"], Value::Null, "{wire:?}");
        assert_eq!(completed[0]["trigger"], "overflow", "{wire:?}");
        assert_eq!(completed[0]["outcome"], "compacted", "{wire:?}");
        let retrying = of_type(&events, "step.retrying");
        assert_eq!(retrying.len(), 1, "{wire:?} {events:?}");
        assert_eq!(
            *retrying[0],
            json!({
                "type": "step.retrying",
                "step": 2,
                "purpose": "turn",
                "attempt": 2,
                "attempts": 2,
                "delay_ms": 0,
                "reason": "context_length",
                "status": 400,
                "sent": true,
                "broken": false,
                "discarded": [],
            }),
            "{wire:?}"
        );
        // The resend comes after the compaction, and only then the reply.
        let at = position(&events, "compaction.completed");
        assert_eq!(events[at + 1]["type"], "step.retrying", "{wire:?}");
        assert_eq!(events[at + 2]["type"], "item.started", "{wire:?}");
        assert!(
            text(&output.stderr).contains("The request was too long for"),
            "{wire:?}: {}",
            text(&output.stderr)
        );

        let result = result(&events);
        assert_eq!(result["outcome"], "completed", "{wire:?}");
        assert_eq!(result["steps"], 2, "{wire:?}");
        assert_eq!(result["provider"], wire.provider(), "{wire:?}");
        // The read ran once, before the overflow, and never again.
        assert_eq!(
            result["tool_calls"].as_array().unwrap().len(),
            1,
            "{wire:?}"
        );
        assert_eq!(result["tool_calls"][0]["status"], "done", "{wire:?}");

        let sent = bodies(server, 4);
        assert!(sent[1].contains("filler line"), "{wire:?}");
        assert!(!sent[2].contains("\"tools\""), "{wire:?}: {}", sent[2]);
        // The resend carries the summary in place of the call and its
        // result, and nothing of the attempt that failed.
        assert!(
            sent[3].contains("Summary of earlier work in this session."),
            "{wire:?}: {}",
            sent[3]
        );
        assert!(!sent[3].contains("filler line"), "{wire:?}");
        let records = session_log(&workspace);
        let kinds = |kind: &str| {
            records
                .iter()
                .filter(|record| record["kind"] == kind)
                .count()
        };
        assert_eq!(kinds("compaction"), 1, "{wire:?}");
        // The read's reply, the summary and the answer report usage; the
        // refused attempt reports none.
        assert_eq!(kinds("usage"), 3, "{wire:?}");
    }
}

#[test]
fn a_second_overflow_after_compaction_ends_the_turn_with_the_context_length_class() {
    let workspace = Workspace::new();
    notes(&workspace, 200);
    let server = Server::start(vec![
        Reply::stream(READ),
        Wire::Responses.overflow(),
        Reply::stream(TEXT),
        Wire::Responses.overflow(),
    ]);
    let output = Wire::Responses.ask(&workspace, &server, &["--json"]);
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    let events = events(&output);
    assert_eq!(of_type(&events, "compaction.started").len(), 1);
    assert_eq!(of_type(&events, "step.retrying").len(), 1);
    let result = result(&events);
    assert_eq!(result["outcome"], "failed");
    assert_eq!(result["stop"], "provider");
    assert_eq!(
        result["error"],
        "The conversation is too long for the model (status 400)."
    );
    // No third attempt and no second compaction.
    requests(server, 4);
}

#[test]
fn an_overflow_with_nothing_to_compact_ends_the_turn_at_once() {
    let workspace = Workspace::new();
    let server = Server::start(vec![Wire::Responses.overflow()]);
    let output = Wire::Responses.ask(&workspace, &server, &["--json"]);
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    let events = events(&output);
    assert!(
        of_type(&events, "compaction.started").is_empty(),
        "{events:?}"
    );
    assert!(of_type(&events, "step.retrying").is_empty(), "{events:?}");
    assert_eq!(
        result(&events)["error"],
        "The conversation is too long for the model (status 400)."
    );
    requests(server, 1);
}

#[test]
fn a_failed_summary_after_an_overflow_ends_the_turn_with_the_overflow() {
    let workspace = Workspace::new();
    notes(&workspace, 200);
    let server = Server::start(vec![
        Reply::stream(READ),
        Wire::Responses.overflow(),
        Reply::status(
            400,
            "application/json",
            r#"{"error":{"message":"synthetic","type":"invalid_request_error","code":"unsupported_value"}}"#,
        ),
    ]);
    let output = Wire::Responses.ask(&workspace, &server, &["--json"]);
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    let events = events(&output);
    let completed = of_type(&events, "compaction.completed");
    assert_eq!(completed.len(), 1, "{events:?}");
    assert_eq!(completed[0]["outcome"], "failed");
    assert_eq!(completed[0]["trigger"], "overflow");
    assert!(of_type(&events, "step.retrying").is_empty(), "{events:?}");
    assert_eq!(
        result(&events)["error"],
        "The conversation is too long for the model (status 400)."
    );
    requests(server, 3);
}

#[test]
fn an_overflow_after_output_began_is_never_sent_again() {
    let workspace = Workspace::new();
    let stream = text(ERROR).replace("server_error", "context_length_exceeded");
    let server = Server::start(vec![Reply::stream(stream.as_bytes())]);
    let output = Wire::Responses.ask(&workspace, &server, &["--json"]);
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    let events = events(&output);
    assert!(
        of_type(&events, "compaction.started").is_empty(),
        "{events:?}"
    );
    assert!(of_type(&events, "step.retrying").is_empty(), "{events:?}");
    // The text that streamed is shown once.
    let deltas: Vec<&Value> = of_type(&events, "item.delta");
    assert_eq!(deltas.len(), 1, "{events:?}");
    requests(server, 1);
}
