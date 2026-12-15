//! Each test walks a synthetic tree in its own temporary folder, which it
//! removes on drop. Most trees hold an empty `.git` folder, so they are a
//! repository's top and no ignore file of a folder above them applies.

use std::cell::Cell;
use std::fs;
use std::ops::ControlFlow;
use std::time::Duration;

use super::*;
use crate::files::tests::Scratch;

const FIXTURE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/gitignore.txt"
));

fn repository() -> Scratch {
    let scratch = Scratch::new();
    fs::create_dir(scratch.path(".git")).unwrap();
    scratch
}

fn walk(scratch: &Scratch, folder: &str) -> Walk {
    Walk::new(&scratch.0, folder, Limits::SEARCH).unwrap()
}

fn paths(walk: &Walk) -> Vec<String> {
    let (paths, ended) = walk.paths(&Cancel::new());
    assert_eq!(ended.stopped, None, "{ended:?}");
    paths
}

struct Case {
    title: String,
    unix: bool,
    root: String,
    files: Vec<(String, String)>,
    checks: Vec<(bool, String)>,
}

/// Reads the cases in the fixture's format, described at its top.
fn cases() -> Vec<Case> {
    let mut cases: Vec<Case> = Vec::new();
    let mut block: Option<usize> = None;
    for line in FIXTURE.split('\n') {
        if let Some(title) = line.strip_prefix("== ") {
            cases.push(Case {
                title: title.to_owned(),
                unix: title.starts_with("[unix] "),
                root: String::new(),
                files: Vec::new(),
                checks: Vec::new(),
            });
            block = None;
            continue;
        }
        let Some(case) = cases.last_mut() else {
            continue;
        };
        if let Some(path) = line.strip_prefix("-- ") {
            case.files.push((path.to_owned(), String::new()));
            block = Some(case.files.len() - 1);
        } else if let Some(path) = line.strip_prefix("+ ") {
            case.checks.push((false, path.replace('␠', " ")));
            block = None;
        } else if let Some(path) = line.strip_prefix("- ") {
            case.checks.push((true, path.replace('␠', " ")));
            block = None;
        } else if let Some(root) = line.strip_prefix("@ root ") {
            case.root = root.to_owned();
            block = None;
        } else if let Some(index) = block {
            let line = line.replace('␠', " ").replace('␍', "\r");
            case.files[index].1.push_str(&line);
            case.files[index].1.push('\n');
        }
    }
    cases
}

#[test]
fn the_gitignore_cases_agree_with_git() {
    let cases = cases();
    assert_eq!(cases.len(), 31);
    for case in cases {
        if case.unix && cfg!(windows) {
            continue;
        }
        let scratch = repository();
        for (path, text) in &case.files {
            scratch.put(path, text.trim_end_matches('\n').to_owned() + "\n");
        }
        for (_, path) in &case.checks {
            if !case.files.iter().any(|(file, _)| file == path) {
                scratch.put(path, "x\n");
            }
        }
        let root = scratch.path(&case.root);
        let prefix = if case.root.is_empty() {
            String::new()
        } else {
            format!("{}/", case.root)
        };
        let mut expected: Vec<String> = case
            .checks
            .iter()
            .filter(|(ignored, path)| !ignored && path.starts_with(&prefix))
            .map(|(_, path)| path[prefix.len()..].to_owned())
            .collect();
        expected.sort();
        let (mut found, ended) = Walk::new(&root, "", Limits::SEARCH)
            .unwrap()
            .paths(&Cancel::new());
        assert_eq!(ended.stopped, None);
        found.sort();
        assert_eq!(found, expected, "{}", case.title);
    }
}

#[test]
fn files_come_in_name_order_folder_by_folder_with_forward_slashes() {
    let scratch = repository();
    for name in [
        "b.txt", "a.rs", "a/c/d.rs", "a/b.rs", "A.md", ".hidden", "a b",
    ] {
        scratch.put(name, "x");
    }
    assert_eq!(
        paths(&walk(&scratch, "")),
        [
            ".hidden", "A.md", "a/b.rs", "a/c/d.rs", "a b", "a.rs", "b.txt"
        ]
    );
    let walk = walk(&scratch, "a");
    assert_eq!(walk.folder(), "a");
    let mut seen = Vec::new();
    walk.run(
        &Cancel::new(),
        |_| true,
        |file| {
            assert!(file.full().ends_with(Path::new(file.within())));
            assert!(file.is_exact() && !file.is_link());
            seen.push((file.path().to_owned(), file.within().to_owned()));
            ControlFlow::Continue(())
        },
    );
    assert_eq!(
        seen,
        [
            ("a/b.rs".into(), "b.rs".into()),
            ("a/c/d.rs".into(), "c/d.rs".into())
        ]
    );
}

