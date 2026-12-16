//! `/undo`, durable byte-exact prior bytes, hash checks, conflict choices
//! (`r`, `d`, `Esc`), untracked command changes and resume file summaries
//! in the interactive session.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use serde_json::{Value, json};

use super::super::Workspace;
use super::{Session, shows_wrapped};

fn script_file(workspace: &Workspace, name: &str, replies: Value) -> std::path::PathBuf {
    workspace.put(name, &json!({ "replies": replies }).to_string());
    workspace.0.join(name)
}

fn read_call(id: &str, path: &str) -> Value {
    json!({"tool_call": {"id": id, "name": "read_file", "arguments": {"path": path}}})
}

fn edit_call(id: &str, path: &str, old: &str, new: &str) -> Value {
    json!({"tool_call": {"id": id, "name": "edit_file", "arguments": {
        "path": path, "old_text": old, "new_text": new
    }}})
}

fn write_call(id: &str, path: &str, content: &str) -> Value {
    json!({"tool_call": {"id": id, "name": "write_file", "arguments": {
        "path": path, "content": content
    }}})
}

fn shell_call(id: &str, command: &str) -> Value {
    json!({"tool_call": {"id": id, "name": "shell", "arguments": {"command": command}}})
}

#[test]
fn review_navigates_files_and_hunks_without_rerunning_changes() {
    let workspace = Workspace::new();
    workspace.put("work/a.txt", "one\ntwo\n");
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions":{"allow":["edit_file","write_file"]}}"#,
    );
    let script = script_file(
        &workspace,
        "review.json",
        json!([
            [read_call("r", "a.txt")],
            [edit_call("e1", "a.txt", "one", "ONE")],
            [write_call("w", "b.txt", "created\n")],
            [edit_call("e2", "a.txt", "two", "TWO")],
            [edit_call("bad", "a.txt", "absent", "never")],
            [{"text":"Finished edits.\n"}],
        ]),
    );
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"/layout review\r", "Layout set to review");
    session.type_until(b"Change\r", "Finished edits.");
    session.idle();
    workspace.put("work/a.txt", "later\n");
    session.type_until(b"my draft\x1bOR", "AXIO / review");
    session.shows("file 1/2 · hunk 1/2");
    session.shows("+ TWO");
    session.type_until(b"n", "hunk 2/2");
    session.shows("+ ONE");
    session.type_until(b"\x1b[C", "file 2/2 · hunk 1/1");
    session.shows("+ created");
    session.type_until(b"\x1b[D", "file 1/2 · hunk 1/2");
    session.type_until(b"n", "hunk 2/2");
    session.type_until(b"p", "hunk 1/2");
    session.type_until(b"q", "my draft");
    assert_eq!(workspace.get("work/a.txt"), "later\n");
    session.send(b"\x15\x04");
    assert!(session.exit().success());
}

