//! Usage and spend: each reply's tokens and estimated cost, per turn and
//! per session, priced from a test catalogue so a change to the bundled
//! prices never changes these results.

use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{Value, json};

use super::server::{Reply, Server};
use super::{
    ANSWER, EDIT, MESSAGES_ANSWER, MESSAGES_EDIT, MESSAGES_READ, MODELS, READ, SCRIPT, TEXT,
    Workspace, axio_in, events, fixture, messages_command, responses_command, result, start, text,
};

/// Fixed test prices in US dollars per million tokens. The Responses
/// fixture model pays 2 for input, 0.20 for cache reads and 8 for output,
/// and every token of a reply with over 500 input tokens pays 4, 0.40 and
/// 12. The Messages one pays 3, 0.30 for reads, 3.75 for writes and 15.
pub(super) fn catalogue() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/models.json")
}

fn run(command: &mut std::process::Command) -> Output {
    start(command).wait_with_output().unwrap()
}

fn of_type<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|event| event["type"] == kind)
        .collect()
}

fn session_records(workspace: &Workspace, kind: &str) -> Vec<Value> {
    let mut records = Vec::new();
    for entry in std::fs::read_dir(workspace.data().join("sessions")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "jsonl") {
            for line in std::fs::read_to_string(path).unwrap().lines() {
                let record: Value = serde_json::from_str(line).unwrap();
                if record["kind"] == kind {
                    records.push(record["body"].clone());
                }
            }
        }
    }
    records
}

fn estimate(usd: f64) -> Value {
    json!({"usd": usd, "source": "estimate"})
}

#[test]
fn a_turn_costs_its_replies_at_the_catalogue_prices_and_the_session_keeps_the_total() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "one\n");
    // fixture-model's 2,000-token window would compact the resumed session
    // once the tools and instructions grow, and a summary request would
    // change the costs this test counts. Compaction has its own tests.
    workspace.put(
        "data/user-settings.json",
        &json!({"compaction": {"thresholds": {"fixture-model": 100_000}}}).to_string(),
    );
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(EDIT),
        Reply::stream(ANSWER),
    ]);
    let output = run(responses_command(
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
    )
    .env(MODELS, catalogue()));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    let events = events(&output);
    // Each reply's usage follows its items, before the next step starts.
    // By hand, per million tokens:
    //   310 input and 40 output: 310 × 2 + 40 × 8 = 940
    //   420 input, 310 of it cached, and 52 output:
    //     110 × 2 + 310 × 0.20 + 52 × 8 = 698
    //   520 input, over the tier, 420 cached, and 9 output:
    //     100 × 4 + 420 × 0.40 + 9 × 12 = 676
    let replies = of_type(&events, "step.usage");
    let costs = [0.00094, 0.000698, 0.000676];
    assert_eq!(replies.len(), 3, "{events:?}");
    for (index, reply) in replies.iter().enumerate() {
        assert_eq!(reply["step"], index + 1);
        assert_eq!(reply["purpose"], "turn");
        assert_eq!(reply["cost"], estimate(costs[index]));
        let at = events.iter().position(|event| event == *reply).unwrap();
        let started = |step: usize| {
            events
                .iter()
                .position(|event| event["type"] == "step.started" && event["step"] == step)
        };
        assert!(started(index + 1).unwrap() < at);
        assert!(started(index + 2).is_none_or(|next| at < next));
        assert_eq!(events[at - 1]["type"], "item.completed", "{events:?}");
    }
    assert_eq!(
        replies[1]["usage"],
        json!({
            "input_tokens": 420,
            "output_tokens": 52,
            "total_tokens": 472,
            "cached_tokens": 310,
            "cache_write_tokens": null,
            "reasoning_tokens": 20,
        })
    );
    let result = result(&events);
    let usage = json!({
        "input_tokens": 1250,
        "output_tokens": 101,
        "total_tokens": 1351,
        "cached_tokens": 730,
        "cache_write_tokens": null,
        "reasoning_tokens": 38,
    });
    assert_eq!(result["usage"], usage);
    assert_eq!(result["cost"], estimate(0.002314));
    assert_eq!(result["session_usage"], usage);
    assert_eq!(result["session_cost"], estimate(0.002314));
    let recorded = session_records(&workspace, "usage");
    assert_eq!(recorded.len(), 3);
    for (record, cost) in recorded.iter().zip(costs) {
        assert_eq!(record["purpose"], "turn");
        assert_eq!(record["provider"], "openai");
        assert_eq!(record["model"], "fixture-model");
        assert_eq!(record["cost"], estimate(cost));
    }

    // The session's total survives a resume: 12 input and 6 output tokens
    // more cost 12 × 2 + 6 × 8 = 72 per million.
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let output = run(responses_command(
        &workspace,
        &server,
        &["--json", "--model", "fixture-model", "--continue", "Hello"],
    )
    .env(MODELS, catalogue()));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let events = self::events(&output);
    let result = super::result(&events);
    assert_eq!(result["cost"], estimate(0.000072));
    assert_eq!(result["usage"]["input_tokens"], 12);
    assert_eq!(result["session_usage"]["input_tokens"], 1262);
    assert_eq!(result["session_usage"]["output_tokens"], 107);
    assert_eq!(result["session_usage"]["cached_tokens"], 730);
    assert_eq!(result["session_cost"], estimate(0.002386));

    // Without --json, one line on stderr sums the turn and the session.
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let output = run(responses_command(
        &workspace,
        &server,
        &["--model", "fixture-model", "--continue", "Hello"],
    )
    .env(MODELS, catalogue()));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stderr),
        "12 tokens in · 6 out · ~$0.0001 · session ~$0.0025 · context 18 of 2,000 tokens (0%)\n"
    );
}