#[test]
fn a_folder_argument_takes_either_separator_where_the_platform_does() {
    let scratch = repository();
    scratch.put("sub/deep/x.txt", "x");
    let walk = Walk::new(&scratch.0, "sub/deep", Limits::SEARCH).unwrap();
    assert_eq!(walk.folder(), "sub/deep");
    assert_eq!(paths(&walk), ["sub/deep/x.txt"]);
    #[cfg(windows)]
    {
        let walk = Walk::new(&scratch.0, "sub\\deep", Limits::SEARCH).unwrap();
        assert_eq!(walk.folder(), "sub/deep");
        assert_eq!(paths(&walk), ["sub/deep/x.txt"]);
    }
    let absolute = scratch.path("sub");
    let walk = Walk::new(&scratch.0, absolute.to_str().unwrap(), Limits::SEARCH).unwrap();
    assert_eq!(walk.folder(), "sub");
}

#[test]
fn version_control_internals_are_never_walked() {
    let scratch = repository();
    for name in [
        ".git/config",
        ".hg/store",
        ".jj/repo",
        ".svn/entries",
        "vendor/.git",
        "src/a.rs",
    ] {
        scratch.put(name, "x");
    }
    assert_eq!(paths(&walk(&scratch, "")), ["src/a.rs"]);
}

#[test]
fn a_nested_repository_starts_its_own_rules() {
    let scratch = repository();
    scratch.put(".gitignore", "*.txt\n");
    scratch.put("top.txt", "x");
    scratch.put("inner/.git/info/exclude", "*.md\n");
    scratch.put("inner/a.txt", "x");
    scratch.put("inner/b.md", "x");
    scratch.put("inner/c.rs", "x");
    assert_eq!(
        paths(&walk(&scratch, "")),
        [".gitignore", "inner/a.txt", "inner/c.rs"]
    );
    // Walking inside it finds the same top.
    assert_eq!(
        paths(&walk(&scratch, "inner")),
        ["inner/a.txt", "inner/c.rs"]
    );
}

#[test]
fn a_linked_worktree_uses_the_exclude_file_of_its_main_repository() {
    let scratch = Scratch::new();
    scratch.put("main/.git/info/exclude", "*.tmp\n");
    scratch.put("main/.git/worktrees/wt/commondir", "../..\n");
    scratch.put("wt/.git", "gitdir: ../main/.git/worktrees/wt\n");
    scratch.put("wt/a.tmp", "x");
    scratch.put("wt/b.rs", "x");
    let walk = Walk::new(&scratch.path("wt"), "", Limits::SEARCH).unwrap();
    assert_eq!(paths(&walk), ["b.rs"]);
}

#[test]
fn a_subfolder_walk_keeps_the_rules_above_it_and_paths_from_the_root() {
    let scratch = repository();
    scratch.put(".gitignore", "*.log\n/app/tmp/\n");
    scratch.put("app/.gitignore", "!keep.log\n");
    for name in [
        "app/a.log",
        "app/keep.log",
        "app/tmp/x.txt",
        "app/src/main.rs",
    ] {
        scratch.put(name, "x");
    }
    assert_eq!(
        paths(&walk(&scratch, "app")),
        ["app/.gitignore", "app/keep.log", "app/src/main.rs"]
    );
}

#[test]
fn the_walked_folder_is_searched_even_when_a_rule_ignores_it() {
    let scratch = repository();
    scratch.put(".gitignore", "build/\n*.d\n");
    scratch.put("build/out.o", "x");
    scratch.put("build/out.d", "x");
    assert_eq!(paths(&walk(&scratch, "")), [".gitignore"]);
    assert_eq!(paths(&walk(&scratch, "build")), ["build/out.o"]);
}

#[test]
fn an_ignore_file_may_start_with_a_byte_order_mark() {
    let scratch = repository();
    scratch.put(".gitignore", "\u{feff}*.log\n");
    scratch.put("debug.log", "x");
    assert_eq!(paths(&walk(&scratch, "")), [".gitignore"]);
}