#[test]
fn undo_restores_edited_and_created_files_byte_exact_and_sequentially() {
    let workspace = Workspace::new();
    let original_a = b"\xef\xbb\xbfone\r\ntwo\r\n";
    fs::write(workspace.work().join("a.txt"), original_a).unwrap();
    fs::set_permissions(
        workspace.work().join("a.txt"),
        fs::Permissions::from_mode(0o751),
    )
    .unwrap();
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions": {"allow": ["edit_file", "write_file"]}}"#,
    );

    let script = script_file(
        &workspace,
        "seq.json",
        json!([
            [read_call("r1", "a.txt")],
            [
                edit_call("e1", "a.txt", "one", "ONE"),
                write_call("w1", "c.txt", "created\n"),
            ],
            [{"text": "Turn 1 done.\n"}],
            [edit_call("e2", "a.txt", "two", "TWO")],
            [{"text": "Turn 2 done.\n"}],
        ]),
    );

    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"First\r", "Turn 1 done.");
    session.idle();
    session.type_until(b"Second\r", "Turn 2 done.");
    session.idle();
    assert_eq!(
        fs::read(workspace.work().join("a.txt")).unwrap(),
        b"\xef\xbb\xbfONE\r\nTWO\r\n"
    );
    assert_eq!(workspace.get("work/c.txt"), "created\n");

    // A later edit to a.txt blocks this entire earlier change set.
    session.type_until(b"/undo 2\r", "A newer change set also touched a.txt");
    assert_eq!(workspace.get("work/c.txt"), "created\n");

    // First /undo reverts Turn 2 only.
    session.type_until(b"/undo\r", "Restored");
    shows_wrapped(&mut session, "a.txt");
    assert_eq!(
        fs::read(workspace.work().join("a.txt")).unwrap(),
        b"\xef\xbb\xbfONE\r\ntwo\r\n"
    );
    assert_eq!(workspace.get("work/c.txt"), "created\n");

    // Second /undo reverts Turn 1: restores original BOM+CRLF bytes and permissions, removes c.txt.
    session.send(b"/undo\r");
    session.until("second undo", |contents| {
        contents.matches("Restored").count() >= 2 && contents.contains("c.txt")
    });
    assert_eq!(
        fs::read(workspace.work().join("a.txt")).unwrap(),
        original_a
    );
    assert_eq!(
        fs::metadata(workspace.work().join("a.txt"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o751
    );
    assert!(!workspace.work().join("c.txt").exists());

    // Third /undo has nothing left.
    session.type_until(b"/undo\r", "Nothing to undo.");
    session.send(b"\x04");
    assert!(session.exit().success());
}

/// Interaction scenario 14 & SEC-026 statements 1 and 2:
/// Axio edits `a.txt` and `b.txt`, the user edits `b.txt`, then `/undo`
/// changes nothing until the user chooses (`d` shows the difference, `Esc`
/// cancels, `r` restores only `a.txt` byte for byte).
#[test]
fn undo_refuses_to_overwrite_a_manual_edit_and_r_restores_only_the_other_file() {
    let workspace = Workspace::new();
    let original_a = b"alpha\r\n";
    workspace.put("work/b.txt", "beta\n");
    fs::write(workspace.work().join("a.txt"), original_a).unwrap();
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions": {"allow": ["edit_file"]}}"#,
    );

    let script = script_file(
        &workspace,
        "conflict.json",
        json!([
            [read_call("r1", "a.txt"), read_call("r2", "b.txt")],
            [
                edit_call("e1", "a.txt", "alpha", "ALPHA"),
                edit_call("e2", "b.txt", "beta", "BETA"),
            ],
            [{"text": "Both edited.\n"}],
        ]),
    );

    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Edit both\r", "Both edited.");
    session.idle();
    assert_eq!(
        fs::read(workspace.work().join("a.txt")).unwrap(),
        b"ALPHA\r\n"
    );
    assert_eq!(workspace.get("work/b.txt"), "BETA\n");

    // Manual edit to b.txt outside Axio.
    workspace.put("work/b.txt", "BETA manual\n");

    // /undo alone changes nothing and offers r / d / Esc.
    session.send(b"/undo\r");
    shows_wrapped(
        &mut session,
        "Kept b.txt: changed since Axio edited it. Nothing was restored.",
    );
    shows_wrapped(
        &mut session,
        "r restores the other 1 file · d shows the difference · Esc cancels",
    );
    assert_eq!(
        fs::read(workspace.work().join("a.txt")).unwrap(),
        b"ALPHA\r\n"
    );
    assert_eq!(workspace.get("work/b.txt"), "BETA manual\n");

    // `d` shows the difference without restoring anything.
    session.send(b"d");
    session.shows("-BETA");
    session.shows("+BETA manual");
    assert_eq!(
        fs::read(workspace.work().join("a.txt")).unwrap(),
        b"ALPHA\r\n"
    );
    assert_eq!(workspace.get("work/b.txt"), "BETA manual\n");

    // Esc cancels without restoring anything.
    session.type_until(b"\x1b", "Undo cancelled.");
    assert_eq!(
        fs::read(workspace.work().join("a.txt")).unwrap(),
        b"ALPHA\r\n"
    );
    assert_eq!(workspace.get("work/b.txt"), "BETA manual\n");

    // Running /undo again and pressing `r` restores only a.txt byte for byte.
    session.send(b"/undo\r");
    session.until("conflict prompt again", |contents| {
        contents.matches("r restores the other 1 file").count() >= 1
    });
    session.type_until(b"r", "Restored 1 file");
    assert_eq!(
        fs::read(workspace.work().join("a.txt")).unwrap(),
        original_a
    );
    assert_eq!(workspace.get("work/b.txt"), "BETA manual\n");

    // Once the manual change is removed, the remaining edit can be retried.
    workspace.put("work/b.txt", "BETA\n");
    session.send(b"/undo\r");
    session.until("the second restore", |contents| {
        contents.matches("Restored 1 file").count() == 2 || contents.contains("Nothing to undo")
    });
    assert_eq!(workspace.get("work/b.txt"), "beta\n");

    session.send(b"\x04");
    assert!(session.exit().success());
}

