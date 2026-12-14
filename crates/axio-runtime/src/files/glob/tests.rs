use super::*;

fn parts(path: &str) -> impl Iterator<Item = &[u8]> + Clone {
    path.split('/').map(str::as_bytes)
}

fn search(pattern: &str, path: &str) -> bool {
    Glob::search(pattern).unwrap().matches(parts(path))
}

/// Each row is a pattern, then paths it matches and paths it does not,
/// separated by `|`.
fn table(rows: &[(&str, &str, &str)]) {
    for (pattern, yes, no) in rows {
        for path in yes.split('|').filter(|path| !path.is_empty()) {
            assert!(search(pattern, path), "{pattern} should match {path}");
        }
        for path in no.split('|').filter(|path| !path.is_empty()) {
            assert!(!search(pattern, path), "{pattern} should not match {path}");
        }
    }
}

#[test]
fn stars_and_question_marks_stay_within_a_folder() {
    table(&[
        ("*.rs", "main.rs|.rs|a.b.rs", "src/main.rs|main.rsx|main.r"),
        ("src/*.rs", "src/lib.rs", "src/a/lib.rs|lib.rs|src"),
        ("?.txt", "a.txt|é.txt", "ab.txt|.txt|a/b.txt"),
        ("a*b*c", "abc|aXbYc|abbbc", "ab|acb|a/b/c"),
        ("*", "a|.hidden", "a/b"),
        ("**b", "b|ab", "a/b"),
        ("a**", "a|abc", "a/b"),
    ]);
}

#[test]
fn a_double_star_segment_matches_any_number_of_folders() {
    table(&[
        ("**/*.rs", "main.rs|src/main.rs|a/b/c/d.rs", "main.c|src/rs"),
        ("src/**/*.rs", "src/a.rs|src/x/y/a.rs", "a.rs|lib/src/a.rs"),
        ("src/**", "src/a|src/a/b", "src|lib/a"),
        ("**", "a|a/b/c", ""),
        ("a/**/b", "a/b|a/x/b|a/x/y/b", "a/bb|x/a/b|a"),
        ("**/**/x", "x|a/x|a/b/x", "y"),
        ("***/x", "x|a/x", ""),
    ]);
}

#[test]
fn brackets_take_sets_ranges_classes_and_negations() {
    table(&[
        ("file[0-2].txt", "file0.txt|file2.txt", "file3.txt|file.txt"),
        ("[!a]*", "b|bc|é", "a|abc"),
        ("[^a]*", "b", "a"),
        ("[]x].c", "].c|x.c", "y.c"),
        ("[!]]", "a", "]"),
        ("[a-]", "a|-", "b"),
        ("[-a]", "a|-", "b"),
        ("v[[:digit:]]", "v1", "va|v"),
        ("[[:upper:][:digit:]]", "A|7", "a"),
        ("[[:alpha]", "a|[|:", "b"),
        ("[é-ê]", "é|ê", "e"),
        ("[\\]]", "]", "\\"),
        ("[a\\-z]", "a|-|z", "b"),
        ("[z-a]", "z", "a|m"),
    ]);
}

#[test]
fn a_backslash_makes_the_next_character_literal() {
    table(&[
        ("\\*", "*", "a"),
        ("a\\?", "a?", "ab"),
        ("\\[a]", "[a]", "a"),
        ("\\{a,b}", "{a,b}", "a|b"),
        ("\\\\", "\\", ""),
    ]);
}

#[test]
fn braces_choose_among_alternatives_in_search_patterns() {
    table(&[
        ("*.{rs,toml}", "a.rs|Cargo.toml", "a.md"),
        (
            "{src,tests}/**/*.rs",
            "src/a.rs|tests/b/c.rs",
            "benches/a.rs",
        ),
        ("{a,b{c,d}}", "a|bc|bd", "b|bcd"),
        ("{a}", "a", "{a}"),
        ("x{,y}", "x|xy", "y"),
        ("[{]a}", "{a}", "a"),
    ]);
    // Ignore files read braces as text.
    let glob = Glob::ignore("*.{js,ts}").unwrap();
    assert!(glob.matches(parts("b.{js,ts}")));
    assert!(!glob.matches(parts("a.js")));
}

#[test]
fn unusable_patterns_say_why() {
    for (pattern, reason) in [
        ("[abc", "a [ has no closing ]"),
        ("a\\", "the pattern ends with an unpaired \\"),
        ("{a,b", "a { has no closing }"),
        ("[[:word:]]", "[:word:] is not a character class"),
    ] {
        let error = Glob::search(pattern).unwrap_err();
        assert_eq!(error.to_string(), reason, "{pattern}");
    }
    // A closing brace on its own is text.
    assert!(search("a}", "a}"));
    let long = "a".repeat(PATTERN_BYTES + 1);
    assert_eq!(
        Glob::search(&long).unwrap_err().to_string(),
        format!("the pattern is longer than {PATTERN_BYTES} bytes")
    );
    assert!(Glob::ignore(&long).is_err());
    let deep = vec!["a"; 128].join("/");
    assert!(Glob::search(&deep).is_err());
    assert!(Glob::search(&vec!["a"; 127].join("/")).is_ok());
    let many = "{a,b}".repeat(7);
    assert_eq!(
        Glob::search(&many).unwrap_err().to_string(),
        "the braces expand to more than 64 patterns"
    );
}

#[test]
fn a_folder_that_cannot_hold_a_match_is_skipped() {
    let check = |pattern: &str, folder: &str, holds: bool| {
        let glob = Glob::search(pattern).unwrap();
        assert_eq!(glob.may_hold(parts(folder)), holds, "{pattern} in {folder}");
    };
    check("*.rs", "src", false);
    check("src/*.rs", "src", true);
    check("src/*.rs", "src/a", false);
    check("src/*.rs", "tests", false);
    check("src/**/*.rs", "src/a/b", true);
    check("**/*.rs", "anything/deep", true);
    check("{src,tests}/*.rs", "tests", true);
    check("{src,tests}/*.rs", "lib", false);
    check("a/**", "a", true);
    check("a/b", "a/b", false);
}

#[test]
fn names_that_are_not_valid_utf8_still_match_by_their_bytes() {
    let glob = Glob::search("a?c").unwrap();
    assert!(glob.matches([&b"a\xffc"[..]].into_iter()));
    assert!(!glob.matches([&b"a\xff\xfec"[..]].into_iter()));
    let glob = Glob::search("*.txt").unwrap();
    assert!(glob.matches([&b"\xff\xfe.txt"[..]].into_iter()));
    let glob = Glob::search("[!a]").unwrap();
    assert!(glob.matches([&b"\xff"[..]].into_iter()));
}

#[test]
fn a_plain_name_pattern_is_known_as_one() {
    assert!(Glob::search("*.rs").unwrap().is_name());
    assert!(Glob::search("{a,b}.rs").unwrap().is_name());
    assert!(!Glob::search("**/*.rs").unwrap().is_name());
    assert!(!Glob::search("{a,b/c}").unwrap().is_name());
}