#[test]
fn a_folder_argument_must_be_a_folder_inside_the_root() {
    let scratch = repository();
    scratch.put("work/notes.txt", "x");
    scratch.put("work/.git/config", "x");
    scratch.put("outside/secret.txt", "x");
    let root = scratch.path("work");
    let class = |folder: &str| match Walk::new(&root, folder, Limits::SEARCH) {
        Ok(_) => None,
        Err(failure) => Some((failure.class, failure.message)),
    };
    let (outside, message) = class("../outside").unwrap();
    assert_eq!(outside, Class::Invalid);
    assert!(
        message.contains("outside the working directory"),
        "{message}"
    );
    let absolute = scratch.path("outside");
    assert_eq!(class(absolute.to_str().unwrap()).unwrap().0, Class::Invalid);
    assert_eq!(class(".git").unwrap().0, Class::Protected);
    assert_eq!(class("missing").unwrap().0, Class::Missing);
    let (file, message) = class("notes.txt").unwrap();
    assert_eq!(file, Class::Invalid);
    assert_eq!(message, "notes.txt is a file, not a folder");
    assert_eq!(class(""), None);
    assert_eq!(class("."), None);
    // Windows resolves `..` in the text before it looks for `sub`, so the
    // folder is the root. Elsewhere `sub` must exist for `..` to leave it.
    #[cfg(windows)]
    assert_eq!(class("./sub/.."), None);
    #[cfg(not(windows))]
    assert_eq!(
        class("./sub/.."),
        Some((Class::Missing, "./sub/.. does not exist".into()))
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(scratch.path("outside"), root.join("away")).unwrap();
        assert_eq!(class("away").unwrap().0, Class::Invalid);
    }
}

#[cfg(unix)]
#[test]
fn links_to_folders_are_not_followed_and_links_to_files_stay_inside() {
    use std::os::unix::fs::symlink;
    let scratch = repository();
    scratch.put("work/.git/config", "x");
    scratch.put("work/src/a.rs", "x");
    scratch.put("outside.txt", "secret");
    let work = scratch.path("work");
    symlink(work.join("src/a.rs"), work.join("alias.rs")).unwrap();
    symlink(scratch.path("outside.txt"), work.join("away.txt")).unwrap();
    symlink(work.join("src"), work.join("again")).unwrap();
    symlink(&scratch.0, work.join("up")).unwrap();
    symlink(work.join("loop-b"), work.join("loop-a")).unwrap();
    symlink(work.join("loop-a"), work.join("loop-b")).unwrap();
    symlink(work.join("missing"), work.join("broken")).unwrap();
    symlink(work.join(".git/config"), work.join("config")).unwrap();
    let walk = Walk::new(&work, "", Limits::SEARCH).unwrap();
    let mut found = Vec::new();
    let ended = walk.run(
        &Cancel::new(),
        |_| true,
        |file| {
            found.push((file.path().to_owned(), file.is_link()));
            ControlFlow::Continue(())
        },
    );
    assert_eq!(ended.stopped, None);
    assert_eq!(
        found,
        [
            ("alias.rs".to_owned(), true),
            ("src/a.rs".to_owned(), false)
        ]
    );
}

#[test]
fn the_entry_limit_stops_the_walk_and_says_so() {
    let scratch = repository();
    for name in ["a", "b", "c", "sub/d", "sub/e", "sub/f"] {
        scratch.put(name, "x");
    }
    // .git, a, b, c and sub, then three inside sub.
    let total = 8;
    let limited = |entries| {
        let walk = Walk::new(
            &scratch.0,
            "",
            Limits {
                entries,
                time: Duration::from_secs(10),
            },
        )
        .unwrap();
        walk.paths(&Cancel::new())
    };
    let (found, ended) = limited(total);
    assert_eq!(found.len(), 6);
    assert_eq!(ended.stopped, None);
    assert_eq!(ended.entries, total);
    let (found, ended) = limited(total - 1);
    assert_eq!(ended.stopped, Some(Stopped::Entries));
    assert_eq!(ended.entries, total - 1);
    assert_eq!(found, ["a", "b", "c"]);
}

#[test]
fn a_spent_time_limit_stops_the_walk_before_it_reads() {
    let scratch = repository();
    scratch.put("a", "x");
    let walk = Walk::new(
        &scratch.0,
        "",
        Limits {
            entries: 10,
            time: Duration::ZERO,
        },
    )
    .unwrap();
    let (found, ended) = walk.paths(&Cancel::new());
    assert!(found.is_empty());
    assert_eq!(ended.stopped, Some(Stopped::Time));
    assert_eq!(ended.entries, 0);
}

