//! The index, the mention parser and the read that guards a later edit.

use std::fs;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axio_core::permission::{Decision, Rule, Rules};

use super::*;
use crate::files::tests::Scratch;
use crate::files::{Class, EDIT};

fn repository() -> Scratch {
    let scratch = Scratch::new();
    fs::create_dir(scratch.path(".git")).unwrap();
    scratch
}

fn touch(path: &std::path::Path, when: SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(when)
        .unwrap();
}

fn rules(text: &str) -> Rules {
    Rules::new(vec![Rule::parse(Decision::Deny, text).unwrap()])
}

#[test]
fn the_index_lists_the_walk_and_withholds_ignored_and_denied_paths() {
    let scratch = repository();
    scratch.put(".gitignore", "skip.txt\nbuild/\n");
    scratch.put("skip.txt", "hidden\n");
    scratch.put("build/out.txt", "built\n");
    scratch.put("keep.txt", "visible\n");
    scratch.put("secret/key.txt", "s3cret-value\n");
    scratch.put("notes/a.txt", "alpha\n");
    let index = Index::build(&scratch.0, &rules("read_file:secret/**"), &Cancel::new()).unwrap();
    let mut paths = index.query("", index.len());
    paths.sort();
    assert_eq!(paths, [".gitignore", "keep.txt", "notes/a.txt"]);
    assert!(!index.contains("skip.txt"));
    assert!(!index.contains("secret/key.txt"));
    assert!(!index.contains("build/out.txt"));
    assert!(index.stopped().is_none());
}

#[test]
fn an_empty_query_lists_recent_files_first_and_a_typed_query_filters() {
    let scratch = repository();
    let older = scratch.put("src/main.rs", "fn main() {}\n");
    let newer = scratch.put("src/mention.rs", "mod mention;\n");
    let readme = scratch.put("README.md", "Read me\n");
    touch(&older, UNIX_EPOCH + Duration::from_secs(10));
    touch(&newer, UNIX_EPOCH + Duration::from_secs(50));
    touch(&readme, UNIX_EPOCH + Duration::from_secs(20));
    let index = Index::build(&scratch.0, &Rules::default(), &Cancel::new()).unwrap();
    assert_eq!(index.query("", 1), ["src/mention.rs"]);
    assert_eq!(index.query("men", 8), ["src/mention.rs"]);
    assert_eq!(index.query("MAIN", 8), ["src/main.rs"]);
    assert!(index.query("readme", 8).contains(&"README.md"));
    assert!(index.query("no-such", 8).is_empty());
}

#[test]
fn only_an_exact_path_or_a_line_range_is_attached() {
    let index = Index::from_listed(
        vec![
            ("notes/a.txt".into(), UNIX_EPOCH),
            ("notes/b.txt".into(), UNIX_EPOCH),
            ("src".into(), UNIX_EPOCH),
        ],
        None,
    );
    let text = "see @notes/a.txt and @notes/b.txt:2-4 then @notes and @src/missing";
    let found = specs(text, &index);
    assert_eq!(
        found,
        [
            Spec {
                path: "notes/a.txt".into(),
                start: None,
                end: None,
            },
            Spec {
                path: "notes/b.txt".into(),
                start: Some(2),
                end: Some(4),
            },
        ]
    );
    // `@src` is the file `src`, not a prefix of something else.
    assert_eq!(specs("@src", &index)[0].path, "src");
    assert!(specs("@notes/a", &index).is_empty());
    assert_eq!(specs("@src @src @src:1-2 @src:1-2", &index).len(), 2);
    assert!(has_token("look @notes/a"));
    assert!(!has_token("mail me@example.test"));
}

#[test]
fn the_cursor_token_is_the_mention_being_typed() {
    let text = "look @notes/a.txt:10-40 now";
    let at = text.find("@notes").unwrap() + "@notes/a".len();
    let token = token_at(text, at).unwrap();
    assert_eq!(token.query, "notes/a.txt");
    assert_eq!(token.suffix, ":10-40");
    assert!(
        token_at("mail me@host", text.len().min(6)).is_none()
            || token_at("mail me@host", 7).is_none()
    );
    assert!(token_at("mail me@host", 9).is_none());
    let bare = "@";
    assert_eq!(token_at(bare, 1).unwrap().query, "");
    assert!(token_at("done @file ", 11).is_none());
}

