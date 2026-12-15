//! What the model saw of each file, kept across a resume: a completed
//! read, edit or write records the file and the hash of its content with
//! the call's result, and a resumed or branched session restores the
//! change ledger from the records on its branch.

use std::cell::RefCell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use axio_core::permission::Rules;
use axio_core::script::{self, Step};
use axio_core::{Item, Status, Stop};
use serde_json::{Value, json};
use sha2::Digest as _;

use super::super::{Body, Store, Writer};
use super::{Scratch, call, header, line, log_path, result};
use crate::Cancel;
use crate::files::{Class, Digest, EDIT, Failure, Files, READ, Seen, WRITE};

fn sha256(bytes: &[u8]) -> Digest {
    Digest(sha2::Sha256::digest(bytes).into())
}

fn hex(digest: Digest) -> String {
    digest.to_string()
}

/// What the model saw of `name` in `root` when it held `content`.
fn seen(root: &Path, name: &str, content: &str) -> Seen {
    Seen {
        path: root.join(name),
        digest: sha256(content.as_bytes()),
    }
}

/// A working folder with these files beside the scratch session store.
fn work(scratch: &Scratch, files: &[(&str, &str)]) -> PathBuf {
    let work = scratch.0.join("work");
    fs::create_dir(&work).unwrap();
    for (name, content) in files {
        fs::write(work.join(name), content).unwrap();
    }
    fs::canonicalize(work).unwrap()
}

/// Runs one recorded turn: the model makes `calls` in its first reply and
/// then answers. Each call runs through `files`, and the session notes
/// each that succeeds, as a host does.
fn run(writer: &mut Writer, files: &mut Files, prompt: &str, calls: &[(&str, Value)]) {
    writer.prompt(prompt).unwrap();
    let steps: Vec<Step> = calls
        .iter()
        .enumerate()
        .map(|(n, (name, arguments))| Step::ToolCall {
            call_id: format!("{prompt}-{n}"),
            name: (*name).into(),
            arguments: arguments.to_string(),
        })
        .collect();
    let tools = Files::tools();
    let writer = RefCell::new(writer);
    let (turn, _cancel) = axio_core::turn();
    let ended = turn.run_steps(
        prompt,
        &tools,
        4,
        |request, stream| match request.step {
            1 => script::play(&steps, stream),
            _ => script::play(&[Step::Text("Done.".into())], stream),
        },
        |batch| {
            for index in 0..batch.calls().len() {
                let call = batch.calls()[index];
                let call_id = call.call_id.to_owned();
                let result = match files
                    .call(call.name, call.arguments, &Cancel::new(), &Rules::default())
                    .unwrap()
                {
                    Ok(done) => {
                        writer
                            .borrow_mut()
                            .seen(&call_id, done.seen.as_ref().unwrap());
                        Ok(done.output)
                    }
                    Err(failure) => Err(failure.to_string()),
                };
                batch.report(index, result)?;
            }
            Ok(())
        },
        |event| writer.borrow_mut().record(event).map_err(io::Error::from),
    );
    assert_eq!(ended.outcome, Ok(()));
    writer.borrow_mut().commit().unwrap();
}

fn edit(files: &mut Files, path: &str, old: &str, new: &str) -> Result<String, Failure> {
    let arguments = json!({ "path": path, "old_text": old, "new_text": new });
    files
        .call(
            EDIT,
            &arguments.to_string(),
            &Cancel::new(),
            &Rules::default(),
        )
        .unwrap()
        .map(|done| done.output)
}

/// A session whose first turn read `a.txt` and `b.txt`, and whose second
/// edited `b.txt` and created `c.txt`.
struct Worked {
    scratch: Scratch,
    root: PathBuf,
    store: Store,
    id: String,
}

fn worked() -> Worked {
    let scratch = Scratch::new();
    let root = work(&scratch, &[("a.txt", "one\n"), ("b.txt", "two\n")]);
    let store = scratch.store();
    let mut writer = store.create("/w").unwrap();
    let id = writer.id().to_owned();
    let mut files = Files::new(&root).unwrap();
    let read = |path: &str| (READ, json!({ "path": path }));
    run(
        &mut writer,
        &mut files,
        "Look",
        &[read("a.txt"), read("b.txt")],
    );
    run(
        &mut writer,
        &mut files,
        "Change",
        &[
            (
                EDIT,
                json!({"path": "b.txt", "old_text": "two", "new_text": "2"}),
            ),
            (WRITE, json!({"path": "c.txt", "content": "three\n"})),
        ],
    );
    Worked {
        scratch,
        root,
        store,
        id,
    }
}

