//! Reasoning levels: chosen with `--reasoning` or the `reasoning` setting,
//! clamped to the levels the model registry or an endpoint records for
//! the model, and sent as each wire format names them. The models come
//! from a test catalogue and the replies from the loopback server.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};

use super::server::{Reply, Server};
use super::{
    ANSWER, ANTHROPIC_KEY_VARIABLE, KEY_VARIABLE, MODELS, READ, TEXT, Workspace, ask_command,
    events, messages_command, request_parts, responses_command, result, start, text,
};

const MESSAGES_TEXT: &[u8] = include_bytes!("../../crates/axio-anthropic/tests/fixtures/text.sse");
const CHAT_TEXT: &[u8] = include_bytes!("../../crates/axio-openai/tests/fixtures/chat/text.sse");

/// `effort-model` (Responses) takes off to xhigh, defaults to medium and
/// writes at most 50,000 tokens. `plain-model` has no levels and
/// `unrecorded-model` none the catalogue knows of. `window-model`
/// (Responses) takes low to max in a window of 70,000 tokens. `adaptive-model`
/// (Messages) thinks adaptively from low to max and `budget-model` with a
/// token budget from off to high.
fn catalogue() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/reasoning.json")
}

/// Runs the command with the test catalogue and returns its output, which
/// must be a success, and the body of the one request it sent.
fn sent(command: &mut Command, server: &Server) -> (Output, Value) {
    let output = start(command.env(MODELS, catalogue()))
        .wait_with_output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let (_, body) = request_parts(&server.request());
    (output, body)
}

fn responses(workspace: &Workspace, args: &[&str]) -> (Output, Value) {
    let server = Server::start(vec![Reply::stream(TEXT)]);
    sent(&mut responses_command(workspace, &server, args), &server)
}

fn messages(workspace: &Workspace, args: &[&str]) -> (Output, Value) {
    let server = Server::start(vec![Reply::stream(MESSAGES_TEXT)]);
    sent(&mut messages_command(workspace, &server, args), &server)
}

/// The lines of stderr that mention reasoning.
fn notices(output: &Output) -> Vec<String> {
    text(&output.stderr)
        .lines()
        .filter(|line| line.to_ascii_lowercase().contains("reasoning"))
        .map(str::to_owned)
        .collect()
}

fn reported(output: &Output) -> Value {
    result(&events(output))["reasoning"].clone()
}

#[test]
fn each_level_reaches_the_responses_api_as_its_effort() {
    let workspace = Workspace::new();
    let levels = json!(["off", "low", "medium", "high", "xhigh"]);
    for (level, effort, limit) in [
        ("off", "none", 32_768),
        ("low", "low", 32_768),
        ("medium", "medium", 32_768),
        ("high", "high", 32_768),
        // Reasoning counts toward the output limit, so the top levels get
        // more room, up to the model's own maximum.
        ("xhigh", "xhigh", 50_000),
    ] {
        let (output, body) = responses(
            &workspace,
            &[
                "--json",
                "--model",
                "effort-model",
                "--reasoning",
                level,
                "Hi",
            ],
        );
        assert_eq!(body["reasoning"], json!({"effort": effort}), "{level}");
        assert_eq!(body["max_output_tokens"], limit, "{level}");
        assert_eq!(body.get("include"), None);
        // A level applied as asked needs no notice.
        assert!(notices(&output).is_empty(), "{:?}", notices(&output));
        assert_eq!(
            reported(&output),
            json!({"requested": level, "level": level, "levels": levels})
        );
    }
}

#[test]
fn each_level_reaches_the_messages_api_as_its_thinking() {
    let workspace = Workspace::new();
    for (level, thinking, effort, limit) in [
        (
            "low",
            json!({"type": "adaptive"}),
            json!({"effort": "low"}),
            32_768,
        ),
        (
            "high",
            json!({"type": "adaptive"}),
            json!({"effort": "high"}),
            32_768,
        ),
        (
            "max",
            json!({"type": "adaptive"}),
            json!({"effort": "max"}),
            65_536,
        ),
    ] {
        let (output, body) = messages(
            &workspace,
            &[
                "--json",
                "--model",
                "anthropic:adaptive-model",
                "--reasoning",
                level,
                "Hi",
            ],
        );
        assert_eq!(body["thinking"], thinking, "{level}");
        assert_eq!(body["output_config"], effort, "{level}");
        assert_eq!(body["max_tokens"], limit, "{level}");
        assert!(notices(&output).is_empty(), "{:?}", notices(&output));
    }
    // A model that thinks to a token budget gets one below its output
    // limit, and off turns thinking off.
    for (level, thinking) in [
        ("off", json!({"type": "disabled"})),
        ("low", json!({"type": "enabled", "budget_tokens": 2048})),
        ("medium", json!({"type": "enabled", "budget_tokens": 8192})),
        ("high", json!({"type": "enabled", "budget_tokens": 16384})),
    ] {
        let (output, body) = messages(
            &workspace,
            &[
                "--json",
                "--model",
                "anthropic:budget-model",
                "--reasoning",
                level,
                "Hi",
            ],
        );
        assert_eq!(body["thinking"], thinking, "{level}");
        assert_eq!(body.get("output_config"), None, "{level}");
        assert_eq!(body["max_tokens"], 32_768, "{level}");
        assert_eq!(
            reported(&output),
            json!({"requested": level, "level": level, "levels": ["off", "low", "medium", "high"]})
        );
    }
}

