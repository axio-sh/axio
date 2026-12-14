//! Resuming and branching: the conversation rebuilt from a log, calls
//! that may have partly run, the latest session of a workspace and
//! sessions named by id.

use std::fs::{self, File};
use std::time::{Duration, SystemTime};

use axio_core::{Exchange, Item, Status, Stop};

use super::super::{Ending, Error, History, Point, Store, Writer};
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

fn exchange(prompt: &str) -> Exchange {
    let call_id = format!("{prompt}-read");
    Exchange {
        prompt: prompt.into(),
        items: vec![
            call(&call_id, "read_file", r#"{"path":"a.txt"}"#),
            result(&call_id, Status::Done, "contents"),
            message(&format!("Answered {prompt}.")),
        ],
    }
}

fn prompts(history: &History) -> Vec<&str> {
    history
        .exchanges
        .iter()
        .map(|exchange| exchange.prompt.as_str())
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

    let history = store.read(&id).unwrap().history();
    assert_eq!(
        history.exchanges,
        [
            exchange("one"),
            Exchange {
                prompt: "two".into(),
                items: vec![message("Partly.")],
            },
        ]
    );
    assert_eq!(
        history.prompts,
        [Point { seq: 1, parent: 0 }, Point { seq: 7, parent: 6 }]
    );
    assert_eq!(history.ending, Ending::Stopped(Stop::Cancelled));
    assert_eq!(history.uncertain().count(), 0);
    assert_eq!(history.unknown, 0);

    let (log, _writer) = store.open(&id).unwrap();
    assert_eq!(log.history(), history);
}

#[test]
fn how_the_latest_turn_ended() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let ending = |write: &dyn Fn(&mut Writer)| {
        let mut writer = store.create("/w").unwrap();
        write(&mut writer);
        writer.commit().unwrap();
        store.read(writer.id()).unwrap().history().ending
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
    let mut history = log.history();
    assert_eq!(history.ending, Ending::Unfinished);
    let last = &history.exchanges[1].items;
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
    let uncertain: Vec<&Item> = history.uncertain().collect();
    assert_eq!(uncertain, [&call("b", "shell", r#"{"command":"b"}"#)]);
    // A read-only view rebuilds the same conversation without writing.
    assert_eq!(store.read(&id).unwrap().history(), history);

    let before = log.records.len();
    writer.settle(&mut history).unwrap();
    writer.settle(&mut history).unwrap();
    drop(writer);
    let log = store.read(&id).unwrap();
    assert_eq!(log.records.len(), before + 2, "one result and a commit");
    assert_eq!(log.committed, log.records.len());
    let settled = log.history();
    assert_eq!(settled.exchanges, history.exchanges);
    assert_eq!(settled.uncertain().count(), 1);
    let (_, mut writer) = store.open(&id).unwrap();
    let mut again = store.read(&id).unwrap().history();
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
    let mut history = store.read(&id).unwrap().history();
    let leaf = writer.head();
    // Back to just before the second prompt, then a revised one.
    let point = history.prompts[1];
    writer.branch(point.parent).unwrap();
    assert_eq!(writer.head(), point.parent);
    history.truncate(1);
    assert_eq!(prompts(&history), ["one"]);
    turn(&mut writer, "two, revised");
    assert!(matches!(writer.branch(leaf + 100), Err(Error::NoRecord)));
    drop(writer);

    let bytes = fs::read(log_path(&store, &id)).unwrap();
    assert_eq!(&bytes[..old.len()], &old[..], "earlier records unchanged");
    let log = store.read(&id).unwrap();
    let revised = log.history();
    assert_eq!(prompts(&revised), ["one", "two, revised"]);
    assert_eq!(revised.prompts[1].parent, point.parent);
    assert_eq!(revised.exchanges[0], exchange("one"));
    assert_eq!(prompts(&log.history_from(leaf)), ["one", "two", "three"]);
    assert_eq!(log.records[point.seq as usize - 1].seq, point.seq);

    // Reopening continues the newest branch.
    let (log, mut writer) = store.open(&id).unwrap();
    assert_eq!(writer.head(), log.records.len() as u64);
    turn(&mut writer, "four");
    drop(writer);
    let log = store.read(&id).unwrap();
    assert_eq!(prompts(&log.history()), ["one", "two, revised", "four"]);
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
    assert_eq!(prompts(&log.history()), ["again"]);
    let leaf = log.records.len() as u64 - 2;
    assert_eq!(prompts(&log.history_from(leaf)), ["one", "two"]);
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
    let history = store.read("later").unwrap().history();
    assert_eq!(history.unknown, 2);
    assert_eq!(history.exchanges[0].items, [message("Hi.")]);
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
    let mut history = log.history();
    writer.settle(&mut history).unwrap();
    assert_eq!(history.exchanges.len(), 1000);
    assert_eq!(history.ending, Ending::Finished);
    assert!(history.exchanges.iter().all(|turn| turn.items.len() == 4));
}
