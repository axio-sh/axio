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
    ANSWER, READ, TEXT, Workspace, events, request_parts, responses_command, result, start, text,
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