#[test]
fn a_level_the_model_lacks_becomes_the_nearest_with_a_notice() {
    let workspace = Workspace::new();
    let (output, body) = responses(
        &workspace,
        &[
            "--json",
            "--model",
            "effort-model",
            "--reasoning",
            "max",
            "Hi",
        ],
    );
    assert_eq!(body["reasoning"], json!({"effort": "xhigh"}));
    assert_eq!(
        notices(&output),
        ["effort-model has no reasoning level max, so it uses xhigh, the nearest it has."]
    );
    assert_eq!(
        reported(&output),
        json!({"requested": "max", "level": "xhigh",
               "levels": ["off", "low", "medium", "high", "xhigh"]})
    );
    // Off is a level like any other: a model that cannot stop reasoning
    // reasons as little as it can.
    let (output, body) = messages(
        &workspace,
        &[
            "--model",
            "anthropic:adaptive-model",
            "--reasoning",
            "off",
            "Hi",
        ],
    );
    assert_eq!(body["thinking"], json!({"type": "adaptive"}));
    assert_eq!(body["output_config"], json!({"effort": "low"}));
    assert_eq!(
        notices(&output),
        ["adaptive-model has no reasoning level off, so it uses low, the nearest it has."]
    );
}

#[test]
fn no_level_is_sent_where_the_levels_are_not_known() {
    let workspace = Workspace::new();
    let (output, body) = responses(
        &workspace,
        &[
            "--json",
            "--model",
            "plain-model",
            "--reasoning",
            "high",
            "Hi",
        ],
    );
    assert_eq!(body.get("reasoning"), None);
    assert_eq!(
        notices(&output),
        ["plain-model has no reasoning levels, so high is not sent."]
    );
    assert_eq!(
        reported(&output),
        json!({"requested": "high", "level": null, "levels": []})
    );
    // A model the registry lists without levels, or does not list at all,
    // keeps its own default rather than risk a request it would refuse.
    for model in ["unrecorded-model", "unlisted-model"] {
        let (output, body) = responses(
            &workspace,
            &["--json", "--model", model, "--reasoning", "high", "Hi"],
        );
        assert_eq!(body.get("reasoning"), None, "{model}");
        assert_eq!(
            notices(&output),
            [format!(
                "The model registry does not say which reasoning levels {model} has, so high \
                 is not sent and the model uses its default."
            )]
        );
        assert_eq!(
            reported(&output),
            json!({"requested": "high", "level": null, "levels": null})
        );
    }
}

#[test]
fn without_a_choice_requests_carry_no_level() {
    let workspace = Workspace::new();
    let (output, body) = responses(&workspace, &["--json", "--model", "effort-model", "Hi"]);
    assert_eq!(body.get("reasoning"), None);
    assert_eq!(body["max_output_tokens"], 32_768);
    assert!(notices(&output).is_empty(), "{:?}", notices(&output));
    // The level in effect is the model's default, where the registry
    // records it.
    assert_eq!(
        reported(&output),
        json!({"requested": null, "level": "medium",
               "levels": ["off", "low", "medium", "high", "xhigh"]})
    );
    let (output, body) = messages(
        &workspace,
        &["--json", "--model", "anthropic:budget-model", "Hi"],
    );
    assert_eq!(body.get("thinking"), None);
    assert_eq!(body.get("output_config"), None);
    assert_eq!(reported(&output)["level"], "off");
}

