//! The environment section: what the model is told about where it works.
//! `axio ask` gathers it once when a session starts, records it in the
//! session's header and sends the same bytes with every later request,
//! including those of a continued session.

use std::fs;
use std::process::Output;

use serde_json::Value;

use super::server::{Reply, Server};
use super::settings::{decide, git};
use super::{
    ANSWER, MODELS, READ, TEXT, Workspace, events, request_parts, responses_command, result, start,
    text,
};

/// A synthetic variable whose value must never reach the model.
const CANARY: &str = "AXIO_TEST_CANARY";
const CANARY_VALUE: &str = "canary-value-5f3a9c2e";

/// The environment section of the instructions: the last one.
pub(super) fn section(instructions: &str) -> &str {
    let start = instructions
        .find("\n# Environment\n")
        .unwrap_or_else(|| panic!("no environment section:\n{instructions}"));
    &instructions[start + 1..]
}

/// The working directory as the model is told it: canonical, without
/// the prefix Windows adds to a canonical path.
pub(super) fn shown(workspace: &Workspace) -> String {
    let path = fs::canonicalize(workspace.work()).unwrap();
    let path = path.to_string_lossy();
    path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
}

/// Checks that `section` names each field CTX-002 lists, with a date in
/// the form 2026-12-15.
pub(super) fn assert_fields(section: &str, workspace: &Workspace) {
    let lines: Vec<&str> = section.lines().collect();
    assert_eq!(lines[0], "# Environment", "{section}");
    let field = |name: &str| {
        lines
            .iter()
            .find_map(|line| line.strip_prefix(&format!("- {name}: ")))
            .unwrap_or_else(|| panic!("no {name}:\n{section}"))
    };
    assert_eq!(field("Working directory"), shown(workspace));
    assert!(!field("Operating system").is_empty());
    assert!(!field("Shell").is_empty());
    let date = field("Date").as_bytes();
    assert!(
        date.len() == 10
            && date.iter().enumerate().all(|(index, byte)| match index {
                4 | 7 => *byte == b'-',
                _ => byte.is_ascii_digit(),
            }),
        "{section}"
    );
    assert_eq!(field("Model"), "fixture-model from openai");
    assert!(
        field("Permissions").starts_with("by default, "),
        "{section}"
    );
    assert!(!field("Git").is_empty());
}

fn bodies(server: Server, count: usize) -> Vec<Value> {
    let bodies = (0..count)
        .map(|_| {
            let body = request_parts(&server.request()).1;
            server.closed();
            body
        })
        .collect();
    assert!(server.finish().is_empty());
    bodies
}

fn run(workspace: &Workspace, server: &Server, args: &[&str]) -> Output {
    let output = start(responses_command(workspace, server, args).env(CANARY, CANARY_VALUE))
        .wait_with_output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    output
}

