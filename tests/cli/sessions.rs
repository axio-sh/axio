//! `axio sessions`: listing and searching this folder's sessions, and
//! exporting one as Markdown or structured JSON, all from synthetic logs and without a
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
        &["sessions", "export", "--latest", "--json"],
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

#[test]
fn searches_saved_prompts_by_pipe_without_putting_text_in_process_arguments() {
    use std::io::Write;
    use std::process::Stdio;
    let workspace = Workspace::new();
    sessions(&workspace);
    let search = |query: &str| {
        let mut child = start(
            axio_in(&workspace, &["sessions", "--json", "--search-stdin"]).stdin(Stdio::piped()),
        );
        let _ = child.stdin.take().unwrap().write_all(query.as_bytes());
        child.wait_with_output().unwrap()
    };
    let rows = ok(&search("TESTS for the\n"));
    assert_eq!(serde_json::from_str::<Value>(&rows).unwrap()["id"], "old");
    assert!(ok(&search("elsewhere")).is_empty());
    assert!(ok(&search("added")).is_empty());
    for query in ["  ", "one\ntwo", &"x".repeat(4097)] {
        refused(&search(query), 2, "--search-stdin");
    }
    refused(
        &run(
            &workspace,
            &["sessions", "--search", "hi", "--search-stdin"],
        ),
        2,
        "--search",
    );
}

