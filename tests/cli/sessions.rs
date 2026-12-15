//! `axio sessions`: listing and searching this folder's sessions, and
//! exporting one as Markdown, all from synthetic logs and without a
//! provider.

use std::fs;
use std::process::Output;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use super::resume::crc32c;
use super::{Workspace, axio_in, start, text};

/// A log line by the documented rule, following `parent`.
fn record(seq: u64, parent: Option<u64>, kind: &str, body: Value) -> String {
    let parent = parent.map_or("null".to_string(), |parent| parent.to_string());
    let content = format!(r#"{{"seq":{seq},"parent":{parent},"kind":"{kind}","body":{body}"#);
    let crc = crc32c(content.as_bytes());
    format!("{content},\"crc\":\"{crc:08x}\"}}\n")
}

/// Writes a log of `records`, each `(kind, body)` following the one
/// before, for a session created in `folder` and last written `age` ago.
fn session(workspace: &Workspace, id: &str, folder: &str, records: &[(&str, Value)], age: u64) {
    let header = json!({
        "format": 1, "id": id, "created": 1_765_000_000_000u64, "workspace": folder,
        "environment": "Private environment notes",
    });
    let mut log = record(0, None, "session", header);
    for (index, (kind, body)) in records.iter().enumerate() {
        let seq = index as u64 + 1;
        log.push_str(&record(seq, Some(seq - 1), kind, body.clone()));
    }
    write(workspace, id, &log, age);
}

fn write(workspace: &Workspace, id: &str, log: &str, age: u64) {
    let name = format!("data/sessions/{id}.jsonl");
    workspace.put(&name, log);
    let file = fs::File::options()
        .write(true)
        .open(workspace.0.join(name))
        .unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(age))
        .unwrap();
}

fn here(workspace: &Workspace) -> String {
    fs::canonicalize(workspace.work())
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn prompt(text: &str) -> (&'static str, Value) {
    ("prompt", json!({ "text": text }))
}

fn message(text: &str) -> (&'static str, Value) {
    ("item", json!({ "type": "message", "text": text }))
}

fn run(workspace: &Workspace, args: &[&str]) -> Output {
    start(&mut axio_in(workspace, args))
        .wait_with_output()
        .unwrap()
}

fn ok(output: &Output) -> String {
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    text(&output.stdout)
}

/// A one-line failure with this exit code that mentions `needle`.
fn refused(output: &Output, code: i32, needle: &str) {
    assert_eq!(output.status.code(), Some(code), "{}", text(&output.stderr));
    assert!(output.stdout.is_empty(), "{}", text(&output.stdout));
    let error = text(&output.stderr);
    assert_eq!(error.lines().count(), 1, "{error}");
    assert!(error.contains(needle), "{error}");
}

/// Three sessions here and one elsewhere, newest last.
fn sessions(workspace: &Workspace) {
    let here = here(workspace);
    session(
        workspace,
        "old",
        &here,
        &[
            prompt("Fix the parser"),
            message("Fixed."),
            prompt("Now add tests for the lexer"),
            message("Added."),
            ("commit", json!({})),
        ],
        300,
    );
    session(
        workspace,
        "elsewhere",
        "/another/folder",
        &[prompt("Fix the lexer elsewhere"), ("commit", json!({}))],
        10,
    );
    session(
        workspace,
        "new",
        &here,
        &[
            prompt("Write\u{1b}[2J the docs\nwith two lines"),
            ("commit", json!({})),
        ],
        60,
    );
    session(workspace, "empty", &here, &[], 120);
}

#[test]
fn sessions_lists_this_folders_sessions_newest_first() {
    let workspace = Workspace::new();
    sessions(&workspace);
    let output = run(&workspace, &["sessions"]);
    let listed = ok(&output);
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    let rows: Vec<&str> = listed.lines().collect();
    assert_eq!(rows.len(), 3, "{listed}");
    assert!(rows[0].starts_with("new "), "{listed}");
    assert!(rows[0].contains("1 turn "), "{listed}");
    assert!(rows[0].ends_with("Write<U+001B>[2J the docs …"), "{listed}");
    assert!(rows[1].starts_with("empty "), "{listed}");
    assert!(rows[1].ends_with("(no prompt yet)"), "{listed}");
    assert!(rows[2].starts_with("old "), "{listed}");
    assert!(rows[2].contains("2 turns"), "{listed}");
    assert!(rows[2].ends_with("Fix the parser"), "{listed}");
    assert!(!listed.contains("elsewhere"), "{listed}");
    assert!(!listed.contains(&here(&workspace)), "{listed}");
    // Each row says when the session was last written, in UTC.
    assert!(rows.iter().all(|row| row.contains(" UTC ")), "{listed}");

    let output = run(&workspace, &["sessions", "--limit", "1"]);
    assert_eq!(ok(&output).lines().count(), 1);
    assert_eq!(
        text(&output.stderr),
        "2 older sessions not listed. Use --limit to list more.\n"
    );
}

#[test]
fn sessions_finds_a_phrase_in_any_prompt_of_this_folder() {
    let workspace = Workspace::new();
    sessions(&workspace);
    let found = ok(&run(&workspace, &["sessions", "--search", "TESTS for the"]));
    assert_eq!(found.lines().count(), 1, "{found}");
    assert!(found.starts_with("old "), "{found}");
    // Replies and other folders are not searched.
    let none = run(&workspace, &["sessions", "--search", "added"]);
    assert_eq!(ok(&none), "");
    assert_eq!(text(&none.stderr), "No session in this folder matches.\n");
    assert_eq!(
        ok(&run(&workspace, &["sessions", "--search=elsewhere"])),
        ""
    );
    refused(
        &run(&workspace, &["sessions", "--search", " "]),
        2,
        "--search needs",
    );
}

#[test]
fn sessions_json_is_one_object_per_session() {
    let workspace = Workspace::new();
    sessions(&workspace);
    let output = ok(&run(
        &workspace,
        &["sessions", "--json", "--search", "parser"],
    ));
    let rows: Vec<Value> = output
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 1, "{output}");
    let row = &rows[0];
    let keys: Vec<&str> = row
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        ["first", "id", "modified", "partial", "state", "turns"]
    );
    assert_eq!(row["id"], "old");
    assert_eq!(row["first"], "Fix the parser");
    assert_eq!(row["turns"], 2);
    assert_eq!(row["partial"], false);
    assert_eq!(row["state"], "ready");
    let modified = row["modified"].as_str().unwrap();
    assert!(
        modified.len() == 20 && modified.ends_with('Z'),
        "{modified}"
    );

    let all = ok(&run(&workspace, &["sessions", "--json"]));
    let ids: Vec<Value> = all
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["id"].clone())
        .collect();
    assert_eq!(ids, [json!("new"), json!("empty"), json!("old")]);
}