#[test]
fn a_resumed_branch_holds_what_the_model_last_saw_of_each_file() {
    let Worked {
        scratch: _scratch,
        root,
        store,
        id,
    } = worked();
    let (log, _writer) = store.open(&id).unwrap();
    assert_eq!(
        log.branch().seen,
        [
            seen(&root, "a.txt", "one\n"),
            seen(&root, "b.txt", "2\n"),
            seen(&root, "c.txt", "three\n"),
        ]
    );
}

#[test]
fn an_unchanged_file_is_changed_after_a_resume_without_another_read() {
    let Worked {
        scratch: _scratch,
        root,
        store,
        id,
    } = worked();
    let (log, _writer) = store.open(&id).unwrap();

    // Without the log's reads, as before, the change is refused.
    let mut fresh = Files::new(&root).unwrap();
    let unread = edit(&mut fresh, "a.txt", "one", "1").unwrap_err();
    assert_eq!(unread.class, Class::Unread);

    let mut files = Files::new(&root).unwrap();
    files.restore(&log.branch().seen);
    edit(&mut files, "a.txt", "one", "1").unwrap();
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "1\n");
    // A file the model last saw as its own edit left it, too.
    edit(&mut files, "b.txt", "2", "two").unwrap();
    assert_eq!(fs::read_to_string(root.join("b.txt")).unwrap(), "two\n");
}

#[test]
fn a_file_changed_since_is_stale_after_a_resume_and_left_alone() {
    let Worked {
        scratch: _scratch,
        root,
        store,
        id,
    } = worked();
    let (log, _writer) = store.open(&id).unwrap();
    fs::write(root.join("c.txt"), "three, checked\n").unwrap();
    fs::remove_file(root.join("a.txt")).unwrap();

    let mut files = Files::new(&root).unwrap();
    files.restore(&log.branch().seen);
    let stale = edit(&mut files, "c.txt", "three", "3").unwrap_err();
    assert_eq!(stale.class, Class::Stale);
    assert_eq!(
        fs::read_to_string(root.join("c.txt")).unwrap(),
        "three, checked\n"
    );
    // A file removed since may not be created again unread.
    let write = json!({ "path": "a.txt", "content": "uno\n" }).to_string();
    let removed = files
        .call(WRITE, &write, &Cancel::new(), &Rules::default())
        .unwrap()
        .unwrap_err();
    assert_eq!(removed.class, Class::Stale);
    assert!(!root.join("a.txt").exists());
}

#[test]
fn a_branch_holds_what_the_model_saw_at_its_fork_point() {
    let Worked {
        scratch: _scratch,
        root,
        store,
        id,
    } = worked();
    let (log, mut writer) = store.open(&id).unwrap();
    let change = log.branch().prompts[1];
    writer.branch(change.parent).unwrap();
    let fork = log.branch_from(change.parent);
    assert_eq!(
        fork.seen,
        [seen(&root, "a.txt", "one\n"), seen(&root, "b.txt", "two\n")]
    );

    // The abandoned branch's edit is news to the fork, and its new file
    // was never seen there.
    let mut files = Files::new(&root).unwrap();
    files.restore(&fork.seen);
    let stale = edit(&mut files, "b.txt", "2", "two").unwrap_err();
    assert_eq!(stale.class, Class::Stale);
    let unread = edit(&mut files, "c.txt", "three", "3").unwrap_err();
    assert_eq!(unread.class, Class::Unread);
    assert_eq!(fs::read_to_string(root.join("b.txt")).unwrap(), "2\n");
    assert_eq!(fs::read_to_string(root.join("c.txt")).unwrap(), "three\n");

    // A resume continues the fork, with its own reads.
    let read = (READ, json!({ "path": "c.txt" }));
    run(&mut writer, &mut files, "Change again", &[read]);
    drop(writer);
    let (log, _writer) = store.open(&id).unwrap();
    assert_eq!(
        log.branch().seen,
        [
            seen(&root, "a.txt", "one\n"),
            seen(&root, "b.txt", "two\n"),
            seen(&root, "c.txt", "three\n"),
        ]
    );
}

