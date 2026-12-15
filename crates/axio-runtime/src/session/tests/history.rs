//! Resuming and branching: the conversation rebuilt from a log, calls
//! that may have partly run, compaction on a branch, the latest session of
//! a workspace and sessions named by id.

use std::fs::{self, File};
use std::time::{Duration, SystemTime};

use axio_core::{Entry, History, Item, Status, Stop};

use super::super::{Branch, Checkpoint, Ending, Error, Point, Store, Writer};
use super::{Scratch, call, header, line, log_path, result};

fn message(text: &str) -> Item {
    Item::Message { text: text.into() }
}

/// Writes one finished turn: a prompt, a read and an answer.
fn turn(writer: &mut Writer, prompt: &str) {
    let call_id = format!("{prompt}-read");
    writer.prompt(prompt).unwrap();
    writer
        .item(&call(&call_id, "read_file", r#"{"path":"a.txt"}"#))
        .unwrap();
    writer.commit().unwrap();
    writer
        .item(&result(&call_id, Status::Done, "contents"))
        .unwrap();
    writer
        .item(&message(&format!("Answered {prompt}.")))
        .unwrap();
    writer.commit().unwrap();
}

/// One turn of a conversation: its prompt and items.
type Turn = (String, Vec<Item>);

fn exchange(prompt: &str) -> Turn {
    let call_id = format!("{prompt}-read");
    (
        prompt.into(),
        vec![
            call(&call_id, "read_file", r#"{"path":"a.txt"}"#),
            result(&call_id, Status::Done, "contents"),
            message(&format!("Answered {prompt}.")),
        ],
    )
}

/// The conversation split into turns at its prompts. It fails on a
/// summary, which belongs to no turn.
fn turns(history: &History) -> Vec<Turn> {
    let mut turns: Vec<Turn> = Vec::new();
    for entry in history.entries() {
        match entry {
            Entry::Prompt(text) => turns.push((text.clone(), Vec::new())),
            Entry::Item(item) => turns.last_mut().unwrap().1.push(item.clone()),
            other => panic!("{other:?}"),
        }
    }
    turns
}

fn prompts(branch: &Branch) -> Vec<&str> {
    branch
        .history
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            Entry::Prompt(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn history_rebuilds_each_turn_of_the_log() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/w").unwrap();
    let id = writer.id().to_owned();
    assert_eq!(writer.head(), 0);
    turn(&mut writer, "one");
    writer.prompt("two").unwrap();
    writer.item(&message("Partly.")).unwrap();
    writer.interrupted(Stop::Cancelled).unwrap();
    writer.commit().unwrap();
    drop(writer);

    let branch = store.read(&id).unwrap().branch();
    assert_eq!(
        turns(&branch.history),
        [exchange("one"), ("two".into(), vec![message("Partly.")])]
    );
    // Each entry is marked with its record's sequence number.
    assert_eq!(branch.history.marks(), [1, 2, 4, 5, 7, 8]);
    assert_eq!(
        branch.prompts,
        [
            Point {
                seq: 1,
                parent: 0,
                draft_bytes: 3
            },
            Point {
                seq: 7,
                parent: 6,
                draft_bytes: 3
            }
        ]
    );
    assert_eq!(branch.ending, Ending::Stopped(Stop::Cancelled));
    assert_eq!(branch.uncertain().count(), 0);
    assert_eq!(branch.unknown, 0);

    let (log, _writer) = store.open(&id).unwrap();
    assert_eq!(log.branch(), branch);
}

#[test]
fn how_the_latest_turn_ended() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let ending = |write: &dyn Fn(&mut Writer)| {
        let mut writer = store.create("/w").unwrap();
        write(&mut writer);
        writer.commit().unwrap();
        store.read(writer.id()).unwrap().branch().ending
    };
    assert_eq!(ending(&|_| {}), Ending::Empty);
    assert_eq!(ending(&|writer| turn(writer, "one")), Ending::Finished);
    // Axio exited while the model answered, or between tool results and
    // the next reply.
    assert_eq!(
        ending(&|writer| {
            writer.prompt("one").unwrap();
        }),
        Ending::Unfinished
    );
    assert_eq!(
        ending(&|writer| {
            turn(writer, "one");
            writer.prompt("two").unwrap();
            writer.item(&call("c", "read_file", "{}")).unwrap();
            writer.item(&result("c", Status::Done, "x")).unwrap();
        }),
        Ending::Unfinished
    );
    assert_eq!(
        ending(&|writer| {
            writer.prompt("one").unwrap();
            writer.interrupted(Stop::Provider).unwrap();
        }),
        Ending::Stopped(Stop::Provider)
    );
}

#[test]
fn a_call_without_a_result_may_have_partly_run_and_is_settled_once() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/w").unwrap();
    let id = writer.id().to_owned();
    turn(&mut writer, "one");
    writer.prompt("count").unwrap();
    writer
        .item(&call("a", "shell", r#"{"command":"a"}"#))
        .unwrap();
    writer
        .item(&call("b", "shell", r#"{"command":"b"}"#))
        .unwrap();
    writer.commit().unwrap();
    writer.item(&result("a", Status::Done, "ran a")).unwrap();
    writer.commit().unwrap();
    // Axio was killed while `b` ran: its result was never written.
    drop(writer);

    let (log, mut writer) = store.open(&id).unwrap();
    let mut branch = log.branch();
    assert_eq!(branch.ending, Ending::Unfinished);
    let turned = turns(&branch.history);
    let last = &turned[1].1;
    assert_eq!(last.len(), 4);
    let Item::ToolResult {
        call_id,
        status,
        output,
    } = &last[3]
    else {
        panic!("{last:?}");
    };
    assert_eq!((call_id.as_str(), *status), ("b", Status::Interrupted));
    assert!(output.contains("may have partly run"), "{output}");
    assert!(output.contains("not run again"), "{output}");
    let uncertain: Vec<&Item> = branch.uncertain().collect();
    assert_eq!(uncertain, [&call("b", "shell", r#"{"command":"b"}"#)]);
    // A read-only view rebuilds the same conversation without writing.
    assert_eq!(store.read(&id).unwrap().branch(), branch);

    let before = log.records.len();
    writer.settle(&mut branch).unwrap();
    writer.settle(&mut branch).unwrap();
    drop(writer);
    let log = store.read(&id).unwrap();
    assert_eq!(log.records.len(), before + 2, "one result and a commit");
    assert_eq!(log.committed, log.records.len());
    let settled = log.branch();
    assert_eq!(settled.history.entries(), branch.history.entries());
    assert_eq!(settled.uncertain().count(), 1);
    let (_, mut writer) = store.open(&id).unwrap();
    let mut again = store.read(&id).unwrap().branch();
    writer.settle(&mut again).unwrap();
    drop(writer);
    assert_eq!(store.read(&id).unwrap().records.len(), before + 2);
}

#[test]
fn a_branch_follows_an_earlier_record_and_keeps_the_old_one() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/w").unwrap();
    let id = writer.id().to_owned();
    for prompt in ["one", "two", "three"] {
        turn(&mut writer, prompt);
    }
    let old = fs::read(log_path(&store, &id)).unwrap();
    let branch = store.read(&id).unwrap().branch();
    let leaf = writer.head();
    // Back to just before the second prompt, then a revised one.
    let point = branch.prompts[1];
    writer.branch(point.parent).unwrap();
    assert_eq!(writer.head(), point.parent);
    let before = store.read(&id).unwrap().branch_from(point.parent);
    assert_eq!(prompts(&before), ["one"]);
    assert_eq!(before.ending, Ending::Finished);
    turn(&mut writer, "two, revised");
    assert!(matches!(writer.branch(leaf + 100), Err(Error::NoRecord)));
    drop(writer);

    let bytes = fs::read(log_path(&store, &id)).unwrap();
    assert_eq!(&bytes[..old.len()], &old[..], "earlier records unchanged");
    let log = store.read(&id).unwrap();
    let revised = log.branch();
    assert_eq!(prompts(&revised), ["one", "two, revised"]);
    assert_eq!(revised.prompts[1].parent, point.parent);
    assert_eq!(turns(&revised.history)[0], exchange("one"));
    assert_eq!(prompts(&log.branch_from(leaf)), ["one", "two", "three"]);
    assert_eq!(log.records[point.seq as usize - 1].seq, point.seq);

    // Reopening continues the newest branch.
    let (log, mut writer) = store.open(&id).unwrap();
    assert_eq!(writer.head(), log.records.len() as u64);
    turn(&mut writer, "four");
    drop(writer);
    let log = store.read(&id).unwrap();
    assert_eq!(prompts(&log.branch()), ["one", "two, revised", "four"]);
}

#[test]
fn branching_with_uncommitted_records_commits_them_on_the_old_branch() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/w").unwrap();
    let id = writer.id().to_owned();
    turn(&mut writer, "one");
    writer.prompt("two").unwrap();
    writer.branch(0).unwrap();
    writer.prompt("again").unwrap();
    writer.commit().unwrap();
    drop(writer);
    let log = store.read(&id).unwrap();
    assert_eq!(log.committed, log.records.len());
    assert_eq!(prompts(&log.branch()), ["again"]);
    let leaf = log.records.len() as u64 - 2;
    assert_eq!(prompts(&log.branch_from(leaf)), ["one", "two"]);
}

#[test]
fn unknown_records_on_the_branch_are_counted() {
    let scratch = Scratch::new();
    let store = scratch.store();
    fs::create_dir(store.dir()).unwrap();
    let mut bytes = header(1, "later").into_bytes();
    bytes.extend(line(1, Some(0), "prompt", r#"{"text":"one"}"#).bytes());
    bytes.extend(line(2, Some(1), "label", r#"{"name":"x"}"#).bytes());
    bytes.extend(line(3, Some(2), "item", r#"{"type":"image","data":"…"}"#).bytes());
    bytes.extend(line(4, Some(3), "item", r#"{"type":"message","text":"Hi."}"#).bytes());
    fs::write(log_path(&store, "later"), &bytes).unwrap();
    let branch = store.read("later").unwrap().branch();
    assert_eq!(branch.unknown, 2);
    assert_eq!(turns(&branch.history)[0].1, [message("Hi.")]);
}

/// Compacts the active branch as the interactive session does, keeping at
/// most `keep` estimated tokens, and returns the conversation the
/// checkpoint leaves.
fn compact(store: &Store, writer: &mut Writer, keep: u64, summary: &str) -> History {
    writer.commit().unwrap();
    let mut history = store.read(writer.id()).unwrap().branch().history;
    let cut = history.plan(keep).unwrap();
    let seq = writer.next_seq();
    let checkpoint = Checkpoint {
        boundary: history.marks().get(cut).copied().unwrap_or(seq),
        before: history.tokens(),
        after: 0,
        summary: summary.into(),
    };
    assert_eq!(writer.compaction(&checkpoint).unwrap(), seq);
    writer.commit().unwrap();
    history.compact(cut, seq, summary.into());
    history
}

fn summaries(branch: &Branch) -> Vec<&str> {
    branch
        .history
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            Entry::Summary(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_compaction_belongs_to_the_branch_it_was_written_on() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/w").unwrap();
    let id = writer.id().to_owned();
    for prompt in ["one", "two", "three"] {
        turn(&mut writer, prompt);
    }
    // Keep only the latest turn: the first two lose their reads.
    let compacted = compact(&store, &mut writer, 30, "## Progress\nRead a.txt twice.");
    let log = store.read(&id).unwrap();
    let branch = log.branch();
    assert_eq!(branch.history, compacted);
    assert_eq!(summaries(&branch), ["## Progress\nRead a.txt twice."]);
    assert!(!branch.history.entries().contains(&Entry::Item(call(
        "one-read",
        "read_file",
        r#"{"path":"a.txt"}"#
    ))));
    assert_eq!(prompts(&branch), ["one", "two", "three"]);
    assert_eq!(branch.prompts.len(), 3);
    assert_eq!(branch.ending, Ending::Finished);
    let compacted_leaf = writer.head();

    // A branch before the third prompt starts before the compaction, so
    // it is rebuilt from the records in full.
    let point = branch.prompts[2];
    let before = log.branch_from(point.parent);
    assert_eq!(turns(&before.history), [exchange("one"), exchange("two")]);
    writer.branch(point.parent).unwrap();
    turn(&mut writer, "three, revised");
    let log = store.read(&id).unwrap();
    assert_eq!(
        turns(&log.branch().history),
        [exchange("one"), exchange("two"), exchange("three, revised")]
    );
    // The compacted branch keeps its summary.
    let old = log.branch_from(compacted_leaf);
    assert_eq!(old.history, compacted);

    // A branch after the compaction carries it.
    writer.branch(compacted_leaf).unwrap();
    turn(&mut writer, "four");
    let later = store.read(&id).unwrap().branch();
    assert_eq!(summaries(&later), ["## Progress\nRead a.txt twice."]);
    assert_eq!(prompts(&later), ["one", "two", "three", "four"]);
    let (fourth, items) = turns_after_summary(&later);
    assert_eq!(fourth, ["three", "four"]);
    assert_eq!(items, 6);
}

/// The prompts after the latest summary, and how many items follow it.
fn turns_after_summary(branch: &Branch) -> (Vec<&str>, usize) {
    let entries = branch.history.entries();
    let start = entries
        .iter()
        .rposition(|entry| matches!(entry, Entry::Summary(_)))
        .unwrap();
    let after = &entries[start + 1..];
    let prompts = after
        .iter()
        .filter_map(|entry| match entry {
            Entry::Prompt(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let items = after
        .iter()
        .filter(|entry| matches!(entry, Entry::Item(_)))
        .count();
    (prompts, items)
}

#[test]
fn calls_that_may_have_partly_run_are_reported_after_a_compaction() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/w").unwrap();
    let id = writer.id().to_owned();
    turn(&mut writer, "one");
    writer.prompt("count").unwrap();
    writer
        .item(&call("a", "shell", r#"{"command":"a"}"#))
        .unwrap();
    writer.commit().unwrap();
    writer
        .item(&result("a", Status::Interrupted, "stopped"))
        .unwrap();
    writer.interrupted(Stop::Cancelled).unwrap();
    // Nothing kept: every read and call becomes the summary.
    let compacted = compact(&store, &mut writer, 0, "## Progress\nCounted.");
    drop(writer);

    let (log, mut writer) = store.open(&id).unwrap();
    let mut branch = log.branch();
    assert_eq!(branch.history, compacted);
    assert!(
        !branch
            .history
            .entries()
            .iter()
            .any(|entry| matches!(entry, Entry::Item(Item::ToolCall { .. })))
    );
    assert_eq!(branch.ending, Ending::Stopped(Stop::Cancelled));
    let uncertain: Vec<&Item> = branch.uncertain().collect();
    assert_eq!(uncertain, [&call("a", "shell", r#"{"command":"a"}"#)]);
    // The call has its result, so nothing is settled.
    let records = log.records.len();
    writer.settle(&mut branch).unwrap();
    drop(writer);
    assert_eq!(store.read(&id).unwrap().records.len(), records);
}

/// Sets a log's modification time, so the order does not depend on the
/// file system's clock resolution.
fn touch(store: &Store, id: &str, seconds: u64) {
    let file = File::options()
        .write(true)
        .open(log_path(store, id))
        .unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
        .unwrap();
}

#[test]
fn the_latest_session_is_the_last_written_in_its_workspace() {
    let scratch = Scratch::new();
    let store = scratch.store();
    assert_eq!(store.latest("/w").unwrap(), None);
    assert!(!store.dir().exists(), "looking creates nothing");

    let ids: Vec<String> = ["/w", "/w", "/other"]
        .iter()
        .map(|workspace| store.create(workspace).unwrap().id().to_owned())
        .collect();
    touch(&store, &ids[0], 3_000);
    touch(&store, &ids[1], 2_000);
    touch(&store, &ids[2], 4_000);
    assert_eq!(store.latest("/w").unwrap().as_ref(), Some(&ids[0]));
    assert_eq!(store.latest("/other").unwrap().as_ref(), Some(&ids[2]));
    assert_eq!(store.latest("/none").unwrap(), None);
    touch(&store, &ids[1], 5_000);
    assert_eq!(store.latest("/w").unwrap().as_ref(), Some(&ids[1]));
    // A damaged header is passed over.
    fs::write(log_path(&store, "broken"), "{\"seq\":0}\n").unwrap();
    touch(&store, "broken", 9_000);
    assert_eq!(store.latest("/w").unwrap().as_ref(), Some(&ids[1]));
}

#[test]
fn an_id_prefix_names_its_sessions() {
    let scratch = Scratch::new();
    let store = scratch.store();
    assert_eq!(store.find("fix").unwrap(), Vec::<String>::new());
    for id in ["fix-a", "fix-ab", "fix-b", "other"] {
        drop(store.create_named(id, "/w").unwrap());
    }
    assert_eq!(store.find("fix-b").unwrap(), ["fix-b"]);
    assert_eq!(store.find("fix-a").unwrap(), ["fix-a"], "an exact id wins");
    assert_eq!(store.find("fix-").unwrap(), ["fix-a", "fix-ab", "fix-b"]);
    assert_eq!(store.find("none").unwrap(), Vec::<String>::new());
    assert!(matches!(store.find("../x"), Err(Error::InvalidId)));
}

#[test]
fn a_chosen_id_is_used_only_when_it_is_free() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create_named("nightly-1", "/w").unwrap();
    assert_eq!(writer.id(), "nightly-1");
    writer.prompt("one").unwrap();
    writer.commit().unwrap();
    let before = fs::read(log_path(&store, "nightly-1")).unwrap();
    assert!(matches!(
        store.create_named("nightly-1", "/w"),
        Err(Error::Locked)
    ));
    drop(writer);
    let refused = store.create_named("nightly-1", "/w").unwrap_err();
    assert!(matches!(refused, Error::Exists), "{refused:?}");
    assert!(refused.to_string().contains("already"), "{refused}");
    assert_eq!(fs::read(log_path(&store, "nightly-1")).unwrap(), before);
    assert!(matches!(
        store.create_named("../x", "/w"),
        Err(Error::InvalidId)
    ));
}

/// Writes a session of 1,000 turns like the one the Stage 06 resume
/// target names, and returns its id.
pub(super) fn thousand_turns(store: &Store) -> String {
    let mut writer = store.create("/w").unwrap();
    for turn in 0..1000 {
        let call_id = format!("c{turn}");
        writer
            .prompt(&format!("Read file {turn}, please."))
            .unwrap();
        writer
            .item(&Item::Reasoning {
                text: "I should read it first.".into(),
            })
            .unwrap();
        writer
            .item(&call(&call_id, "read_file", r#"{"path":"src/main.rs"}"#))
            .unwrap();
        writer.commit().unwrap();
        writer
            .item(&result(
                &call_id,
                Status::Done,
                &"fn main() {}\n".repeat(20),
            ))
            .unwrap();
        writer
            .item(&message("The file defines an empty main function."))
            .unwrap();
        writer.commit().unwrap();
    }
    writer.id().to_owned()
}

#[test]
fn a_thousand_turns_resume_whole() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let id = thousand_turns(&store);
    let (log, mut writer) = store.open(&id).unwrap();
    let mut branch = log.branch();
    writer.settle(&mut branch).unwrap();
    let turned = turns(&branch.history);
    assert_eq!(turned.len(), 1000);
    assert_eq!(branch.prompts.len(), 1000);
    assert_eq!(branch.ending, Ending::Finished);
    assert!(turned.iter().all(|(_, items)| items.len() == 4));
}

#[test]
fn a_resumed_branch_counts_background_handles_from_every_branch() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/w").unwrap();
    let id = writer.id().to_owned();
    assert_eq!(store.read(&id).unwrap().branch().background, 0);
    let started = |handle: &str| {
        format!(
            "Started sh serve.sh in the background as {handle}. Use process with this handle \
             to poll its new output, write to its input or stop it. It stops when the session \
             ends."
        )
    };
    writer.prompt("one").unwrap();
    let point = writer.head();
    for (call_id, output) in [
        ("a", started("bg-1")),
        (
            "b",
            format!(
                "{}\n\n[Background command bg-1 (x) exited.]",
                started("bg-3")
            ),
        ),
        // Output a command printed names no handle.
        ("c", "echo in the background as bg-90.".into()),
    ] {
        writer
            .item(&call(call_id, "shell", r#"{"command":"x"}"#))
            .unwrap();
        writer
            .item(&result(call_id, Status::Done, &output))
            .unwrap();
    }
    writer.commit().unwrap();
    // A branch from before those commands still counts them.
    writer.branch(point - 1).unwrap();
    turn(&mut writer, "two");
    drop(writer);
    let log = store.read(&id).unwrap();
    let branch = log.branch();
    assert_eq!(prompts(&branch), ["two"]);
    assert_eq!(branch.background, 3);
}

#[test]
fn a_model_change_belongs_to_the_prompt_on_its_branch() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create("/w").unwrap();
    writer
        .prompt_with_model("first", "", &[], Some("a:original"))
        .unwrap();
    writer.commit().unwrap();
    let before = writer.head();
    writer
        .prompt_with_model("second", "\n\nnew model", &[], Some("b:next"))
        .unwrap();
    writer.commit().unwrap();
    let log = store.read(writer.id()).unwrap();
    let branch = log.branch();
    assert_eq!(branch.model.as_deref(), Some("b:next"));
    assert_eq!(prompts(&branch), ["first", "second\n\nnew model"]);
    assert_eq!(branch.prompts[1].draft_bytes, "second".len());
    assert_eq!(log.branch_from(before).model.as_deref(), Some("a:original"));
    assert_eq!(log.branch_from(0).model.as_deref(), Some("a:original"));
}