#[test]
fn cache_writes_are_priced_and_shown_for_an_anthropic_model() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "one\n");
    let server = Server::start(vec![
        Reply::stream(MESSAGES_READ),
        Reply::stream(MESSAGES_EDIT),
        Reply::stream(MESSAGES_ANSWER),
    ]);
    let output = run(messages_command(
        &workspace,
        &server,
        &[
            "--model",
            "anthropic:fixture-model",
            "--allow",
            "edit_file",
            "Go",
        ],
    )
    .env(MODELS, catalogue()));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    // By hand, per million tokens, from 10 uncached input tokens per reply,
    // the cache reads and writes, and the output:
    //   10 × 3 + 300 × 3.75 + 40 × 15 = 1,755
    //   10 × 3 + 100 × 3.75 + 310 × 0.30 + 52 × 15 = 1,278
    //   10 × 3 + 90 × 3.75 + 420 × 0.30 + 9 × 15 = 628.5
    // which is $0.0036615 in all.
    assert_eq!(
        text(&output.stderr),
        "Read notes.txt\nEdited notes.txt +1 −1\n\
         1,250 tokens in (730 cached, 490 written) · 101 out · ~$0.0037 · context 529 tokens \
         (window unknown)\n"
    );
    let costs: Vec<Value> = session_records(&workspace, "usage")
        .iter()
        .map(|record| record["cost"].clone())
        .collect();
    assert_eq!(
        costs,
        [estimate(0.001755), estimate(0.001278), estimate(0.0006285)]
    );
    let usage = &session_records(&workspace, "usage")[0]["usage"];
    assert_eq!(usage["cached_tokens"], 0);
    assert_eq!(usage["cache_write_tokens"], 300);
}

#[test]
fn a_model_without_prices_reports_usage_with_an_unknown_cost() {
    for model in ["unpriced-model", "uncatalogued-model"] {
        let workspace = Workspace::new();
        let server = Server::start(vec![Reply::stream(TEXT)]);
        let output =
            run(
                responses_command(&workspace, &server, &["--json", "--model", model, "Hello"])
                    .env(MODELS, catalogue()),
            );
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        let events = events(&output);
        let reply = of_type(&events, "step.usage")[0];
        assert_eq!(reply["usage"]["input_tokens"], 12);
        assert_eq!(reply["cost"], Value::Null);
        let result = result(&events);
        assert_eq!(result["usage"]["input_tokens"], 12);
        assert_eq!(result["cost"], Value::Null);
        assert_eq!(result["session_usage"]["input_tokens"], 12);
        assert_eq!(result["session_cost"], Value::Null);
        assert_eq!(session_records(&workspace, "usage")[0]["cost"], Value::Null);

        let server = Server::start(vec![Reply::stream(TEXT)]);
        let output = run(responses_command(
            &workspace,
            &server,
            &["--model", model, "--continue", "Hello"],
        )
        .env(MODELS, catalogue()));
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        assert_eq!(
            text(&output.stderr),
            "12 tokens in · 6 out · cost unknown · session cost unknown · context 18 tokens \
             (window unknown)\n"
        );
    }
}

#[test]
fn local_commands_never_load_the_model_catalogue() {
    let workspace = Workspace::new();
    workspace.put("newer.json", r#"{"format": 2, "models": []}"#);
    let missing = workspace.0.join("missing.json");
    let newer = workspace.0.join("newer.json");
    for catalogue in [&missing, &newer] {
        for args in [&["--help"][..], &["--version"], &["ask", "--help"]] {
            let output = run(axio_in(&workspace, args).env(MODELS, catalogue));
            assert_eq!(output.status.code(), Some(0), "{args:?}");
            assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
        }
        // The script provider has no model to look up.
        let output = run(axio_in(&workspace, &["ask", "Say hello"])
            .env(MODELS, catalogue)
            .env(SCRIPT, fixture("answer.json")));
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    }

    // A model run looks its model up, so a catalogue it cannot use stops
    // it before anything is sent.
    for (catalogue, problem) in [
        (&missing, "it could not be opened"),
        (
            &newer,
            "it uses catalogue format 2, newer than this version's format 1",
        ),
    ] {
        let server = Server::start(Vec::new());
        let output =
            run(
                responses_command(&workspace, &server, &["--model", "fixture-model", "Hello"])
                    .env(MODELS, catalogue),
            );
        assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
        let error = text(&output.stderr);
        assert!(
            error.starts_with(&format!(
                "{MODELS} must name a model catalogue, but {problem}"
            )),
            "{error}"
        );
        assert!(server.finish().is_empty(), "a request was sent");
    }
}