#[test]
fn sessions_says_when_this_folder_has_none_and_refuses_bad_options() {
    let workspace = Workspace::new();
    let output = run(&workspace, &["sessions"]);
    assert_eq!(ok(&output), "");
    assert_eq!(text(&output.stderr), "No sessions in this folder.\n");
    for args in [
        &["sessions", "--limit", "0"][..],
        &["sessions", "--limit", "x"],
        &["sessions", "--limit"],
        &["sessions", "--json", "--json"],
        &["sessions", "--bogus-secret"],
        &["sessions", "export", "a", "b"],
    ] {
        let output = run(&workspace, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty());
        assert!(!text(&output.stderr).contains("bogus-secret"));
    }
}

/// A session with two turns, a branch, calls, reasoning and synthetic
/// credentials in a tool's output.
fn worked(workspace: &Workspace, id: &str, age: u64) {
    let here = here(workspace);
    let header = json!({
        "format": 1, "id": id, "created": 1_765_000_000_000u64, "workspace": here,
        "environment": "Private environment notes",
    });
    let output = "key.pem:\n-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n\
                  -----END OPENSSH PRIVATE KEY-----\ntoken sk-proj-abcdefghijklmnopqrstuvwx1234 \
                  and synthetic-known-credential-42\n```\nfence";
    let records = [
        record(0, None, "session", header),
        record(1, Some(0), "prompt", json!({"text": "Abandoned prompt"})),
        record(
            2,
            Some(1),
            "item",
            json!({"type":"message","text":"Abandoned reply"}),
        ),
        record(3, Some(0), "prompt", json!({"text": "Read the key"})),
        record(
            4,
            Some(3),
            "item",
            json!({"type":"reasoning","text":"Private reasoning"}),
        ),
        record(
            5,
            Some(4),
            "item",
            json!({"type":"tool_call","call_id":"c1","name":"shell",
                   "arguments":"{\"command\":\"cat key.pem\"}"}),
        ),
        record(
            6,
            Some(5),
            "item",
            json!({"type":"tool_result","call_id":"c1","status":"done","output":output}),
        ),
        record(
            7,
            Some(6),
            "item",
            json!({"type":"message","text":"It holds a **key**."}),
        ),
        record(8, Some(7), "commit", json!({})),
        record(
            9,
            Some(8),
            "prompt",
            json!({"text": "Thanks\u{1b}]0;title\u{7}"}),
        ),
        record(
            10,
            Some(9),
            "item",
            json!({"type":"message","text":"You're welcome."}),
        ),
        record(11, Some(10), "commit", json!({})),
    ];
    write(workspace, id, &records.concat(), age);
}

fn export(workspace: &Workspace, args: &[&str]) -> Output {
    let mut command = axio_in(workspace, &[&["sessions", "export"][..], args].concat());
    command.env("OPENAI_API_KEY", "synthetic-known-credential-42");
    start(&mut command).wait_with_output().unwrap()
}