#[test]
fn a_range_reads_those_lines_and_a_changed_file_is_stale() {
    let scratch = repository();
    let mut lines = String::new();
    for number in 1..=45 {
        lines.push_str(&format!("line {number:02}\n"));
    }
    scratch.put("notes/a.txt", &lines);
    let index = Index::build(&scratch.0, &Rules::default(), &Cancel::new()).unwrap();
    let spec = specs("please @notes/a.txt:10-40", &index)
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(spec.start, Some(10));
    assert_eq!(spec.end, Some(40));
    let mut files = crate::files::Files::new(&scratch.0).unwrap();
    let read = read(&mut files, &spec).unwrap();
    assert!(read.output.contains("line 10"), "{}", read.output);
    assert!(read.output.contains("line 40"), "{}", read.output);
    assert!(!read.output.contains("line 09"), "{}", read.output);
    assert!(!read.output.contains("line 41"), "{}", read.output);
    let prompt = with_reads(
        "please @notes/a.txt:10-40",
        &[(&spec, read.output.as_str())],
    );
    assert!(prompt.contains("line 10") && prompt.contains("line 40"));
    assert!(!prompt.contains("line 09") && !prompt.contains("line 41"));

    scratch.put("notes/a.txt", "rewritten\n");
    let stale = files
        .call(
            EDIT,
            r#"{"path":"notes/a.txt","old_text":"line 10","new_text":"changed"}"#,
            &Cancel::new(),
            &Rules::default(),
        )
        .unwrap()
        .unwrap_err();
    assert_eq!(stale.class, Class::Stale);
    assert_eq!(
        fs::read(scratch.path("notes/a.txt")).unwrap(),
        b"rewritten\n"
    );
}

#[test]
fn an_unchanged_file_can_be_edited_after_it_was_attached() {
    let scratch = repository();
    scratch.put("notes/a.txt", "alpha\n");
    let index = Index::build(&scratch.0, &Rules::default(), &Cancel::new()).unwrap();
    let spec = specs("@notes/a.txt", &index).into_iter().next().unwrap();
    let mut files = crate::files::Files::new(&scratch.0).unwrap();
    read(&mut files, &spec).unwrap();
    let edited = files
        .call(
            EDIT,
            r#"{"path":"notes/a.txt","old_text":"alpha","new_text":"beta"}"#,
            &Cancel::new(),
            &Rules::default(),
        )
        .unwrap()
        .unwrap();
    assert!(edited.output.contains("Edited"), "{}", edited.output);
    assert_eq!(fs::read(scratch.path("notes/a.txt")).unwrap(), b"beta\n");
}

/// Times queries over an index of 100,000 paths. Run it on a hosted runner
/// with `--release --ignored`. It fails when the nearest-rank p95 is above
/// 16 ms, or 24 ms on Windows. Debug builds are not timed.
#[test]
#[ignore]
fn querying_one_hundred_thousand_paths() {
    let listed: Vec<_> = (0..100_000)
        .map(|index| {
            (
                format!(
                    "pkg{:02}/mod{}/f{:04}.rs",
                    index / 1000,
                    (index / 100) % 10,
                    index
                ),
                UNIX_EPOCH + Duration::from_secs(index),
            )
        })
        .collect();
    let index = Index::from_listed(listed, None);
    assert_eq!(index.len(), 100_000);
    let queries = ["", "f1234", "mod3", "pkg07/mod1", "ZZZ", "f0"];
    for query in queries {
        let _ = index.query(query, 8);
    }
    let mut samples = Vec::new();
    for round in 0..40 {
        let query = queries[round % queries.len()];
        let start = std::time::Instant::now();
        let hits = index.query(query, 8);
        samples.push(start.elapsed());
        if query.is_empty() || query == "f1234" {
            assert!(!hits.is_empty(), "{query}");
        }
    }
    samples.sort();
    let p95 = samples[(samples.len() * 95 - 1) / 100];
    let milliseconds = p95.as_secs_f64() * 1000.0;
    println!(
        "file mention query over 100,000 paths: p95 {milliseconds:.2} ms, \
         median {:.2} ms, {} samples",
        samples[samples.len() / 2].as_secs_f64() * 1000.0,
        samples.len()
    );
    if cfg!(debug_assertions) {
        return;
    }
    let budget = if cfg!(windows) { 24.0 } else { 16.0 };
    assert!(
        milliseconds <= budget,
        "p95 {milliseconds:.2} ms is above the {budget:.0} ms budget"
    );
}

