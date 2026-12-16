//! Each test owns a private directory under the system temporary directory
//! and removes it on drop, including when an assertion fails. Every test
//! that changes or refuses a change checks that no temporary file is left.

use std::fs;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use axio_core::permission::{Decision, Rule, Rules};
use axio_core::script::{self, Step};
use axio_core::{Effect, Item, Status, turn};

use crate::Cancel;
use crate::files::walk::{Limits, Stopped, Walk};
use serde_json::{Value, json};

use super::*;

pub(super) struct Scratch(pub(super) PathBuf);

impl Scratch {
    pub(super) fn new() -> Scratch {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let dir = std::env::temp_dir().join(format!(
            "axio-files-{}-{}-{nanos}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Scratch(dir)
    }

    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    pub(super) fn put(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, bytes).unwrap();
        path
    }

    fn get(&self, name: &str) -> Vec<u8> {
        fs::read(self.path(name)).unwrap()
    }

    fn files(&self) -> Files {
        Files::new(&self.0).unwrap()
    }

    /// Fails if any file or folder other than `expected` is present,
    /// which catches a leftover temporary file.
    fn assert_only(&self, expected: &[&str]) {
        let mut found = Vec::new();
        list(&self.0, &self.0, &mut found);
        found.sort();
        let mut expected: Vec<String> = expected.iter().map(|name| name.to_string()).collect();
        expected.sort();
        assert_eq!(found, expected);
    }
}

fn list(root: &Path, dir: &Path, found: &mut Vec<String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if fs::symlink_metadata(&path).unwrap().is_dir() {
            list(root, &path, found);
        }
        found.push(name);
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(files: &mut Files, name: &str, arguments: Value) -> Result<String, Failure> {
    files
        .call(
            name,
            &arguments.to_string(),
            &Cancel::new(),
            &Rules::default(),
        )
        .expect("a file tool")
        .map(|done| done.output)
}

fn read(files: &mut Files, path: &str) -> String {
    run(files, READ, json!({ "path": path })).unwrap()
}

fn edit(files: &mut Files, path: &str, old: &str, new: &str) -> Result<String, Failure> {
    run(
        files,
        EDIT,
        json!({ "path": path, "old_text": old, "new_text": new }),
    )
}

fn write(files: &mut Files, path: &str, content: &str) -> Result<String, Failure> {
    run(files, WRITE, json!({ "path": path, "content": content }))
}

fn numbered(lines: std::ops::RangeInclusive<usize>) -> String {
    lines.map(|n| format!("line {n}\n")).collect()
}

fn class(result: Result<String, Failure>) -> (Class, String) {
    let failure = result.expect_err("a failure");
    assert!(
        failure.to_string().starts_with(failure.class.as_str()),
        "{failure}"
    );
    (failure.class, failure.message)
}

#[test]
fn declarations_mark_reads_read_only_and_changes_mutating() {
    let tools = Files::tools();
    let effects: Vec<_> = tools
        .iter()
        .map(|tool| (tool.name(), tool.effect()))
        .collect();
    assert_eq!(
        effects,
        [
            (READ, Effect::ReadOnly),
            (EDIT, Effect::Mutating),
            (WRITE, Effect::Mutating),
            (FIND, Effect::ReadOnly),
            (SEARCH, Effect::ReadOnly)
        ]
    );
    assert!(
        tools[0]
            .validate(r#"{"path":"a","offset":2,"limit":3}"#)
            .is_ok()
    );
    for bad in [
        json!({"path":"a"}),
        json!({"path":"a","old_text":"x","new_text":"y","edits":[]}),
        json!({"path":"a","new_text":"x","edits":[]}),
    ] {
        assert!(tools[1].validate(&bad.to_string()).is_err());
    }
    assert!(tools[1].validate(r#"{"path":"a","old_text":"x"}"#).is_err());
    assert!(
        tools[3]
            .validate(r#"{"pattern":"**/*.rs","path":"src","limit":5,"count_only":true}"#)
            .is_ok()
    );
    assert!(tools[3].validate(r#"{"path":"src"}"#).is_err());
    assert!(
        tools[3]
            .validate(r#"{"pattern":"*","count_only":"yes"}"#)
            .is_err()
    );
    assert!(
        tools[4]
            .validate(
                r#"{"pattern":"fn main","literal":true,"ignore_case":false,"path":"src",
                    "glob":"**/*.rs","context":2,"files_only":false,"count_only":false,
                    "limit":5,"offset":10}"#
            )
            .is_ok()
    );
    assert!(tools[4].validate(r#"{"path":"src"}"#).is_err());
    assert!(
        tools[4]
            .validate(r#"{"pattern":"x","context":"2"}"#)
            .is_err()
    );
}

#[test]
fn a_read_returns_exactly_the_requested_lines_numbered_from_the_offset() {
    let scratch = Scratch::new();
    scratch.put("a.txt", numbered(1..=100));
    let mut files = scratch.files();
    let output = run(
        &mut files,
        READ,
        json!({ "path": "a.txt", "offset": 10, "limit": 31 }),
    )
    .unwrap();
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(lines.len(), 32, "{output}");
    assert_eq!(lines[0], "    10\tline 10");
    assert_eq!(lines[30], "    40\tline 40");
    assert!(lines[31].contains("60 more lines"), "{output}");
    assert!(lines[31].contains("offset 41"), "{output}");
}

#[test]
fn a_read_that_reaches_the_end_says_so() {
    let scratch = Scratch::new();
    scratch.put("a.txt", "one\r\ntwo");
    let mut files = scratch.files();
    let output = read(&mut files, "a.txt");
    assert_eq!(
        output,
        "     1\tone\n     2\ttwo\n[Lines 1-2 of 2, the end of the file.]"
    );
}

#[test]
fn a_long_file_stops_at_the_line_cap_with_a_hint_to_continue() {
    let scratch = Scratch::new();
    scratch.put("a.txt", numbered(1..=READ_LINES + 5));
    let mut files = scratch.files();
    let output = read(&mut files, "a.txt");
    let last = output.lines().last().unwrap();
    assert_eq!(output.lines().count(), READ_LINES + 1);
    assert!(last.contains("5 more lines"), "{last}");
    assert!(
        last.contains(&format!("offset {}", READ_LINES + 1)),
        "{last}"
    );
    assert!(last.contains("not kept"), "{last}");
}

#[test]
fn wide_lines_stop_at_the_byte_cap_and_a_huge_line_is_shortened() {
    let scratch = Scratch::new();
    let wide = "x".repeat(1000);
    let mut text = String::new();
    for _ in 0..200 {
        text.push_str(&wide);
        text.push('\n');
    }
    scratch.put("wide.txt", &text);
    scratch.put("huge.txt", "y".repeat(READ_BYTES * 2));
    let mut files = scratch.files();
    let output = read(&mut files, "wide.txt");
    assert!(output.len() <= READ_BYTES + 400, "{}", output.len());
    assert!(output.lines().last().unwrap().contains("more lines"));
    let output = read(&mut files, "huge.txt");
    assert!(output.len() < READ_BYTES, "{}", output.len());
    assert!(output.contains("bytes in all"), "{output}");
}

#[test]
fn binary_and_invalid_text_are_refused_without_content() {
    let scratch = Scratch::new();
    scratch.put("nul.bin", b"abc\0secret");
    scratch.put("latin.txt", b"caf\xe9 secret");
    let mut files = scratch.files();
    for name in ["nul.bin", "latin.txt"] {
        let (class, message) = class(run(&mut files, READ, json!({ "path": name })));
        assert_eq!(class, Class::Binary);
        assert!(!message.contains("secret"), "{message}");
        assert!(message.contains("bytes"), "{message}");
    }
}

#[test]
fn reads_of_missing_files_folders_and_ranges_past_the_end_fail() {
    let scratch = Scratch::new();
    scratch.put("a.txt", "one\n");
    fs::create_dir(scratch.path("dir")).unwrap();
    let mut files = scratch.files();
    let missing = run(&mut files, READ, json!({ "path": "none.txt" }));
    assert_eq!(class(missing).0, Class::Missing);
    let folder = run(&mut files, READ, json!({ "path": "dir" }));
    assert_eq!(class(folder).0, Class::Invalid);
    let past = run(&mut files, READ, json!({ "path": "a.txt", "offset": 3 }));
    assert_eq!(class(past).0, Class::Invalid);
    let zero = run(&mut files, READ, json!({ "path": "a.txt", "limit": 0 }));
    assert_eq!(class(zero).0, Class::Invalid);
}

#[test]
fn an_exact_unique_edit_applies_and_reports_a_diff() {
    let scratch = Scratch::new();
    scratch.put("a.rs", numbered(1..=10));
    let mut files = scratch.files();
    read(&mut files, "a.rs");
    let preview = files
        .preview(
            EDIT,
            &json!({"path":"a.rs","old_text":"line 5\n","new_text":"five\nand a half\n"})
                .to_string(),
        )
        .unwrap()
        .unwrap();
    let output = edit(&mut files, "a.rs", "line 5\n", "five\nand a half\n").unwrap();
    let mut expected = numbered(1..=4);
    expected.push_str("five\nand a half\n");
    expected.push_str(&numbered(6..=10));
    assert_eq!(scratch.get("a.rs"), expected.as_bytes());
    assert!(output.contains("+2 -1"), "{output}");
    assert!(output.contains("first changed line 5"), "{output}");
    assert!(!output.contains("@@"), "{output}");
    assert!(preview.diff.contains("@@ -2,7 +2,8 @@"), "{}", preview.diff);
    assert!(
        preview.diff.contains("\n-line 5\n+five\n+and a half\n"),
        "{}",
        preview.diff
    );
    assert!(preview.diff.contains("\n line 4\n"), "{}", preview.diff);
    scratch.assert_only(&["a.rs"]);
    let [change] = files.changes() else {
        panic!("{:?}", files.changes())
    };
    assert_eq!(change.before, Some(digest(numbered(1..=10).as_bytes())));
    assert_eq!(change.after, digest(expected.as_bytes()));
}

fn digest(bytes: &[u8]) -> Digest {
    use sha2::Digest as _;
    Digest(sha2::Sha256::digest(bytes).into())
}

#[test]
fn a_preview_shows_the_change_a_call_would_make_and_writes_nothing() {
    let scratch = Scratch::new();
    scratch.put("a.rs", numbered(1..=10));
    let mut files = scratch.files();
    let arguments = json!({ "path": "a.rs", "old_text": "line 5\n", "new_text": "five\n" });
    let arguments = arguments.to_string();
    // Checked as the call would be: the model has not read the file.
    let unread = files.preview(EDIT, &arguments).expect("a change tool");
    assert_eq!(unread.unwrap_err().class, Class::Unread);

    read(&mut files, "a.rs");
    let preview = files.preview(EDIT, &arguments).unwrap().unwrap();
    assert_eq!((preview.added, preview.removed), (1, 1));
    assert!(preview.diff.contains("@@ -2,7 +2,7 @@"), "{}", preview.diff);
    assert!(
        preview.diff.contains("\n-line 5\n+five\n"),
        "{}",
        preview.diff
    );
    assert_eq!(preview.before, Some(digest(numbered(1..=10).as_bytes())));
    assert_eq!(scratch.get("a.rs"), numbered(1..=10).as_bytes());
    assert!(files.changes().is_empty());

    // The call then applies the same change.
    let output = files
        .call(EDIT, &arguments, &Cancel::new(), &Rules::default())
        .unwrap()
        .unwrap()
        .output;
    assert_eq!(output, "Edited a.rs: +1 -1, first changed line 5.");
    assert_eq!(
        scratch.get("a.rs"),
        numbered(1..=10).replace("line 5", "five").as_bytes()
    );

    // A new file is shown whole.
    let created = json!({ "path": "new/b.txt", "content": "one\ntwo\n" }).to_string();
    let preview = files.preview(WRITE, &created).unwrap().unwrap();
    assert_eq!(
        (preview.added, preview.removed, preview.before),
        (2, 0, None)
    );
    assert!(preview.diff.contains("+one\n+two\n"), "{}", preview.diff);
    assert!(files.preview(READ, &created).is_none());
    scratch.assert_only(&["a.rs"]);
}

#[test]
fn a_missing_old_text_fails_with_the_closest_current_text() {
    let scratch = Scratch::new();
    let text = "fn main() {\n    let total = add(1, 2);\n    println!(\"{total}\");\n}\n";
    scratch.put("main.rs", text);
    let mut files = scratch.files();
    read(&mut files, "main.rs");
    let (class, message) = class(edit(
        &mut files,
        "main.rs",
        "let totl = add(1, 2);\nprintln!(\"{total}\");",
        "x",
    ));
    assert_eq!(class, Class::NotFound);
    assert!(message.contains("lines 2-3"), "{message}");
    assert!(message.contains("    let total = add(1, 2);"), "{message}");
    assert_eq!(scratch.get("main.rs"), text.as_bytes());
    scratch.assert_only(&["main.rs"]);
}

#[test]
fn several_matches_fail_and_name_their_lines() {
    let scratch = Scratch::new();
    scratch.put("a.txt", "same\nother\nsame\n");
    let mut files = scratch.files();
    read(&mut files, "a.txt");
    let (class, message) = class(edit(&mut files, "a.txt", "same", "new"));
    assert_eq!(class, Class::SeveralMatches);
    assert!(
        message.contains("2 times") && message.contains("lines 1, 3"),
        "{message}"
    );
    // Overlapping occurrences count too.
    scratch.put("b.txt", "aaa\n");
    read(&mut files, "b.txt");
    assert_eq!(
        class_of(edit(&mut files, "b.txt", "aa", "b")),
        Class::SeveralMatches
    );
    assert_eq!(scratch.get("a.txt"), b"same\nother\nsame\n");
    assert_eq!(scratch.get("b.txt"), b"aaa\n");
    scratch.assert_only(&["a.txt", "b.txt"]);
}

fn class_of(result: Result<String, Failure>) -> Class {
    class(result).0
}

#[test]
fn empty_and_unchanged_replacements_are_invalid() {
    let scratch = Scratch::new();
    scratch.put("a.txt", "one\n");
    let mut files = scratch.files();
    read(&mut files, "a.txt");
    assert_eq!(class_of(edit(&mut files, "a.txt", "", "x")), Class::Invalid);
    assert_eq!(
        class_of(edit(&mut files, "a.txt", "one", "one")),
        Class::Invalid
    );
    assert_eq!(scratch.get("a.txt"), b"one\n");
}

#[test]
fn an_edit_keeps_crlf_endings_and_the_byte_order_mark() {
    let scratch = Scratch::new();
    let before = "\u{feff}one\r\ntwo\r\nthree\r\n";
    scratch.put("a.txt", before);
    let mut files = scratch.files();
    let output = read(&mut files, "a.txt");
    assert!(output.starts_with("     1\tone\n"), "{output:?}");
    edit(&mut files, "a.txt", "one\ntwo\n", "uno\ndos\n").unwrap();
    assert_eq!(
        scratch.get("a.txt"),
        "\u{feff}uno\r\ndos\r\nthree\r\n".as_bytes()
    );
}

#[test]
fn mixed_endings_outside_the_replaced_text_are_left_alone() {
    let scratch = Scratch::new();
    scratch.put("a.txt", "a\r\nb\nc\r\nd\n");
    let mut files = scratch.files();
    read(&mut files, "a.txt");
    edit(&mut files, "a.txt", "c", "see").unwrap();
    assert_eq!(scratch.get("a.txt"), b"a\r\nb\nsee\r\nd\n");
    edit(&mut files, "a.txt", "b\nsee", "bee\nsea").unwrap();
    assert_eq!(scratch.get("a.txt"), b"a\r\nbee\nsea\r\nd\n");
}

#[test]
fn a_change_to_a_file_the_model_has_not_read_is_refused() {
    let scratch = Scratch::new();
    scratch.put("a.txt", "one\n");
    let mut files = scratch.files();
    assert_eq!(
        class_of(edit(&mut files, "a.txt", "one", "two")),
        Class::Unread
    );
    assert_eq!(class_of(write(&mut files, "a.txt", "two\n")), Class::Unread);
    assert_eq!(scratch.get("a.txt"), b"one\n");
    assert_eq!(
        class_of(edit(&mut files, "none.txt", "a", "b")),
        Class::Missing
    );
    scratch.assert_only(&["a.txt"]);
    assert!(files.changes().is_empty());
}

#[test]
fn a_stale_edit_or_write_leaves_the_file_untouched() {
    let scratch = Scratch::new();
    scratch.put("a.txt", "one\n");
    let mut files = scratch.files();
    read(&mut files, "a.txt");
    scratch.put("a.txt", "one\nchanged elsewhere\n");
    let (class, message) = class(edit(&mut files, "a.txt", "one", "two"));
    assert_eq!(class, Class::Stale);
    assert!(
        message.contains("a.txt") && message.contains("read it again"),
        "{message}"
    );
    assert_eq!(class_of(write(&mut files, "a.txt", "two\n")), Class::Stale);
    assert_eq!(scratch.get("a.txt"), b"one\nchanged elsewhere\n");
    fs::remove_file(scratch.path("a.txt")).unwrap();
    assert_eq!(class_of(write(&mut files, "a.txt", "two\n")), Class::Stale);
    scratch.assert_only(&[]);
}

#[test]
fn a_second_change_applies_without_another_read() {
    let scratch = Scratch::new();
    scratch.put("a.txt", "one\n");
    let mut files = scratch.files();
    read(&mut files, "a.txt");
    edit(&mut files, "a.txt", "one", "two").unwrap();
    edit(&mut files, "a.txt", "two", "three").unwrap();
    write(&mut files, "a.txt", "four\n").unwrap();
    edit(&mut files, "a.txt", "four", "five").unwrap();
    assert_eq!(scratch.get("a.txt"), b"five\n");
    assert_eq!(files.changes().len(), 4);
    assert_eq!(files.changes()[1].before, Some(files.changes()[0].after));
}

#[test]
fn each_completed_call_names_the_file_and_the_content_the_model_saw() {
    let scratch = Scratch::new();
    scratch.put("a.txt", "one\n");
    scratch.put("empty.txt", "");
    let mut files = scratch.files();
    let root = files.root().to_owned();
    let mut seen = |name: &str, arguments: Value| {
        files
            .call(
                name,
                &arguments.to_string(),
                &Cancel::new(),
                &Rules::default(),
            )
            .unwrap()
            .unwrap()
            .seen
            .expect("a file the call saw")
    };
    let a = root.join("a.txt");
    assert_eq!(
        seen(READ, json!({ "path": "a.txt", "limit": 1 })),
        Seen {
            path: a.clone(),
            digest: digest(b"one\n")
        }
    );
    assert_eq!(
        seen(READ, json!({ "path": "empty.txt" })).digest,
        digest(b"")
    );
    let edited = json!({ "path": "a.txt", "old_text": "one", "new_text": "two" });
    assert_eq!(
        seen(EDIT, edited),
        Seen {
            path: a.clone(),
            digest: digest(b"two\n")
        }
    );
    let written = json!({ "path": "new/b.txt", "content": "three\n" });
    assert_eq!(
        seen(WRITE, written),
        Seen {
            path: root.join("new").join("b.txt"),
            digest: digest(b"three\n")
        }
    );
    // What a call saw is what the ledger holds.
    assert_eq!(files.changes()[0].after, digest(b"two\n"));
}

#[test]
fn a_restored_ledger_guards_changes_as_the_reads_it_holds() {
    let scratch = Scratch::new();
    scratch.put("a.txt", "one\n");
    scratch.put("b.txt", "two\n");
    scratch.put("c.txt", "three\n");
    let mut files = scratch.files();
    let root = files.root().to_owned();
    read(&mut files, "c.txt");
    files.restore(&[
        Seen {
            path: root.join("a.txt"),
            digest: digest(b"one\n"),
        },
        Seen {
            path: root.join("b.txt"),
            digest: digest(b"an older two\n"),
        },
    ]);
    edit(&mut files, "a.txt", "one", "1").unwrap();
    assert_eq!(class(edit(&mut files, "b.txt", "two", "2")).0, Class::Stale);
    // Restoring replaces what the ledger held before.
    assert_eq!(
        class(edit(&mut files, "c.txt", "three", "3")).0,
        Class::Unread
    );
    assert_eq!(scratch.get("a.txt"), b"1\n");
    assert_eq!(scratch.get("b.txt"), b"two\n");
    assert_eq!(scratch.get("c.txt"), b"three\n");
}

#[test]
fn a_write_creates_a_file_and_its_folders_without_a_read() {
    let scratch = Scratch::new();
    let mut files = scratch.files();
    let output = write(&mut files, "src/new/a.txt", "one\ntwo\n").unwrap();
    assert!(
        output.contains("Created src/new/a.txt") && output.contains("2 lines"),
        "{output}"
    );
    assert_eq!(scratch.get("src/new/a.txt"), b"one\ntwo\n");
    assert_eq!(files.changes()[0].before, None);
    scratch.assert_only(&["src", "src/new", "src/new/a.txt"]);
}

#[test]
fn a_whole_file_write_keeps_endings_and_reports_a_diff() {
    let scratch = Scratch::new();
    scratch.put("a.txt", "\u{feff}one\r\ntwo\r\n");
    let mut files = scratch.files();
    read(&mut files, "a.txt");
    let output = write(&mut files, "a.txt", "one\n2\n").unwrap();
    assert_eq!(scratch.get("a.txt"), "\u{feff}one\r\n2\r\n".as_bytes());
    assert!(
        output.contains("+1 -1") && output.contains("\n-two\n+2"),
        "{output}"
    );
    scratch.assert_only(&["a.txt"]);
}

#[test]
fn content_over_the_limit_is_refused_before_anything_is_written() {
    let scratch = Scratch::new();
    let mut files = scratch.files();
    let big = "x".repeat(FILE_LIMIT + 1);
    assert_eq!(
        class_of(write(&mut files, "dir/a.txt", &big)),
        Class::TooLarge
    );
    scratch.assert_only(&[]);
}

#[test]
fn version_control_internals_are_protected() {
    let scratch = Scratch::new();
    scratch.put(".git/config", "[core]\n");
    let mut files = scratch.files();
    read(&mut files, ".git/config");
    let edited = edit(&mut files, ".git/config", "[core]", "[x]");
    assert_eq!(class_of(edited), Class::Protected);
    assert_eq!(
        class_of(write(&mut files, ".GIT/hooks/a", "x")),
        Class::Protected
    );
    assert_eq!(
        class_of(write(&mut files, "sub/../.git/b", "x")),
        Class::Protected
    );
    assert_eq!(scratch.get(".git/config"), b"[core]\n");
    scratch.assert_only(&[".git", ".git/config"]);
}

#[test]
fn absolute_paths_and_dot_segments_resolve_to_the_same_file() {
    let scratch = Scratch::new();
    scratch.put("a.txt", "one\n");
    let mut files = scratch.files();
    let absolute = scratch.path("a.txt");
    read(&mut files, absolute.to_str().unwrap());
    edit(&mut files, "./sub/../a.txt", "one", "two").unwrap();
    assert_eq!(scratch.get("a.txt"), b"two\n");
}

#[test]
fn a_read_guards_an_edit_whatever_the_spelling_of_the_name() {
    let scratch = Scratch::new();
    scratch.put("Notes.txt", "one\n");
    let insensitive = scratch.path("notes.txt").exists();
    let mut files = scratch.files();
    read(&mut files, "Notes.txt");
    let spelled = if insensitive {
        "NOTES.txt"
    } else {
        "Notes.txt"
    };
    edit(&mut files, spelled, "one", "two").unwrap();
    assert_eq!(scratch.get("Notes.txt"), b"two\n");
}

#[test]
fn hard_links_are_refused_for_changes_on_every_platform() {
    let scratch = Scratch::new();
    scratch.put("a.txt", "one\n");
    fs::hard_link(scratch.path("a.txt"), scratch.path("hard.txt")).unwrap();
    let mut files = scratch.files();
    read(&mut files, "hard.txt");
    assert_eq!(
        class_of(edit(&mut files, "hard.txt", "one", "two")),
        Class::Link
    );
    read(&mut files, "a.txt");
    assert_eq!(class_of(write(&mut files, "a.txt", "two")), Class::Link);
    assert_eq!(scratch.get("a.txt"), b"one\n");
    assert_eq!(scratch.get("hard.txt"), b"one\n");
    scratch.assert_only(&["a.txt", "hard.txt"]);
}

#[cfg(unix)]
#[test]
fn symbolic_and_hard_links_are_refused_for_changes() {
    let scratch = Scratch::new();
    scratch.put("a.txt", "one\n");
    std::os::unix::fs::symlink(scratch.path("a.txt"), scratch.path("link.txt")).unwrap();
    fs::hard_link(scratch.path("a.txt"), scratch.path("hard.txt")).unwrap();
    let mut files = scratch.files();
    // Reading through a link is allowed; changing through one is not.
    read(&mut files, "link.txt");
    assert_eq!(
        class_of(edit(&mut files, "link.txt", "one", "two")),
        Class::Link
    );
    assert_eq!(class_of(write(&mut files, "link.txt", "two")), Class::Link);
    read(&mut files, "hard.txt");
    assert_eq!(
        class_of(edit(&mut files, "hard.txt", "one", "two")),
        Class::Link
    );
    assert_eq!(
        class_of(edit(&mut files, "a.txt", "one", "two")),
        Class::Link
    );
    assert_eq!(scratch.get("a.txt"), b"one\n");
    assert!(
        fs::symlink_metadata(scratch.path("link.txt"))
            .unwrap()
            .is_symlink()
    );
    scratch.assert_only(&["a.txt", "hard.txt", "link.txt"]);
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_into_version_control_internals_is_refused() {
    let scratch = Scratch::new();
    scratch.put(".git/config", "[core]\n");
    std::os::unix::fs::symlink(scratch.path(".git"), scratch.path("meta")).unwrap();
    let mut files = scratch.files();
    assert_eq!(
        class_of(write(&mut files, "meta/new", "x")),
        Class::Protected
    );
    scratch.assert_only(&[".git", ".git/config", "meta"]);
}

#[cfg(unix)]
#[test]
fn a_replacement_keeps_the_file_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let path = scratch.put("run.sh", "echo one\n");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
    let mut files = scratch.files();
    read(&mut files, "run.sh");
    edit(&mut files, "run.sh", "one", "two").unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o750);
}

#[test]
fn a_folder_in_the_way_is_refused_without_leftovers() {
    let scratch = Scratch::new();
    let mut files = scratch.files();
    fs::create_dir(scratch.path("a.txt")).unwrap();
    assert_eq!(class_of(write(&mut files, "a.txt", "x")), Class::Invalid);
    scratch.assert_only(&["a.txt"]);
}

#[test]
fn a_change_made_while_writing_is_kept_and_the_temporary_file_removed() {
    let scratch = Scratch::new();
    let path = scratch.put("a.txt", "one\n");
    let mut files = scratch.files();
    read(&mut files, "a.txt");
    let folder = scratch.0.clone();
    ledger::tests::inject(move || {
        // The temporary file exists at this point.
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
        fs::write(&path, "one\nfrom elsewhere\n").unwrap();
    });
    let (class, message) = class(edit(&mut files, "a.txt", "one", "two"));
    assert_eq!(class, Class::Stale);
    assert!(message.contains("while it was being written"), "{message}");
    assert_eq!(scratch.get("a.txt"), b"one\nfrom elsewhere\n");
    scratch.assert_only(&["a.txt"]);
    assert!(files.changes().is_empty());
}

#[test]
fn a_failure_after_the_temporary_file_is_written_removes_it() {
    let scratch = Scratch::new();
    let path = scratch.put("a.txt", "one\n");
    let mut files = scratch.files();
    read(&mut files, "a.txt");
    ledger::tests::inject(move || {
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("inner"), "x").unwrap();
    });
    assert_eq!(
        class_of(write(&mut files, "a.txt", "two\n")),
        Class::Invalid
    );
    scratch.assert_only(&["a.txt", "a.txt/inner"]);
}

#[test]
fn unknown_tools_are_not_file_tools() {
    let scratch = Scratch::new();
    let mut files = scratch.files();
    assert!(
        files
            .call("shell", "{}", &Cancel::new(), &Rules::default())
            .is_none()
    );
}

fn call(call_id: &str, name: &str, arguments: Value) -> Step {
    Step::ToolCall {
        call_id: call_id.into(),
        name: name.into(),
        arguments: arguments.to_string(),
    }
}

/// Runs a scripted turn: one reply per entry, then a closing message.
fn scripted(files: &mut Files, replies: Vec<Vec<Step>>, between: impl Fn(u32)) -> Vec<Item> {
    let tools = Files::tools();
    let (turn, _cancel) = turn();
    let ended = turn.run_steps(
        "Change one to two.",
        &tools,
        10,
        |request, stream| {
            between(request.step);
            match replies.get(request.step as usize - 1) {
                Some(steps) => script::play(steps, stream),
                None => stream.text("Done."),
            }
        },
        |batch| files.execute(batch),
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Ok(()));
    ended.items
}

fn results(items: &[Item]) -> Vec<(Status, String)> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::ToolResult { status, output, .. } => Some((*status, output.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn a_scripted_turn_reads_then_edits_a_file() {
    let scratch = Scratch::new();
    scratch.put("notes.txt", "one\r\nkeep\r\n");
    let mut files = scratch.files();
    let items = scripted(
        &mut files,
        vec![
            vec![call("r", READ, json!({ "path": "notes.txt" }))],
            vec![call(
                "e",
                EDIT,
                json!({ "path": "notes.txt", "old_text": "one\n", "new_text": "two\n" }),
            )],
        ],
        |_| {},
    );
    let results = results(&items);
    assert_eq!(results[0].0, Status::Done);
    assert!(results[0].1.contains("     1\tone"), "{results:?}");
    assert_eq!(results[1].0, Status::Done, "{results:?}");
    assert_eq!(
        results[1].1,
        "Edited notes.txt: +1 -1, first changed line 1."
    );
    assert_eq!(scratch.get("notes.txt"), b"two\r\nkeep\r\n");
    scratch.assert_only(&["notes.txt"]);
}

#[test]
fn a_scripted_edit_after_the_file_changed_leaves_it_untouched() {
    let scratch = Scratch::new();
    scratch.put("notes.txt", "one\n");
    let path = scratch.path("notes.txt");
    let mut files = scratch.files();
    let items = scripted(
        &mut files,
        vec![
            vec![call("r", READ, json!({ "path": "notes.txt" }))],
            vec![call(
                "e",
                EDIT,
                json!({ "path": "notes.txt", "old_text": "one", "new_text": "two" }),
            )],
        ],
        // Another process changes the file between the read and the edit.
        |step| {
            if step == 2 {
                fs::write(&path, "one\nthree\n").unwrap();
            }
        },
    );
    let results = results(&items);
    assert_eq!(results[1].0, Status::Failed, "{results:?}");
    assert!(results[1].1.starts_with("stale: "), "{results:?}");
    assert_eq!(scratch.get("notes.txt"), b"one\nthree\n");
    assert!(files.changes().is_empty());
    scratch.assert_only(&["notes.txt"]);
}

#[test]
fn a_scripted_reply_writes_the_same_file_twice_in_call_order() {
    let scratch = Scratch::new();
    let mut files = scratch.files();
    let items = scripted(
        &mut files,
        vec![vec![
            call("a", WRITE, json!({ "path": "a.txt", "content": "first\n" })),
            call(
                "b",
                WRITE,
                json!({ "path": "a.txt", "content": "second\n" }),
            ),
            call("c", "shell", json!({})),
        ]],
        |_| {},
    );
    let results = results(&items);
    assert_eq!(results[0].0, Status::Done, "{results:?}");
    assert_eq!(results[1].0, Status::Done, "{results:?}");
    assert_eq!(scratch.get("a.txt"), b"second\n");
    scratch.assert_only(&["a.txt"]);
}

#[test]
fn locate_names_the_file_a_call_would_reach() {
    let scratch = Scratch::new();
    scratch.put("work/a.txt", "a");
    scratch.put("outside.txt", "secret");
    let files = Files::new(scratch.path("work")).unwrap();
    let root = files.root().to_path_buf();
    assert_eq!(root, fs::canonicalize(scratch.path("work")).unwrap());
    assert_eq!(files.locate("a.txt").unwrap(), root.join("a.txt"));
    assert_eq!(
        files.locate("./sub/../new.txt").unwrap(),
        root.join("new.txt")
    );
    let outside = fs::canonicalize(scratch.path("outside.txt")).unwrap();
    assert_eq!(files.locate("../outside.txt").unwrap(), outside);
    assert_eq!(files.locate(outside.to_str().unwrap()).unwrap(), outside);
    assert_eq!(files.locate("").unwrap_err().class, Class::Invalid);
    #[cfg(unix)]
    {
        // Links are judged by where they lead.
        std::os::unix::fs::symlink(&outside, scratch.path("work/link.txt")).unwrap();
        assert_eq!(files.locate("link.txt").unwrap(), outside);
        std::os::unix::fs::symlink(&scratch.0, scratch.path("work/up")).unwrap();
        assert_eq!(files.locate("up/outside.txt").unwrap(), outside);
    }
}

// ---- find_files -------------------------------------------------------------

/// A repository's top, so no ignore file of a folder above it applies.
fn repository() -> Scratch {
    let scratch = Scratch::new();
    scratch.put(".git/HEAD", "ref: refs/heads/main\n");
    scratch
}

fn search(files: &mut Files, arguments: Value) -> Result<Done, Failure> {
    files
        .call(
            FIND,
            &arguments.to_string(),
            &Cancel::new(),
            &Rules::default(),
        )
        .expect("a file tool")
}

fn found(files: &mut Files, arguments: Value) -> String {
    let done = search(files, arguments).unwrap();
    assert_eq!(done.seen, None);
    done.output
}

#[test]
fn a_search_skips_what_git_ignores_and_keeps_hidden_files() {
    let scratch = repository();
    scratch.put(".gitignore", "target/\n*.log\n");
    for name in [
        ".env",
        ".github/workflows/ci.yml",
        "README.md",
        "src/main.rs",
        "src/lib.rs",
        "target/debug/build.rs",
        "debug.log",
    ] {
        scratch.put(name, "x");
    }
    let mut files = scratch.files();
    let done = search(&mut files, json!({ "pattern": "**/*" })).unwrap();
    assert_eq!(
        done.output,
        ".env\n.github/workflows/ci.yml\n.gitignore\nREADME.md\nsrc/lib.rs\nsrc/main.rs\n\
         [6 files match **/*.]"
    );
    assert_eq!(
        done.found,
        Some(Found {
            matched: 6,
            listed: 6,
            lines: None,
            stopped: None
        })
    );
    assert_eq!(
        found(&mut files, json!({ "pattern": "**/*.rs" })),
        "src/lib.rs\nsrc/main.rs\n[2 files match **/*.rs.]"
    );
    assert_eq!(
        found(
            &mut files,
            json!({ "pattern": "./{src,.github}/**/*.{rs,yml}" })
        ),
        ".github/workflows/ci.yml\nsrc/lib.rs\nsrc/main.rs\n\
         [3 files match ./{src,.github}/**/*.{rs,yml}.]"
    );
}

#[test]
fn above_the_cap_the_result_says_how_many_were_not_listed() {
    let scratch = repository();
    for index in 0..510 {
        scratch.put(&format!("notes/{index:03}.txt"), "x");
    }
    let mut files = scratch.files();
    let done = search(&mut files, json!({ "pattern": "notes/*.txt" })).unwrap();
    let lines: Vec<&str> = done.output.lines().collect();
    assert_eq!(lines.len(), FIND_PATHS + 1);
    assert_eq!(lines[0], "notes/000.txt");
    assert_eq!(lines[499], "notes/499.txt");
    assert_eq!(
        lines[500],
        "[Listed 500 of the 510 files that match notes/*.txt; 10 more are not listed. To \
         see them, narrow the pattern or path.]"
    );
    assert_eq!(
        done.found,
        Some(Found {
            matched: 510,
            listed: 500,
            lines: None,
            stopped: None
        })
    );
    let output = found(
        &mut files,
        json!({ "pattern": "**/*.txt", "path": "notes", "limit": 2 }),
    );
    assert_eq!(
        output,
        "notes/000.txt\nnotes/001.txt\n[Listed 2 of the 510 files that match **/*.txt in \
         notes; 508 more are not listed. To see them, raise limit (at most 500) or narrow \
         the pattern or path.]"
    );
}

#[test]
fn long_paths_stop_the_list_at_the_byte_cap() {
    let scratch = repository();
    let folder = "f".repeat(100);
    for index in 0..330 {
        let name = format!("{folder}/{index:03}{}", "x".repeat(97));
        scratch.put(&name, "x");
    }
    let mut files = scratch.files();
    let done = search(&mut files, json!({ "pattern": "**" })).unwrap();
    let listed = done.found.unwrap().listed;
    assert_eq!(listed, READ_BYTES / 202);
    let (paths, note) = done.output.rsplit_once('\n').unwrap();
    assert!(paths.len() < READ_BYTES, "{}", paths.len());
    assert!(
        note.starts_with(&format!("[Listed {listed} of the 330 files that match **;")),
        "{note}"
    );
}

#[test]
fn a_count_returns_only_the_number_of_matches() {
    let scratch = repository();
    for name in ["a.txt", "b.txt", "c.md", "sub/d.txt"] {
        scratch.put(name, "x");
    }
    let mut files = scratch.files();
    let count = |files: &mut Files, pattern: &str| {
        found(files, json!({ "pattern": pattern, "count_only": true }))
    };
    assert_eq!(count(&mut files, "**/*.txt"), "3 files match **/*.txt.");
    assert_eq!(count(&mut files, "*.md"), "1 file matches *.md.");
    let done = search(
        &mut files,
        json!({ "pattern": "**/*.txt", "count_only": true }),
    )
    .unwrap();
    assert_eq!(
        done.found,
        Some(Found {
            matched: 3,
            listed: 0,
            lines: None,
            stopped: None
        })
    );
}

#[test]
fn a_search_below_a_folder_matches_from_it_and_lists_from_the_root() {
    let scratch = repository();
    scratch.put(".gitignore", "target/\n");
    for name in ["src/main.rs", "src/lib.rs", "src/deep/x.rs", "top.rs"] {
        scratch.put(name, "x");
    }
    scratch.put("target/debug/gen.rs", "x");
    let mut files = scratch.files();
    assert_eq!(
        found(&mut files, json!({ "pattern": "*.rs", "path": "src" })),
        "src/lib.rs\nsrc/main.rs\n[2 files match *.rs in src.]"
    );
    let absolute = scratch.path("src");
    assert_eq!(
        found(
            &mut files,
            json!({ "pattern": "deep/*", "path": absolute.to_str().unwrap() })
        ),
        "src/deep/x.rs\n[1 file matches deep/* in src.]"
    );
    // A folder named in path is searched even when a rule ignores it.
    assert_eq!(
        found(
            &mut files,
            json!({ "pattern": "**/*.rs", "path": "target" })
        ),
        "target/debug/gen.rs\n[1 file matches **/*.rs in target.]"
    );
}

#[test]
fn a_search_that_finds_nothing_says_why_it_may_have_missed() {
    let scratch = repository();
    scratch.put("src/main.rs", "x");
    let mut files = scratch.files();
    assert_eq!(
        found(&mut files, json!({ "pattern": "*.rs" })),
        "[No files match *.rs. * and ? stay within one name, so this searched only the \
         folder itself; use **/*.rs to search its subfolders too. Ignored paths are \
         skipped; name an ignored folder in path to search it.]"
    );
    assert_eq!(
        found(&mut files, json!({ "pattern": "**/*.py" })),
        "[No files match **/*.py. Ignored paths are skipped; name an ignored folder in path \
         to search it.]"
    );
}

#[test]
fn unusable_patterns_folders_and_options_are_refused() {
    let scratch = repository();
    scratch.put("work/.git/HEAD", "x");
    scratch.put("work/notes.txt", "x");
    scratch.put("outside/secret.txt", "x");
    let mut files = Files::new(scratch.path("work")).unwrap();
    let refused = |files: &mut Files, arguments: Value| {
        class(search(files, arguments).map(|done| done.output))
    };
    let cases = [
        (
            json!({ "pattern": "" }),
            Class::Invalid,
            "the pattern is empty",
        ),
        (
            json!({ "pattern": "./" }),
            Class::Invalid,
            "the pattern is empty",
        ),
        (
            json!({ "pattern": "/etc/*" }),
            Class::Invalid,
            "/etc/* is absolute, but patterns match paths below path; put the folder in path \
             and a relative pattern, such as **/*.rs, in pattern",
        ),
        (
            json!({ "pattern": "../outside/*" }),
            Class::Invalid,
            "../outside/* leaves the searched folder; put the folder to search in path",
        ),
        (
            json!({ "pattern": "src/" }),
            Class::Invalid,
            "src/ ends with /, so it could match only folders, and find_files lists files; \
             use src/** for the files below it",
        ),
        (
            json!({ "pattern": "[abc" }),
            Class::Invalid,
            "[abc is not a usable pattern: a [ has no closing ]",
        ),
        (
            json!({ "pattern": "*", "path": "../outside" }),
            Class::Invalid,
            "../outside is outside the working directory, and searches stay inside it",
        ),
        (
            json!({ "pattern": "*", "path": ".git" }),
            Class::Protected,
            ".git is inside version-control internals, which searches skip",
        ),
        (
            json!({ "pattern": "*", "path": "missing" }),
            Class::Missing,
            "missing does not exist",
        ),
        (
            json!({ "pattern": "*", "path": "notes.txt" }),
            Class::Invalid,
            "notes.txt is a file, not a folder",
        ),
        (
            json!({ "pattern": "*", "limit": 0 }),
            Class::Invalid,
            "limit counts from 1",
        ),
        (
            json!({ "pattern": "*", "count_only": "yes" }),
            Class::Invalid,
            "count_only must be true or false",
        ),
    ];
    for (arguments, expected, message) in cases {
        assert_eq!(
            refused(&mut files, arguments.clone()),
            (expected, message.to_owned()),
            "{arguments}"
        );
    }
    assert_eq!(files.folder("").unwrap(), files.root());
    assert_eq!(
        files.folder("../outside").unwrap_err().class,
        Class::Invalid
    );
}

#[test]
fn a_cancelled_search_says_it_was_stopped() {
    let scratch = repository();
    scratch.put("a.txt", "x");
    let mut files = scratch.files();
    let cancel = Cancel::new();
    cancel.cancel();
    let done = files
        .call(FIND, r#"{"pattern":"**"}"#, &cancel, &Rules::default())
        .unwrap()
        .unwrap();
    assert_eq!(
        done.output,
        "[No files match ** before the search stopped. The search was stopped, so more \
         files may match.]"
    );
    assert_eq!(done.found.unwrap().stopped, Some(Stopped::Cancelled));
}

#[test]
fn a_scripted_turn_finds_a_file_then_reads_it_by_the_path_it_was_given() {
    let scratch = repository();
    scratch.put("notes/todo.txt", "one\n");
    scratch.put("notes/done.md", "two\n");
    let mut files = scratch.files();
    let items = scripted(
        &mut files,
        vec![
            vec![call("f", FIND, json!({ "pattern": "**/*.txt" }))],
            vec![call("r", READ, json!({ "path": "notes/todo.txt" }))],
        ],
        |_| {},
    );
    let results = results(&items);
    assert_eq!(
        results[0],
        (
            Status::Done,
            "notes/todo.txt\n[1 file matches **/*.txt.]".to_owned()
        )
    );
    assert_eq!(results[1].0, Status::Done, "{results:?}");
    assert!(results[1].1.contains("     1\tone"), "{results:?}");
}

#[test]
fn a_scripted_turn_searches_file_contents_then_reads_the_line_it_found() {
    let scratch = repository();
    scratch.put(
        "src/lib.rs",
        "pub fn parse() {}\n\npub fn run() {\n    parse();\n}\n",
    );
    scratch.put("src/main.rs", "fn main() {}\n");
    let mut files = scratch.files();
    let items = scripted(
        &mut files,
        vec![
            vec![call(
                "s",
                SEARCH,
                json!({ "pattern": r"parse\(\)", "glob": "**/*.rs" }),
            )],
            vec![call(
                "r",
                READ,
                json!({ "path": "src/lib.rs", "offset": 4, "limit": 1 }),
            )],
        ],
        |_| {},
    );
    let results = results(&items);
    assert_eq!(
        results[0],
        (
            Status::Done,
            "src/lib.rs\n1:pub fn parse() {}\n4:    parse();\n[2 lines in 1 file match \
             parse\\(\\).]"
                .to_owned()
        )
    );
    assert_eq!(results[1].0, Status::Done, "{results:?}");
    assert!(
        results[1].1.starts_with("     4\t    parse();"),
        "{results:?}"
    );
}

fn deny(rules: &[&str]) -> Rules {
    Rules::new(
        rules
            .iter()
            .map(|rule| Rule::parse(Decision::Deny, rule).unwrap())
            .collect(),
    )
}

fn search_with(scratch: &Scratch, arguments: Value, rules: &Rules) -> String {
    Files::new(&scratch.0)
        .unwrap()
        .call(FIND, &arguments.to_string(), &Cancel::new(), rules)
        .unwrap()
        .unwrap()
        .output
}

#[test]
fn deny_rules_withhold_what_they_cover_and_skip_a_folder_they_cover_whole() {
    let scratch = repository();
    for name in ["a.txt", "app/.env", "app/main.rs", "secret/key.txt"] {
        scratch.put(name, "x");
    }
    for n in 0..40 {
        scratch.put(&format!("secret/many/{n}.txt"), "x");
    }
    let rules = deny(&["read_file:secret/**", "find_files:**/.env"]);
    assert_eq!(
        search_with(&scratch, json!({"pattern": "**"}), &rules),
        "a.txt\napp/main.rs\n[2 files match **. 1 matching file and 1 folder withheld by \
         deny rules.]"
    );
    assert_eq!(
        search_with(
            &scratch,
            json!({"pattern": "**", "count_only": true}),
            &rules
        ),
        "2 files match **. 1 matching file and 1 folder withheld by deny rules."
    );
    // Only folders the pattern could reach count.
    assert_eq!(
        search_with(&scratch, json!({"pattern": "app/*"}), &rules),
        "app/main.rs\n[1 file matches app/*. 1 matching file withheld by deny rules.]"
    );
    // A search of a folder the rules cover whole reads nothing.
    assert!(
        search_with(&scratch, json!({"pattern": "**", "path": "secret"}), &rules)
            .starts_with("[No files match ** in secret. 1 folder withheld by deny rules.")
    );
    assert_eq!(
        search_with(&scratch, json!({"pattern": "**"}), &Rules::default())
            .lines()
            .count(),
        45
    );

    // The walk never reads the covered folder: the root's four entries
    // and app's two are all it looks at.
    let walk = Walk::new(&scratch.0, "", Limits::SEARCH).unwrap();
    let withheld = Withheld::new(&rules, walk.root(), FIND);
    let mut seen = Vec::new();
    let ended = walk.run(
        &Cancel::new(),
        |folder| !withheld.folder(folder.path()),
        |file| {
            if !withheld.file(file) {
                seen.push(file.path().to_owned());
            }
            ControlFlow::Continue(())
        },
    );
    assert_eq!(seen, ["a.txt", "app/main.rs"]);
    assert_eq!(ended.entries, 6);
}

/// A deny rule governs the tool it names, and a `read_file` deny rule
/// every search too, since a search shows what a read would.
#[test]
fn each_search_honours_its_own_deny_rules_and_those_for_reads() {
    let scratch = repository();
    scratch.put("notes.txt", "x\n");
    scratch.put("secret/key.txt", "x\n");
    let find = |rules: &Rules| search_with(&scratch, json!({"pattern": "**"}), rules);
    let search = |rules: &Rules| {
        let arguments = json!({"pattern": "x", "files_only": true}).to_string();
        Files::new(&scratch.0)
            .unwrap()
            .call(SEARCH, &arguments, &Cancel::new(), rules)
            .unwrap()
            .unwrap()
            .output
    };
    let found = "notes.txt\nsecret/key.txt\n[2 files match **.]";
    let found_less = "notes.txt\n[1 file matches **. 1 folder withheld by deny rules.]";
    let searched = "notes.txt\nsecret/key.txt\n[2 files have lines that match x.]";
    let searched_less = "notes.txt\n[1 file has lines that match x. 1 folder withheld by deny \
                         rules was not searched.]";
    assert_eq!(find(&Rules::default()), found);
    assert_eq!(search(&Rules::default()), searched);
    for (rule, find_output, search_output) in [
        ("read_file:secret/**", found_less, searched_less),
        ("find_files:secret/**", found_less, searched),
        ("search_files:secret/**", found, searched_less),
    ] {
        let rules = deny(&[rule]);
        assert_eq!(find(&rules), find_output, "find_files with {rule}");
        assert_eq!(search(&rules), search_output, "search_files with {rule}");
    }
}

#[cfg(unix)]
#[test]
fn a_link_is_withheld_when_a_read_of_it_would_be_denied() {
    let scratch = repository();
    scratch.put("notes.txt", "x");
    scratch.put("secret/key.txt", "x");
    std::os::unix::fs::symlink(scratch.path("secret/key.txt"), scratch.path("key.txt")).unwrap();
    std::os::unix::fs::symlink(scratch.path("notes.txt"), scratch.path("more.txt")).unwrap();
    assert_eq!(
        search_with(
            &scratch,
            json!({"pattern": "*.txt"}),
            &deny(&["read_file:secret/**"])
        ),
        "more.txt\nnotes.txt\n[2 files match *.txt. 1 matching file withheld by deny rules.]"
    );
}

#[test]
fn batch_edit_matches_original_bytes_and_previews_one_atomic_change() {
    let scratch = Scratch::new();
    scratch.put("a", "\u{feff}one\r\ntwo\nthree one\n");
    let mut files = scratch.files();
    read(&mut files, "a");
    let args = json!({"path":"a","edits":[
        {"old_text":"three","new_text":"one"},
        {"old_text":"one","new_text":"two","replace_all":true},
        {"old_text":"two","new_text":"three"}
    ]});
    let preview = files.preview(EDIT, &args.to_string()).unwrap().unwrap();
    assert!(!preview.diff.contains("+two one") && preview.diff.contains("+one two"));
    let result = run(&mut files, EDIT, args).unwrap();
    assert!(!result.contains("@@"));
    assert_eq!(
        scratch.get("a"),
        "\u{feff}two\r\nthree\none two\n".as_bytes()
    );
    assert_eq!(files.changes().len(), 1);
}

#[test]
fn batch_edit_refuses_overlap_misses_ambiguity_and_omissions_before_writing() {
    let scratch = Scratch::new();
    scratch.put("a", "abc abc def");
    let mut files = scratch.files();
    read(&mut files, "a");
    for (old, new, reason) in [
        ("ef", "x", "overlap"),
        ("absent", "x", "does not occur"),
        ("abc", "x", "2 times"),
        ("abc abc", "// ... rest of code ...", "placeholder"),
    ] {
        let args = json!({"path":"a","edits":[{"old_text":"def","new_text":"d"},{"old_text":old,"new_text":new}]});
        let failure = run(&mut files, EDIT, args).unwrap_err();
        assert!(
            failure.message.contains("edit 2") && failure.message.contains(reason),
            "{failure}"
        );
    }
    for args in [
        json!({"path":"a","edits":[]}),
        json!({"path":"a","old_text":"def","new_text":"x","edits":[]}),
        json!({"path":"a","old_text":"def","new_text":"rest of code…"}),
        json!({"path":"a","old_text":"abc","new_text":"x","replace_all":"true"}),
    ] {
        assert!(run(&mut files, EDIT, args).is_err());
    }
    assert_eq!(scratch.get("a"), b"abc abc def");
    assert!(files.changes().is_empty());
}

#[test]
fn review_keeps_the_complete_hunk_and_the_original_preview() {
    let scratch = Scratch::new();
    scratch.put("a.txt", numbered(1..=100));
    let mut files = scratch.files();
    read(&mut files, "a.txt");
    let args = json!({"path":"a.txt","content":numbered(101..=200)}).to_string();
    let short = files.preview(WRITE, &args).unwrap().unwrap();
    assert!(short.diff.contains("120 more changed lines"));
    let (same, full) = files.review_preview(WRITE, &args).unwrap().unwrap();
    assert_eq!(same, short);
    let full = full.unwrap();
    assert_eq!(full.endings, vec![LineEnding::Lf; 200]);
    let full = full.text;
    assert!(full.contains("-line 100\n+line 101\n"));
    assert!(full.ends_with("+line 200\n"));
}