/// SEC-026 statement 3: a file changed by a shell command is listed as
/// untracked and never restored automatically.
#[test]
fn undo_lists_files_changed_by_commands_as_untracked_and_never_restores_them() {
    let workspace = Workspace::new();
    workspace.put("work/a.txt", "before\n");
    workspace.put("work/other.txt", "orig\n");
    workspace.put(
        "cmd1.sh",
        "printf 'cmd\\n' > cmd.txt\nprintf 'mut!\\n' > other.txt\n",
    );
    workspace.put("cmd2.sh", "printf 'only\\n' > only_cmd.txt\n");
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions": {"allow": ["edit_file", "shell"]}}"#,
    );

    let script = script_file(
        &workspace,
        "cmd.json",
        json!([
            [read_call("r1", "a.txt")],
            [
                edit_call("e1", "a.txt", "before", "after"),
                shell_call("s1", "sh ../cmd1.sh"),
            ],
            [{"text": "Done 1.\n"}],
            [shell_call("s2", "sh ../cmd2.sh")],
            [{"text": "Done 2.\n"}],
        ]),
    );

    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Run turn 1\r", "Done 1.");
    session.idle();
    assert_eq!(workspace.get("work/a.txt"), "after\n");
    assert_eq!(workspace.get("work/cmd.txt"), "cmd\n");
    assert_eq!(workspace.get("work/other.txt"), "mut!\n");

    session.type_until(b"/undo\r", "Restored");
    shows_wrapped(&mut session, "Untracked");
    shows_wrapped(&mut session, "cmd.txt");
    shows_wrapped(&mut session, "other.txt");
    assert_eq!(workspace.get("work/a.txt"), "before\n");
    assert_eq!(workspace.get("work/cmd.txt"), "cmd\n");
    assert_eq!(workspace.get("work/other.txt"), "mut!\n");

    // A turn with only command changes reports them as untracked and restores nothing.
    session.type_until(b"Run turn 2\r", "Done 2.");
    session.idle();
    session.type_until(b"/undo\r", "only_cmd.txt");
    shows_wrapped(&mut session, "Untracked");
    assert_eq!(workspace.get("work/only_cmd.txt"), "only\n");

    session.type_until(b"/undo 1\r", "Review change set 1");
    session.shows("Untracked command change: only_cmd.txt");
    session.shows("Nothing to restore");
    session.type_until(b"rd\x1b", "Undo cancelled.");
    assert_eq!(workspace.get("work/only_cmd.txt"), "only\n");
    session.send(b"\x04");
    assert!(session.exit().success());
}