fn odd() -> Index {
    Index::from_listed(
        vec![
            ("my notes/café plan.md".into(), UNIX_EPOCH),
            ("say \"hi\".txt".into(), UNIX_EPOCH),
            ("a.txt".into(), UNIX_EPOCH),
            ("a.txt:3".into(), UNIX_EPOCH),
            ("日本/メモ.txt".into(), UNIX_EPOCH),
        ],
        None,
    )
}

fn whole(path: &str) -> Spec {
    Spec {
        path: path.into(),
        start: None,
        end: None,
    }
}

#[test]
fn a_quoted_mention_names_a_path_with_spaces_quotes_or_a_colon() {
    let index = odd();
    let text = r#"see @"my notes/café plan.md":2-3 and @"say \"hi\".txt" then @日本/メモ.txt"#;
    assert_eq!(
        specs(text, &index),
        [
            Spec {
                path: "my notes/café plan.md".into(),
                start: Some(2),
                end: Some(3),
            },
            whole("say \"hi\".txt"),
            whole("日本/メモ.txt"),
        ]
    );
    // Quoting decides between a file named `a.txt:3` and line 3 of `a.txt`.
    assert_eq!(specs(r#"@"a.txt:3""#, &index), [whole("a.txt:3")]);
    let line = Spec {
        path: "a.txt".into(),
        start: Some(3),
        end: Some(3),
    };
    assert_eq!(specs(r#"@"a.txt":3"#, &index), [line]);
    // An unquoted name keeps its earlier meaning: the exact file first.
    assert_eq!(specs("@a.txt:3", &index), [whole("a.txt:3")]);
    // An unfinished quote or a part of a spaced name attaches nothing.
    assert!(specs(r#"@"my notes/café plan.md"#, &index).is_empty());
    assert!(specs("@my notes/café plan.md", &index).is_empty());
    // Each label reads back as the same selection.
    for spec in [
        whole("my notes/café plan.md"),
        whole("say \"hi\".txt"),
        whole("a.txt:3"),
        whole("日本/メモ.txt"),
    ] {
        assert_eq!(
            specs(&spec.label(), &index),
            std::slice::from_ref(&spec),
            "{}",
            spec.label()
        );
    }
    assert_eq!(whole("a.txt").label(), "@a.txt");
    assert_eq!(whole("a.txt:3").label(), r#"@"a.txt:3""#);
}

#[test]
fn the_cursor_token_can_be_quoted_and_unicode_queries_match() {
    let text = r#"look @"my notes/caf":4 now"#;
    let at = text.find("caf").unwrap() + 2;
    let token = token_at(text, at).unwrap();
    assert_eq!(token.query, "my notes/caf");
    assert_eq!(token.suffix, ":4");
    assert_eq!(&text[token.span.clone()], r#"@"my notes/caf":4"#);
    // A quote still open runs to the cursor's end of the text.
    let open = r#"@"my no"#;
    let token = token_at(open, open.len()).unwrap();
    assert_eq!(token.query, "my no");
    assert_eq!(token.span, 0..open.len());
    let index = odd();
    assert_eq!(index.query("café", 8), ["my notes/café plan.md"]);
    assert_eq!(index.query("メモ", 8), ["日本/メモ.txt"]);
}
