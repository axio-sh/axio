//! Listing a workspace's sessions for a picker: newest first, each read
//! from a bounded start of its log, with its lock and format.

use std::fs::{self, File};
use std::time::{Duration, SystemTime};

use super::super::{FORMAT, Store, Summary, Writer};
use super::{Scratch, header, line, log_path};

fn touch(store: &Store, id: &str, seconds: u64) {
    let file = File::options()
        .write(true)
        .open(log_path(store, id))
        .unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
        .unwrap();
}

fn turn(writer: &mut Writer, prompt: &str) {
    writer.prompt(prompt).unwrap();
    writer
        .item(&axio_core::Item::Message {
            text: format!("answer to {prompt}"),
        })
        .unwrap();
    writer.commit().unwrap();
}

fn ids(sessions: &[Summary]) -> Vec<&str> {
    sessions.iter().map(|summary| summary.id.as_str()).collect()
}

#[test]
fn sessions_of_a_workspace_are_listed_newest_first() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let listing = store.sessions("/w", 10).unwrap();
    assert!(listing.sessions.is_empty());
    assert_eq!(listing.more, 0);
    assert!(!store.dir().exists(), "listing creates nothing");

    for (id, workspace, prompts) in [
        (
            "old",
            "/w",
            &["Fix the \u{1b}[31mresize\ntest", "And again"][..],
        ),
        ("new", "/w", &["Add a flag"][..]),
        ("empty", "/w", &[][..]),
        ("elsewhere", "/other", &["Not here"][..]),
    ] {
        let mut writer = store.create_named(id, workspace).unwrap();
        for prompt in prompts {
            turn(&mut writer, prompt);
        }
    }
    touch(&store, "old", 1_000);
    touch(&store, "new", 3_000);
    touch(&store, "empty", 2_000);
    touch(&store, "elsewhere", 4_000);
    // A log whose header cannot be read is passed over.
    fs::write(log_path(&store, "broken"), "{\"seq\":0}\n").unwrap();

    let listing = store.sessions("/w", 10).unwrap();
    assert_eq!(ids(&listing.sessions), ["new", "empty", "old"]);
    assert_eq!(listing.more, 0);
    let old = &listing.sessions[2];
    assert_eq!(
        old.first.as_deref(),
        Some("Fix the \u{1b}[31mresize\ntest"),
        "the first prompt as written; the picker escapes it"
    );
    assert_eq!(old.turns, 2);
    assert!(!old.cut && !old.locked && !old.damaged);
    assert_eq!(old.format, FORMAT);
    assert_eq!(
        old.modified,
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000)
    );
    let empty = &listing.sessions[1];
    assert_eq!((empty.first.as_deref(), empty.turns), (None, 0));

    // A limit keeps the newest and counts the rest.
    let listing = store.sessions("/w", 2).unwrap();
    assert_eq!(ids(&listing.sessions), ["new", "empty"]);
    assert_eq!(listing.more, 1);
}

#[test]
fn a_session_open_elsewhere_is_marked_and_listing_leaves_it_open() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create_named("busy", "/w").unwrap();
    turn(&mut writer, "Still going");
    drop(store.create_named("idle", "/w").unwrap());

    let listing = store.sessions("/w", 10).unwrap();
    let busy = listing.sessions.iter().find(|s| s.id == "busy").unwrap();
    let idle = listing.sessions.iter().find(|s| s.id == "idle").unwrap();
    assert!(busy.locked);
    assert!(!idle.locked);
    // The writer keeps its lock and goes on.
    turn(&mut writer, "Once more");
    assert!(store.open("busy").is_err());
    drop(writer);
    let listing = store.sessions("/w", 10).unwrap();
    assert!(listing.sessions.iter().all(|summary| !summary.locked));
    assert!(store.open("busy").is_ok());
}

#[test]
fn a_newer_format_and_damage_are_reported() {
    let scratch = Scratch::new();
    let store = scratch.store();
    fs::create_dir(store.dir()).unwrap();
    let newer = [
        header(FORMAT + 1, "newer"),
        line(1, Some(0), "prompt", r#"{"text":"From the future"}"#),
    ]
    .concat();
    fs::write(log_path(&store, "newer"), &newer).unwrap();
    let damaged = [
        header(FORMAT, "damaged"),
        line(1, Some(0), "prompt", r#"{"text":"Before the damage"}"#),
        "{\"seq\":2,\"parent\":1,\"kind\":\"prompt\",\"body\":{},\"crc\":\"00000000\"}\n".into(),
    ]
    .concat();
    fs::write(log_path(&store, "damaged"), &damaged).unwrap();

    let listing = store.sessions("/w", 10).unwrap();
    let newer_summary = listing.sessions.iter().find(|s| s.id == "newer").unwrap();
    assert_eq!(newer_summary.format, FORMAT + 1);
    assert_eq!(newer_summary.first.as_deref(), Some("From the future"));
    let damaged_summary = listing.sessions.iter().find(|s| s.id == "damaged").unwrap();
    assert!(damaged_summary.damaged);
    assert_eq!(damaged_summary.turns, 1);
    // Listing changed neither file.
    assert_eq!(
        fs::read_to_string(log_path(&store, "newer")).unwrap(),
        newer
    );
    assert_eq!(
        fs::read_to_string(log_path(&store, "damaged")).unwrap(),
        damaged
    );
}

#[test]
fn each_log_is_read_only_up_to_a_bound() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mut writer = store.create_named("long", "/w").unwrap();
    let filler = "x".repeat(4_096);
    let mut turns = 0;
    while fs::metadata(log_path(&store, "long")).unwrap().len() < 2 * Store::SUMMARY_BYTES {
        turn(&mut writer, &format!("Prompt {turns} {filler}"));
        turns += 1;
    }
    drop(writer);

    let listing = store.sessions("/w", 10).unwrap();
    let long = &listing.sessions[0];
    assert!(long.cut, "the log goes on past the part read");
    assert!(!long.damaged, "a record cut by the bound is not damage");
    assert!(
        long.turns > 0 && long.turns < turns,
        "{} of {turns}",
        long.turns
    );
    assert!(long.first.as_deref().unwrap().starts_with("Prompt 0 "));
}