/// Durable prior bytes survive exit and resume, and resume summarises both
/// intact Axio edits, external edits and untracked command changes.
#[test]
fn undo_survives_resume_and_resume_summarises_changed_and_externally_edited_files() {
    let workspace = Workspace::new();
    workspace.put("work/a.txt", "a0\n");
    workspace.put("work/b.txt", "b0\n");
    workspace.put("cmd.sh", "printf 'from shell\\n' > cmd.txt\n");
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions": {"allow": ["edit_file", "shell"]}}"#,
    );

    let script = script_file(
        &workspace,
        "resume-undo.json",
        json!([
            [read_call("r1", "a.txt"), read_call("r2", "b.txt")],
            [
                edit_call("e1", "a.txt", "a0", "a1"),
                edit_call("e2", "b.txt", "b0", "b1"),
                shell_call("s1", "sh ../cmd.sh"),
            ],
            [{"text": "Updated.\n"}],
        ]),
    );

    let mut first = Session::start(&workspace, Some(&script));
    first.type_until(b"Update files\r", "Updated.");
    first.idle();
    first.send(b"\x04");
    assert!(first.exit().success());

    // Edit b.txt outside Axio before resuming.
    workspace.put("work/b.txt", "b_outside\n");

    let mut resumed = Session::launch(&workspace, Some(&script), &["--continue"], &[]);
    resumed.shows("Resumed session");
    shows_wrapped(&mut resumed, "Changed in this session: a.txt");
    shows_wrapped(&mut resumed, "Changed outside Axio: b.txt");
    shows_wrapped(&mut resumed, "Changed by commands (untracked): cmd.txt");

    // Immediately run /undo in the resumed session (before any new prompt).
    resumed.send(b"/undo\r");
    shows_wrapped(
        &mut resumed,
        "Kept b.txt: changed since Axio edited it. Nothing was restored.",
    );
    resumed.type_until(b"r", "Restored 1 file");
    assert_eq!(workspace.get("work/a.txt"), "a0\n");
    assert_eq!(workspace.get("work/b.txt"), "b_outside\n");
    assert_eq!(workspace.get("work/cmd.txt"), "from shell\n");

    resumed.send(b"\x04");
    assert!(resumed.exit().success());
}

/// Completed atomic edits in a turn stopped by Ctrl+C stay undoable.
#[test]
fn undo_reverts_completed_edit_from_an_interrupted_turn() {
    let workspace = Workspace::new();
    workspace.put("work/a.txt", "before\n");
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions": {"allow": ["edit_file", "shell"]}}"#,
    );

    let script = script_file(
        &workspace,
        "interrupt-undo.json",
        json!([
            [read_call("r1", "a.txt")],
            [
                edit_call("e1", "a.txt", "before", "after"),
                shell_call("s1", "sleep 30"),
            ],
            [{"text": "Unreachable.\n"}],
        ]),
    );

    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Edit and sleep\r", "Running sleep 30");
    assert_eq!(workspace.get("work/a.txt"), "after\n");
    session.type_until(b"\x03", "Stopped.");
    session.idle();

    session.type_until(b"/undo\r", "Restored");
    assert_eq!(workspace.get("work/a.txt"), "before\n");
    session.send(b"\x04");
    assert!(session.exit().success());
}

