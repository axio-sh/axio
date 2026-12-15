//! Saved output tests: what a keeper saves, how the tool reads it back and
//! what it refuses.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use axio_core::Effect;
use serde_json::json;

use super::{Budget, NAME, Outputs};
use crate::Cancel;
use crate::process::Kept;

/// A private directory removed on drop, whatever the test's outcome.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "axio-outputs-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        Scratch(path)
    }

    fn outputs(&self) -> Outputs {
        Outputs::new(self.0.join("s.outputs"), Budget::default())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `count` numbered lines, as a command would print them.
fn lines(count: usize) -> Vec<u8> {
    (1..=count)
        .flat_map(|n| format!("line {n}\n").into_bytes())
        .collect()
}

/// Saves `bytes` through a keeper, a piece at a time.
fn save(outputs: &Outputs, bytes: &[u8]) -> Kept {
    let mut keeper = outputs.keeper();
    for piece in bytes.chunks(4096) {
        keeper.write(piece);
    }
    keeper.finish()
}

fn call(outputs: &Outputs, arguments: serde_json::Value) -> Result<String, String> {
    outputs.call(&arguments.to_string(), &Cancel::new())
}

#[test]
fn the_declaration_is_read_only() {
    let tool = Outputs::tool();
    assert_eq!(tool.name(), NAME);
    assert_eq!(tool.effect(), Effect::ReadOnly);
    assert!(tool.validate(r#"{"handle": "out-1"}"#).is_ok());
    assert!(
        tool.validate(r#"{"handle": "out-1", "offset": 3, "limit": 2, "pattern": "x"}"#)
            .is_ok()
    );
    assert!(tool.validate("{}").is_err());
    assert!(
        tool.validate(r#"{"handle": "out-1", "path": "/"}"#)
            .is_err()
    );
}

#[test]
fn a_saved_output_is_kept_byte_for_byte_and_read_by_range() {
    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    let bytes = lines(3000);
    assert_eq!(
        save(&outputs, &bytes),
        Kept::Saved {
            handle: "out-1".into(),
            bytes: bytes.len() as u64,
            complete: true,
        }
    );
    assert_eq!(fs::read(outputs.dir().join("out-1")).unwrap(), bytes);

    let text = call(
        &outputs,
        json!({"handle": "out-1", "offset": 1500, "limit": 3}),
    )
    .unwrap();
    assert_eq!(
        text,
        "  1500\tline 1500\n  1501\tline 1501\n  1502\tline 1502\n\
         [Lines 1500-1502 of 3000 in out-1. 1498 more lines: read again with offset 1503.]"
    );
    let text = call(&outputs, json!({"handle": "out-1", "offset": 2999})).unwrap();
    assert!(
        text.ends_with(
            "  3000\tline 3000\n[Lines 2999-3000 of 3000 in out-1, the end of the output.]"
        ),
        "{text}"
    );
    // A read with no limit stops at 2,000 lines.
    let text = call(&outputs, json!({"handle": "out-1"})).unwrap();
    assert!(
        text.contains("\n  2000\tline 2000\n[Lines 1-2000 of 3000"),
        "{text}"
    );
    let past = call(&outputs, json!({"handle": "out-1", "offset": 3001})).unwrap_err();
    assert_eq!(
        past,
        "invalid: offset 3001 is past the end; out-1 has 3000 lines"
    );
}

#[test]
fn a_long_line_is_shown_shortened_and_its_length_given() {
    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    let long = "x".repeat(5000);
    let bytes = format!("first\n{long}\nlast\n");
    save(&outputs, bytes.as_bytes());
    let text = call(&outputs, json!({"handle": "out-1"})).unwrap();
    let shown = format!(
        "     2\t{} … [line shortened, 5000 bytes in all]\n",
        "x".repeat(2000)
    );
    assert!(text.contains(&shown), "{text}");
    assert!(text.ends_with("     3\tlast\n[Lines 1-3 of 3 in out-1, the end of the output.]"));
}

#[test]
fn a_search_lists_matching_lines_from_an_offset() {
    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    let mut bytes = lines(3000);
    bytes.extend_from_slice(b"error: the build failed\r\n");
    save(&outputs, &bytes);

    let text = call(
        &outputs,
        json!({"handle": "out-1", "pattern": "^line 2[0-9]{2}5$", "limit": 2}),
    )
    .unwrap();
    assert_eq!(
        text,
        "2005:line 2005\n2015:line 2015\n\
         [2 matching lines listed, from line 1 to line 2015. More lines match after it: \
         search again with offset 2016.]"
    );
    let text = call(
        &outputs,
        json!({"handle": "out-1", "pattern": "ERROR:", "literal": true, "ignore_case": true}),
    )
    .unwrap();
    assert_eq!(
        text,
        "3001:error: the build failed\n[1 matching line from line 1 to the end of out-1.]"
    );
    let text = call(
        &outputs,
        json!({"handle": "out-1", "pattern": "line 1$", "offset": 2}),
    )
    .unwrap();
    assert_eq!(text, "[No line matches from line 2 to the end of out-1.]");
    let invalid = call(&outputs, json!({"handle": "out-1", "pattern": "("})).unwrap_err();
    assert!(invalid.starts_with("invalid: "), "{invalid}");
}

#[test]
fn a_cancelled_search_says_it_stopped() {
    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    save(&outputs, &lines(100));
    let cancel = Cancel::new();
    cancel.cancel();
    let text = outputs
        .call(r#"{"handle": "out-1", "pattern": "line"}"#, &cancel)
        .unwrap();
    assert_eq!(text, "[The search was stopped before it finished.]");
}

#[test]
fn handles_continue_after_a_reopen_and_partial_files_are_removed() {
    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    assert!(matches!(save(&outputs, b"one\n"), Kept::Saved { handle, .. } if handle == "out-1"));
    // A run killed while saving leaves a partial file.
    fs::write(outputs.dir().join("out-7.partial"), "cut short").unwrap();

    let reopened = scratch.outputs();
    assert!(matches!(save(&reopened, b"two\n"), Kept::Saved { handle, .. } if handle == "out-8"));
    assert!(!reopened.dir().join("out-7.partial").exists());
    assert_eq!(
        call(&reopened, json!({"handle": "out-1"})).unwrap(),
        "     1\tone\n[Lines 1-1 of 1 in out-1, the end of the output.]"
    );
    // Nothing is created until something is saved.
    let empty = Outputs::new(scratch.0.join("other.outputs"), Budget::default());
    drop(empty.keeper());
    assert!(!scratch.0.join("other.outputs").exists());
}

#[test]
fn an_output_past_its_cap_keeps_its_start() {
    let scratch = Scratch::new();
    let outputs = Outputs::new(
        scratch.0.join("s.outputs"),
        Budget {
            output: 1000,
            session: 1 << 20,
        },
    );
    let bytes = lines(1000);
    assert_eq!(
        save(&outputs, &bytes),
        Kept::Saved {
            handle: "out-1".into(),
            bytes: 1000,
            complete: false,
        }
    );
    assert_eq!(
        fs::read(outputs.dir().join("out-1")).unwrap(),
        &bytes[..1000]
    );
}

#[test]
fn the_session_budget_refuses_output_past_it() {
    let scratch = Scratch::new();
    let budget = Budget {
        output: 1000,
        session: 1500,
    };
    let outputs = Outputs::new(scratch.0.join("s.outputs"), budget);
    let bytes = lines(1000);
    assert!(matches!(
        save(&outputs, &bytes),
        Kept::Saved { bytes: 1000, .. }
    ));
    assert!(matches!(
        save(&outputs, &bytes),
        Kept::Saved {
            bytes: 500,
            complete: false,
            ..
        }
    ));
    let Kept::Failed(reason) = save(&outputs, &bytes) else {
        panic!("saved past the session's budget");
    };
    assert_eq!(
        reason,
        "this session has already saved 1500 bytes of output, its limit"
    );
    // The budget counts what earlier runs saved too.
    let reopened = Outputs::new(scratch.0.join("s.outputs"), budget);
    assert!(matches!(save(&reopened, &bytes), Kept::Failed(_)));
}

#[test]
fn unknown_and_malformed_handles_are_refused() {
    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    assert_eq!(
        call(&outputs, json!({"handle": "out-1"})).unwrap_err(),
        "missing: no output is saved as out-1 in this session"
    );
    save(&outputs, b"saved\n");
    assert_eq!(
        call(&outputs, json!({"handle": "out-2"})).unwrap_err(),
        "missing: no output is saved as out-2 in this session"
    );
    for handle in [
        "",
        "out-0",
        "out-01",
        "out-1.partial",
        "../out-1",
        "out-1/",
        "OUT-1",
    ] {
        assert_eq!(
            call(&outputs, json!({"handle": handle})).unwrap_err(),
            "invalid: a handle is out- and a number, as a cut result names it",
            "{handle}"
        );
    }
    for arguments in [
        json!({"handle": "out-1", "offset": 0}),
        json!({"handle": "out-1", "limit": 0}),
        json!({"handle": 1}),
        json!({"handle": "out-1", "literal": "yes"}),
    ] {
        let failure = call(&outputs, arguments.clone()).unwrap_err();
        assert!(failure.starts_with("invalid: "), "{arguments} {failure}");
    }
}

#[test]
fn a_folder_that_cannot_be_written_saves_nothing() {
    let scratch = Scratch::new();
    let blocked = scratch.0.join("s.outputs");
    fs::write(&blocked, "a file where the folder would be").unwrap();
    let outputs = Outputs::new(&blocked, Budget::default());
    let Kept::Failed(reason) = save(&outputs, &lines(10)) else {
        panic!("saved into a file");
    };
    assert!(
        reason.starts_with("its folder could not be used ("),
        "{reason}"
    );
    assert_eq!(
        fs::read_to_string(&blocked).unwrap(),
        "a file where the folder would be"
    );
}

#[cfg(unix)]
#[test]
fn saved_output_is_private_and_links_are_refused() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    save(&outputs, b"private\n");
    let mode = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(outputs.dir()), 0o700);
    assert_eq!(mode(&outputs.dir().join("out-1")), 0o600);

    fs::write(scratch.0.join("elsewhere"), "not saved output\n").unwrap();
    symlink(scratch.0.join("elsewhere"), outputs.dir().join("out-2")).unwrap();
    let failure = call(&outputs, json!({"handle": "out-2"})).unwrap_err();
    assert!(failure.starts_with("link: "), "{failure}");

    // A folder others can change, or one that is a link, is not used.
    let linked = Outputs::new(scratch.0.join("linked.outputs"), Budget::default());
    symlink(outputs.dir(), linked.dir()).unwrap();
    assert!(call(&linked, json!({"handle": "out-1"})).is_err());
    assert!(matches!(save(&linked, b"x\n"), Kept::Failed(_)));
    fs::set_permissions(outputs.dir(), fs::Permissions::from_mode(0o777)).unwrap();
    assert!(call(&outputs, json!({"handle": "out-1"})).is_err());
    assert!(matches!(save(&outputs, b"x\n"), Kept::Failed(_)));
}

#[test]
fn exhausted_handles_fail_without_overwriting_saved_output() {
    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    assert!(matches!(save(&outputs, b"one"), Kept::Saved { .. }));
    for n in [u64::MAX - 1, u64::MAX] {
        let path = outputs.dir().join(format!("out-{n}"));
        fs::write(&path, "old").unwrap();
        assert!(matches!(save(&scratch.outputs(), b"new"), Kept::Failed(_)));
        assert_eq!(fs::read(&path).unwrap(), b"old");
    }
}

#[test]
fn saved_regression_blank_lines_at_eof_are_searchable() {
    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    for (n, bytes, line) in [(1, "\n", 1), (2, "a\n\n", 2)] {
        save(&outputs, bytes.as_bytes());
        let result = call(
            &outputs,
            json!({"handle":format!("out-{n}"),"pattern":"^$"}),
        )
        .unwrap();
        assert!(result.starts_with(&format!("{line}:\n")), "{result}");
    }
}

#[test]
fn saved_regression_repeated_scans_count_each_file_once() {
    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    save(&outputs, b"abc");
    let mut state = outputs.state();
    outputs.scan(&mut state).unwrap();
    assert_eq!(state.used, 3);
}

#[test]
fn saved_regression_range_reads_respect_text_boundaries() {
    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    let line = "x".repeat(super::LINE_BYTES);
    save(&outputs, format!("{line}\r\n{}😀\n", &line[1..]).as_bytes());
    let result = call(&outputs, json!({"handle":"out-1"})).unwrap();
    assert_eq!(result.lines().next().unwrap(), format!("     1\t{line}"));
    assert!(!result.contains('�'));
    assert!(result.lines().nth(1).unwrap().contains("line shortened"));
    save(&outputs, &vec![0xff; 900]);
    assert!(
        call(&outputs, json!({"handle":"out-2"}))
            .unwrap()
            .contains("line shortened")
    );
}

#[test]
fn saved_regression_abandoned_keeper_returns_its_reservation() {
    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    let mut keeper = outputs.keeper();
    keeper.write(b"abc");
    drop(keeper);
    assert_eq!(outputs.state().used, 0);
    assert_eq!(fs::read_dir(outputs.dir()).unwrap().count(), 0);
}

#[test]
fn saved_regression_directory_sync_failure_rolls_back_the_rename() {
    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    let open = outputs.begin().unwrap();
    let result = outputs.complete(open.number, open.file, |_| {
        Err(std::io::Error::other("sync failed"))
    });
    assert!(result.is_err());
    assert_eq!(fs::read_dir(outputs.dir()).unwrap().count(), 0);
}

#[test]
fn saved_regression_cancelled_read_stops_before_counting_remaining_lines() {
    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    save(&outputs, &lines(100));
    let cancel = Cancel::new();
    cancel.cancel();
    let result = outputs.call(r#"{"handle":"out-1","limit":1}"#, &cancel);
    assert!(result.unwrap_err().contains("cancelled"));
}

#[test]
fn saved_regression_paging_includes_footer_in_the_byte_budget() {
    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    for (n, width) in [(1, 1016), (2, 1020)] {
        save(
            &outputs,
            format!("{}\n", "x".repeat(width)).repeat(100).as_bytes(),
        );
        let mut args = json!({"handle":format!("out-{n}")});
        if n == 2 {
            args["pattern"] = json!("x");
        }
        let first = call(&outputs, args.clone()).unwrap();
        assert!(
            first.len() <= super::RESULT_BYTES,
            "{} bytes for {args}",
            first.len()
        );
        let next = first.lines().count();
        assert!(first.contains(&format!("offset {next}.")));
        args["offset"] = json!(next);
        let second = call(&outputs, args).unwrap();
        assert_eq!(next + second.lines().count(), 102);
    }
}

#[test]
fn saved_regression_search_crosses_block_boundary() {
    let scratch = Scratch::new();
    let outputs = scratch.outputs();
    let prefix = format!("{}\n", "x".repeat(1023)).repeat(1023);
    let bytes = format!("{prefix}{}\n\nend\n", "x".repeat(1022));
    save(&outputs, bytes.as_bytes());
    let found = call(&outputs, json!({"handle":"out-1","pattern":"^$|^end$"})).unwrap();
    assert!(found.starts_with("1025:\n1026:end\n"), "{found}");
}