#[test]
fn the_setting_chooses_a_level_and_the_flag_wins() {
    let workspace = Workspace::new();
    workspace.put("data/user-settings.json", r#"{"reasoning": "low"}"#);
    // A project's level waits for trust, which a headless run never gives.
    workspace.put(
        "work/.axio/project-settings.json",
        r#"{"reasoning": "high"}"#,
    );
    let (output, body) = responses(&workspace, &["--json", "--model", "effort-model", "Hi"]);
    assert_eq!(body["reasoning"], json!({"effort": "low"}));
    assert!(
        text(&output.stderr).contains(".axio/project-settings.json"),
        "{}",
        text(&output.stderr)
    );
    let (_, body) = responses(
        &workspace,
        &["--model", "effort-model", "--reasoning=medium", "Hi"],
    );
    assert_eq!(body["reasoning"], json!({"effort": "medium"}));
    // The flag can also leave the level to the model, whatever the
    // settings say.
    let (output, body) = responses(
        &workspace,
        &[
            "--json",
            "--model",
            "effort-model",
            "--reasoning",
            "default",
            "Hi",
        ],
    );
    assert_eq!(body.get("reasoning"), None);
    assert_eq!(reported(&output)["requested"], Value::Null);
}

#[test]
fn an_endpoint_gets_a_level_only_from_the_levels_it_lists() {
    let workspace = Workspace::new();
    let server = Server::start(vec![
        Reply::stream(CHAT_TEXT),
        Reply::stream(CHAT_TEXT),
        Reply::stream(CHAT_TEXT),
    ]);
    let endpoint = |reasoning: Option<Value>| {
        let mut endpoint =
            json!({"base_url": server.base(), "models": ["fixture-model"], "local": true});
        if let Some(reasoning) = reasoning {
            endpoint["reasoning"] = reasoning;
        }
        json!({"endpoints": {"local": endpoint}}).to_string()
    };
    let run = || {
        let mut command = ask_command(
            &workspace,
            None,
            &[
                "--json",
                "--model",
                "local:fixture-model",
                "--reasoning",
                "max",
                "Hi",
            ],
        );
        command
            .env(KEY_VARIABLE, "sk-synthetic-cloud-openai-0123456789")
            .env(ANTHROPIC_KEY_VARIABLE, "sk-ant-synthetic-cloud-0123456789");
        let sent = sent(&mut command, &server);
        server.closed();
        sent
    };
    workspace.put(
        "data/user-settings.json",
        &endpoint(Some(json!(["low", "medium", "high"]))),
    );
    let (output, body) = run();
    assert_eq!(body["reasoning_effort"], "high");
    // An endpoint's server keeps its own output limit at every level.
    assert_eq!(body.get("max_tokens"), None);
    assert_eq!(
        notices(&output),
        ["fixture-model has no reasoning level max, so it uses high, the nearest it has."]
    );
    assert_eq!(
        reported(&output),
        json!({"requested": "max", "level": "high", "levels": ["low", "medium", "high"]})
    );
    workspace.put(
        "data/user-settings.json",
        &endpoint(Some(json!(["low", "high", "max"]))),
    );
    let (_, body) = run();
    assert_eq!(body["reasoning_effort"], "max");
    assert_eq!(body.get("max_tokens"), None);
    workspace.put("data/user-settings.json", &endpoint(None));
    let (output, body) = run();
    assert_eq!(body.get("reasoning_effort"), None);
    assert_eq!(body.get("max_tokens"), None);
    assert_eq!(
        notices(&output),
        [
            "Endpoint local does not list the reasoning levels it accepts, so max is not sent \
          and the model uses its default."
        ]
    );
}

#[test]
fn an_invalid_level_exits_2_without_echoing_it() {
    let workspace = Workspace::new();
    for (args, message) in [
        (
            &["--model", "effort-model", "--reasoning", "loud", "Hi"][..],
            "Invalid --reasoning: a level is one of off, minimal, low, medium, high, xhigh and \
             max, or default for the model's own.",
        ),
        (
            &["--model", "effort-model", "--reasoning"][..],
            "--reasoning needs a level, such as high.",
        ),
    ] {
        let server = Server::start(vec![]);
        let output = start(responses_command(&workspace, &server, args).env(MODELS, catalogue()))
            .wait_with_output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
        assert_eq!(text(&output.stderr).trim_end(), message);
        assert!(server.finish().is_empty(), "a request was sent");
    }
}

/// The reasoning records of the workspace's one session, in order.
fn recorded(workspace: &Workspace) -> Vec<(String, Value)> {
    let mut records = Vec::new();
    for entry in std::fs::read_dir(workspace.data().join("sessions")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "jsonl") {
            for line in std::fs::read_to_string(path).unwrap().lines() {
                let record: Value = serde_json::from_str(line).unwrap();
                let kind = record["kind"].as_str().unwrap().to_owned();
                if ["reasoning", "prompt"].contains(&kind.as_str()) {
                    records.push((kind, record["body"].clone()));
                }
            }
        }
    }
    records
}