#[test]
fn cancelling_stops_the_walk_at_the_next_entry() {
    let scratch = repository();
    for name in ["a", "b", "sub/c", "sub/d"] {
        scratch.put(name, "x");
    }
    let walk = walk(&scratch, "");
    let cancel = Cancel::new();
    cancel.cancel();
    let (found, ended) = walk.paths(&cancel);
    assert!(found.is_empty());
    assert_eq!(ended.stopped, Some(Stopped::Cancelled));

    let cancel = Cancel::new();
    let visited = Cell::new(0);
    let ended = walk.run(
        &cancel,
        |_| true,
        |_| {
            visited.set(visited.get() + 1);
            cancel.cancel();
            ControlFlow::Continue(())
        },
    );
    assert_eq!(visited.get(), 1);
    assert_eq!(ended.stopped, Some(Stopped::Cancelled));
}

#[test]
fn the_visitor_can_stop_the_walk_and_enter_can_skip_folders() {
    let scratch = repository();
    for name in ["a", "skip/b", "skip/c", "take/d"] {
        scratch.put(name, "x");
    }
    let walk = walk(&scratch, "");
    let mut entered = Vec::new();
    let mut found = Vec::new();
    let ended = walk.run(
        &Cancel::new(),
        |folder| {
            entered.push(folder.within().to_owned());
            folder.within() != "skip"
        },
        |file| {
            found.push(file.path().to_owned());
            ControlFlow::Continue(())
        },
    );
    assert_eq!(entered, ["skip", "take"]);
    assert_eq!(found, ["a", "take/d"]);
    assert_eq!(ended.stopped, None);
    // .git, a, skip and take, then d: nothing inside skip was read.
    assert_eq!(ended.entries, 5);

    let ended = walk.run(&Cancel::new(), |_| true, |_| ControlFlow::Break(()));
    assert_eq!(ended.stopped, Some(Stopped::Visitor));

    // A folder is named from the working directory and from the walk.
    scratch.put("take/inner/e", "x");
    let mut named = Vec::new();
    Walk::new(&scratch.0, "take", Limits::SEARCH).unwrap().run(
        &Cancel::new(),
        |folder| {
            named.push((folder.path().to_owned(), folder.within().to_owned()));
            assert!(folder.full().ends_with("take/inner"));
            true
        },
        |_| ControlFlow::Continue(()),
    );
    assert_eq!(named, [("take/inner".to_owned(), "inner".to_owned())]);
}

#[cfg(unix)]
#[test]
fn an_unreadable_folder_is_skipped_and_counted() {
    use std::os::unix::fs::PermissionsExt;
    struct Restore(PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }
    let scratch = repository();
    scratch.put("a", "x");
    scratch.put("closed/b", "x");
    scratch.put("open/c", "x");
    let closed = scratch.path("closed");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    let _restore = Restore(closed.clone());
    if fs::read_dir(&closed).is_ok() {
        // Running with privileges that read any folder.
        return;
    }
    let (found, ended) = walk(&scratch, "").paths(&Cancel::new());
    assert_eq!(found, ["a", "open/c"]);
    assert_eq!(ended.stopped, None);
    assert_eq!(ended.unreadable, 1);
}

#[cfg(target_os = "linux")]
#[test]
fn names_that_are_not_valid_utf8_are_shown_with_replacement_characters() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let scratch = repository();
    scratch.put(".gitignore", "*.log\nskip?\n");
    let raw = |bytes: &[u8]| scratch.0.join(OsStr::from_bytes(bytes));
    fs::write(raw(b"bad\xff.txt"), "x").unwrap();
    fs::write(raw(b"gone\xfe.log"), "x").unwrap();
    fs::write(raw(b"skip\xfd"), "x").unwrap();
    fs::create_dir(raw(b"dir\xfc")).unwrap();
    fs::write(raw(b"dir\xfc/inner.txt"), "x").unwrap();
    let walk = walk(&scratch, "");
    let mut found = Vec::new();
    walk.run(
        &Cancel::new(),
        |_| true,
        |file| {
            assert!(file.full().exists());
            found.push((file.path().to_owned(), file.is_exact()));
            ControlFlow::Continue(())
        },
    );
    assert_eq!(
        found,
        [
            (".gitignore".to_owned(), true),
            ("bad\u{fffd}.txt".to_owned(), false),
            ("dir\u{fffd}/inner.txt".to_owned(), false),
        ]
    );
}