#[test]
fn an_older_log_resumes_with_nothing_read() {
    let scratch = Scratch::new();
    let root = work(&scratch, &[("a.txt", "one\n")]);
    let store = scratch.store();
    fs::create_dir(store.dir()).unwrap();
    // As an Axio before file versions were recorded wrote it.
    let log = [
        header(1, "older"),
        line(1, Some(0), "prompt", r#"{"text":"Look"}"#),
        line(
            2,
            Some(1),
            "item",
            r#"{"type":"tool_call","call_id":"c1","name":"read_file","arguments":"{\"path\":\"a.txt\"}"}"#,
        ),
        line(3, Some(2), "commit", "{}"),
        line(
            4,
            Some(3),
            "item",
            r#"{"type":"tool_result","call_id":"c1","status":"done","output":"one"}"#,
        ),
        line(
            5,
            Some(4),
            "item",
            r#"{"type":"message","text":"It says one."}"#,
        ),
        line(6, Some(5), "commit", "{}"),
    ]
    .concat();
    fs::write(log_path(&store, "older"), &log).unwrap();

    let (log, mut writer) = store.open("older").unwrap();
    let mut branch = log.branch();
    assert!(branch.seen.is_empty());
    writer.settle(&mut branch).unwrap();
    let mut files = Files::new(&root).unwrap();
    files.restore(&branch.seen);
    let unread = edit(&mut files, "a.txt", "one", "1").unwrap_err();
    assert_eq!(unread.class, Class::Unread);
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "one\n");
    // The session goes on, and records reads from here.
    run(
        &mut writer,
        &mut files,
        "Again",
        &[(READ, json!({ "path": "a.txt" }))],
    );
    drop(writer);
    let (log, _writer) = store.open("older").unwrap();
    assert_eq!(log.branch().seen, [seen(&root, "a.txt", "one\n")]);
}

/// The body of a `done` result that records what the model saw.
fn done_with(call_id: &str, path: &str, sha256: &str) -> String {
    json!({
        "type": "tool_result", "call_id": call_id, "status": "done",
        "seen": {"path": path, "sha256": sha256}, "output": "ok"
    })
    .to_string()
}

