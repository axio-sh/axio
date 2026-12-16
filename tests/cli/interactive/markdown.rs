//! Markdown in the interactive session's answers, and applied diffs that
//! fold with a pointer to their details.

use serde_json::json;

use super::super::Workspace;
use super::{AFTER_GUARD, Session, session_log};

/// An answer that uses each kind of block, with a clipboard sequence
/// hidden in it.
const ANSWER: &str = "# Plan\n\n\
The **first** step uses `cargo` and [the guide](https://example.org/guide).\n\n\
- [x] read the notes\n\
- write the \u{1b}]52;c;c2VjcmV0\u{7}summary\n\n\
| Step | Time |\n\
| --- | ---: |\n\
| read | 2 s |\n\n\
```sh\n\
cargo test\n\
```\n\
Done.\n";

#[test]
fn only_visible_web_targets_and_regular_workspace_files_become_links() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let workspace = Workspace::new();
    workspace.put("work/src/notes.md", "hello");
    workspace.put("work/run.sh", "exit 0");
    let root = workspace.work();
    std::fs::set_permissions(root.join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    symlink("src/notes.md", root.join("alias.md")).unwrap();
    let text = "[guide](https://example.org/guide).\nSee src/notes.md:12 and run.sh alias.md ../other.md\n\x1b]8;;https://hidden.example\x07label\x1b]8;;\x07\nComplete.";
    workspace.put(
        "links.json",
        &json!({"replies":[[{"text":text}]]}).to_string(),
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("links.json")));
    session.model.capture = Some(Vec::new());
    session.type_until(b"Explain\r", "Complete.");
    session.idle();
    session.shows("guide (https://example.org/guide).");
    session.shows("src/notes.md:12 and run.sh alias.md ../other.md");
    let bytes = session.model.capture.take().unwrap();
    let raw = String::from_utf8_lossy(&bytes);
    assert!(raw.contains("\x1b]8;;https://example.org/guide\x1b\\"));
    assert!(raw.contains("\x1b]8;;file:///"));
    assert!(raw.contains("/src/notes.md#L12\x1b\\"));
    assert!(!raw.contains("hidden.example"));
    assert_eq!(raw.matches("\x1b]8;;").count(), 4);
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn an_answer_renders_its_markdown_as_it_streams_and_the_log_keeps_the_source() {
    let workspace = Workspace::new();
    // The answer arrives in pieces that split lines and marks.
    let steps: Vec<_> = ANSWER
        .as_bytes()
        .chunks(13)
        .map(|piece| json!({"text": String::from_utf8_lossy(piece)}))
        .collect();
    assert!(ANSWER.is_ascii());
    workspace.put("markdown.json", &json!({"replies": [steps]}).to_string());
    let mut session = Session::start(&workspace, Some(&workspace.0.join("markdown.json")));
    session.type_until(b"Plan it\r", "Done.");
    session.idle();
    let contents = session.contents();
    let answer = &contents[contents.find("› Plan it").unwrap()..];
    let rows: Vec<&str> = answer.lines().map(str::trim_end).collect();
    for row in [
        "Plan",
        "The first step uses `cargo` and the guide (https://example.org/guide).",
        "• [✓] read the notes",
        "• write the summary",
        "Step │ Time",
        "─────┼─────",
        "read │  2 s",
        "```sh",
        "cargo test",
        "```",
        "Done.",
    ] {
        assert!(rows.contains(&row), "{row:?} in\n{answer}");
    }
    for source in ["# Plan", "**first**", "](", "| ---", "c2VjcmV0"] {
        assert!(!answer.contains(source), "{source:?} in\n{answer}");
    }
    session.send(b"\x04");
    assert!(session.exit().success());

    // The session records the answer as the model wrote it.
    let records = session_log(&workspace);
    let item = records
        .iter()
        .find(|record| record["kind"] == "item")
        .expect("the answer");
    let text = item["body"]["text"].as_str().unwrap();
    assert!(text.contains("The **first** step uses `cargo`"), "{text}");
    assert!(text.contains("| --- | ---: |"), "{text}");
}

