use std::time::Duration;

use axio_runtime::files::{Digest, Preview};

use super::*;

fn call(name: &str, arguments: &str) -> Call {
    Call::new("call-1", name, arguments)
}

fn preview(added: usize, removed: usize, existed: bool) -> Preview {
    Preview {
        added,
        removed,
        diff: String::new(),
        before: existed.then_some(Digest([0; 32])),
    }
}

#[test]
fn each_tool_has_running_done_and_approval_wording() {
    let read = call("read_file", r#"{"path": "src/main.rs"}"#);
    assert_eq!(running(&read), "Reading src/main.rs");
    assert_eq!(done(&read, None), "Read src/main.rs");
    assert_eq!(proposal(&read, None), "Read src/main.rs");

    let edit = call(
        "edit_file",
        r#"{"path": "notes.txt", "old_text": "a", "new_text": "b"}"#,
    );
    let change = preview(12, 3, true);
    assert_eq!(running(&edit), "Editing notes.txt");
    assert_eq!(proposal(&edit, Some(&change)), "Edit notes.txt · +12 −3");
    assert_eq!(done(&edit, Some(&change)), "Edited notes.txt +12 −3");
    assert_eq!(action(&edit), "edit notes.txt");

    let write = call("write_file", r#"{"path": "new.txt", "content": "x\n"}"#);
    assert_eq!(
        proposal(&write, Some(&preview(1, 0, false))),
        "Create new.txt · +1"
    );
    assert_eq!(
        done(&write, Some(&preview(1, 0, false))),
        "Created new.txt +1"
    );
    assert_eq!(
        done(&write, Some(&preview(2, 1, true))),
        "Wrote new.txt +2 −1"
    );

    let shell = call("shell", r#"{"command": "cargo test\necho done"}"#);
    assert_eq!(running(&shell), "Running cargo test");
    assert_eq!(proposal(&shell, None), "Run cargo test");
    assert_eq!(shell.command_lines(), ["cargo test", "echo done"]);
    let elapsed = Duration::from_millis(4_210);
    assert_eq!(
        ran(&shell, elapsed, true, false),
        "Ran cargo test · done in 4.2 s"
    );
    assert_eq!(
        ran(&shell, elapsed, false, false),
        "Ran cargo test · failed after 4.2 s"
    );
    assert_eq!(
        ran(&shell, elapsed, false, true),
        "Ran cargo test · stopped by you after 4.2 s"
    );
    assert_eq!(failed(&shell), "Could not run cargo test");
    assert_eq!(
        withdrawn(&edit),
        "notes.txt changed since this edit was proposed. Nothing was written."
    );
}

#[test]
fn diff_rows_number_each_line_and_keep_its_sign() {
    let diff = "--- a/notes.txt\n+++ b/notes.txt\n@@ -3,4 +3,4 @@\n one\n-two\n+2\n three\n\
                … 4 more changed lines not shown\n";
    assert_eq!(
        diff_rows(diff),
        [
            ("   3   one".to_owned(), Shade::Context),
            ("   4 - two".to_owned(), Shade::Removed),
            ("   4 + 2".to_owned(), Shade::Added),
            ("   5   three".to_owned(), Shade::Context),
            ("… 4 more changed lines not shown".to_owned(), Shade::Note),
        ]
    );
    // A new file's range starts at line 0.
    let created = "--- a/new.txt\n+++ b/new.txt\n@@ -0,0 +1 @@\n+first\n";
    assert_eq!(
        diff_rows(created),
        [("   1 + first".to_owned(), Shade::Added)]
    );
}

#[test]
fn a_long_path_keeps_its_end() {
    assert_eq!(shorten("in /a/b", 20), "in /a/b");
    // Exactly the width: `in `, the ellipsis and the last 12 columns.
    assert_eq!(
        shorten("in /srv/build/projects/work", 16),
        "in …rojects/work"
    );
}

#[test]
fn tail_keeps_the_last_lines() {
    assert_eq!(tail("a\nb\nc\nd\n", 2), "c\nd");
    assert_eq!(tail("a", 5), "a");
    assert_eq!(tail("", 5), "");
}