#[test]
fn a_file_call_an_older_axio_recorded_forgets_the_reads_before_it() {
    let scratch = Scratch::new();
    let store = scratch.store();
    fs::create_dir(store.dir()).unwrap();
    let a = hex(sha256(b"one\n"));
    let c = hex(sha256(b"three\n"));
    let read = |seq, call_id: &str, path: &str| {
        let arguments = json!({ "path": path }).to_string();
        let body = json!({"type": "tool_call", "call_id": call_id, "name": "read_file", "arguments": arguments});
        line(seq, Some(seq - 1), "item", &body.to_string())
    };
    let log = [
        header(1, "mixed"),
        line(1, Some(0), "prompt", r#"{"text":"Look"}"#),
        read(2, "c1", "a.txt"),
        line(3, Some(2), "item", &done_with("c1", "/w/a.txt", &a)),
        // An older Axio continued the session and read without recording.
        read(4, "c2", "b.txt"),
        line(
            5,
            Some(4),
            "item",
            r#"{"type":"tool_result","call_id":"c2","status":"done","output":"two"}"#,
        ),
        read(6, "c3", "c.txt"),
        line(7, Some(6), "item", &done_with("c3", "/w/c.txt", &c)),
        line(8, Some(7), "commit", "{}"),
    ]
    .concat();
    fs::write(log_path(&store, "mixed"), &log).unwrap();
    let branch = store.read("mixed").unwrap().branch();
    assert_eq!(
        branch.seen,
        [Seen {
            path: "/w/c.txt".into(),
            digest: sha256(b"three\n"),
        }]
    );
}

#[test]
fn a_done_result_records_the_file_the_call_saw_before_its_output() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/w").unwrap();
    let id = writer.id().to_owned();
    writer.prompt("Look").unwrap();
    writer
        .item(&call("c1", "read_file", r#"{"path":"a.txt"}"#))
        .unwrap();
    writer.commit().unwrap();
    let a = Seen {
        path: "/w/a.txt".into(),
        digest: sha256(b"one\n"),
    };
    writer.seen("c1", &a);
    writer.item(&result("c1", Status::Done, "one")).unwrap();
    writer.commit().unwrap();
    drop(writer);

    let text = fs::read_to_string(log_path(&store, &id)).unwrap();
    let expected = format!(
        r#""status":"done","seen":{{"path":"/w/a.txt","sha256":"{}"}},"output":"one""#,
        hex(a.digest)
    );
    assert!(text.contains(&expected), "{text}");
    let log = store.read(&id).unwrap();
    assert_eq!(
        log.records[3].body,
        Body::Item(result("c1", Status::Done, "one"), Some(a))
    );
}

#[test]
fn only_a_well_formed_record_on_a_done_result_counts() {
    let scratch = Scratch::new();
    let store = scratch.store();
    fs::create_dir(store.dir()).unwrap();
    let a = hex(sha256(b"one\n"));
    let failed = json!({
        "type": "tool_result", "call_id": "c2", "status": "failed",
        "seen": {"path": "/w/b.txt", "sha256": a}, "output": "no"
    });
    let log = [
        header(1, "odd"),
        line(1, Some(0), "prompt", r#"{"text":"Look"}"#),
        line(2, Some(1), "item", &done_with("c1", "/w/a.txt", &a)),
        line(3, Some(2), "item", &failed.to_string()),
        line(4, Some(3), "item", &done_with("c3", "/w/c.txt", "abc")),
        line(
            5,
            Some(4),
            "item",
            &done_with("c4", "/w/d.txt", &a.to_uppercase()),
        ),
        line(6, Some(5), "commit", "{}"),
    ]
    .concat();
    fs::write(log_path(&store, "odd"), &log).unwrap();
    let log = store.read("odd").unwrap();
    assert_eq!(log.damage, None);
    let recorded: Vec<Option<&Seen>> = log
        .records
        .iter()
        .filter_map(|record| match &record.body {
            Body::Item(_, seen) => Some(seen.as_ref()),
            _ => None,
        })
        .collect();
    assert_eq!(recorded.len(), 4);
    assert_eq!(recorded[0].map(|seen| &seen.path), Some(&"/w/a.txt".into()));
    assert_eq!(recorded[1..], [None, None, None]);
    // The log has no calls for these results, so nothing says they were
    // file calls, and the first read stands.
    assert_eq!(log.branch().seen.len(), 1);
}

#[test]
fn a_call_that_failed_or_was_interrupted_records_no_read() {
    let scratch = Scratch::new();
    let root = work(&scratch, &[("a.txt", "one\n")]);
    let store = scratch.store();
    let mut writer = store.create("/w").unwrap();
    let id = writer.id().to_owned();
    let mut files = Files::new(&root).unwrap();
    writer.prompt("Look").unwrap();
    let tools = Files::tools();
    let steps = [
        Step::ToolCall {
            call_id: "missing".into(),
            name: READ.into(),
            arguments: r#"{"path":"missing.txt"}"#.into(),
        },
        Step::ToolCall {
            call_id: "late".into(),
            name: READ.into(),
            arguments: r#"{"path":"a.txt"}"#.into(),
        },
    ];
    let writer_cell = RefCell::new(&mut writer);
    let (turn, cancel) = axio_core::turn();
    let ended = turn.run_steps(
        "Look",
        &tools,
        4,
        |_, stream| script::play(&steps, stream),
        |batch| {
            for index in 0..batch.calls().len() {
                let call = batch.calls()[index];
                let call_id = call.call_id.to_owned();
                let result = match files
                    .call(call.name, call.arguments, &Cancel::new(), &Rules::default())
                    .unwrap()
                {
                    Ok(done) => {
                        writer_cell
                            .borrow_mut()
                            .seen(&call_id, done.seen.as_ref().unwrap());
                        // The turn stops before the result is reported, so
                        // the model never sees it.
                        cancel.request();
                        Ok(done.output)
                    }
                    Err(failure) => Err(failure.to_string()),
                };
                batch.report(index, result)?;
            }
            Ok(())
        },
        |event| {
            writer_cell
                .borrow_mut()
                .record(event)
                .map_err(io::Error::from)
        },
    );
    assert_eq!(ended.outcome, Err(Stop::Cancelled));
    writer.commit().unwrap();
    drop(writer);

    let log = store.read(&id).unwrap();
    let results: Vec<(&str, Status, bool)> = log
        .records
        .iter()
        .filter_map(|record| match &record.body {
            Body::Item(
                Item::ToolResult {
                    call_id, status, ..
                },
                seen,
            ) => Some((call_id.as_str(), *status, seen.is_some())),
            _ => None,
        })
        .collect();
    assert_eq!(
        results,
        [
            ("missing", Status::Failed, false),
            ("late", Status::Interrupted, false)
        ]
    );
    let text = fs::read_to_string(log_path(&store, &id)).unwrap();
    assert!(!text.contains(r#""seen""#), "{text}");
    assert!(log.branch().seen.is_empty());
}

#[test]
fn mention_reads_precede_edits_in_the_same_turn_after_resume() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/w").unwrap();
    let id = writer.id().to_owned();
    let root = Path::new("/w");
    let a = seen(root, "a.txt", "before");
    let b = seen(root, "b.txt", "unchanged");
    writer
        .prompt_with_reads("Read @a.txt @b.txt", "\n\nattached text", &[a, b.clone()])
        .unwrap();
    let edited = seen(root, "a.txt", "after");
    writer
        .item(&call("c1", "edit_file", r#"{"path":"a.txt"}"#))
        .unwrap();
    writer.seen("c1", &edited);
    writer.item(&result("c1", Status::Done, "edited")).unwrap();
    writer.commit().unwrap();
    drop(writer);
    let log = store.read(&id).unwrap();
    assert_eq!(log.branch().seen, [edited, b]);
}