#[test]
fn export_writes_the_active_branch_as_markdown_without_internals() {
    let workspace = Workspace::new();
    worked(&workspace, "0193-worked", 60);
    sessions(&workspace);
    let output = export(&workspace, &["0193"]);
    let markdown = ok(&output);
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    assert!(
        markdown.starts_with("# Session 0193-worked\n"),
        "{markdown}"
    );
    let order = [
        "## You",
        "Read the key",
        "## Axio",
        "`shell` `cat key.pem` · done",
        "It holds a **key**.",
        "## You",
        "Thanks",
        "## Axio",
        "You're welcome.",
    ];
    let mut at = 0;
    for part in order {
        let found = markdown[at..].find(part);
        assert!(found.is_some(), "{part:?} after byte {at} in {markdown}");
        at += found.unwrap() + part.len();
    }
    for hidden in [
        "Abandoned",
        "Private",
        "PRIVATE KEY",
        "sk-proj",
        "synthetic-known",
        "\u{1b}",
        "\u{7}",
        "title",
        &here(&workspace),
    ] {
        assert!(!markdown.contains(hidden), "{hidden:?} in {markdown}");
    }
}

#[test]
fn a_full_export_shows_calls_with_credentials_redacted() {
    let workspace = Workspace::new();
    worked(&workspace, "worked", 60);
    let markdown = ok(&export(&workspace, &["--full", "worked"]));
    assert!(
        markdown.contains("{\"command\":\"cat key.pem\"}"),
        "{markdown}"
    );
    assert!(
        markdown.contains(
            "key.pem:\n[redacted private key]\ntoken [redacted] and [redacted]\n```\nfence"
        ),
        "{markdown}"
    );
    // The output's own fence cannot end the block it is shown in.
    assert!(markdown.contains("\n````\nkey.pem:"), "{markdown}");
    for hidden in [
        "PRIVATE KEY-----",
        "b3BlbnNz",
        "sk-proj",
        "synthetic-known",
        "Private",
    ] {
        assert!(!markdown.contains(hidden), "{hidden:?} in {markdown}");
    }
}

#[test]
fn export_chooses_the_latest_session_here_or_refuses() {
    let workspace = Workspace::new();
    refused(
        &export(&workspace, &["--latest"]),
        2,
        "No session in this folder",
    );
    worked(&workspace, "worked", 600);
    sessions(&workspace);
    let latest = ok(&export(&workspace, &["--latest"]));
    assert!(latest.starts_with("# Session new\n"), "{latest}");
    refused(&export(&workspace, &[]), 2, "--latest");
    refused(&export(&workspace, &["worked", "--latest"]), 2, "--latest");
    refused(
        &export(&workspace, &["missing"]),
        2,
        "No session id starts with missing",
    );
    refused(&export(&workspace, &["e"]), 2, "Give more of the id");
}

#[test]
fn export_to_a_file_never_replaces_one() {
    let workspace = Workspace::new();
    worked(&workspace, "worked", 60);
    let shown = ok(&export(&workspace, &["worked"]));
    let output = export(&workspace, &["worked", "--output", "worked.md"]);
    assert_eq!(ok(&output), "");
    assert_eq!(text(&output.stderr), "Wrote worked.md\n");
    assert_eq!(workspace.get("work/worked.md"), shown);

    workspace.put("work/kept.md", "keep me");
    refused(
        &export(&workspace, &["worked", "--output=kept.md"]),
        2,
        "kept.md already exists",
    );
    assert_eq!(workspace.get("work/kept.md"), "keep me");
    refused(
        &export(&workspace, &["worked", "--output", "missing/out.md"]),
        1,
        "Could not write missing/out.md",
    );
    assert!(!workspace.work().join("missing").exists());
}

#[cfg(debug_assertions)]
#[test]
fn session_output_omits_saved_keys_and_custom_endpoint_values() {
    let workspace = Workspace::new();
    workspace.put("work/a", "");
    let stored = "fixture-only-stored-value";
    let configured = "fixture-only-custom-value";
    let store = axio_runtime::credentials::Store::fixture(&workspace.data());
    store.set("opencode-go", stored).unwrap();
    workspace.put("data/user-settings.json", r#"{"endpoints":{"remote":{"base_url":"https://example.test/v1","models":["example"],"key_variable":"AXIO_TEST_CUSTOM_CRED"}}}"#);
    session(
        &workspace,
        "sample",
        &here(&workspace),
        &[prompt(&format!("check {stored} and {configured}"))],
        0,
    );
    for args in [
        &["sessions", "--json"][..],
        &["sessions", "export", "--latest"],
    ] {
        let output = axio_in(&workspace, args)
            .env("AXIO_DEV_AUTH_FIXTURE", "1")
            .env("AXIO_TEST_CUSTOM_CRED", configured)
            .output()
            .unwrap();
        assert!(output.status.success());
        let shown = text(&output.stdout);
        assert!(!shown.contains(stored) && !shown.contains(configured));
        assert!(shown.contains("check [redacted] and [redacted]"));
    }
}
