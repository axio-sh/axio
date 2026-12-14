//! Each test searches a synthetic tree in its own temporary folder, which
//! it removes on drop. Most trees hold `.git`, so they are a repository's
//! top and no ignore file of a folder above them applies.

use std::fs;
use std::ops::ControlFlow;
use std::path::Path;

use axio_core::permission::{Decision, Rule, Rules};
use serde_json::{Value, json};

use super::matcher::{self, CHECK_BYTES, Matcher, Required, Scan};
use crate::Cancel;
use crate::files::tests::Scratch;
use crate::files::walk::Stopped;
use crate::files::{Class, Done, FIND_PATHS, Failure, Files, Found, READ_BYTES, SEARCH};

fn repository() -> Scratch {
    let scratch = Scratch::new();
    scratch.put(".git/HEAD", "ref: refs/heads/main\n");
    scratch
}

fn call(scratch: &Scratch, arguments: Value, rules: &Rules) -> Result<Done, Failure> {
    call_in(&scratch.0, arguments, rules)
}

fn call_in(root: &Path, arguments: Value, rules: &Rules) -> Result<Done, Failure> {
    Files::new(root)
        .unwrap()
        .call(SEARCH, &arguments.to_string(), &Cancel::new(), rules)
        .expect("a file tool")
}

fn search(scratch: &Scratch, arguments: Value) -> String {
    let done = call(scratch, arguments, &Rules::default()).unwrap();
    assert_eq!(done.seen, None);
    done.output
}

fn with(scratch: &Scratch, arguments: Value, rules: &Rules) -> String {
    call(scratch, arguments, rules).unwrap().output
}

fn refused(root: &Path, arguments: Value) -> (Class, String) {
    let failure = call_in(root, arguments, &Rules::default()).expect_err("a failure");
    (failure.class, failure.message)
}

fn rules(rules: &[(Decision, &str)]) -> Rules {
    Rules::new(
        rules
            .iter()
            .map(|(decision, rule)| Rule::parse(*decision, rule).unwrap())
            .collect(),
    )
}

#[test]
fn a_literal_search_matches_regular_expression_characters_as_written() {
    let scratch = repository();
    scratch.put(
        "src/lib.rs",
        "let total = values[0] + (a.b)*2;\nlet other = values0 + aXb;\n",
    );
    assert_eq!(
        search(
            &scratch,
            json!({ "pattern": "values[0] + (a.b)*", "literal": true })
        ),
        "src/lib.rs\n1:let total = values[0] + (a.b)*2;\n\
         [1 line in 1 file matches values[0] + (a.b)*.]"
    );
    // As a regular expression `.` matches any character, so both lines
    // match; as literal text only the first does.
    assert_eq!(
        search(&scratch, json!({ "pattern": "a.b" })),
        "src/lib.rs\n1:let total = values[0] + (a.b)*2;\n2:let other = values0 + aXb;\n\
         [2 lines in 1 file match a.b.]"
    );
    assert_eq!(
        search(&scratch, json!({ "pattern": "a.b", "literal": true })),
        "src/lib.rs\n1:let total = values[0] + (a.b)*2;\n[1 line in 1 file matches a.b.]"
    );
    // Text that is not a regular expression fails with the way out, and
    // is found as literal text.
    let (class, message) = refused(&scratch.0, json!({ "pattern": "values[" }));
    assert_eq!(class, Class::Invalid);
    assert!(
        message.starts_with("values[ is not a regular expression this search understands: ")
            && message.ends_with("To search for the text as written, set literal to true"),
        "{message}"
    );
    assert_eq!(
        search(&scratch, json!({ "pattern": "values[", "literal": true })),
        "src/lib.rs\n1:let total = values[0] + (a.b)*2;\n[1 line in 1 file matches values[.]"
    );
    // Literal text is never compiled as a regular expression, and neither
    // is searched as one when it is plain text.
    for (pattern, literal) in [("values[", true), ("(", true), ("values", false)] {
        assert!(
            Matcher::new(pattern, literal, false).unwrap().is_literal(),
            "{pattern}"
        );
    }
    assert!(!Matcher::new("a.b", false, false).unwrap().is_literal());
}