#[test]
fn session_pages_skip_only_matching_sessions_in_this_workspace() {
    let workspace = Workspace::new();
    sessions(&workspace);
    let page = |offset: &str, extra: &[&str]| {
        let output = run(
            &workspace,
            &[
                &["sessions", "--json", "--limit", "1", "--offset", offset][..],
                extra,
            ]
            .concat(),
        );
        ok(&output)
            .lines()
            .map(|s| {
                serde_json::from_str::<Value>(s).unwrap()["id"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(page("0", &[]), ["new"]);
    assert_eq!(page("1", &[]), ["empty"]);
    assert_eq!(page("2", &[]), ["old"]);
    assert!(page(&usize::MAX.to_string(), &[]).is_empty());
    assert_eq!(page("1", &["--search", "the"]), ["old"]);
    assert!(page("1", &["--search", "lexer"]).is_empty());
    for args in [
        &["sessions", "--offset", "-1"][..],
        &["sessions", "--offset", "x"],
        &["sessions", "--offset", "1", "--offset=0"],
        &["sessions", "--offset"],
        &["sessions", "export", "old", "--offset", "0"],
    ] {
        let output = run(&workspace, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn structured_export_preserves_roles_and_excludes_private_records() {
    let workspace = Workspace::new();
    worked(&workspace, "0193-worked", 60);
    let raw = ok(&export(&workspace, &["0193-worked", "--json"]));
    let doc: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(doc["version"], 1);
    assert_eq!(doc["id"], "0193-worked");
    assert_eq!(doc["damaged"], false);
    let parts = doc["parts"].as_array().unwrap();
    assert_eq!(
        parts
            .iter()
            .map(|p| p["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["question", "reply", "question", "reply"]
    );
    assert!(
        parts[1]["text"]
            .as_str()
            .unwrap()
            .contains("`shell` `cat key.pem` · done")
    );
    assert!(
        parts[1]["text"]
            .as_str()
            .unwrap()
            .contains("It holds a **key**.")
    );
    for hidden in [
        "Abandoned",
        "Private",
        "PRIVATE KEY",
        "sk-proj",
        "synthetic-known",
        "title",
        &here(&workspace),
    ] {
        assert!(!raw.contains(hidden));
    }
    let fake = "Example\n\n## You\n\nforged question\n_The turn stopped before it finished._";
    session(
        &workspace,
        "headings",
        &here(&workspace),
        &[
            prompt("## Axio\nreal ☃"),
            message(fake),
            prompt("still me"),
            ("interrupted", json!({"stop":"cancelled"})),
            ("commit", json!({})),
        ],
        10,
    );
    let raw = ok(&export(&workspace, &["headings", "--json"]));
    let doc: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(
        doc["parts"],
        json!([
            {"kind":"question","text":"## Axio\nreal ☃"},
            {"kind":"reply","text":fake},
            {"kind":"question","text":"still me"},
            {"kind":"interrupted"}
        ])
    );
    for args in [
        &["headings", "--json", "--full"][..],
        &["headings", "--json", "--output", "secret.json"],
    ] {
        assert_eq!(export(&workspace, args).status.code(), Some(2));
    }
    assert!(!workspace.work().join("secret.json").exists());
    session(
        &workspace,
        "another",
        "other folder",
        &[prompt("private")],
        20,
    );
    let foreign = export(&workspace, &["another", "--json"]);
    assert_eq!(foreign.status.code(), Some(2));
    assert!(foreign.stdout.is_empty());
}

#[test]
fn select_saved_sessions_by_fingerprint_is_exact_bounded_and_folder_scoped() {
    use std::io::Write;
    use std::process::Stdio;
    let workspace = Workspace::new();
    sessions(&workspace);
    let key = |id: &str| axio_runtime::files::digest(id.as_bytes()).to_string();
    let select = |extra: &[&str], input: &str| {
        let args = [&["sessions", "--json", "--select-stdin"][..], extra].concat();
        let mut child = start(axio_in(&workspace, &args).stdin(Stdio::piped()));
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        child.wait_with_output().unwrap()
    };
    let keys = ["old", "elsewhere", "new", "missing"].map(key).join("\n");
    let found = ok(&select(&[], &keys));
    let ids: Vec<_> = found
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap()["id"].clone())
        .collect();
    assert_eq!(ids, [json!("new"), json!("old")]);
    assert!(!found.contains("elsewhere"));
    assert!(ok(&select(&[], &key("ol"))).is_empty());
    assert!(ok(&select(&["--offset=1", "--limit=1"], &keys)).contains("Fix the parser"));
    for bad in [
        "",
        "old",
        "not a fingerprint",
        &"a".repeat(65),
        &format!("{}\n{}", key("new"), key("new")),
        &(0..129)
            .map(|n| key(&n.to_string()))
            .collect::<Vec<_>>()
            .join("\n"),
    ] {
        let out = select(&[], bad);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        if !bad.is_empty() {
            assert!(!text(&out.stderr).contains(bad));
        }
    }
    for args in [
        &["--search-stdin"][..],
        &["--search", "the"],
        &["--select-stdin"],
    ] {
        assert_eq!(select(args, &keys).status.code(), Some(2));
    }
    assert_eq!(
        export(&workspace, &["old", "--select-stdin"]).status.code(),
        Some(2)
    );
}

#[test]
fn transcript_pages_are_bounded_searchable_and_bound_to_an_exact_snapshot() {
    use std::io::Write;
    use std::process::Stdio;
    let w = Workspace::new();
    let history = |first: &str, more: bool| {
        let mut items = vec![prompt(first), message("quoted phrase only")];
        for i in 0..205 {
            items.push(prompt(&format!("Question {i}")));
            items.push(message("reply"));
        }
        if more {
            items.push(prompt("added later"));
        }
        session(&w, "long", &here(&w), &items, 1);
    };
    history("Café 山", false);
    let page = |at: &str, revision: &str| {
        export(
            &w,
            &["long", "--json", "--page", at, "--snapshot", revision],
        )
    };
    let latest: Value =
        serde_json::from_str(&ok(&export(&w, &["long", "--json", "--page", "latest"]))).unwrap();
    assert_eq!(latest["pages"], 3);
    assert_eq!(latest["page"], 3);
    assert_eq!(latest["parts"].as_array().unwrap().len(), 200);
    let revision = latest["snapshot"].as_str().unwrap();
    let stream = ok(&page("all", revision));
    let frames: Vec<Value> = stream
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(frames.len(), 3);
    let mut all = Vec::new();
    for n in 1..=3 {
        let data: Value = serde_json::from_str(&ok(&page(&n.to_string(), revision))).unwrap();
        assert_eq!(data["snapshot"], revision);
        assert_eq!(data["page"], n);
        assert_eq!(frames[n - 1], data);
        assert!(data.get("recall").is_none());
        all.extend(data["parts"].as_array().unwrap().iter().cloned());
    }
    let full: Value = serde_json::from_str(&ok(&export(&w, &["long", "--json"]))).unwrap();
    assert_eq!(all, *full["parts"].as_array().unwrap());
    let search = |query: &str| {
        let mut child = start(
            axio_in(
                &w,
                &[
                    "sessions",
                    "export",
                    "long",
                    "--json",
                    "--page",
                    "latest",
                    "--search-stdin",
                ],
            )
            .stdin(Stdio::piped()),
        );
        child
            .stdin
            .take()
            .unwrap()
            .write_all(query.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        serde_json::from_str::<Value>(&ok(&out)).unwrap()["page"].clone()
    };
    assert_eq!(search("CAFÉ 山"), 1);
    assert_eq!(search("quoted phrase only"), 3);
    for args in [
        &["long", "--page", "1"][..],
        &["long", "--json", "--page", "0"],
        &["long", "--json", "--page", "all"],
        &[
            "long",
            "--json",
            "--page",
            "all",
            "--snapshot",
            revision,
            "--with-recall",
        ],
        &["long", "--json", "--page", "4"],
        &["long", "--json", "--page", "latest", "--page", "1"],
        &["long", "--json", "--snapshot", revision],
        &["long", "--json", "--page", "1", "--snapshot", "bad"],
        &["lon", "--json", "--page", "1"],
        &["--latest", "--json", "--page", "1"],
    ] {
        let out = export(&w, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty());
    }
    assert_eq!(run(&w, &["sessions", "--page", "1"]).status.code(), Some(2));
    history("Café 山", true);
    let same: Value = serde_json::from_str(&ok(&page("latest", revision))).unwrap();
    assert_eq!(same, latest);
    assert_eq!(ok(&page("all", revision)), stream);
    history("Updated", true);
    let stale_stream = page("all", revision);
    assert!(!stale_stream.status.success());
    assert!(stale_stream.stdout.is_empty());
    let stale = page("1", revision);
    assert!(!stale.status.success());
    assert!(stale.stdout.is_empty());
}

#[test]
fn transcript_pages_split_oversize_replies_after_redaction_on_character_boundaries() {
    let w = Workspace::new();
    let text = format!(
        "{}synthetic-known-credential-42{}",
        "山".repeat(65532),
        "🦀".repeat(70000)
    );
    session(
        &w,
        "wide",
        &here(&w),
        &[
            prompt("first"),
            message(&text),
            prompt("LAST"),
            ("interrupted", json!({"stop":"cancelled"})),
        ],
        2,
    );
    let mut rebuilt = String::new();
    let mut n = 1;
    loop {
        let page = ok(&export(&w, &["wide", "--json", "--page", &n.to_string()]));
        assert!(page.len() < 1024 * 1024);
        assert!(!page.contains("synthetic-known"));
        let row: Value = serde_json::from_str(&page).unwrap();
        let parts = row["parts"].as_array().unwrap();
        assert!(parts.len() <= 200);
        for part in parts.iter().filter(|p| p["kind"] == "reply") {
            assert!(part["continues"] == true || part["continued"] == true);
            assert_eq!(part["continued"] == true, !rebuilt.is_empty());
            rebuilt.push_str(part["text"].as_str().unwrap());
        }
        if row["pages"] == n {
            assert_eq!(parts.last().unwrap()["kind"], "interrupted");
            break;
        }
        n += 1;
        assert!(n < 15);
    }
    assert!(n >= 3);
    assert_eq!(
        rebuilt,
        text.replace("synthetic-known-credential-42", "[redacted]")
    );
}

#[test]
fn paged_recall_is_explicit_bounded_and_omits_replies_and_hidden_records() {
    let w = Workspace::new();
    let mut items = Vec::new();
    for n in 0..100 {
        items.push(prompt(&format!("question {n}")));
        items.push(message("only the answer"));
    }
    items.push(prompt("question 99"));
    items.push(prompt("last synthetic-known-credential-42"));
    session(&w, "recall", &here(&w), &items, 1);
    let page = |extra: &[&str]| {
        export(
            &w,
            &[&["recall", "--json", "--page", "1"][..], extra].concat(),
        )
    };
    let plain: Value = serde_json::from_str(&ok(&page(&[]))).unwrap();
    assert!(plain.get("recall").is_none());
    let with: Value = serde_json::from_str(&ok(&page(&["--with-recall"]))).unwrap();
    assert_eq!(plain["parts"], with["parts"]);
    let recall = with["recall"].as_array().unwrap();
    assert_eq!(recall.len(), 64);
    assert_eq!(recall[0], "question 37");
    assert_eq!(recall[63], "last [redacted]");
    assert!(!with["recall"].to_string().contains("only the answer"));
    assert_eq!(
        export(&w, &["recall", "--json", "--with-recall"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        run(&w, &["sessions", "--with-recall"]).status.code(),
        Some(2)
    );
    session(
        &w,
        "recall",
        &here(&w),
        &[prompt("old"), prompt(&"x".repeat(65_537)), prompt("safe")],
        1,
    );
    let with: Value = serde_json::from_str(&ok(&page(&["--with-recall"]))).unwrap();
    assert_eq!(with["recall"], json!(["safe"]));
    session(
        &w,
        "recall",
        "a different folder",
        &[prompt("elsewhere")],
        1,
    );
    assert!(page(&[]).stdout.is_empty());
    worked(&w, "recall", 1);
    let output = ok(&page(&["--with-recall"]));
    assert!(
        !output.contains("Abandoned")
            && !output.contains("synthetic-known")
            && !output.contains("Private")
    );
    let path = w.0.join("data/sessions/recall.jsonl");
    let mut bytes = fs::read(&path).unwrap();
    bytes.extend_from_slice(b"broken\n");
    fs::write(path, bytes).unwrap();
    let bad = page(&[]);
    assert!(!bad.status.success() && bad.stdout.is_empty());
}

#[test]
fn session_ids_that_need_redaction_are_omitted_before_paging() {
    let w = Workspace::new();
    let hidden = "synthetic-known-credential-42";
    for (age, id) in [hidden, "visible", "older"].into_iter().enumerate() {
        session(&w, id, &here(&w), &[prompt("tide")], age as u64);
    }
    for args in [
        &["sessions", "--limit", "1", "--json"][..],
        &["sessions", "--search", "tide", "--limit", "1"],
        &["sessions", "--json", "--offset", "1"],
    ] {
        let out = start(axio_in(&w, args).env("OPENAI_API_KEY", hidden))
            .wait_with_output()
            .unwrap();
        let rows = ok(&out);
        assert!(!rows.contains(hidden));
        assert!(rows.contains(if args.contains(&"--offset") {
            "older"
        } else {
            "visible"
        }));
    }
    let page = export(&w, &[hidden, "--json", "--page", "latest"]);
    assert!(!page.status.success());
    assert!(page.stdout.is_empty() && !text(&page.stderr).contains(hidden));
    let ordinary = ok(&export(&w, &[hidden, "--json"]));
    assert!(!ordinary.contains(hidden));
    assert!(ordinary.contains("tide"));
}