#[test]
fn the_session_records_each_change_of_level_before_the_prompt_it_applies_to() {
    let workspace = Workspace::new();
    let prompt = |text: &str| ("prompt".to_owned(), json!({ "text": text }));
    let change = |requested: Value, level: Value| {
        (
            "reasoning".to_owned(),
            json!({"requested": requested, "level": level}),
        )
    };
    responses(&workspace, &["--model", "effort-model", "One"]);
    // The first prompt records its model, with no reasoning override.
    let first = (
        "prompt".to_owned(),
        json!({"text": "One", "model": "openai:effort-model"}),
    );
    assert_eq!(recorded(&workspace), std::slice::from_ref(&first));
    for args in [
        &[
            "--continue",
            "--model",
            "effort-model",
            "--reasoning",
            "max",
            "Two",
        ][..],
        &[
            "--continue",
            "--model",
            "effort-model",
            "--reasoning",
            "max",
            "Three",
        ],
        &["--continue", "--model", "effort-model", "Four"],
    ] {
        responses(&workspace, args);
    }
    assert_eq!(
        recorded(&workspace),
        [
            first,
            change(json!("max"), json!("xhigh")),
            prompt("Two"),
            // The same level again changes nothing.
            prompt("Three"),
            change(Value::Null, Value::Null),
            prompt("Four"),
        ]
    );
}

/// Runs `axio ask --json` on `window-model` against a server that
/// answers with `replies`, after a read of about 6,700 tokens. Returns the
/// events and the server.
fn reading(
    workspace: &Workspace,
    args: &[&str],
    replies: &[&'static [u8]],
) -> (Vec<Value>, Server) {
    workspace.put(
        "work/notes.txt",
        &format!("one\n{}", "filler line\n".repeat(1_200)),
    );
    let server = Server::start(replies.iter().map(|reply| Reply::stream(reply)).collect());
    let args = [&["--json", "--model", "window-model"], args, &["Go"]].concat();
    let output = start(responses_command(workspace, &server, &args).env(MODELS, catalogue()))
        .wait_with_output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    (events(&output), server)
}

/// The bodies of the `count` requests the server received, in order,
/// after which it must have received no other.
fn bodies(server: Server, count: usize) -> Vec<Value> {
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

fn compactions(events: &[Value]) -> Vec<&Value> {
    events
        .iter()
        .filter(|event| event["type"] == "compaction.started")
        .collect()
}

#[test]
fn the_compaction_threshold_leaves_room_for_the_reply_the_level_allows() {
    // With the usual output limit of 32,768 tokens, window-model compacts
    // over nine tenths of the 37,232 left for input: 33,508 tokens. The
    // read stays well under that.
    let workspace = Workspace::new();
    let (events, server) = reading(&workspace, &[], &[READ, ANSWER]);
    assert!(compactions(&events).is_empty(), "{events:?}");
    for request in bodies(server, 2) {
        assert_eq!(request["max_output_tokens"], 32_768);
    }
    // At max a reply may take 65,536 tokens, which leaves 4,464 for input
    // and a threshold of 4,017, so the same read compacts before the next
    // request rather than leave too little room for its reply.
    let workspace = Workspace::new();
    let (events, server) = reading(&workspace, &["--reasoning", "max"], &[READ, TEXT, ANSWER]);
    let started = compactions(&events);
    assert_eq!(started.len(), 1, "no compaction at max: {events:?}");
    assert_eq!(started[0]["threshold"], 4_017);
    let requests = bodies(server, 3);
    for request in [&requests[0], &requests[2]] {
        assert_eq!(request["max_output_tokens"], 65_536);
        assert_eq!(request["reasoning"], json!({"effort": "max"}));
    }
}

#[test]
fn a_summary_request_reasons_at_most_at_high_with_the_usual_output_limit() {
    // A summary is bounded writing: the two highest levels, and the output
    // limit they raise, would make every compaction dear for little gain.
    let workspace = Workspace::new();
    workspace.put(
        "data/user-settings.json",
        &json!({"compaction": {"thresholds": {"window-model": 900}}}).to_string(),
    );
    let (events, server) = reading(&workspace, &["--reasoning", "max"], &[READ, TEXT, ANSWER]);
    assert_eq!(compactions(&events).len(), 1, "{events:?}");
    let requests = bodies(server, 3);
    let summary = &requests[1];
    assert!(summary.get("tools").is_none(), "{summary}");
    assert_eq!(
        (&summary["max_output_tokens"], &summary["reasoning"]),
        (&json!(32_768), &json!({"effort": "high"}))
    );
    // A level at or below high is the user's choice for the summary too.
    let (events, server) = reading(&workspace, &["--reasoning", "low"], &[READ, TEXT, ANSWER]);
    assert_eq!(compactions(&events).len(), 1, "{events:?}");
    for request in bodies(server, 3) {
        assert_eq!(request["max_output_tokens"], 32_768);
        assert_eq!(request["reasoning"], json!({"effort": "low"}));
    }
}