#[test]
fn results_stop_at_the_limit_and_say_how_many_more_exist() {
    let scratch = repository();
    scratch.put("a.txt", "todo one\nskip\ntodo two\n");
    scratch.put("b.txt", "todo three\n");
    scratch.put("c.txt", "nothing\ntodo four\ntodo five\n");
    let done = call(
        &scratch,
        json!({ "pattern": "todo", "limit": 2 }),
        &Rules::default(),
    )
    .unwrap();
    assert_eq!(
        done.output,
        "a.txt\n1:todo one\n3:todo two\n[Listed lines 1-2 of the 5 lines in 3 files that \
         match todo; 3 more are not listed. To see them, call again with offset 2, raise \
         limit (at most 500) or narrow the pattern, path or glob.]"
    );
    assert_eq!(
        done.found,
        Some(Found {
            matched: 3,
            listed: 2,
            lines: Some(5),
            stopped: None
        })
    );
    // The next page continues where the first stopped.
    assert_eq!(
        search(
            &scratch,
            json!({ "pattern": "todo", "limit": 2, "offset": 2 })
        ),
        "b.txt\n1:todo three\nc.txt\n2:todo four\n[Listed lines 3-4 of the 5 lines in 3 files \
         that match todo; 1 more is not listed. To see it, call again with offset 4, raise \
         limit (at most 500) or narrow the pattern, path or glob.]"
    );
    assert_eq!(
        search(&scratch, json!({ "pattern": "todo", "offset": 4 })),
        "c.txt\n3:todo five\n[Listed line 5 of the 5 lines in 3 files that match todo, the \
         last of them.]"
    );
    assert_eq!(
        search(&scratch, json!({ "pattern": "todo", "offset": 9 })),
        "[Offset 9 is past the end of the 5 lines in 3 files that match todo; nothing is \
         listed.]"
    );
    // Files and counts page by file.
    assert_eq!(
        search(
            &scratch,
            json!({ "pattern": "todo", "files_only": true, "limit": 2 })
        ),
        "a.txt\nb.txt\n[Listed files 1-2 of the 3 files with lines that match todo; 1 more is \
         not listed. To see it, call again with offset 2, raise limit (at most 500) or narrow \
         the pattern, path or glob.]"
    );
    let done = call(
        &scratch,
        json!({ "pattern": "todo", "files_only": true }),
        &Rules::default(),
    )
    .unwrap();
    assert_eq!(
        done.output,
        "a.txt\nb.txt\nc.txt\n[3 files have lines that match todo.]"
    );
    assert_eq!(done.found.unwrap().lines, None);
    assert_eq!(
        search(&scratch, json!({ "pattern": "todo", "count_only": true })),
        "a.txt:2\nb.txt:1\nc.txt:2\n[5 lines in 3 files match todo.]"
    );
    assert_eq!(
        search(
            &scratch,
            json!({ "pattern": "todo", "count_only": true, "offset": 1, "limit": 1 })
        ),
        "b.txt:1\n[Listed file 2 of the 3 files with the 5 lines that match todo; 1 more is \
         not listed. To see it, call again with offset 2, raise limit (at most 500) or narrow \
         the pattern, path or glob.]"
    );
    assert_eq!(
        search(&scratch, json!({ "pattern": "absent" })),
        "[No lines match absent. Ignored paths are skipped; name an ignored folder in path \
         to search it.]"
    );
}

#[test]
fn long_lists_stop_at_the_byte_cap() {
    let scratch = repository();
    let line = format!("{} needle\n", "x".repeat(440));
    scratch.put("wide.txt", line.repeat(300));
    let done = call(
        &scratch,
        json!({ "pattern": "needle", "limit": FIND_PATHS }),
        &Rules::default(),
    )
    .unwrap();
    let listed = done.found.unwrap().listed;
    let (lines, note) = done.output.rsplit_once('\n').unwrap();
    assert!(lines.len() <= READ_BYTES, "{}", lines.len());
    assert!(listed > 100 && listed < 300, "{listed}");
    assert_eq!(
        note,
        format!(
            "[Listed lines 1-{listed} of the 300 lines in 1 file that match needle; {} more \
             are not listed. To see them, call again with offset {listed} or narrow the \
             pattern, path or glob.]",
            300 - listed
        )
    );
}

