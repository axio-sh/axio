use std::time::Duration;

use axio_runtime::files::walk::Stopped;
use axio_runtime::files::{Digest, Found, Preview};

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

    let saved = call("read_output", r#"{"handle": "out-3", "pattern": "error"}"#);
    assert_eq!(running(&saved), "Reading saved output out-3");
    assert_eq!(done(&saved, None), "Read saved output out-3");
    assert_eq!(proposal(&saved, None), "Read saved output out-3");
    assert_eq!(failed(&saved), "Could not read saved output out-3");

    let poll = call(
        "process",
        r#"{"handle": "bg-2", "action": "poll", "wait": 5}"#,
    );
    assert_eq!(running(&poll), "Polling bg-2");
    assert_eq!(done(&poll, None), "Polled bg-2");
    assert_eq!(proposal(&poll, None), "Poll bg-2");
    let write = call(
        "process",
        r#"{"handle": "bg-2", "action": "write", "input": "y\n"}"#,
    );
    assert_eq!(running(&write), "Sending input to bg-2");
    assert_eq!(done(&write, None), "Sent input to bg-2");
    assert_eq!(proposal(&write, None), "Send input to bg-2");
    assert_eq!(write.input_lines(), ["y"]);
    let stop = call("process", r#"{"handle": "bg-2", "action": "stop"}"#);
    assert_eq!(running(&stop), "Stopping bg-2");
    assert_eq!(done(&stop, None), "Stopped bg-2");
    assert_eq!(failed(&stop), "Could not stop bg-2");

    let server = call("shell", r#"{"command": "npm run dev", "background": true}"#);
    assert_eq!(running(&server), "Starting npm run dev in the background");
    assert_eq!(
        ran(&server, Duration::from_millis(40), true, false),
        "Started npm run dev in the background"
    );
    assert_eq!(proposal(&server, None), "Run npm run dev in the background");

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
fn a_search_names_its_pattern_and_folder_and_says_what_it_found() {
    let search = call("find_files", r#"{"pattern": "**/*.rs", "path": "src"}"#);
    assert_eq!(running(&search), "Searching for **/*.rs in src");
    assert_eq!(proposal(&search, None), "Search for **/*.rs in src");
    assert_eq!(action(&search), "search for **/*.rs in src");
    assert_eq!(failed(&search), "Could not search for **/*.rs in src");
    let found = |matched, listed, stopped| Found {
        matched,
        listed,
        lines: None,
        stopped,
    };
    assert_eq!(
        searched(&search, &found(12, 12, None), false),
        "Found 12 files matching **/*.rs in src"
    );
    assert_eq!(
        searched(&search, &found(1_250, 500, None), false),
        "Found 1,250 files matching **/*.rs in src · listed 500"
    );
    assert_eq!(
        searched(&search, &found(3, 3, Some(Stopped::Cancelled)), true),
        "Found 3 files matching **/*.rs in src · stopped by you"
    );
    assert_eq!(
        searched(&search, &found(3, 3, Some(Stopped::Cancelled)), false),
        "Found 3 files matching **/*.rs in src · stopped"
    );
    assert_eq!(
        searched(&search, &found(9, 9, Some(Stopped::Entries)), false),
        "Found 9 files matching **/*.rs in src · stopped at the entry limit"
    );
    assert_eq!(
        searched(&search, &found(9, 9, Some(Stopped::Time)), false),
        "Found 9 files matching **/*.rs in src · stopped at the time limit"
    );

    // The working directory goes unnamed.
    let everywhere = call("find_files", r#"{"pattern": "*.md", "path": "."}"#);
    assert_eq!(running(&everywhere), "Searching for *.md");
    assert_eq!(
        searched(&everywhere, &found(0, 0, None), false),
        "Found no files matching *.md"
    );
    assert_eq!(
        searched(&everywhere, &found(1, 1, None), false),
        "Found 1 file matching *.md"
    );
    let count = call("find_files", r#"{"pattern": "*.md", "count_only": true}"#);
    assert_eq!(
        searched(&count, &found(2_000, 0, None), false),
        "Counted 2,000 files matching *.md"
    );
    let unnamed = call("find_files", "{}");
    assert_eq!(running(&unnamed), "Searching for files");
}

#[test]
fn a_content_search_names_its_pattern_and_says_how_many_lines_it_found() {
    let search = call("search_files", r#"{"pattern": "fn main", "path": "src"}"#);
    assert_eq!(running(&search), "Searching files for fn main in src");
    assert_eq!(proposal(&search, None), "Search files for fn main in src");
    assert_eq!(action(&search), "search files for fn main in src");
    assert_eq!(failed(&search), "Could not search files for fn main in src");
    let found = |matched, listed, lines, stopped| Found {
        matched,
        listed,
        lines,
        stopped,
    };
    assert_eq!(
        searched(&search, &found(3, 12, Some(12), None), false),
        "Found 12 lines in 3 files matching fn main in src"
    );
    assert_eq!(
        searched(&search, &found(1, 1, Some(1), None), false),
        "Found 1 line in 1 file matching fn main in src"
    );
    assert_eq!(
        searched(&search, &found(40, 100, Some(1_250), None), false),
        "Found 1,250 lines in 40 files matching fn main in src · listed 100"
    );
    assert_eq!(
        searched(&search, &found(0, 0, Some(0), None), false),
        "Found no lines matching fn main in src"
    );
    assert_eq!(
        searched(
            &search,
            &found(2, 5, Some(5), Some(Stopped::Cancelled)),
            true
        ),
        "Found 5 lines in 2 files matching fn main in src · stopped by you"
    );
    let files = call("search_files", r#"{"pattern": "todo", "files_only": true}"#);
    assert_eq!(
        searched(&files, &found(7, 7, None, None), false),
        "Found 7 files with lines matching todo"
    );
    assert_eq!(
        searched(&files, &found(0, 0, None, None), false),
        "Found no files with lines matching todo"
    );
    let count = call("search_files", r#"{"pattern": "todo", "count_only": true}"#);
    assert_eq!(
        searched(&count, &found(600, 500, Some(2_000), None), false),
        "Counted 2,000 lines in 600 files matching todo · listed 500"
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

/// A hunk of `changed` replaced lines from `start`, with three lines of
/// context on each side.
fn hunk(start: usize, changed: usize) -> String {
    let old = (start - 3..start).chain(start + changed..start + changed + 3);
    let mut text = format!(
        "@@ -{},{} +{},{} @@\n",
        start - 3,
        changed + 6,
        start - 3,
        changed + 6
    );
    for (index, line) in old.enumerate() {
        if index == 3 {
            for n in start..start + changed {
                text.push_str(&format!("-line {n}\n"));
            }
            for n in start..start + changed {
                text.push_str(&format!("+LINE {n}\n"));
            }
        }
        text.push_str(&format!(" line {line}\n"));
    }
    text
}

#[test]
fn applied_diffs_over_twenty_lines_fold_after_their_first_hunk() {
    let head = "--- a/big.txt\n+++ b/big.txt\n";
    // Short diffs show whole, however many hunks they have.
    let short = format!("{head}{}{}", hunk(4, 1), hunk(40, 1));
    let shown = applied(&short);
    assert_eq!(shown.lines().count(), 16, "{shown}");
    assert!(!shown.contains("more lines"), "{shown}");

    // A longer one shows its first hunk, then how much the details hold.
    let long = format!("{head}{}{}", hunk(4, 1), hunk(40, 8));
    let shown = applied(&long);
    let lines: Vec<&str> = shown.lines().collect();
    assert_eq!(lines.len(), 9, "{shown}");
    assert_eq!(lines[0], "   1   line 1");
    assert_eq!(lines[3], "   4 - line 4");
    assert_eq!(lines[7], "   7   line 7");
    assert_eq!(lines[8], "… 22 more lines · Ctrl+O shows the whole diff");
    assert!(!shown.contains("LINE 40"), "{shown}");

    // A first hunk that is long on its own still stops at 20 rows.
    let huge = format!("{head}{}", hunk(4, 20));
    let shown = applied(&huge);
    let lines: Vec<&str> = shown.lines().collect();
    assert_eq!(lines.len(), 21, "{shown}");
    assert_eq!(lines[20], "… 26 more lines · Ctrl+O shows the whole diff");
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

#[test]
fn a_running_row_counts_whole_seconds_then_minutes() {
    let row = |secs| running_for("Running cargo test", Duration::from_secs(secs));
    assert_eq!(row(0), "Running cargo test");
    assert_eq!(row(1), "Running cargo test · 1 s");
    assert_eq!(row(59), "Running cargo test · 59 s");
    assert_eq!(row(60), "Running cargo test · 1 min");
    assert_eq!(row(75), "Running cargo test · 1 min 15 s");
    assert_eq!(
        running_for("Running a", Duration::from_millis(1_999)),
        "Running a · 1 s"
    );
}

#[test]
fn details_name_the_call_and_hold_what_the_model_received() {
    let command = Call::new("c1", "shell", r#"{"command": "make\nmake test"}"#);
    assert_eq!(
        details(&command, "Exit code 0 after 0.10 s.\n\nok\n", None),
        "$ make\n  make test\n\nExit code 0 after 0.10 s.\n\nok\n"
    );
    let read = Call::new("r1", "read_file", r#"{"path": "notes.txt"}"#);
    assert_eq!(
        details(&read, "1\ta draft\n", None),
        "read_file notes.txt\n\n1\ta draft\n"
    );
    let edit = Call::new("e1", "edit_file", r#"{"path": "notes.txt"}"#);
    assert_eq!(
        details(
            &edit,
            "Edited notes.txt.",
            Some("@@ -1 +1 @@\n-a draft\n+a final\n")
        ),
        "edit_file notes.txt\n\n   1 - a draft\n   1 + a final\n\nEdited notes.txt."
    );
}