#[test]
fn the_environment_reaches_the_model_and_keeps_its_bytes_across_steps_and_resume() {
    let workspace = Workspace::new();
    // A repository as far as the model needs: the branch comes from HEAD,
    // which Axio reads without running Git.
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    workspace.put("work/notes.txt", "one\n");
    let server = Server::start(vec![Reply::stream(READ), Reply::stream(ANSWER)]);
    let output = run(
        &workspace,
        &server,
        &["--json", "--model", "fixture-model", "Read the notes"],
    );
    let first = bodies(server, 2);
    let instructions = first[0]["instructions"].as_str().unwrap();
    assert!(instructions.starts_with("You are Axio"), "{instructions}");
    assert_eq!(first[1]["instructions"], first[0]["instructions"]);
    let recorded = section(instructions);
    assert_fields(recorded, &workspace);
    assert!(
        recorded.contains("which this run cannot ask for"),
        "{recorded}"
    );
    assert!(
        recorded.contains("- Git: repository at the working directory, on branch main.\n"),
        "{recorded}"
    );
    // The project is not trusted, so Git did not run.
    assert!(
        recorded.contains("- Working tree: not read, because the project is not trusted.\n"),
        "{recorded}"
    );
    for body in &first {
        assert!(!body.to_string().contains(CANARY_VALUE));
    }

    // The header records the section, and a continued session sends the
    // same bytes although the branch has changed since.
    let id = result(&events(&output))["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let log = workspace.get(&format!("data/sessions/{id}.jsonl"));
    let header: Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
    assert_eq!(header["body"]["environment"], recorded);
    workspace.put("work/.git/HEAD", "ref: refs/heads/other\n");
    let server = Server::start(vec![Reply::stream(TEXT)]);
    run(
        &workspace,
        &server,
        &["--continue", "--model", "fixture-model", "Say hello"],
    );
    let continued = bodies(server, 1);
    assert_eq!(continued[0]["instructions"], first[0]["instructions"]);

    // A new session gathers its own.
    let server = Server::start(vec![Reply::stream(TEXT)]);
    run(
        &workspace,
        &server,
        &["--model", "fixture-model", "Say hello"],
    );
    let fresh = bodies(server, 1);
    let instructions = fresh[0]["instructions"].as_str().unwrap();
    assert!(
        section(instructions).contains("on branch other."),
        "{instructions}"
    );
}

#[test]
fn a_trusted_repository_shows_its_working_tree() {
    let workspace = Workspace::new();
    workspace.put(
        "work/.axio/project-settings.json",
        r#"{"permissions": {"ask": ["shell"]}}"#,
    );
    workspace.put("work/a.txt", "one\n");
    workspace.put("work/b.txt", "one\n");
    git(&workspace, &["init", "-q"]);
    git(&workspace, &["add", "."]);
    git(&workspace, &["commit", "-q", "-m", "Start"]);
    workspace.put("work/a.txt", "two\n");
    workspace.put("work/b.txt", "two\n");
    git(&workspace, &["add", "b.txt"]);
    workspace.put("work/c.txt", "new\n");
    decide(&workspace, true);
    let server = Server::start(vec![Reply::stream(TEXT)]);
    run(
        &workspace,
        &server,
        &["--model", "fixture-model", "Say hello"],
    );
    let body = &bodies(server, 1)[0];
    let section = section(body["instructions"].as_str().unwrap());
    assert_fields(section, &workspace);
    // Each change as Git's short status shows it.
    let tail = [
        "- Git: repository at the working directory, on branch main.",
        "- Working tree: 1 staged, 1 modified, 1 untracked.",
        "   M a.txt",
        "  M  b.txt",
        "  ?? c.txt",
        "",
    ]
    .join("\n");
    assert!(section.ends_with(&tail), "{section}");
}

/// How many environment sections `text` holds.
pub(super) fn sections(text: &str) -> usize {
    text.matches("# Environment\n").count()
}

/// How many environment sections the strings within `value` hold.
pub(super) fn sections_in(value: &Value) -> usize {
    match value {
        Value::String(text) => sections(text),
        Value::Array(values) => values.iter().map(sections_in).sum(),
        Value::Object(fields) => fields.values().map(sections_in).sum(),
        _ => 0,
    }
}

#[test]
fn automatic_compaction_keeps_the_environment_once_in_the_instructions() {
    let workspace = Workspace::new();
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    // About 23,000 bytes of output: well over small-window-model's
    // threshold of 6,300 tokens, so the second request compacts first.
    workspace.put(
        "work/notes.txt",
        &format!("one\n{}", "filler line\n".repeat(1_200)),
    );
    let ask = |server: &Server, args: &[&str]| {
        let mut command = responses_command(&workspace, server, args);
        command.env(MODELS, super::usage::catalogue());
        let output = start(&mut command).wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        output
    };
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(TEXT),
        Reply::stream(ANSWER),
    ]);
    let output = ask(&server, &["--json", "--model", "small-window-model", "Go"]);
    assert!(
        events(&output)
            .iter()
            .any(|event| event["type"] == "compaction.completed"),
        "no compaction"
    );
    let turn = bodies(server, 3);
    let server = Server::start(vec![Reply::stream(TEXT)]);
    ask(
        &server,
        &["--continue", "--model", "small-window-model", "Again"],
    );
    let continued = bodies(server, 1);

    let instructions = turn[0]["instructions"].as_str().unwrap();
    assert_eq!(sections(instructions), 1, "{instructions}");
    let recorded = section(instructions);
    // The request before the compaction, the one after it and the first
    // of the continued session send the same instructions.
    assert_eq!(turn[2]["instructions"], turn[0]["instructions"]);
    assert_eq!(continued[0]["instructions"], turn[0]["instructions"]);
    // The summary request has its own instructions, and the section never
    // joins the conversation that compaction rewrites.
    let summary = turn[1]["instructions"].as_str().unwrap();
    assert_eq!(sections(summary), 0, "{summary}");
    for body in turn.iter().chain(&continued) {
        assert_eq!(sections_in(&body["input"]), 0, "{body}");
    }
    for body in [&turn[0], &turn[2], &continued[0]] {
        assert_eq!(sections_in(body), 1, "{body}");
    }
    let id = result(&events(&output))["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let log = workspace.get(&format!("data/sessions/{id}.jsonl"));
    let header: Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
    assert_eq!(header["body"]["environment"], recorded);
    // The log holds it once, in the header, and has the checkpoint.
    let records: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(records.iter().any(|record| record["kind"] == "compaction"));
    let held: usize = records.iter().map(sections_in).sum();
    assert_eq!(held, 1, "{log}");
}

#[test]
fn model_changes_are_replayed_once_without_rewriting_the_environment() {
    let workspace = Workspace::new();
    let mut instructions = None;
    let mut id = String::new();
    for (i, model) in [
        "fixture-model",
        "other-model",
        "other-model",
        "fixture-model",
    ]
    .iter()
    .enumerate()
    {
        let server = Server::start(vec![Reply::stream(TEXT)]);
        let mut args = vec!["--json", "--model", model];
        if i > 0 {
            args.push("--continue");
        }
        args.push("Hello");
        let output = run(&workspace, &server, &args);
        let body = &bodies(server, 1)[0];
        let prefix = instructions.get_or_insert_with(|| body["instructions"].clone());
        assert_eq!(body["instructions"], *prefix);
        let input = body["input"].to_string();
        assert_eq!(
            input.matches("Current model: openai:other-model").count(),
            usize::from(i > 0)
        );
        assert_eq!(
            input.matches("Current model: openai:fixture-model").count(),
            usize::from(i == 3)
        );
        id = result(&events(&output))["session"]
            .as_str()
            .unwrap()
            .to_owned();
    }
    let log = super::resume::records(&workspace, &id);
    let prompts: Vec<_> = log.iter().filter(|r| r["kind"] == "prompt").collect();
    assert_eq!(prompts.len(), 4);
    assert!(prompts.iter().all(|r| r["body"]["text"] == "Hello"));
    assert_eq!(prompts[1]["body"]["model"], "openai:other-model");
}