/// When every file in the latest change set was edited outside Axio, `r` is
/// not offered, `d` shows the difference and `Esc` leaves everything intact.
#[test]
fn undo_with_no_clean_files_offers_diff_and_cancel_only() {
    let workspace = Workspace::new();
    workspace.put("work/only.txt", "before\n");
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions": {"allow": ["edit_file"]}}"#,
    );

    let script = script_file(
        &workspace,
        "all-conflict.json",
        json!([
            [read_call("r1", "only.txt")],
            [edit_call("e1", "only.txt", "before", "axio")],
            [{"text": "Edited.\n"}],
        ]),
    );

    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Edit\r", "Edited.");
    session.idle();
    workspace.put("work/only.txt", "manual\n");

    session.send(b"/undo\r");
    shows_wrapped(
        &mut session,
        "Kept only.txt: changed since Axio edited it. Nothing was restored.",
    );
    shows_wrapped(&mut session, "d shows the difference · Esc cancels");
    assert!(!session.contents().contains("r restores"));
    // Pressing `r` does nothing when no clean files exist.
    session.send(b"r");
    session.send(b"d");
    session.shows("-axio");
    session.shows("+manual");
    session.type_until(b"\x1b", "Undo cancelled.");
    assert_eq!(workspace.get("work/only.txt"), "manual\n");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn numbered_undo_reviews_an_earlier_change_and_keeps_the_latest_for_retry() {
    let workspace = Workspace::new();
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions":{"allow":["write_file"]}}"#,
    );
    let script = script_file(
        &workspace,
        "numbered.json",
        json!([
            [write_call("a","a.txt","first\n")], [{"text":"First done.\n"}],
            [write_call("b","b.txt","second\n")], [{"text":"Second done.\n"}],
        ]),
    );
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"First\r", "First done.");
    session.idle();
    session.type_until(b"Second\r", "Second done.");
    session.idle();
    workspace.put("work/b.txt", "manual\n");
    session.type_until(b"/undo\r", "Kept b.txt");
    session.type_until(b"\x1b", "Undo cancelled.");
    session.type_until(b"/undo 2\r", "Review change set 2");
    session.shows("a.txt");
    session.shows("Remove created files: a.txt");
    session.shows("r confirms");
    assert_eq!(workspace.get("work/a.txt"), "first\n");
    session.type_until(b"r", "Restored 1 file");
    assert!(!workspace.work().join("a.txt").exists());
    assert_eq!(workspace.get("work/b.txt"), "manual\n");
    session.send(b"\x04");
    assert!(session.exit().success());

    workspace.put("work/b.txt", "second\n");
    let mut resumed = Session::launch(&workspace, Some(&script), &["--continue"], &[]);
    resumed.type_until(b"/undo 2\r", "Only 1 change set");
    assert_eq!(workspace.get("work/b.txt"), "second\n");
    resumed.type_until(b"/undo\r", "Restored 1 file");
    assert!(!workspace.work().join("b.txt").exists());
    resumed.send(b"\x04");
    assert!(resumed.exit().success());
}