#[test]
fn an_applied_diff_folds_after_twenty_rows_and_its_details_hold_the_rest() {
    let workspace = Workspace::new();
    let before: String = (1..=60).map(|n| format!("line {n}\n")).collect();
    let after: String = (1..=60)
        .map(|n| match n {
            20..=34 => format!("late {n}\n"),
            n => format!("line {n}\n"),
        })
        .collect();
    workspace.put("work/big.txt", &before);
    let script = json!({"replies": [
        [{"tool_call": {"id": "read-1", "name": "read_file", "arguments": {"path": "big.txt"}}}],
        [{"tool_call": {"id": "write-1", "name": "write_file",
            "arguments": {"path": "big.txt", "content": after}}}],
        [{"text": "Rewrote it.\n"}]
    ]});
    workspace.put("write.json", &script.to_string());
    let mut session = Session::start(&workspace, Some(&workspace.0.join("write.json")));
    session.type_until(b"Rewrite big.txt\r", "Write big.txt");
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"y", "Rewrote it.");
    session.idle();
    assert_eq!(workspace.get("work/big.txt"), after);

    // The row shows 20 rows of the diff, then says what the details hold.
    let contents = session.contents();
    let row = contents
        .find("Wrote big.txt +15 −15")
        .unwrap_or_else(|| panic!("no row in\n{contents}"));
    let shown = &contents[row..contents.rfind("Rewrote it.").unwrap()];
    assert!(shown.contains("21 + late 21"), "{shown}");
    assert!(
        shown.contains("… 16 more lines · Ctrl+O shows the whole diff"),
        "{shown}"
    );
    assert!(!shown.contains("late 22"), "{shown}");

    // Ctrl+O lists the row, and Enter shows the whole diff.
    session.type_until(b"\x0f", "Enter shows its details");
    session.send(b"\r");
    session.until("the whole diff", |contents| {
        contents
            .rfind("Details: Wrote big.txt")
            .is_some_and(|at| contents[at..].contains("34 + late 34"))
    });
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn streaming_tiny_chunks_keeps_a_live_draft_and_records_the_exact_reply() {
    let workspace = Workspace::new();
    let mut steps = vec![json!({"text":"Arrival "}), json!({"pause_ms":400})];
    let body = "界 café ".repeat(48);
    steps.extend(body.chars().map(|c| json!({"text":c.to_string()})));
    steps.push(json!({"text":"finished."}));
    workspace.put("burst.json", &json!({"replies":[steps]}).to_string());
    let mut session = Session::start(&workspace, Some(&workspace.0.join("burst.json")));
    session.type_until(b"go\r", "Arrival");
    session.type_until(b"next draft", "› next draft");
    session.shows("finished.");
    session.idle();
    assert!(session.visible().contains("› next draft"));
    session.type_until(b"\x15", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    let records = session_log(&workspace);
    let reply = records.iter().find(|r| r["kind"] == "item").unwrap();
    assert_eq!(reply["body"]["text"], format!("Arrival {body}finished."));
}

#[test]
fn large_proposal_is_read_only_until_an_explicit_inline_answer() {
    let workspace = Workspace::new();
    let before: String = (1..=70).map(|n| format!("old {n}\n")).collect();
    let after: String = (1..=70)
        .map(|n| match n {
            5..=65 => format!("updated {n}\n"),
            _ => format!("old {n}\n"),
        })
        .collect();
    workspace.put("work/review.txt", &before);
    let script = json!({"replies":[
        [{"tool_call":{"id":"r","name":"read_file","arguments":{"path":"review.txt"}}}],
        [{"tool_call":{"id":"w","name":"write_file","arguments":{"path":"review.txt","content":after}}}],
        [{"text":"Finished review."}]
    ]});
    workspace.put("diff.json", &script.to_string());
    let mut session = Session::launch(
        &workspace,
        Some(&workspace.0.join("diff.json")),
        &[],
        &[("NO_COLOR", "1")],
    );
    session.type_until(b"Change\r", "Write review.txt");
    session.shows("d full diff");
    session.type_until(b"d", "Proposed diff");
    assert_eq!(session.model.mode(1049), Some(true));
    assert_eq!(session.model.mode(1000), Some(true));
    assert_eq!(session.model.mode(1006), Some(true));
    session.type_until(b"\x1b[<65;1;2M", "row 4");
    session.type_until(b"\x1b[<64;1;2M", "row 1 ");
    let first = session.visible();
    assert!(
        first.contains("4   old 4") && first.contains("5 - old 5"),
        "{first}"
    );
    session.resize(40, 12);
    session.type_until(b"ysn\r\x1b[F", "65 + updated 65");
    assert!(session.visible().contains("66   old 66"));
    assert_eq!(workspace.get("work/review.txt"), before);
    session.type_until(b"\x1b[H", "5 - old 5");
    session.type_until(b"q\r", "Review first");
    assert_eq!(session.model.mode(1049), Some(false));
    session.shows("d full diff");
    assert_eq!(workspace.get("work/review.txt"), before);
    session.type_until(b"n", "Finished review.");
    assert_eq!(workspace.get("work/review.txt"), before);
    session.send(b"\x04");
    assert!(session.exit().success());
}