#[test]
fn a_cancelled_search_stops_and_says_so() {
    let scratch = repository();
    scratch.put("a.txt", "todo\n");
    let cancel = Cancel::new();
    cancel.cancel();
    let done = Files::new(&scratch.0)
        .unwrap()
        .call(SEARCH, r#"{"pattern": "todo"}"#, &cancel, &Rules::default())
        .unwrap()
        .unwrap();
    assert_eq!(
        done.output,
        "[No lines match todo before the search stopped. The search was stopped, so more lines \
         may match.]"
    );
    assert_eq!(done.found.unwrap().stopped, Some(Stopped::Cancelled));
    // A file named in path stops too.
    let done = Files::new(&scratch.0)
        .unwrap()
        .call(
            SEARCH,
            r#"{"pattern": "todo", "path": "a.txt"}"#,
            &cancel,
            &Rules::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(done.found.unwrap().stopped, Some(Stopped::Cancelled));
}

#[test]
fn a_scan_checks_for_cancellation_between_matches_and_blocks_of_text() {
    let mut folded = String::new();
    // Before each search for the next match.
    let text = "hit\n".repeat(10);
    let literal = Matcher::new("hit", true, false).unwrap();
    let mut checks = 0;
    let mut found = 0;
    let scan = literal.scan(
        &text,
        &mut folded,
        &mut || {
            checks += 1;
            checks == 4
        },
        |_| {
            found += 1;
            ControlFlow::Continue(())
        },
    );
    assert_eq!((scan, found), (Scan::Cancelled, 3));

    // A regular expression without literal text to find scans in blocks,
    // checking before each.
    let text = "0123456789abcdef\n".repeat(64 << 10);
    let regex = Matcher::new(r"\d[a-f][g-z]", false, false).unwrap();
    assert_eq!(regex.required(), None);
    let mut checks = 0;
    let scan = regex.scan(
        &text,
        &mut folded,
        &mut || {
            checks += 1;
            false
        },
        |_| ControlFlow::Continue(()),
    );
    assert_eq!(scan, Scan::Done);
    assert!(checks >= text.len() / (CHECK_BYTES + 17), "{checks}");
    let mut checks = 0;
    let scan = regex.scan(
        &text,
        &mut folded,
        &mut || {
            checks += 1;
            checks == 3
        },
        |_| ControlFlow::Continue(()),
    );
    assert_eq!((scan, checks), (Scan::Cancelled, 3));
}

#[test]
fn binary_files_are_skipped_and_counted() {
    let scratch = repository();
    scratch.put("a.txt", "needle\n");
    scratch.put("image.png", b"needle\0\x89PNG");
    scratch.put("data.bin", b"\0\0needle");
    // A NUL byte past the first 8 KiB does not make a file binary.
    let mut late = "x".repeat(8 << 10).into_bytes();
    late.extend_from_slice(b"\nneedle\n\0\n");
    scratch.put("late.txt", late);
    let done = call(&scratch, json!({ "pattern": "needle" }), &Rules::default()).unwrap();
    assert_eq!(
        done.output,
        "a.txt\n1:needle\nlate.txt\n2:needle\n[2 lines in 2 files match needle. 2 binary files \
         were skipped.]"
    );
    assert_eq!(done.found.unwrap().matched, 2);
    assert_eq!(
        search(
            &scratch,
            json!({ "pattern": "needle", "path": "image.png" })
        ),
        "[No lines match needle in image.png. 1 binary file was skipped. Ignored paths are \
         skipped; name an ignored folder in path to search it.]"
    );
}

#[test]
fn files_over_the_size_limit_are_skipped_and_counted() {
    let scratch = repository();
    let mut large = "needle\n".repeat((crate::files::FILE_LIMIT / 7) + 1);
    large.truncate(crate::files::FILE_LIMIT + 1);
    scratch.put("large.txt", large);
    scratch.put("small.txt", "needle\n");
    assert_eq!(
        search(&scratch, json!({ "pattern": "needle" })),
        "small.txt\n1:needle\n[1 line in 1 file matches needle. 1 file over 8 MiB was skipped.]"
    );
}

#[test]
fn deny_rules_keep_what_they_cover_out_of_matches_counts_and_totals() {
    let scratch = repository();
    for (name, text) in [
        ("a.txt", "key = 1\n"),
        ("app/.env", "key = 3\n"),
        ("app/main.rs", "key\n"),
        ("private/p.txt", "key\n"),
        ("secret/key.txt", "key = 2\n"),
        ("secret/deep/k.txt", "key\n"),
    ] {
        scratch.put(name, text);
    }
    let denied = rules(&[
        (Decision::Deny, "read_file:secret/**"),
        (Decision::Deny, "search_files:**/.env"),
        (Decision::Deny, "search_files:private/**"),
    ]);
    let done = call(&scratch, json!({ "pattern": "key" }), &denied).unwrap();
    assert_eq!(
        done.output,
        "a.txt\n1:key = 1\napp/main.rs\n1:key\n[2 lines in 2 files match key. 1 file and 2 \
         folders withheld by deny rules were not searched.]"
    );
    assert_eq!(
        done.found,
        Some(Found {
            matched: 2,
            listed: 2,
            lines: Some(2),
            stopped: None
        })
    );
    assert_eq!(
        with(
            &scratch,
            json!({ "pattern": "key", "count_only": true }),
            &denied
        ),
        "a.txt:1\napp/main.rs:1\n[2 lines in 2 files match key. 1 file and 2 folders withheld \
         by deny rules were not searched.]"
    );
    assert_eq!(
        with(
            &scratch,
            json!({ "pattern": "key", "files_only": true, "limit": 1 }),
            &denied
        ),
        "a.txt\n[Listed file 1 of the 2 files with lines that match key; 1 more is not listed. \
         To see it, call again with offset 1, raise limit (at most 500) or narrow the pattern, \
         path or glob. 1 file and 2 folders withheld by deny rules were not searched.]"
    );
    // Naming a withheld folder or file reads nothing from it.
    for path in ["secret", "secret/key.txt", "private"] {
        let output = with(&scratch, json!({ "pattern": "key", "path": path }), &denied);
        assert!(
            output.starts_with(&format!("[No lines match key in {path}. 1 ")),
            "{output}"
        );
        assert!(output.contains("withheld by deny rules was not searched."));
    }
    // Without the rules every file matches.
    assert_eq!(
        call(&scratch, json!({ "pattern": "key" }), &Rules::default())
            .unwrap()
            .found
            .unwrap()
            .lines,
        Some(6)
    );
}

#[cfg(unix)]
#[test]
fn a_link_is_withheld_when_a_read_of_its_target_would_be_denied() {
    let scratch = repository();
    scratch.put("notes.txt", "key\n");
    scratch.put("secret/key.txt", "key\n");
    std::os::unix::fs::symlink(scratch.path("secret/key.txt"), scratch.path("key.txt")).unwrap();
    std::os::unix::fs::symlink(scratch.path("notes.txt"), scratch.path("more.txt")).unwrap();
    let denied = rules(&[(Decision::Deny, "read_file:secret/**")]);
    assert_eq!(
        with(&scratch, json!({ "pattern": "key" }), &denied),
        "more.txt\n1:key\nnotes.txt\n1:key\n[2 lines in 2 files match key. 1 file and 1 folder \
         withheld by deny rules were not searched.]"
    );
    let output = with(
        &scratch,
        json!({ "pattern": "key", "path": "key.txt" }),
        &denied,
    );
    assert!(output.starts_with("[No lines match key in key.txt. 1 file withheld"));
}

#[test]
fn read_file_ask_rules_keep_a_files_lines_out_of_a_search() {
    let scratch = repository();
    scratch.put("notes/open.txt", "plan\n");
    scratch.put("notes/private.txt", "plan\n");
    scratch.put("notes/draft.md", "plan\n");
    let asking = rules(&[
        (Decision::Ask, "read_file:notes/private.txt"),
        (Decision::Ask, "read_file:**/*.md"),
    ]);
    assert_eq!(
        with(&scratch, json!({ "pattern": "plan" }), &asking),
        "notes/open.txt\n1:plan\n[1 line in 1 file matches plan. 2 files were not searched, \
         since reading them needs approval; read them with read_file.]"
    );
    // A search_files ask rule judges the call by the path it searches,
    // before it runs, so once approved the search reads every file.
    for rule in ["search_files", "search_files:**/*.md"] {
        assert_eq!(
            with(
                &scratch,
                json!({ "pattern": "plan" }),
                &rules(&[(Decision::Ask, rule)])
            ),
            "notes/draft.md\n1:plan\nnotes/open.txt\n1:plan\nnotes/private.txt\n1:plan\n[3 \
             lines in 3 files match plan.]",
            "{rule}"
        );
    }
    // An allow rule does not lift an ask rule.
    let both = rules(&[
        (Decision::Allow, "read_file"),
        (Decision::Ask, "read_file:notes/private.txt"),
    ]);
    assert!(
        with(&scratch, json!({ "pattern": "plan" }), &both).ends_with(
            "1 file was not searched, since reading it needs approval; read it with \
                        read_file.]"
        )
    );
}

#[test]
fn long_lines_are_cut_around_the_match() {
    let scratch = repository();
    let wide = format!("{}needle{}", "a".repeat(3000), "b".repeat(3000));
    scratch.put("min.js", format!("{}\n{wide}\n", "c".repeat(1000)));
    let output = search(&scratch, json!({ "pattern": "needle", "context": 1 }));
    assert_eq!(
        output,
        format!(
            "min.js\n1-{}… [line shortened, 1000 bytes in all]\n2:…{}needle{}… [line \
             shortened, 6006 bytes in all]\n[1 line in 1 file matches needle.]",
            "c".repeat(500),
            "a".repeat(125),
            "b".repeat(369)
        )
    );
    // Cuts fall on character boundaries.
    scratch.put(
        "min.js",
        format!("{}needle{}\n", "é".repeat(1000), "ü".repeat(1000)),
    );
    let output = search(&scratch, json!({ "pattern": "needle" }));
    assert!(output.contains("needle"), "{output}");
    assert!(
        output.contains("[line shortened, 4006 bytes in all]"),
        "{output}"
    );
}

#[test]
fn text_that_is_not_utf8_is_searched_with_replacement_characters() {
    let scratch = repository();
    scratch.put("latin.txt", b"caf\xe9 needle\nplain\n");
    scratch.put("other.txt", b"\xff\xfe no match\n");
    scratch.put("utf8.txt", "needle in caf\u{e9}\n");
    let done = call(&scratch, json!({ "pattern": "needle" }), &Rules::default()).unwrap();
    assert_eq!(
        done.output,
        "latin.txt\n1:caf\u{fffd} needle\nutf8.txt\n1:needle in caf\u{e9}\n[2 lines in 2 files \
         match needle. 1 file with matches is not valid UTF-8: invalid bytes show as \u{fffd}, \
         and read_file cannot open it.]"
    );
    // A pattern can match around the replaced byte.
    assert_eq!(
        search(&scratch, json!({ "pattern": r"caf.\s" })),
        "latin.txt\n1:caf\u{fffd} needle\n[1 line in 1 file matches caf.\\s. 1 file with \
         matches is not valid UTF-8: invalid bytes show as \u{fffd}, and read_file cannot open \
         it.]"
    );
}

#[test]
fn ignore_case_folds_ascii_letters_in_both_modes() {
    let scratch = repository();
    scratch.put(
        "f.txt",
        "Needle\nNEEDLE here\nneedle\nnope\n\u{c9}cole\n\u{e9}cole\n",
    );
    let lines = |arguments: Value| {
        call(&scratch, arguments, &Rules::default())
            .unwrap()
            .found
            .unwrap()
            .lines
            .unwrap()
    };
    assert_eq!(lines(json!({ "pattern": "needle" })), 1);
    assert_eq!(lines(json!({ "pattern": "needle", "literal": true })), 1);
    assert_eq!(
        lines(json!({ "pattern": "needle", "ignore_case": true })),
        3
    );
    assert_eq!(
        lines(json!({ "pattern": "NEEDLE", "literal": true, "ignore_case": true })),
        3
    );
    assert_eq!(
        lines(json!({ "pattern": "ne+dle$", "ignore_case": true })),
        2
    );
    // Letters outside ASCII keep their case.
    assert_eq!(
        lines(json!({ "pattern": "\u{e9}cole", "literal": true, "ignore_case": true })),
        1
    );
    assert_eq!(
        lines(json!({ "pattern": "\u{e9}col+e", "ignore_case": true })),
        1
    );
}

#[test]
fn context_lines_surround_matches_without_repeating_or_hiding_one() {
    let scratch = repository();
    scratch.put(
        "f.txt",
        "l1\nl2\nhit3\nl4\nhit5\nl6\nl7\nl8\nl9\nl10\nhit11\nl12\n",
    );
    assert_eq!(
        search(&scratch, json!({ "pattern": "hit", "context": 2 })),
        "f.txt\n1-l1\n2-l2\n3:hit3\n4-l4\n5:hit5\n6-l6\n7-l7\n--\n9-l9\n10-l10\n11:hit11\n\
         12-l12\n[3 lines in 1 file match hit.]"
    );
    // Context stops short of a match that is skipped or not listed.
    assert_eq!(
        search(
            &scratch,
            json!({ "pattern": "hit", "context": 3, "offset": 1, "limit": 1 })
        ),
        "f.txt\n4-l4\n5:hit5\n6-l6\n7-l7\n8-l8\n[Listed line 2 of the 3 lines in 1 file that \
         match hit; 1 more is not listed. To see it, call again with offset 2, raise limit (at \
         most 500) or narrow the pattern, path or glob.]"
    );
    scratch.put("near.txt", "hit1\nhit2\nl3\nhit4\nl5\n");
    assert_eq!(
        search(
            &scratch,
            json!({ "pattern": "hit", "path": "near.txt", "context": 3, "offset": 2 })
        ),
        "near.txt\n3-l3\n4:hit4\n5-l5\n[Listed line 3 of the 3 lines in 1 file that match hit \
         in near.txt, the last of them.]"
    );
    // Line endings are not shown, and anchors see the line without them.
    scratch.put("crlf.txt", "a\r\nhit\r\nb\r\n");
    assert_eq!(
        search(
            &scratch,
            json!({ "pattern": "^hit$", "path": "crlf.txt", "context": 1 })
        ),
        "crlf.txt\n1-a\n2:hit\n3-b\n[1 line in 1 file matches ^hit$ in crlf.txt.]"
    );
}

#[test]
fn a_search_covers_a_folder_or_one_file_and_skips_what_git_ignores() {
    let scratch = repository();
    scratch.put(".gitignore", "target/\n*.log\n");
    scratch.put("src/main.rs", "fn main() { run(); }\n");
    scratch.put("src/lib.rs", "pub fn run() {}\n");
    scratch.put("docs/run.md", "run it\n");
    scratch.put("target/debug/gen.rs", "fn run() {}\n");
    scratch.put("debug.log", "run\n");
    scratch.put(".hidden/tool.rs", "run\n");
    assert_eq!(
        search(&scratch, json!({ "pattern": "run" })),
        ".hidden/tool.rs\n1:run\ndocs/run.md\n1:run it\nsrc/lib.rs\n1:pub fn run() {}\n\
         src/main.rs\n1:fn main() { run(); }\n[4 lines in 4 files match run.]"
    );
    assert_eq!(
        search(&scratch, json!({ "pattern": "run", "glob": "**/*.rs" })),
        ".hidden/tool.rs\n1:run\nsrc/lib.rs\n1:pub fn run() {}\nsrc/main.rs\n1:fn main() { \
         run(); }\n[3 lines in 3 files match run.]"
    );
    assert_eq!(
        search(
            &scratch,
            json!({ "pattern": "run", "glob": "*.rs", "path": "src" })
        ),
        "src/lib.rs\n1:pub fn run() {}\nsrc/main.rs\n1:fn main() { run(); }\n[2 lines in 2 \
         files match run in src.]"
    );
    // A folder or file named in path is searched even when ignored.
    assert_eq!(
        search(&scratch, json!({ "pattern": "run", "path": "target" })),
        "target/debug/gen.rs\n1:fn run() {}\n[1 line in 1 file matches run in target.]"
    );
    assert_eq!(
        search(&scratch, json!({ "pattern": "run", "path": "debug.log" })),
        "debug.log\n1:run\n[1 line in 1 file matches run in debug.log.]"
    );
    let absolute = scratch.path("src/lib.rs");
    assert_eq!(
        search(
            &scratch,
            json!({ "pattern": "run", "path": absolute.to_str().unwrap() })
        ),
        "src/lib.rs\n1:pub fn run() {}\n[1 line in 1 file matches run in src/lib.rs.]"
    );
    // A glob applies to a named file's name.
    assert!(
        search(
            &scratch,
            json!({ "pattern": "run", "path": "src/main.rs", "glob": "*.md" })
        )
        .starts_with("[No lines match run in src/main.rs.")
    );
    let files = Files::new(&scratch.0).unwrap();
    assert_eq!(files.searched("").unwrap(), files.root());
    assert_eq!(
        files.searched("src/lib.rs").unwrap(),
        files.root().join("src").join("lib.rs")
    );
}

#[test]
fn a_regular_expression_reads_each_line_alone() {
    let scratch = repository();
    scratch.put("f.txt", "a\n\nfoo\nbar\n");
    scratch.put("empty.txt", "");
    // An empty line matches; the end of the file is not a line.
    assert_eq!(
        search(&scratch, json!({ "pattern": "^$" })),
        "f.txt\n2:\n[1 line in 1 file matches ^$.]"
    );
    assert_eq!(
        search(&scratch, json!({ "pattern": "^", "count_only": true })),
        "f.txt:4\n[4 lines in 1 file match ^.]"
    );
    // A match never spans a line ending.
    assert!(search(&scratch, json!({ "pattern": r"foo\sbar" })).starts_with("[No lines match"));
    assert!(search(&scratch, json!({ "pattern": "foo\nbar" })).starts_with("[No lines match"));
    // A byte-order mark is not part of the first line.
    scratch.put("bom.rs", "\u{feff}fn main() {}\n");
    assert_eq!(
        search(&scratch, json!({ "pattern": "^fn", "path": "bom.rs" })),
        "bom.rs\n1:fn main() {}\n[1 line in 1 file matches ^fn in bom.rs.]"
    );
}

#[test]
fn unusable_patterns_paths_and_options_are_refused() {
    let scratch = repository();
    scratch.put("work/.git/HEAD", "x");
    scratch.put("work/notes.txt", "x");
    scratch.put("outside/secret.txt", "x");
    let work = scratch.path("work");
    let cases = [
        (
            json!({ "pattern": "" }),
            Class::Invalid,
            "the pattern is empty",
        ),
        (
            json!({ "pattern": "a\nb", "literal": true }),
            Class::Invalid,
            "the pattern holds a line break, but lines are searched one at a time, so it \
             cannot match; search for one line of it",
        ),
        (
            json!({ "pattern": "x".repeat(4097) }),
            Class::Invalid,
            "the pattern is 4097 bytes, and at most 4096 are searched for",
        ),
        (
            json!({ "pattern": "x", "files_only": true, "count_only": true }),
            Class::Invalid,
            "files_only and count_only cannot both be true",
        ),
        (
            json!({ "pattern": "x", "context": 11 }),
            Class::Invalid,
            "context is at most 10 lines",
        ),
        (
            json!({ "pattern": "x", "limit": 0 }),
            Class::Invalid,
            "limit counts from 1",
        ),
        (
            json!({ "pattern": "x", "literal": "yes" }),
            Class::Invalid,
            "literal must be true or false",
        ),
        (
            json!({ "pattern": "x", "glob": "/etc/*" }),
            Class::Invalid,
            "/etc/* is absolute, but globs match paths below path; put the folder in path and \
             a relative glob, such as **/*.rs, in glob",
        ),
        (
            json!({ "pattern": "x", "glob": "src/" }),
            Class::Invalid,
            "src/ ends with /, so it could match only folders, and search_files searches \
             files; use src/** for the files below it",
        ),
        (
            json!({ "pattern": "x", "path": "../outside" }),
            Class::Invalid,
            "../outside is outside the working directory, and searches stay inside it",
        ),
        (
            json!({ "pattern": "x", "path": "../outside/secret.txt" }),
            Class::Invalid,
            "../outside/secret.txt is outside the working directory, and searches stay inside it",
        ),
        (
            json!({ "pattern": "x", "path": ".git" }),
            Class::Protected,
            ".git is inside version-control internals, which searches skip",
        ),
        (
            json!({ "pattern": "x", "path": ".git/HEAD" }),
            Class::Protected,
            ".git/HEAD is inside version-control internals, which searches skip",
        ),
        (
            json!({ "pattern": "x", "path": "missing" }),
            Class::Missing,
            "missing does not exist",
        ),
    ];
    for (arguments, class, message) in cases {
        assert_eq!(
            refused(&work, arguments.clone()),
            (class, message.to_owned()),
            "{arguments}"
        );
    }
}

#[test]
fn text_every_match_holds_is_read_from_the_pattern_conservatively() {
    let found = |pattern| matcher::required(pattern).map(|Required { text, whole }| (text, whole));
    let some = |text: &str, whole| Some((text.to_owned(), whole));
    assert_eq!(found("parse_config"), some("parse_config", true));
    assert_eq!(found(r"a\.b\(c\)"), some("a.b(c)", true));
    assert_eq!(found(r"fn\s+parse_\w+"), some("parse_", false));
    assert_eq!(found("fo?o"), some("f", false));
    assert_eq!(found("ab*c"), some("a", false));
    assert_eq!(found("ab+c"), some("ab", false));
    assert_eq!(found("x{2}yz"), some("yz", false));
    assert_eq!(found("abc{0}d"), some("ab", false));
    assert_eq!(found("abc{,2}d"), some("ab", false));
    assert_eq!(found("[abc]def"), some("def", false));
    assert_eq!(found("[]abc]x"), some("x", false));
    assert_eq!(found("(abc)?de"), some("de", false));
    assert_eq!(found(r"\x41BC"), some("BC", false));
    assert_eq!(found(r"\u{263A}xy"), some("xy", false));
    assert_eq!(found(r"\b{start}word"), some("word", false));
    assert_eq!(found("^impl Foo$"), some("impl Foo", false));
    for none in ["foo|bar", "(?i)foo", "(?x)a b", ".*", r"\d+", "a?", "(abc)"] {
        assert_eq!(found(none), None, "{none}");
    }
}

/// Every pattern finds exactly the lines a regular expression matches
/// when each line is searched alone, whatever text narrows its search.
#[test]
fn narrowing_by_required_text_never_misses_or_adds_a_line() {
    let text = [
        "foo",
        "FOO",
        "fooo",
        "fbar",
        "foobar",
        "f bar",
        "a.b",
        "axb",
        "abbc",
        "ac",
        "abc",
        "a]b",
        "a}b",
        "x12y",
        "x1y",
        "user_id",
        "caf\u{e9}",
        "CAF\u{c9}",
        "foo bar",
        "foo   bar",
        "AbC",
        "x\r",
        "10px",
        "a+b",
        "qz",
        "q123z",
        "impl Foo",
        " impl Foo ",
        "word",
        "a word",
        "sword",
        "",
        "\u{263A}xy",
        "ABC",
        "fn parse_config()",
        "fn  parse_x",
        "deadbeef",
    ]
    .join("\n");
    let text = format!("{text}\r\nlast");
    let patterns = [
        "foo",
        "fo+",
        "fo?o",
        "f(oo)?bar",
        "a.b",
        r"a\.b",
        "x{0}y",
        "ab{2}c",
        "ab{0,2}c",
        "ab*c",
        "a[bc]d",
        "[a-z]+_id",
        r"\bfoo\b",
        "foo|bar",
        "(?i)foo",
        "^foo",
        "foo$",
        r"\x41BC",
        r"\d+px",
        r"a\+b",
        "caf\u{e9}",
        " foo ",
        "a]b",
        "a}b",
        r"foo\s+bar",
        "foo.*bar",
        "(foo)bar",
        "(?:foo)bar",
        "[[:alpha:]]x",
        r"q\w*z",
        r"x\d{2,}y",
        "^impl Foo$",
        r"\bword\b",
        r"\b{start}word",
        "^$",
        "x$",
        r"\u{263A}x",
        "fn +parse_",
        r"[^a]bc",
        "d[aeiou]+db",
        "abc{1}",
    ];
    let mut folded = String::new();
    for pattern in patterns {
        for ignore_case in [false, true] {
            let Ok(matcher) = Matcher::new(pattern, false, ignore_case) else {
                panic!("{pattern} does not compile");
            };
            let regex = regex_lite::RegexBuilder::new(pattern)
                .case_insensitive(ignore_case)
                .build()
                .unwrap();
            let expected: Vec<usize> = text
                .split('\n')
                .map(|line| line.strip_suffix('\r').unwrap_or(line))
                .enumerate()
                .filter(|(_, line)| regex.is_match(line))
                .map(|(index, _)| index + 1)
                .collect();
            let mut found = Vec::new();
            let scan = matcher.scan(&text, &mut folded, &mut || false, |line| {
                found.push(line.number);
                ControlFlow::Continue(())
            });
            assert_eq!(scan, Scan::Done);
            assert_eq!(
                found,
                expected,
                "{pattern} ignoring case {ignore_case}, narrowed by {:?}",
                matcher.required()
            );
        }
    }
}

/// Searches a synthetic tree of 100,000 files: 100 packages of 10 modules
/// of 100 source files, each about 1 KiB, with one file in 100 naming
/// the identifier searched for. It times the walk alone, a literal
/// search, a regular expression narrowed by text it requires, one that
/// requires none, a search that ignores case, and how long a search takes
/// to stop once cancelled. Run it by hand with `--release --ignored --nocapture`; it
/// reports and does not judge, since the time depends on the file system
/// and its cache.
#[test]
#[ignore]
fn searching_a_hundred_thousand_files() {
    use std::time::{Duration, Instant};

    let scratch = repository();
    scratch.put(".gitignore", "/target/\n");
    let body = (0..30)
        .map(|line| format!("    let value_{line} = compute(input, {line}); // step\n"))
        .collect::<String>();
    let mut files = 0;
    for package in 0..100 {
        for module in 0..10 {
            let folder = scratch.path(&format!("pkg{package:02}/mod{module}"));
            fs::create_dir_all(&folder).unwrap();
            for file in 0..100 {
                let named = if file == 42 {
                    "fn handle_request_42() {}\n"
                } else {
                    ""
                };
                fs::write(
                    folder.join(format!("f{file:02}.rs")),
                    format!("fn f{file}() {{\n{body}{named}}}\n"),
                )
                .unwrap();
                files += 1;
            }
        }
    }
    assert_eq!(files, 100_000);
    let runs = 5;
    let mut report = Vec::new();
    // The walk alone, for comparison: find_files counting every file.
    let mut walks = Vec::new();
    for _ in 0..runs {
        let start = Instant::now();
        let done = Files::new(&scratch.0)
            .unwrap()
            .call(
                crate::files::FIND,
                r#"{"pattern": "**", "count_only": true}"#,
                &Cancel::new(),
                &Rules::default(),
            )
            .unwrap()
            .unwrap();
        walks.push(start.elapsed());
        assert_eq!(done.found.unwrap().matched, files + 1);
    }
    walks.sort();
    report.push(format!(
        "find_files count of every file: median {:.0} ms, slowest {:.0} ms",
        walks[runs / 2].as_secs_f64() * 1000.0,
        walks[runs - 1].as_secs_f64() * 1000.0
    ));
    let mut time = |label: &str, arguments: Value, lines: usize| {
        let mut times = Vec::new();
        for _ in 0..runs {
            let start = Instant::now();
            let done = call(&scratch, arguments.clone(), &Rules::default()).unwrap();
            times.push(start.elapsed());
            let found = done.found.unwrap();
            assert_eq!(found.stopped, None, "{label}");
            assert_eq!(found.lines, Some(lines), "{label}");
        }
        times.sort();
        report.push(format!(
            "{label}: median {:.0} ms, slowest {:.0} ms",
            times[runs / 2].as_secs_f64() * 1000.0,
            times[runs - 1].as_secs_f64() * 1000.0
        ));
    };
    time(
        "literal handle_request",
        json!({ "pattern": "handle_request", "literal": true }),
        1000,
    );
    time(
        r"regex fn\s+handle_\w+",
        json!({ "pattern": r"fn\s+handle_\w+" }),
        1000,
    );
    time(
        "literal HANDLE_REQUEST ignoring case",
        json!({ "pattern": "HANDLE_REQUEST", "literal": true, "ignore_case": true }),
        1000,
    );
    time(
        r"regex \d{3}\)",
        json!({ "pattern": r"\d{3}\)", "count_only": true }),
        0,
    );
    // Cancellation: a search that requires no text is stopped from
    // another thread once it has run for a while.
    let mut stops = Vec::new();
    for _ in 0..9 {
        let cancel = Cancel::new();
        let root = scratch.0.clone();
        let search = {
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                let done = Files::new(&root)
                    .unwrap()
                    .call(
                        SEARCH,
                        r#"{"pattern": "\\d{3}\\)", "count_only": true}"#,
                        &cancel,
                        &Rules::default(),
                    )
                    .unwrap()
                    .unwrap();
                (Instant::now(), done.found.unwrap().stopped)
            })
        };
        std::thread::sleep(Duration::from_millis(200));
        let cancelled = Instant::now();
        cancel.cancel();
        let (ended, stopped) = search.join().unwrap();
        assert_eq!(stopped, Some(Stopped::Cancelled));
        stops.push(ended.duration_since(cancelled));
    }
    stops.sort();
    report.push(format!(
        "cancel to return: median {:.2} ms, slowest {:.2} ms of {}",
        stops[stops.len() / 2].as_secs_f64() * 1000.0,
        stops[stops.len() - 1].as_secs_f64() * 1000.0,
        stops.len()
    ));
    println!(
        "Searched {files} files ({runs} runs each):\n{}",
        report.join("\n")
    );
}