#[test]
fn numbered_undo_can_be_cancelled_and_rechecks_files_after_review() {
    let workspace = Workspace::new();
    workspace.put("work/a.txt", "before\n");
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions":{"allow":["edit_file"]}}"#,
    );
    let script = script_file(
        &workspace,
        "review.json",
        json!([
            [read_call("read", "a.txt")], [edit_call("edit","a.txt","before","after")],
            [{"text":"Edit done.\n"}],
        ]),
    );
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Edit\r", "Edit done.");
    session.idle();
    session.type_until(b"/undo 1\r", "Restore previous contents: a.txt");
    session.type_until(b"\x1b", "Undo cancelled.");
    assert_eq!(workspace.get("work/a.txt"), "after\n");
    session.type_until(b"/undo 1\r", "Restore previous contents: a.txt");
    workspace.put("work/a.txt", "manual\n");
    session.type_until(b"r", "Nothing was restored");
    shows_wrapped(&mut session, "Repeat the same undo command to retry.");
    assert_eq!(workspace.get("work/a.txt"), "manual\n");
    workspace.put("work/a.txt", "after\n");
    session.type_until(b"/undo 1\r", "r confirms");
    session.type_until(b"r", "Restored 1 file");
    assert_eq!(workspace.get("work/a.txt"), "before\n");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn numbered_undo_scrolls_to_the_last_path_and_cancels_without_writing() {
    let workspace = Workspace::new();
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions":{"allow":["write_file"]}}"#,
    );
    let calls: Vec<_> = (1..=12)
        .map(|i| write_call(&format!("w{i}"), &format!("file-{i:02}.txt"), "keep\n"))
        .collect();
    let script = script_file(
        &workspace,
        "many.json",
        json!([calls,[{"text":"All files created.\n"}]]),
    );
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Create files\r", "All files created.");
    session.idle();
    session.resize(40, 16);
    session.type_until(b"/undo 1\r", "Review change set 1");
    session.shows("Remove created files: file-01.txt");
    session.type_until(b"\x1b[F", "Remove created files: file-12.txt");
    session.shows("r confirms 12");
    session.resize(40, 4);
    session.shows("Esc · enlarge to review");
    session.resize(40, 16);
    session.shows("r confirms 12");
    session.type_until(b"\x1b[H", "Remove created files: file-01.txt");
    session.type_until(b"\x1b", "Undo cancelled.");
    for i in 1..=12 {
        assert_eq!(workspace.get(&format!("work/file-{i:02}.txt")), "keep\n");
    }
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn undo_keeps_a_newer_command_overlap_live_and_after_resume() {
    let workspace = Workspace::new();
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions":{"allow":["write_file","shell"]}}"#,
    );
    workspace.put("rewrite.sh", "printf 'shell' > a.txt\n");
    let script = script_file(
        &workspace,
        "mixed.json",
        json!([
            [write_call("w1","a.txt","first")],
            [{"text":"First done."}],
            [write_call("w2","b.txt","second"), shell_call("s","sh ../rewrite.sh")],
            [{"text":"Second done."}],
        ]),
    );
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"First\r", "First done.");
    session.idle();
    session.type_until(b"Second\r", "Second done.");
    session.idle();
    assert_eq!(workspace.get("work/a.txt"), "shell");
    session.type_until(b"/undo\r", "Restored 1 file");
    assert!(!workspace.work().join("b.txt").exists());
    // Even matching bytes cannot prove an older write is still the latest.
    workspace.put("work/a.txt", "first");
    for resume in [false, true] {
        if resume {
            session = Session::launch(&workspace, Some(&script), &["--continue"], &[]);
        }
        session.type_until(b"/undo 2\r", "A newer change set also touched a.txt");
        session.type_until(b"/undo\r", "Use /undo 2");
        assert_eq!(workspace.get("work/a.txt"), "first");
        session.send(b"\x04");
        assert!(session.exit().success());
    }
}

#[test]
fn undo_list_browses_without_writing_and_opens_the_selected_review() {
    let workspace = Workspace::new();
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions":{"allow":["write_file"]}}"#,
    );
    let script = script_file(
        &workspace,
        "browse.json",
        json!([
            [write_call("one","first.txt","one")], [{"text":"First done."}],
            [write_call("two","second.txt","two")], [{"text":"Second done."}],
        ]),
    );
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"First\r", "First done.");
    session.idle();
    session.type_until(b"Second\r", "Second done.");
    session.idle();
    // Accepting a partial menu match must never perform an immediate restore.
    session.type_until(b"/und\r", "Change sets · newest first");
    session.type_until(b"\x1b", "Undo cancelled.");
    assert_eq!(workspace.get("work/second.txt"), "two");
    session.type_until(b"/undo list\r", "Change sets · newest first");
    session.shows("› 1  second.txt");
    session.shows("2  first.txt");
    session.type_until(b"r\x1b[B", "› 2  first.txt");
    session.type_until(b"\r", "Review change set 2");
    session.shows("Remove created files: first.txt");
    assert_eq!(workspace.get("work/first.txt"), "one");
    assert_eq!(workspace.get("work/second.txt"), "two");
    session.type_until(b"r", "Restored 1 file");
    assert!(!workspace.work().join("first.txt").exists());
    session.send(b"\x04");
    assert!(session.exit().success());
    let mut resumed = Session::launch(&workspace, Some(&script), &["--continue"], &[]);
    resumed.type_until(b"/undo list\r", "› 1  second.txt");
    resumed.type_until(b"\x1b", "Undo cancelled.");
    assert_eq!(workspace.get("work/second.txt"), "two");
    resumed.send(b"\x04");
    assert!(resumed.exit().success());
}

