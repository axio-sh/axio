use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use axio_core::script::{self, Step};
use axio_core::summary;
use axio_core::{Effect, Entry, History, Item, Prompt, Reason, Status, Stop, Tool};

use super::fault::{Fault, Journal, Op};
use super::format::crc32c;
use super::{Body, Checkpoint, Error, FORMAT, Listed, Log, Record, Store, Writer, storage};
use crate::usage::{self, Spent, Usage};

mod history;
mod listing;
mod reads;
mod undo;

/// A private directory removed on drop, whatever the test's outcome.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "axio-session-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        Scratch(path)
    }

    fn store(&self) -> Store {
        Store::new(self.0.join("sessions"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn log_path(store: &Store, id: &str) -> PathBuf {
    store.dir().join(format!("{id}.jsonl"))
}

fn result(call_id: &str, status: Status, output: &str) -> Item {
    Item::ToolResult {
        call_id: call_id.into(),
        status,
        output: output.into(),
    }
}

fn call(call_id: &str, name: &str, arguments: &str) -> Item {
    Item::ToolCall {
        call_id: call_id.into(),
        name: name.into(),
        arguments: arguments.into(),
    }
}

/// One item of every kind and every tool result status.
fn every_item() -> Vec<Item> {
    vec![
        Item::Message {
            text: "Line one\nline \"two\" ✓".into(),
        },
        Item::Reasoning {
            text: "thinking".into(),
        },
        call("c1", "read_file", r#"{"path":"a.txt"}"#),
        result("c1", Status::Running, ""),
        result("c1", Status::Done, "contents"),
        result("c1", Status::Failed, "no such file"),
        result("c1", Status::Interrupted, "may have partly run"),
        result("c1", Status::NotRun(Reason::Truncated), "cut off"),
        result("c1", Status::NotRun(Reason::Unknown), "unknown tool"),
        result("c1", Status::NotRun(Reason::Invalid), "bad arguments"),
        result("c1", Status::NotRun(Reason::Refused), "not allowed"),
        result(
            "c1",
            Status::NotRun(Reason::Stopped(Stop::StepLimit)),
            "limit",
        ),
    ]
}

fn items(log: &Log) -> Vec<Item> {
    log.records
        .iter()
        .filter_map(|record| match &record.body {
            Body::Item(item, _) => Some(item.clone()),
            _ => None,
        })
        .collect()
}

/// Builds a line by the documented rule, independently of the writer.
fn line(seq: u64, parent: Option<u64>, kind: &str, body: &str) -> String {
    let parent = parent.map_or("null".to_string(), |parent| parent.to_string());
    let content = format!(r#"{{"seq":{seq},"parent":{parent},"kind":"{kind}","body":{body}"#);
    let crc = crc32c(content.as_bytes());
    format!("{content},\"crc\":\"{crc:08x}\"}}\n")
}

fn header(format: u32, id: &str) -> String {
    line(
        0,
        None,
        "session",
        &format!(r#"{{"format":{format},"id":"{id}","created":0,"workspace":"/w"}}"#),
    )
}

#[test]
fn crc32c_matches_the_standard_check_value() {
    assert_eq!(crc32c(b"123456789"), 0xe306_9283);
    assert_eq!(crc32c(b""), 0);
}

#[test]
fn records_of_every_kind_survive_a_reopen() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/work/project").unwrap();
    let id = writer.id().to_owned();
    assert_eq!(writer.prompt("Fix the \"bug\"\n").unwrap(), 1);
    for item in every_item() {
        writer.item(&item).unwrap();
    }
    writer.interrupted(Stop::Cancelled).unwrap();
    writer.commit().unwrap();
    drop(writer);

    let log = store.read(&id).unwrap();
    assert_eq!(log.header.format, FORMAT);
    assert_eq!(log.header.id, id);
    assert_eq!(log.header.workspace, "/work/project");
    assert_eq!(
        log.records[0].body,
        Body::Prompt {
            model: None,
            attachments: String::new(),
            reads: Vec::new(),
            text: "Fix the \"bug\"\n".into()
        }
    );
    assert_eq!(items(&log), every_item());
    let count = log.records.len();
    assert_eq!(
        log.records[count - 2].body,
        Body::Interrupted(Stop::Cancelled)
    );
    assert_eq!(log.records[count - 1].body, Body::Commit);
    assert_eq!(log.committed, count);
    assert_eq!((log.torn, log.damage), (0, None));
    for (index, record) in log.records.iter().enumerate() {
        assert_eq!(record.seq, index as u64 + 1);
        assert_eq!(record.parent, Some(index as u64));
    }

    let (opened, _writer) = store.open(&id).unwrap();
    assert_eq!(opened, log);
}

#[test]
fn the_header_keeps_the_environment_the_session_started_with() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let environment = "# Environment\n- Date: 2026-12-15\n- Git: \"main\"\n";
    let mut writer = store
        .create_with_environment(Some("with-env"), "/w", environment)
        .unwrap();
    assert_eq!(writer.id(), "with-env");
    writer.prompt("hello").unwrap();
    writer.commit().unwrap();
    drop(writer);
    let log = store.read("with-env").unwrap();
    assert_eq!(log.header.environment.as_deref(), Some(environment));
    let (opened, _writer) = store.open("with-env").unwrap();
    assert_eq!(opened.header.environment.as_deref(), Some(environment));
    let generated = store.create_with_environment(None, "/w", "").unwrap();
    assert!(!generated.id().is_empty());

    // A header without one, as earlier versions write, reads as none, and
    // a session created without one writes none.
    let id = "earlier";
    fs::write(log_path(&store, id), header(FORMAT, id)).unwrap();
    assert_eq!(store.read(id).unwrap().header.environment, None);
    let writer = store.create_named("plain", "/w").unwrap();
    let text = fs::read_to_string(log_path(&store, writer.id())).unwrap();
    assert!(!text.contains("environment"), "{text}");
}

#[test]
fn every_line_is_json_with_a_checksum_a_reader_can_verify() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/w").unwrap();
    writer.prompt("hello").unwrap();
    for item in every_item() {
        writer.item(&item).unwrap();
    }
    writer.commit().unwrap();
    let bytes = fs::read(log_path(&store, writer.id())).unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(text.ends_with('\n'));
    for (seq, line) in text.lines().enumerate() {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(value["seq"], seq as u64);
        let (content, crc) = line.split_at(line.len() - 18);
        assert_eq!(
            crc,
            format!(",\"crc\":\"{:08x}\"}}", crc32c(content.as_bytes()))
        );
        assert_eq!(value["crc"], crc[8..16]);
    }
    let first: serde_json::Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!(first["kind"], "session");
    assert_eq!(first["parent"], serde_json::Value::Null);
    assert_eq!(first["body"]["format"], FORMAT);
}

#[test]
fn a_second_writer_is_refused_until_the_first_is_dropped() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/w").unwrap();
    let id = writer.id().to_owned();
    writer.prompt("one").unwrap();
    writer.commit().unwrap();

    assert!(matches!(store.open(&id), Err(Error::Locked)));
    assert!(Error::Locked.to_string().contains("another process"));
    assert_eq!(store.read(&id).unwrap().records.len(), 2);

    drop(writer);
    let (log, mut writer) = store.open(&id).unwrap();
    assert_eq!(log.records.len(), 2);
    assert_eq!(writer.prompt("two").unwrap(), 3);
}

#[test]
fn a_torn_final_record_is_removed_at_every_byte_offset() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/w").unwrap();
    writer.prompt("one").unwrap();
    writer.commit().unwrap();
    writer.item(&every_item()[0]).unwrap();
    let full = fs::read(log_path(&store, writer.id())).unwrap();
    let reference = store.read(writer.id()).unwrap();
    drop(writer);
    let last = full[..full.len() - 1]
        .iter()
        .rposition(|&b| b == b'\n')
        .unwrap()
        + 1;

    for cut in last..full.len() {
        let id = format!("torn{cut}");
        fs::write(log_path(&store, &id), &full[..cut]).unwrap();
        let read = store.read(&id).unwrap();
        assert_eq!(read.torn, (cut - last) as u64);
        assert_eq!(fs::read(log_path(&store, &id)).unwrap(), &full[..cut]);

        let (log, mut writer) = store.open(&id).unwrap();
        assert_eq!(
            log.records,
            reference.records[..reference.records.len() - 1]
        );
        assert_eq!(log.committed, 2);
        assert_eq!(log.torn, (cut - last) as u64);
        assert_eq!(fs::read(log_path(&store, &id)).unwrap(), &full[..last]);
        writer.prompt("again").unwrap();
        writer.commit().unwrap();
        drop(writer);
        let log = store.read(&id).unwrap();
        assert_eq!(log.records.len(), 4);
        assert_eq!((log.torn, log.damage), (0, None));
    }
}

#[test]
fn damage_before_the_tail_is_reported_and_changes_nothing() {
    let scratch = Scratch::new();
    let store = scratch.store();
    fs::create_dir(store.dir()).unwrap();
    let mut good = header(1, "d").into_bytes();
    good.extend(line(1, Some(0), "prompt", r#"{"text":"one"}"#).bytes());
    good.extend(line(2, Some(1), "prompt", r#"{"text":"two"}"#).bytes());
    good.extend(line(3, Some(2), "commit", "{}").bytes());

    let damaged = |from: &str, to: &str| {
        let text = String::from_utf8(good.clone()).unwrap();
        let mut bytes = text.replacen(from, to, 1).into_bytes();
        // A torn tail after damage is left alone too.
        bytes.extend_from_slice(br#"{"seq":4"#);
        bytes
    };
    let cases = [
        (damaged("two", "twx"), 3, "checksum"),
        (damaged(r#""seq":2"#, r#""seq":7"#), 3, "checksum"),
        (damaged("commit", "commiT"), 4, "checksum"),
        (
            {
                let mut bytes = header(1, "d").into_bytes();
                bytes.extend(line(2, Some(1), "prompt", r#"{"text":"x"}"#).bytes());
                bytes
            },
            2,
            "sequence",
        ),
        (
            {
                let mut bytes = header(1, "d").into_bytes();
                bytes.extend(line(1, Some(1), "prompt", r#"{"text":"x"}"#).bytes());
                bytes
            },
            2,
            "parent",
        ),
        (
            {
                let mut bytes = header(1, "d").into_bytes();
                bytes.extend(line(1, Some(0), "item", r#"{"type":"message"}"#).bytes());
                bytes
            },
            2,
            "malformed",
        ),
        (b"not json\n".to_vec(), 1, "checksum"),
    ];
    for (index, (bytes, line, problem)) in cases.into_iter().enumerate() {
        let id = format!("damaged{index}");
        let path = log_path(&store, &id);
        fs::write(&path, &bytes).unwrap();
        match store.open(&id) {
            Err(Error::Damaged(damage)) => {
                assert_eq!(damage.line, line, "case {index}");
                assert!(damage.problem.contains(problem), "case {index}: {damage:?}");
                assert!(
                    Error::Damaged(damage)
                        .to_string()
                        .contains(&format!("line {line}"))
                );
            }
            other => panic!("case {index}: {other:?}"),
        }
        assert_eq!(fs::read(&path).unwrap(), bytes, "case {index}");
        match store.read(&id) {
            Ok(log) => {
                assert_eq!(log.damage.map(|damage| damage.line), Some(line));
                assert_eq!(log.records.len() as u64, line - 2);
            }
            Err(Error::Damaged(damage)) => assert_eq!((damage.line, line), (1, 1)),
            Err(other) => panic!("case {index}: {other:?}"),
        }
        assert_eq!(fs::read(&path).unwrap(), bytes, "case {index}");
    }
}

#[test]
fn a_newer_format_opens_read_only_and_unchanged() {
    let scratch = Scratch::new();
    let store = scratch.store();
    fs::create_dir(store.dir()).unwrap();
    let mut bytes = header(FORMAT + 1, "newer").into_bytes();
    bytes.extend(line(1, Some(0), "prompt", r#"{"text":"hi","lang":"en"}"#).bytes());
    bytes.extend(line(2, Some(0), "label", r#"{"name":"start"}"#).bytes());
    bytes.extend_from_slice(br#"{"seq":3,"#);
    let path = log_path(&store, "newer");
    fs::write(&path, &bytes).unwrap();

    match store.open("newer") {
        Err(Error::ReadOnly { format }) => assert_eq!(format, FORMAT + 1),
        other => panic!("{other:?}"),
    }
    assert_eq!(fs::read(&path).unwrap(), bytes);

    let log = store.read("newer").unwrap();
    assert_eq!(log.header.format, FORMAT + 1);
    assert_eq!(
        log.records,
        [
            Record {
                seq: 1,
                parent: Some(0),
                body: Body::Prompt {
                    model: None,
                    attachments: String::new(),
                    text: "hi".into(),
                    reads: Vec::new()
                },
            },
            Record {
                seq: 2,
                parent: Some(0),
                body: Body::Unknown {
                    kind: "label".into()
                },
            },
        ]
    );
    assert_eq!(log.torn, 9);
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn unknown_kinds_open_as_placeholders_and_the_log_stays_writable() {
    let scratch = Scratch::new();
    let store = scratch.store();
    fs::create_dir(store.dir()).unwrap();
    let mut bytes = header(FORMAT, "unknown").into_bytes();
    bytes.extend(line(1, Some(0), "label", r#"{"name":"x"}"#).bytes());
    bytes.extend(line(2, Some(1), "item", r#"{"type":"image","data":"…"}"#).bytes());
    bytes.extend(
        line(
            3,
            Some(2),
            "item",
            r#"{"type":"tool_result","call_id":"c","status":"queued","output":""}"#,
        )
        .bytes(),
    );
    bytes.extend(line(4, Some(3), "interrupted", r#"{"stop":"eclipse"}"#).bytes());
    fs::write(log_path(&store, "unknown"), &bytes).unwrap();

    let (log, mut writer) = store.open("unknown").unwrap();
    let kinds: Vec<_> = log
        .records
        .iter()
        .map(|record| match &record.body {
            Body::Unknown { kind } => kind.as_str(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(kinds, ["label", "item", "item", "interrupted"]);
    assert_eq!(log.committed, 0);
    assert_eq!(writer.prompt("next").unwrap(), 5);
    writer.commit().unwrap();
    drop(writer);
    let log = store.read("unknown").unwrap();
    assert_eq!(log.records.len(), 6);
    assert_eq!(log.committed, 6);
}

/// What a scripted session asks the writer to do.
enum Act {
    Prompt(&'static str),
    Item(Item),
    Interrupted(Stop),
    Commit,
}

fn acts() -> Vec<Act> {
    vec![
        Act::Prompt("list the files"),
        Act::Item(Item::Reasoning {
            text: "look first".into(),
        }),
        Act::Item(call("c1", "list", "{}")),
        Act::Commit,
        Act::Item(result("c1", Status::Done, "a.txt\nb.txt")),
        Act::Item(Item::Message {
            text: "Two files.".into(),
        }),
        Act::Commit,
        Act::Prompt("delete them"),
        Act::Item(call("c2", "delete", r#"{"path":"a.txt"}"#)),
        Act::Commit,
        Act::Item(result("c2", Status::Interrupted, "may have partly run")),
        Act::Interrupted(Stop::Cancelled),
        Act::Commit,
    ]
}

/// Plays the acts until one fails. Returns the records the writer
/// acknowledged and how many of them an acknowledged commit covers.
fn play(writer: &mut Writer) -> (usize, usize) {
    let (mut acked, mut committed) = (0, 0);
    for act in acts() {
        let commit = matches!(act, Act::Commit);
        let outcome = match act {
            Act::Prompt(text) => writer.prompt(text).map(drop),
            Act::Item(item) => writer.item(&item).map(drop),
            Act::Interrupted(stop) => writer.interrupted(stop).map(drop),
            Act::Commit => writer.commit(),
        };
        if outcome.is_err() {
            assert!(matches!(writer.prompt("later"), Err(Error::Failed)));
            assert!(matches!(writer.commit(), Err(Error::Failed)));
            break;
        }
        acked += 1;
        if commit {
            committed = acked;
        }
    }
    (acked, committed)
}

/// Content after the header, whose id differs between runs.
fn after_header(bytes: &[u8]) -> &[u8] {
    &bytes[bytes
        .iter()
        .position(|&b| b == b'\n')
        .map_or(0, |end| end + 1)..]
}

/// Checks that a repaired log accepts and keeps a new record.
fn continue_after_repair(store: &Store, id: &str, mut writer: Writer, records: usize) {
    writer.prompt("resumed").unwrap();
    writer.commit().unwrap();
    drop(writer);
    let log = store.read(id).unwrap();
    assert_eq!(log.records.len(), records + 2, "{id}");
    assert_eq!(
        (log.torn, log.damage, log.committed),
        (0, None, records + 2)
    );
}

#[test]
fn a_fault_at_every_write_and_byte_leaves_exactly_the_written_records() {
    let scratch = Scratch::new();
    let store = Store::volatile(scratch.0.join("sessions"));
    let journal = Journal::default();
    let mut writer = store
        .create_faulty("ref-0000-0000", Fault::None, journal.clone())
        .unwrap();
    assert_eq!(play(&mut writer), (acts().len(), acts().len()));
    drop(writer);
    let reference = store.read("ref-0000-0000").unwrap();
    let reference_bytes = fs::read(log_path(&store, "ref-0000-0000")).unwrap();
    let ops = journal.lock().unwrap().clone();
    let writes: Vec<usize> = ops
        .iter()
        .filter_map(|op| match op {
            Op::Write(size) => Some(*size),
            Op::Sync => None,
        })
        .collect();
    let syncs = ops.len() - writes.len();
    assert_eq!(writes.len(), reference.records.len() + 1);
    assert_eq!(syncs, 5);

    let mut runs = 0;
    for (call, &size) in writes.iter().enumerate() {
        for keep in 0..size {
            runs += 1;
            let id = format!("w{call:03}-{keep:08}");
            let fault = Fault::Write { call, keep };
            let created = store.create_faulty(&id, fault, Journal::default());
            let path = log_path(&store, &id);
            let Ok(mut writer) = created else {
                assert_eq!(call, 0);
                // The header never became whole, so there is no session.
                assert!(matches!(store.open(&id), Err(Error::Damaged(_))), "{id}");
                assert!(matches!(store.read(&id), Err(Error::Damaged(_))), "{id}");
                assert_eq!(fs::metadata(&path).unwrap().len(), keep as u64);
                continue;
            };
            let (acked, committed) = play(&mut writer);
            drop(writer);
            assert_eq!(acked, call - 1, "{id}");

            let (log, writer) = store.open(&id).unwrap();
            assert_eq!(log.records, reference.records[..acked], "{id}");
            assert_eq!(log.committed, committed, "{id}");
            assert_eq!(log.torn, keep as u64, "{id}");
            let bytes = fs::read(&path).unwrap();
            let expected = after_header(&reference_bytes);
            let kept = after_header(&bytes);
            assert_eq!(kept, &expected[..kept.len()], "{id}");
            continue_after_repair(&store, &id, writer, acked);
        }
    }
    assert_eq!(runs, writes.iter().sum::<usize>());

    for call in 0..syncs {
        let id = format!("s{call:03}-{:08}", 0);
        let created = store.create_faulty(&id, Fault::Sync { call }, Journal::default());
        let Ok(mut writer) = created else {
            assert_eq!(call, 0);
            // The header was written but its sync failed: the session may
            // or may not survive a power loss, and it reads as empty.
            let (log, writer) = store.open(&id).unwrap();
            assert!(log.records.is_empty());
            continue_after_repair(&store, &id, writer, 0);
            continue;
        };
        let (acked, committed) = play(&mut writer);
        drop(writer);
        let (log, writer) = store.open(&id).unwrap();
        // The commit record reached the file before its sync failed, so
        // the reader sees it; the writer reported the commit as failed.
        assert_eq!(log.records, reference.records[..acked + 1], "{id}");
        assert!(log.committed > committed, "{id}");
        assert_eq!(log.committed, acked + 1, "{id}");
        assert_eq!(log.torn, 0, "{id}");
        continue_after_repair(&store, &id, writer, acked + 1);
    }

    let mut writer = store
        .create_faulty("short-0000", Fault::Short(5), Journal::default())
        .unwrap();
    assert_eq!(play(&mut writer), (acts().len(), acts().len()));
    drop(writer);
    let bytes = fs::read(log_path(&store, "short-0000")).unwrap();
    assert_eq!(after_header(&bytes), after_header(&reference_bytes));
}

fn read_tool() -> Tool {
    Tool::new(
        "read_file",
        "Reads a file.",
        serde_json::json!({
            "type": "object",
            "properties": {"path": {"type": "string"}},
            "required": ["path"]
        }),
        Effect::ReadOnly,
    )
    .unwrap()
}

/// The log on disk at this moment: synced, committed and in transcript
/// order.
fn assert_synced(store: &Store, id: &str, journal: &Journal, items_so_far: &[Item]) {
    assert_eq!(journal.lock().unwrap().last(), Some(&Op::Sync));
    let log = store.read(id).unwrap();
    assert_eq!(log.committed, log.records.len());
    assert_eq!(items(&log), items_so_far);
}

#[test]
fn each_step_is_committed_before_the_next_starts_and_before_tools_run() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let journal = Journal::default();
    let mut writer = store
        .create_faulty("steps", Fault::None, journal.clone())
        .unwrap();
    writer.prompt("read a.txt").unwrap();
    let tools = [read_tool()];
    let mut seen = Vec::new();
    let (turn, _cancel) = axio_core::turn();
    let ended = turn.run_steps(
        "read a.txt",
        &tools,
        4,
        |request, stream| {
            assert_synced(&store, "steps", &journal, request.items);
            match request.step {
                1 => script::play(
                    &[
                        Step::Reasoning("plan".into()),
                        Step::Text("Reading.".into()),
                        Step::ToolCall {
                            call_id: "c1".into(),
                            name: "missing".into(),
                            arguments: "{}".into(),
                        },
                        Step::ToolCall {
                            call_id: "c2".into(),
                            name: "read_file".into(),
                            arguments: r#"{"path":"a.txt"}"#.into(),
                        },
                    ],
                    stream,
                ),
                _ => script::play(&[Step::Text("It says hello.".into())], stream),
            }
        },
        |batch| {
            let log = store.read("steps").unwrap();
            seen = items(&log);
            assert_eq!(journal.lock().unwrap().last(), Some(&Op::Sync));
            assert_eq!(log.committed, log.records.len());
            batch.report(0, Ok("hello".into()))
        },
        |event| writer.record(event).map_err(io::Error::from),
    );
    assert_eq!(ended.outcome, Ok(()));
    // The calls, and the refusal of the unknown one, were durable before
    // the known call ran.
    assert_eq!(seen, ended.items[..5]);
    assert_eq!(seen[3], call("c2", "read_file", r#"{"path":"a.txt"}"#));
    assert!(matches!(
        &seen[4],
        Item::ToolResult {
            call_id,
            status: Status::NotRun(Reason::Unknown),
            ..
        } if call_id == "c1"
    ));
    assert_synced(&store, "steps", &journal, &ended.items);
    let log = store.read("steps").unwrap();
    assert_eq!(
        log.records[0].body,
        Body::Prompt {
            model: None,
            attachments: String::new(),
            reads: Vec::new(),
            text: "read a.txt".into()
        }
    );
    assert_eq!(log.records.last().unwrap().body, Body::Commit);
}

#[test]
fn an_interrupted_turn_records_every_answer_and_a_marker() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let journal = Journal::default();
    let mut writer = store
        .create_faulty("stopped", Fault::None, journal.clone())
        .unwrap();
    writer.prompt("read twice").unwrap();
    let tools = [read_tool()];
    let (turn, cancel) = axio_core::turn();
    let ended = turn.run_steps(
        "read twice",
        &tools,
        4,
        |_, stream| {
            script::play(
                &[
                    Step::ToolCall {
                        call_id: "c1".into(),
                        name: "read_file".into(),
                        arguments: r#"{"path":"a.txt"}"#.into(),
                    },
                    Step::ToolCall {
                        call_id: "c2".into(),
                        name: "read_file".into(),
                        arguments: r#"{"path":"b.txt"}"#.into(),
                    },
                ],
                stream,
            )
        },
        |batch| {
            assert_eq!(journal.lock().unwrap().last(), Some(&Op::Sync));
            batch.report(1, Ok("b".into()))?;
            cancel.request();
            batch.check()
        },
        |event| writer.record(event).map_err(io::Error::from),
    );
    assert_eq!(ended.outcome, Err(Stop::Cancelled));
    writer.commit().unwrap();
    drop(writer);

    let log = store.read("stopped").unwrap();
    assert_eq!(items(&log), ended.items);
    let statuses: Vec<_> = ended
        .items
        .iter()
        .filter_map(|item| match item {
            Item::ToolResult { status, .. } => Some(*status),
            _ => None,
        })
        .collect();
    assert_eq!(statuses, [Status::Interrupted, Status::Done]);
    let count = log.records.len();
    assert_eq!(
        log.records[count - 2].body,
        Body::Interrupted(Stop::Cancelled)
    );
    assert_eq!(log.records[count - 1].body, Body::Commit);
    assert_eq!(log.committed, count);
}

#[test]
fn ids_are_checked_and_reading_creates_nothing() {
    let scratch = Scratch::new();
    let store = scratch.store();
    for id in ["", "../escape", "a/b", "-x", ".hidden", &"x".repeat(65)] {
        assert!(matches!(store.open(id), Err(Error::InvalidId)), "{id}");
        assert!(matches!(store.read(id), Err(Error::InvalidId)), "{id}");
    }
    assert!(matches!(store.read("absent"), Err(Error::Io(_))));
    assert!(matches!(store.open("absent"), Err(Error::Io(_))));
    assert!(!store.dir().exists());
    assert!(storage::valid_id(&storage::new_id()));
    assert_ne!(storage::new_id(), storage::new_id());
}

fn locate(pairs: &[(&str, &str)]) -> io::Result<PathBuf> {
    storage::locate(&|name| {
        pairs
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| OsString::from(value))
    })
}

/// The store `AXIO_DIR` names, with the checks the CLI's store gets.
#[cfg(unix)]
fn located(dir: &Path) -> io::Result<Store> {
    let dir = OsString::from(dir);
    Store::located(&|name| (name == "AXIO_DIR").then(|| dir.clone()))
}

#[cfg(unix)]
#[test]
fn the_store_is_refused_in_a_data_folder_that_others_can_write() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let data = scratch.0.join("data");
    let chmod = |path: &Path, mode: u32| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap()
    };
    // Nothing exists yet, so nothing is refused or created.
    let store = located(&data).unwrap();
    assert_eq!(store.dir(), data.join("sessions"));
    assert!(!data.exists());
    store.create("/w").unwrap();
    assert!(located(&data).is_ok());
    for path in [data.clone(), data.join("sessions")] {
        chmod(&path, 0o770);
        let error = located(&data).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(
            error.to_string().contains(&path.display().to_string())
                && error.to_string().contains("other users"),
            "{error}"
        );
        chmod(&path, 0o700);
    }
    assert!(located(&data).is_ok());
}

#[cfg(unix)]
#[test]
fn the_location_follows_the_override_then_the_platform_data_directory() {
    let profile = "/srv/profile";
    assert_eq!(
        locate(&[("AXIO_DIR", "/srv/axio"), ("HOME", profile)]).unwrap(),
        Path::new("/srv/axio/sessions")
    );
    let relative = locate(&[("AXIO_DIR", "axio"), ("HOME", profile)]).unwrap_err();
    assert_eq!(relative.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(
        locate(&[("XDG_DATA_HOME", "/srv/data"), ("HOME", profile)]).unwrap(),
        Path::new("/srv/data/axio/sessions")
    );
    assert_eq!(
        locate(&[("XDG_DATA_HOME", "data"), ("HOME", profile)]).unwrap(),
        Path::new("/srv/profile/.local/share/axio/sessions")
    );
    // An earlier release's variable is never consulted.
    assert_eq!(
        locate(&[("AXIO_HOME", "/srv/earlier"), ("HOME", profile)]).unwrap(),
        Path::new("/srv/profile/.local/share/axio/sessions")
    );
    let none = locate(&[("AXIO_HOME", "/srv/earlier")]).unwrap_err();
    assert_eq!(none.kind(), io::ErrorKind::NotFound);
}

#[cfg(windows)]
#[test]
fn the_location_follows_the_override_then_the_platform_data_directory() {
    let local = r"D:\profile\AppData\Local";
    assert_eq!(
        locate(&[("AXIO_DIR", r"D:\axio"), ("LOCALAPPDATA", local)]).unwrap(),
        Path::new(r"D:\axio\sessions")
    );
    let relative = locate(&[("AXIO_DIR", "axio"), ("LOCALAPPDATA", local)]).unwrap_err();
    assert_eq!(relative.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(
        locate(&[("AXIO_HOME", r"D:\earlier"), ("LOCALAPPDATA", local)]).unwrap(),
        Path::new(r"D:\profile\AppData\Local\axio\sessions")
    );
    let none = locate(&[("AXIO_HOME", r"D:\earlier")]).unwrap_err();
    assert_eq!(none.kind(), io::ErrorKind::NotFound);
}

#[cfg(unix)]
#[test]
fn storage_is_private_and_refuses_symbolic_links() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let scratch = Scratch::new();
    let mode = |path: &Path| fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777;
    let store = Store::new(scratch.0.join("data/axio/sessions"));
    let writer = store.create("/w").unwrap();
    let id = writer.id().to_owned();
    for dir in ["data", "data/axio", "data/axio/sessions"] {
        assert_eq!(mode(&scratch.0.join(dir)), 0o700, "{dir}");
    }
    assert_eq!(mode(&log_path(&store, &id)), 0o600);
    assert_eq!(mode(&store.dir().join(format!("{id}.lock"))), 0o600);
    drop(writer);

    let target = scratch.0.join("target.txt");
    fs::write(&target, "keep").unwrap();
    symlink(&target, log_path(&store, "linked")).unwrap();
    for outcome in [store.open("linked").err(), store.read("linked").err()] {
        match outcome {
            Some(Error::Io(error)) => assert_eq!(error.kind(), io::ErrorKind::InvalidInput),
            other => panic!("{other:?}"),
        }
    }
    fs::copy(log_path(&store, &id), log_path(&store, "locklink")).unwrap();
    symlink(&target, store.dir().join("locklink.lock")).unwrap();
    assert!(matches!(store.open("locklink"), Err(Error::Io(_))));
    assert_eq!(fs::read_to_string(&target).unwrap(), "keep");

    let real = scratch.0.join("real");
    fs::create_dir(&real).unwrap();
    symlink(&real, scratch.0.join("link")).unwrap();
    let linked = Store::new(scratch.0.join("link"));
    assert!(matches!(linked.create("/w"), Err(Error::Io(_))));
    assert!(matches!(linked.read(&id), Err(Error::Io(_))));
    assert_eq!(fs::read_dir(&real).unwrap().count(), 0);
}

/// Prints how long resuming a session of 1,000 turns takes: opening it
/// for writing, which verifies every record, and rebuilding the
/// conversation. In an optimised build the median must stay within the
/// Stage 06 target of 50 ms; CI runs it with `--release --ignored` after
/// each merge, since wall time on shared runners is too noisy to gate
/// pull requests.
#[test]
#[ignore]
fn resuming_a_thousand_turns() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let id = history::thousand_turns(&store);
    let size = fs::metadata(log_path(&store, &id)).unwrap().len();
    let mut times = Vec::new();
    for _ in 0..20 {
        let start = std::time::Instant::now();
        let (log, mut writer) = store.open(&id).unwrap();
        let mut branch = log.branch();
        writer.settle(&mut branch).unwrap();
        times.push(start.elapsed());
        assert_eq!(branch.prompts.len(), 1000);
    }
    times.sort();
    let median = times[times.len() / 2];
    println!(
        "Resumed 1,000 turns ({size} bytes, 7,000 records) in a median of {:.1} ms, slowest {:.1} ms, over {} runs.",
        median.as_secs_f64() * 1000.0,
        times[times.len() - 1].as_secs_f64() * 1000.0,
        times.len()
    );
    // A debug build is several times slower and only reports.
    if !cfg!(debug_assertions) {
        assert!(
            median <= std::time::Duration::from_millis(50),
            "the median resume took {median:?}, over the 50 ms target"
        );
    }
}

/// The example in the architecture notes, byte for byte.
const DOCUMENTED: &str = r#"{"seq":0,"parent":null,"kind":"session","body":{"format":1,"id":"019b2a7c4e10-5f3a9c2e7d41b806","created":1765700000000,"workspace":"/work/project"},"crc":"e7c35880"}
{"seq":1,"parent":0,"kind":"prompt","body":{"text":"Read a.txt"},"crc":"703ec4ab"}
{"seq":2,"parent":1,"kind":"item","body":{"type":"tool_call","call_id":"c1","name":"read_file","arguments":"{\"path\":\"a.txt\"}"},"crc":"91589b5e"}
{"seq":3,"parent":2,"kind":"commit","body":{},"crc":"4b6926ea"}
{"seq":4,"parent":3,"kind":"item","body":{"type":"tool_result","call_id":"c1","status":"done","seen":{"path":"/work/project/a.txt","sha256":"5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03"},"output":"hello"},"crc":"66ad597c"}
{"seq":5,"parent":4,"kind":"item","body":{"type":"message","text":"It says hello."},"crc":"2e6af9d5"}
{"seq":6,"parent":5,"kind":"commit","body":{},"crc":"9c61fb2a"}
"#;

#[test]
fn the_documented_example_is_what_the_writer_produces() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/work/project").unwrap();
    writer.prompt("Read a.txt").unwrap();
    writer
        .item(&call("c1", "read_file", r#"{"path":"a.txt"}"#))
        .unwrap();
    writer.commit().unwrap();
    let digest: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(b"hello\n").into();
    writer.seen(
        "c1",
        &crate::files::Seen {
            path: "/work/project/a.txt".into(),
            digest: crate::files::Digest(digest),
        },
    );
    writer.item(&result("c1", Status::Done, "hello")).unwrap();
    writer
        .item(&Item::Message {
            text: "It says hello.".into(),
        })
        .unwrap();
    writer.commit().unwrap();
    let bytes = fs::read(log_path(&store, writer.id())).unwrap();
    assert_eq!(after_header(&bytes), after_header(DOCUMENTED.as_bytes()));

    fs::write(log_path(&store, "documented"), DOCUMENTED).unwrap();
    let log = store.read("documented").unwrap();
    assert_eq!(log.header.created, 1_765_700_000_000);
    assert_eq!((log.records.len(), log.committed), (6, 6));
}

/// Runs one turn that reads a file and answers, recording it, and adds it
/// to `history` with each record's sequence number as its mark.
fn read_turn(writer: &mut Writer, history: &mut History, prompt: &str, output: &str) {
    let seq = writer.prompt(prompt).unwrap();
    let tools = [read_tool()];
    let (turn, _cancel) = axio_core::turn();
    let ended = turn.run_steps(
        Prompt {
            instructions: "",
            history: history.entries(),
            text: prompt,
        },
        &tools,
        4,
        |request, stream| match request.step {
            1 => script::play(
                &[
                    Step::Text("Reading.".into()),
                    Step::ToolCall {
                        call_id: format!("call-{seq}"),
                        name: "read_file".into(),
                        arguments: r#"{"path":"a.txt"}"#.into(),
                    },
                ],
                stream,
            ),
            _ => script::play(&[Step::Text(format!("Answer {seq}."))], stream),
        },
        |batch| batch.report(0, Ok(output.into())),
        |event| writer.record(event).map_err(io::Error::from),
    );
    assert_eq!(ended.outcome, Ok(()));
    writer.commit().unwrap();
    history.push(seq, Entry::Prompt(prompt.into()));
    assert_eq!(writer.turn_items().len(), ended.items.len());
    for (item, &seq) in ended.items.into_iter().zip(writer.turn_items()) {
        history.push(seq, Entry::Item(item));
    }
}

#[test]
fn a_compaction_checkpoint_keeps_every_earlier_record() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/work/project").unwrap();
    let id = writer.id().to_owned();
    let mut history = History::new();
    read_turn(&mut writer, &mut history, "Read a.txt", &"a".repeat(400));
    read_turn(&mut writer, &mut history, "Read it again", "alpha");
    let before = store.read(&id).unwrap().records;

    let cut = history.plan(20).unwrap();
    let boundary = history
        .marks()
        .get(cut)
        .copied()
        .unwrap_or(writer.next_seq());
    let summary = summary::summary("## Progress\nRead a.txt twice.", None);
    let checkpoint = Checkpoint {
        boundary,
        before: history.tokens(),
        after: 0,
        summary: summary.clone(),
    };
    let seq = writer.compaction(&checkpoint).unwrap();
    writer.commit().unwrap();
    history.compact(cut, seq, summary);

    let log = store.read(&id).unwrap();
    assert_eq!(log.records[..before.len()], before[..]);
    assert_eq!(log.records[before.len()].seq, seq);
    assert_eq!(log.records[before.len()].body, Body::Compaction(checkpoint));
    let bytes = fs::read_to_string(log_path(&store, &id)).unwrap();
    let line = bytes.lines().nth(seq as usize).unwrap();
    let record: serde_json::Value = serde_json::from_str(line).unwrap();
    assert_eq!(record["kind"], "compaction");
    assert_eq!(record["body"]["boundary"], boundary);
    assert!(record["body"]["before"].as_u64().unwrap() > 100);
    assert!(
        record["body"]["summary"]
            .as_str()
            .unwrap()
            .contains("## Ledger")
    );

    // The log rebuilds what the model sees, including the compaction.
    assert_eq!(log.branch().history, history);
    read_turn(&mut writer, &mut history, "And once more", "alpha");
    assert_eq!(store.read(&id).unwrap().branch().history, history);
    let prompts = history
        .entries()
        .iter()
        .filter(|entry| matches!(entry, Entry::Prompt(_)))
        .count();
    assert_eq!(prompts, 3);
}

#[test]
fn the_instruction_files_are_listed_in_the_session() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/work/project").unwrap();
    let id = writer.id().to_owned();
    let listed = vec![
        Listed {
            path: "~/.config/axio/AGENTS.md".into(),
            source: "personal".into(),
            state: "loaded".into(),
            bytes: 120,
            size: Some(120),
        },
        Listed {
            path: "/work/project/AGENTS.md".into(),
            source: "project".into(),
            state: "link".into(),
            bytes: 0,
            size: None,
        },
    ];
    assert_eq!(writer.instructions(&listed).unwrap(), 1);
    writer.commit().unwrap();
    let log = store.read(&id).unwrap();
    assert_eq!(log.records[0].body, Body::Instructions(listed));
    let bytes = fs::read_to_string(log_path(&store, &id)).unwrap();
    let record: serde_json::Value = serde_json::from_str(bytes.lines().nth(1).unwrap()).unwrap();
    assert_eq!(record["kind"], "instructions");
    assert_eq!(record["body"]["files"][1]["state"], "link");
    assert!(record["body"]["files"][1].get("size").is_none());
}

fn spent(purpose: &str, input: u64, cost: Option<u64>) -> Spent {
    Spent {
        purpose: purpose.into(),
        provider: "openai".into(),
        model: "test-model".into(),
        usage: Some(Usage {
            input,
            output: 10,
            total: input + 10,
            cache_read: Some(input / 2),
            cache_write: None,
            reasoning: Some(4),
        }),
        cost,
    }
}

#[test]
fn each_reply_records_its_usage_after_its_items_and_every_branch_counts() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/work/project").unwrap();
    let id = writer.id().to_owned();
    let replies = [
        spent(usage::TURN, 100, Some(1_500_000)),
        spent(usage::TURN, 300, Some(2_500_000)),
    ];
    writer.prompt("Read a.txt").unwrap();
    let tools = [read_tool()];
    let (turn, _cancel) = axio_core::turn();
    let recorder = std::cell::RefCell::new(&mut writer);
    let ended = turn.run_steps(
        Prompt {
            instructions: "",
            history: &[],
            text: "Read a.txt",
        },
        &tools,
        4,
        |request, stream| {
            let steps = match request.step {
                1 => vec![
                    Step::Text("Reading.".into()),
                    Step::ToolCall {
                        call_id: "c1".into(),
                        name: "read_file".into(),
                        arguments: r#"{"path":"a.txt"}"#.into(),
                    },
                ],
                _ => vec![Step::Text("It says hello.".into())],
            };
            script::play(&steps, stream)?;
            recorder
                .borrow_mut()
                .usage(&replies[request.step as usize - 1]);
            Ok(())
        },
        |batch| batch.report(0, Ok("hello".into())),
        |event| recorder.borrow_mut().record(event).map_err(io::Error::from),
    );
    assert_eq!(ended.outcome, Ok(()));
    writer.commit().unwrap();

    let log = store.read(&id).unwrap();
    let kinds: Vec<&str> = log
        .records
        .iter()
        .map(|record| match &record.body {
            Body::Prompt { .. } => "prompt",
            Body::Item(..) => "item",
            Body::Usage(_) => "usage",
            Body::Commit => "commit",
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "prompt", "commit", "item", "item", "usage", "commit", "item", "commit", "item",
            "usage", "commit"
        ]
    );
    let recorded: Vec<&Spent> = log
        .records
        .iter()
        .filter_map(|record| match &record.body {
            Body::Usage(spent) => Some(spent),
            _ => None,
        })
        .collect();
    assert_eq!(recorded, replies.iter().collect::<Vec<_>>());
    let branch = log.branch();
    assert_eq!(branch.unknown, 0);
    assert_eq!(branch.history.entries().len(), 5);
    assert_eq!(branch.ending, super::Ending::Finished);
    let totals = log.spent();
    assert_eq!(totals.replies, 2);
    assert_eq!(totals.usage.unwrap().input, 400);
    assert_eq!(totals.cost(), Some(4_000_000));

    let bytes = fs::read_to_string(log_path(&store, &id)).unwrap();
    let line = bytes
        .lines()
        .find(|line| line.contains(r#""kind":"usage""#))
        .unwrap();
    let record: serde_json::Value = serde_json::from_str(line).unwrap();
    assert_eq!(
        record["body"],
        serde_json::json!({
            "purpose": "turn",
            "provider": "openai",
            "model": "test-model",
            "usage": {
                "input_tokens": 100,
                "output_tokens": 10,
                "total_tokens": 110,
                "cached_tokens": 50,
                "cache_write_tokens": null,
                "reasoning_tokens": 4,
            },
            "cost": {"usd": 0.0000015, "source": "estimate"},
        })
    );

    // Spending on a branch the session left still counts, and a reply
    // without usage or a price records its cost as unknown.
    drop(writer);
    let (_, mut writer) = store.open(&id).unwrap();
    writer.branch(0).unwrap();
    writer.prompt("Start again").unwrap();
    let silent = Spent {
        usage: None,
        cost: None,
        ..spent(usage::TURN, 0, None)
    };
    writer.usage(&silent);
    writer.commit().unwrap();
    let log = store.read(&id).unwrap();
    assert_eq!(log.branch().prompts.len(), 1);
    assert_eq!(log.spent().replies, 3);
    assert_eq!(log.spent().usage.unwrap().input, 400);
    assert_eq!(log.spent().cost(), None);
    let bytes = fs::read_to_string(log_path(&store, &id)).unwrap();
    let last: serde_json::Value =
        serde_json::from_str(bytes.lines().rev().nth(1).unwrap()).unwrap();
    assert_eq!(last["kind"], "usage");
    assert_eq!(last["body"]["usage"], serde_json::Value::Null);
    assert_eq!(last["body"]["cost"], serde_json::Value::Null);
    drop(writer);
    let (reopened, _) = store.open(&id).unwrap();
    assert_eq!(reopened, log);
}

#[test]
fn a_compaction_records_its_usage_and_keeps_the_session_total() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/work/project").unwrap();
    let id = writer.id().to_owned();
    let mut history = History::new();
    read_turn(&mut writer, &mut history, "Read a.txt", &"a".repeat(400));
    writer.usage(&spent(usage::TURN, 100, Some(7)));
    writer.commit().unwrap();
    let cut = history.plan(20).unwrap();
    writer.usage(&spent(usage::COMPACTION, 200, Some(5)));
    let seq = writer.next_seq();
    let checkpoint = Checkpoint {
        boundary: history.marks()[cut],
        before: history.tokens(),
        after: 0,
        summary: summary::summary("## Progress\nRead a.txt.", None),
    };
    assert_eq!(writer.compaction(&checkpoint).unwrap(), seq);
    writer.commit().unwrap();
    // A compaction that is not kept still records what it cost.
    writer.usage(&spent(usage::COMPACTION, 50, Some(1)));
    writer.commit().unwrap();

    let log = store.read(&id).unwrap();
    let purposes: Vec<&str> = log
        .records
        .iter()
        .filter_map(|record| match &record.body {
            Body::Usage(spent) => Some(spent.purpose.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(purposes, ["turn", "compaction", "compaction"]);
    let branch = log.branch();
    assert!(
        branch
            .history
            .entries()
            .iter()
            .any(|entry| matches!(entry, Entry::Summary(_)))
    );
    assert_eq!(branch.unknown, 0);
    assert_eq!(log.spent().replies, 3);
    assert_eq!(log.spent().cost(), Some(13));
}

#[test]
fn usage_records_from_a_newer_axio_still_count_and_malformed_ones_are_damage() {
    let scratch = Scratch::new();
    let store = scratch.store();
    fs::create_dir(store.dir()).unwrap();
    let mut bytes = header(FORMAT, "usage").into_bytes();
    let body = r#"{"purpose":"title","provider":"openai","model":"m","usage":{"input_tokens":3,
        "output_tokens":2,"total_tokens":5,"cached_tokens":null,"reasoning_tokens":null,
        "audio_tokens":1},"cost":{"usd":0.25,"source":"provider"},"region":"eu"}"#
        .replace(['\n', ' '], "");
    bytes.extend(line(1, Some(0), "usage", &body).bytes());
    fs::write(log_path(&store, "usage"), &bytes).unwrap();
    let log = store.read("usage").unwrap();
    let Body::Usage(spent) = &log.records[0].body else {
        panic!("{:?}", log.records[0].body);
    };
    assert_eq!(spent.purpose, "title");
    assert_eq!(spent.usage.unwrap().cache_write, None);
    assert_eq!(spent.cost, Some(250_000_000_000));

    for body in [
        r#"{"purpose":"turn"}"#,
        r#"{"purpose":"turn","provider":"p","model":"m","usage":null,"cost":{"usd":-1}}"#,
        r#"{"purpose":"turn","provider":"p","model":"m","usage":{"input_tokens":"3"},"cost":null}"#,
    ] {
        let mut bytes = header(FORMAT, "bad").into_bytes();
        bytes.extend(line(1, Some(0), "usage", body).bytes());
        fs::write(log_path(&store, "bad"), &bytes).unwrap();
        let damage = store.read("bad").unwrap().damage;
        assert_eq!(
            damage.map(|d| d.problem),
            Some("the record body is malformed"),
            "{body}"
        );
    }
}

#[test]
fn a_change_of_reasoning_level_is_recorded_and_a_branch_keeps_its_latest() {
    use super::Reasoning;
    use crate::reasoning::Level;

    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/work/project").unwrap();
    let id = writer.id().to_owned();
    let clamped = Reasoning {
        requested: Some(Level::Max),
        level: Some(Level::Xhigh),
    };
    assert_eq!(writer.reasoning(clamped).unwrap(), 1);
    writer.prompt("one").unwrap();
    writer.reasoning(Reasoning::default()).unwrap();
    writer.prompt("two").unwrap();
    writer.commit().unwrap();
    drop(writer);

    let log = store.read(&id).unwrap();
    assert_eq!(log.records[0].body, Body::Reasoning(clamped));
    assert_eq!(log.records[2].body, Body::Reasoning(Reasoning::default()));
    let bytes = fs::read_to_string(log_path(&store, &id)).unwrap();
    let record: serde_json::Value = serde_json::from_str(bytes.lines().nth(1).unwrap()).unwrap();
    assert_eq!(record["kind"], "reasoning");
    assert_eq!(
        record["body"],
        serde_json::json!({"requested": "max", "level": "xhigh"})
    );
    assert_eq!(log.branch().reasoning, Reasoning::default());
    // A branch before the second prompt keeps the level of the first.
    assert_eq!(log.branch_from(2).reasoning, clamped);
    assert_eq!(log.branch_from(2).unknown, 0);

    // A level this version does not know came from a newer Axio.
    fs::create_dir_all(store.dir()).unwrap();
    let mut bytes = header(FORMAT, "newer").into_bytes();
    bytes.extend(
        line(
            1,
            Some(0),
            "reasoning",
            r#"{"requested":"extreme","level":"extreme"}"#,
        )
        .bytes(),
    );
    fs::write(log_path(&store, "newer"), &bytes).unwrap();
    let log = store.read("newer").unwrap();
    assert_eq!(
        log.records[0].body,
        Body::Unknown {
            kind: "reasoning".into()
        }
    );
    assert_eq!(log.branch().reasoning, Reasoning::default());
}

/// Saved output belongs to its session: a resumed run and a branch read
/// it, and handles keep counting across both.
#[test]
fn saved_output_survives_a_resume_and_a_branch() {
    use crate::process::Kept;

    let scratch = Scratch::new();
    let store = scratch.store();
    let save = |outputs: &crate::outputs::Outputs, text: &str| {
        let mut keeper = outputs.keeper();
        keeper.write(text.as_bytes());
        keeper.finish()
    };
    let read = |outputs: &crate::outputs::Outputs, handle: &str| {
        let arguments = format!(r#"{{"handle":"{handle}"}}"#);
        outputs.call(&arguments, &crate::Cancel::new())
    };
    let mut writer = store.create("/w").unwrap();
    let id = writer.id().to_owned();
    let first = writer.prompt("First").unwrap();
    let outputs = store.outputs(&writer);
    assert_eq!(outputs.dir(), store.dir().join(format!("{id}.outputs")));
    assert!(matches!(save(&outputs, "first\n"), Kept::Saved { handle, .. } if handle == "out-1"));
    writer.commit().unwrap();
    drop(writer);

    let (_, mut writer) = store.open(&id).unwrap();
    let outputs = store.outputs(&writer);
    assert!(read(&outputs, "out-1").unwrap().contains("first"));
    writer.prompt("Second").unwrap();
    writer.commit().unwrap();
    // A branch from before the second prompt still reads the output the
    // first turn saved, and its own output gets the next handle.
    writer.branch(first).unwrap();
    assert!(read(&outputs, "out-1").unwrap().contains("first"));
    assert!(matches!(save(&outputs, "branch\n"), Kept::Saved { handle, .. } if handle == "out-2"));
    // The store's listing is not confused by the folder beside the log.
    assert_eq!(store.find(&id[..6]).unwrap(), [id]);
    assert_eq!(store.sessions("/w", 10).unwrap().sessions.len(), 1);
}