#[test]
fn paths_lists_the_files_a_run_visits() {
    let scratch = repository();
    scratch.put(".gitignore", "*.o\n");
    for name in ["x.o", "src/a.rs", "src/b.o", "README"] {
        scratch.put(name, "x");
    }
    let walk = walk(&scratch, "");
    let mut visited = Vec::new();
    walk.run(
        &Cancel::new(),
        |_| true,
        |file| {
            visited.push(file.path().to_owned());
            ControlFlow::Continue(())
        },
    );
    assert_eq!(paths(&walk), visited);
    assert_eq!(visited, [".gitignore", "README", "src/a.rs"]);
}

/// Prints how long walking a synthetic tree of 50,051 listed files takes:
/// 50 packages of 10 modules of 100 listed and 3 ignored files, each
/// package with its own `.gitignore`, and an ignored `gen` folder in
/// every module that the walk never reads. It times listing every path, as a file picker
/// would, a pruned walk that enters one module per package, and a
/// `find_files` count of every source file. Run it
/// by hand with `--release --ignored --nocapture`; it reports and does
/// not judge, since the time depends on the file system and its cache.
#[test]
#[ignore]
fn walking_fifty_thousand_files() {
    let scratch = repository();
    scratch.put(".gitignore", "*.log\n/target/\n");
    for package in 0..50 {
        let package = format!("pkg{package:02}");
        scratch.put(&format!("{package}/.gitignore"), "*.tmp\n!keep.tmp\ngen/\n");
        for module in 0..10 {
            let folder = format!("{package}/mod{module}");
            fs::create_dir_all(scratch.path(&folder)).unwrap();
            for file in 0..99 {
                fs::write(scratch.path(&format!("{folder}/f{file:02}.rs")), "x").unwrap();
            }
            for name in ["a.tmp", "b.tmp", "keep.tmp", "c.log"] {
                fs::write(scratch.path(&format!("{folder}/{name}")), "x").unwrap();
            }
            for file in 0..10 {
                scratch.put(&format!("{folder}/gen/g{file}.rs"), "x");
            }
        }
    }
    let walk = walk(&scratch, "");
    let mut times = Vec::new();
    let mut ended = None;
    for _ in 0..9 {
        let start = std::time::Instant::now();
        let (paths, end) = walk.paths(&Cancel::new());
        times.push(start.elapsed());
        // 99 sources and keep.tmp per module, and the ignore files.
        assert_eq!(paths.len(), 50 * (10 * 100 + 1) + 1);
        ended = Some(end);
    }
    let ended = ended.unwrap();
    assert_eq!(ended.stopped, None);
    times.sort();
    let mut pruned = Vec::new();
    for _ in 0..9 {
        let start = std::time::Instant::now();
        let mut found = 0;
        walk.run(
            &Cancel::new(),
            |folder| !folder.path().contains('/') || folder.path().ends_with("/mod3"),
            |_| {
                found += 1;
                ControlFlow::Continue(())
            },
        );
        pruned.push(start.elapsed());
        assert_eq!(found, 50 * 101 + 1);
    }
    pruned.sort();
    let mut files = crate::files::Files::new(&scratch.0).unwrap();
    let mut counted = Vec::new();
    for _ in 0..9 {
        let start = std::time::Instant::now();
        let done = files
            .call(
                crate::files::FIND,
                r#"{"pattern": "**/*.rs", "count_only": true}"#,
                &Cancel::new(),
                &axio_core::permission::Rules::default(),
            )
            .unwrap()
            .unwrap();
        counted.push(start.elapsed());
        assert_eq!(done.found.unwrap().matched, 50 * 10 * 99);
    }
    counted.sort();
    let ms = |duration: Duration| duration.as_secs_f64() * 1000.0;
    println!(
        "Listed {} files of {} entries in a median of {:.1} ms, slowest {:.1} ms; \
         a walk into one module per package took a median of {:.1} ms; counting \
         **/*.rs with find_files took a median of {:.1} ms; {} runs each.",
        50 * (10 * 100 + 1) + 1,
        ended.entries,
        ms(times[times.len() / 2]),
        ms(times[times.len() - 1]),
        ms(pruned[pruned.len() / 2]),
        ms(counted[counted.len() / 2]),
        times.len()
    );
}