#[test]
fn monochrome_review_keeps_removal_count_and_returns_the_cursor_to_the_editor() {
    let workspace = Workspace::new();
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions":{"allow":["write_file"]}}"#,
    );
    let script = script_file(
        &workspace,
        "colourless.json",
        json!([
            [write_call("a","a.txt","a"), write_call("b","b.txt","b"), write_call("c","c.txt","c")],
            [{"text":"First done."}],
            [write_call("d","d.txt","d")], [{"text":"Second done."}],
        ]),
    );
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"First\r", "First done.");
    session.idle();
    session.type_until(b"Second\r", "Second done.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    workspace.put("work/a.txt", "manual");

    for cols in [40, 80, 120, 220] {
        let mut session = Session::launch(
            &workspace,
            Some(&script),
            &["--continue"],
            &[("NO_COLOR", "1")],
        );
        session.resize(cols, 8);
        session.type_until(b"/undo list\r", "› 1  d.txt");
        session.type_until(b"\x1b[B", "› 2  a.txt +2");
        let screen = session.screen.screen();
        assert!(screen.hide_cursor());
        let row = screen
            .rows(0, cols)
            .position(|line| line.contains("› 2  a.txt"))
            .unwrap() as u16;
        let cell = screen.cell(row, 0).unwrap();
        assert!(cell.inverse());
        assert_eq!(cell.fgcolor(), vt100::Color::Default);
        assert_eq!(cell.bgcolor(), vt100::Color::Default);
        session.type_until(b"\r", "r confirms 2");
        assert!(session.screen.screen().hide_cursor());
        assert!(
            session.visible().contains("remove 2"),
            "{}",
            session.visible()
        );
        session.type_until(b"\x1b[F", "Remove created files: c.txt");
        assert!(session.visible().contains("remove 2"));
        session.type_until(b"\x1b", "Undo cancelled.");
        session.type_until(b"draft", "› draft");
        let screen = session.screen.screen();
        assert!(!screen.hide_cursor());
        let (row, col) = screen.cursor_position();
        assert!(
            screen
                .rows(0, cols)
                .nth(usize::from(row))
                .unwrap()
                .starts_with("› draft")
        );
        assert_eq!(col, 7);
        session.send(b"\x03\x04");
        assert!(session.exit().success());
    }
    assert_eq!(workspace.get("work/a.txt"), "manual");
    assert_eq!(workspace.get("work/b.txt"), "b");
    assert_eq!(workspace.get("work/c.txt"), "c");
}

#[test]
fn strict_partial_edits_remain_reviewable_on_interactive_resume() {
    use super::super::{ask, events, fixture, result, resume};

    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "a draft\n");
    let output = ask(
        &workspace,
        Some(&fixture("task.json")),
        &["--strict", "--json", "--allow", "edit_file", "Finish"],
    );
    assert_eq!(output.status.code(), Some(1));
    let rows = events(&output);
    let id = result(&rows)["session"].as_str().unwrap();
    let before = resume::records(&workspace, id);
    let mut session = Session::launch(
        &workspace,
        Some(&fixture("answer.json")),
        &["--continue"],
        &[],
    );
    session.type_until(b"/undo list\r", "Change sets");
    session.type_until(b"\r", "Restore previous contents: notes.txt");
    assert_eq!(workspace.get("work/notes.txt"), "a final\n");
    session.type_until(b"r", "Restored 1 file");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
    let after = resume::records(&workspace, id);
    assert!(after.starts_with(&before));
    assert!(after.len() > before.len());
}
