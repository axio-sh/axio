//! `@` mentions: a keyboard picker over the workspace index, attachment of
//! an exact path or line range, and a read that makes a later edit stale.
//! A highlighted file that was not inserted is not sent.

use std::fs;

use serde_json::json;

use super::super::resume::recorded_output;
use super::super::server::{Reply, Server};
use super::super::{TEXT, Workspace, request_parts};
use super::{AFTER_GUARD, Session, session_log, shows_wrapped};

fn lines() -> String {
    (1..=5)
        .map(|number| format!("line {number:02}\n"))
        .collect()
}

#[test]
fn a_typed_range_sends_those_lines_and_not_other_files() {
    let workspace = Workspace::new();
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions": {"deny": ["read_file:secret/**"]}}"#,
    );
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    workspace.put("work/.gitignore", "skip.txt\n");
    workspace.put("work/skip.txt", "skipped-body\n");
    workspace.put("work/secret/key.txt", "s3cret-value\n");
    workspace.put("work/notes/a.txt", &lines());
    workspace.put("work/notes/b.txt", "only-b\n");
    let server = Server::start(vec![Reply::stream(TEXT), Reply::stream(TEXT)]);
    let mut session = Session::responses(&workspace, &server, &[]);
    session.send(b"@");
    session.until("the file list", |contents| {
        contents.contains("notes/a.txt") && contents.contains("Enter inserts")
    });
    let open = session.contents();
    assert!(!open.contains("secret/key"), "{open}");
    assert!(!open.contains("skip.txt"), "{open}");
    session.send(b"notes/a");
    session.until("the filtered file", |contents| {
        contents.contains("notes/a.txt") && !contents.contains("notes/b.txt")
    });
    // Enter inserts the path. It does not send, so the model has no request.
    session.send(b"\r");
    session.shows("› @notes/a.txt");
    session.send(b":2-4\r");
    session.shows("Hello, world.");
    session.idle();
    let (_, body) = request_parts(&server.request());
    let sent = body.to_string();
    assert!(sent.contains("line 02"), "{sent}");
    assert!(sent.contains("line 04"), "{sent}");
    assert!(!sent.contains("line 01"), "{sent}");
    assert!(!sent.contains("line 05"), "{sent}");
    assert!(!sent.contains("only-b"), "{sent}");
    assert!(!sent.contains("s3cret-value"), "{sent}");
    assert!(!sent.contains("skipped-body"), "{sent}");
    // The next turn still runs: the attached read is part of the history.
    session.send(b"Thanks\r");
    session.until("the next answer", |contents| {
        contents.matches("Hello, world.").count() == 2
    });
    session.idle();
    server.closed();
    let (_, next) = request_parts(&server.request());
    assert_eq!(next.to_string().matches("line 02").count(), 1, "{next}");
    server.closed();
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn an_unselected_name_is_sent_as_text_and_not_read() {
    let workspace = Workspace::new();
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    workspace.put("work/notes/a.txt", "alpha-body\n");
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let mut session = Session::responses(&workspace, &server, &[]);
    session.send(b"@nope");
    session.shows("No matching files");
    // Esc leaves the typed name. Enter then sends it, without a file.
    session.send(b"\x1b\r");
    session.shows("Hello, world.");
    session.idle();
    let (_, body) = request_parts(&server.request());
    let sent = body.to_string();
    assert!(sent.contains("@nope"), "{sent}");
    assert!(!sent.contains("alpha-body"), "{sent}");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn a_declined_read_sends_nothing() {
    let workspace = Workspace::new();
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions": {"ask": ["read_file:notes/a.txt"]}}"#,
    );
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    workspace.put("work/notes/a.txt", "alpha-body\n");
    let server = Server::start(Vec::new());
    let mut session = Session::responses(&workspace, &server, &[]);
    session.type_until(b"@notes/a.txt", "Enter sends");
    session.send(b"\rfollow-up\rstill typing");
    session.shows("Read notes/a.txt");
    // Keys in the guard after a prompt opens go to the draft.
    std::thread::sleep(AFTER_GUARD);
    session.send(b"n");
    shows_wrapped(
        &mut session,
        "Declined reading notes/a.txt. Nothing was sent.",
    );
    session.shows("› @notes/a.txt");
    session.shows("follow-up");
    session.shows("still typing");
    assert!(!session.contents().contains("queued  follow-up"));
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(
        server.finish().is_empty(),
        "a declined read reaches no model"
    );
}

#[test]
fn an_attached_file_is_stale_after_it_changes() {
    let workspace = Workspace::new();
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions": {"allow": ["edit_file"]}}"#,
    );
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    workspace.put("work/notes/a.txt", &lines());
    workspace.put(
        "edit.json",
        &json!({"replies": [
            [{"text": "Noted.\n"}],
            [{"tool_call": {"id": "edit-1", "name": "edit_file", "arguments": {
                "path": "notes/a.txt", "old_text": "line 02", "new_text": "changed"
            }}}],
            [{"text": "Tried.\n"}]
        ]})
        .to_string(),
    );
    let script = workspace.0.join("edit.json");
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"@notes/a.txt", "Enter sends this file");
    session.type_until(b"\r", "Noted.");
    session.idle();
    fs::write(workspace.work().join("notes/a.txt"), "rewritten\n").unwrap();
    session.type_until(b"Change the second line\r", "Tried.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(workspace.get("work/notes/a.txt"), "rewritten\n");
    let output = recorded_output(&session_log(&workspace), "edit-1");
    assert!(output.starts_with("stale: "), "{output}");
}

#[test]
fn branching_after_resume_reattaches_the_current_file_once() {
    let workspace = Workspace::new();
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    workspace.put("work/a.txt", "original-body\n");
    let server = Server::start(vec![Reply::stream(TEXT), Reply::stream(TEXT)]);
    let mut first = Session::responses(&workspace, &server, &[]);
    // The editor can accept input before the workspace index is ready.
    first.type_until(b"look at @a.txt", "Enter sends this file");
    first.type_until(b"\r", "Hello, world.");
    first.idle();
    first.send(b"\x04");
    assert!(first.exit().success());
    let (_, body) = request_parts(&server.request());
    assert_eq!(body.to_string().matches("original-body").count(), 1);
    server.closed();

    workspace.put("work/a.txt", "replacement-body\n");
    let mut session = Session::responses(&workspace, &server, &["--continue"]);
    session.shows("Resumed session");
    let restored = session.contents();
    session.type_until(b"/branch\r", "Branch before which prompt?");
    session.type_until(b"\r", "Branched before");
    session.shows("Enter sends this file");
    session.send(b"\r");
    session.until("the new answer", |contents| {
        contents.matches("Hello, world.").count() == 2
    });
    session.idle();
    let (_, next) = request_parts(&server.request());
    let sent = next.to_string();
    assert!(!sent.contains("original-body"), "{sent}");
    assert_eq!(sent.matches("replacement-body").count(), 1, "{sent}");
    assert!(!restored.contains("original-body"), "{restored}");
    assert!(!sent.contains("Current model:"), "{sent}");
    let log = session_log(&workspace);
    let revised = log.iter().rev().find(|r| r["kind"] == "prompt").unwrap();
    assert_eq!(revised["body"]["model"], "openai:fixture-model");
    server.closed();
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn a_spaced_unicode_path_is_quoted_and_a_large_paste_survives_completion() {
    let workspace = Workspace::new();
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    workspace.put("work/my notes/café plan.md", &lines());
    workspace.put("work/other/café plan.md", "other-body\n");
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let mut session = Session::responses(&workspace, &server, &[]);
    let paste: String = (1..=40).map(|n| format!("pasted row {n}\n")).collect();
    session.send(format!("\x1b[200~{paste}\x1b[201~").as_bytes());
    session.shows("[Pasted text 1 · 40 lines]");
    session.send(b" @my");
    session.until("the spaced file", |contents| {
        contents.contains("my notes/café plan.md") && contents.contains("Tab completes")
    });
    session.send(b"\t");
    session.shows(r#"@"my notes/café plan.md""#);
    session.send(b":2-3\r");
    session.shows("Hello, world.");
    session.idle();
    let (_, body) = request_parts(&server.request());
    let sent = body.to_string();
    assert!(sent.contains("pasted row 1\\n"), "{sent}");
    assert!(sent.contains("pasted row 40\\n"), "{sent}");
    assert!(!sent.contains("[Pasted text"), "{sent}");
    assert!(sent.contains(r#"@\"my notes/café plan.md\":2-3"#), "{sent}");
    assert!(sent.contains("line 02"), "{sent}");
    assert!(sent.contains("line 03"), "{sent}");
    assert!(!sent.contains("line 04"), "{sent}");
    assert!(!sent.contains("other-body"), "{sent}");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn the_picker_follows_files_that_tools_commands_and_undo_create_or_delete() {
    let workspace = Workspace::new();
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions": {"allow": ["write_file", "shell"]}}"#,
    );
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    workspace.put("work/old.txt", "old-body\n");
    workspace.put(
        "change.json",
        &json!({"replies": [
            [
                {"tool_call": {"id": "w1", "name": "write_file", "arguments": {
                    "path": "fresh.txt", "content": "fresh-body\n"
                }}},
                {"tool_call": {"id": "s1", "name": "shell", "arguments": {
                    "command": "rm old.txt"
                }}}
            ],
            [{"text": "Changed.\n"}]
        ]})
        .to_string(),
    );
    let script = workspace.0.join("change.json");
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"@old.txt", "Enter sends this file");
    session.type_until(b"\x03", "Ask Axio");
    session.type_until(b"Change the files\r", "Changed.");
    session.idle();
    assert!(!workspace.work().join("old.txt").exists());
    // The index was built before the turn. A file the tool wrote is listed
    // once the turn ends, and one the command removed is not.
    session.type_until(b"@fresh.txt", "Enter sends this file");
    session.type_until(b"\x03", "Ask Axio");
    session.type_until(b"@old.txt", "No matching files");
    session.type_until(b"\x03", "Ask Axio");
    // Undo removes the file the tool created, and the picker follows.
    session.type_until(b"/undo\r", "Restored");
    assert!(!workspace.work().join("fresh.txt").exists());
    session.type_until(b"@fresh.txt", "No matching files");
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn reopening_the_picker_finds_external_changes_and_keeps_read_rules() {
    let workspace = Workspace::new();
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    workspace.put("work/before.txt", "before");
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions":{"deny":["read_file:hidden/**"]}}"#,
    );
    let server = Server::start(Vec::new());
    let mut session = Session::responses(&workspace, &server, &[]);
    session.type_until(b"@", "before.txt");
    session.send(b"\x1b");
    session.until("the picker to close", |screen| {
        screen.contains("› @") && !screen.contains("Enter inserts")
    });
    session.type_until(b"\x7f", "Ask Axio");
    fs::rename(
        workspace.work().join("before.txt"),
        workspace.work().join("after.txt"),
    )
    .unwrap();
    workspace.put("work/hidden/private.txt", "hidden");
    session.type_until(b"@", "after.txt");
    let list = session.contents();
    assert!(
        !list.contains("before.txt") && !list.contains("private.txt"),
        "{list}"
    );
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(server.finish().is_empty());
}
