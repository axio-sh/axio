//! Key entry against a private fixture file in a temporary folder. No
//! test reaches a system credential store, a real key or the network.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use axio_runtime::credentials::Store;
use axio_term::{Event, Key, KeyCode, Modifiers};

use super::{Entry, PROVIDERS, Progress};

const KEY: &str = "fixture-key-0123456789";

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path =
            std::env::temp_dir().join(format!("axio-auth-entry-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn store(&self) -> Store {
        Store::fixture(&self.0)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open(folder: &Folder) -> Entry {
    open_until(folder, Instant::now() + Duration::from_secs(60))
}

fn open_until(folder: &Folder, deadline: Instant) -> Entry {
    match Entry::open(&PROVIDERS[0], folder.store(), deadline) {
        Ok(entry) => entry,
        Err(message) => panic!("{message}"),
    }
}

fn refusal(result: Result<Entry, &'static str>) -> &'static str {
    match result {
        Ok(_) => panic!("expected a refusal"),
        Err(message) => message,
    }
}

fn typed(entry: &mut Entry, text: &str) -> Progress {
    let mut progress = Progress::Pending;
    for c in text.chars() {
        progress = entry.input(Event::Key(Key::char(c)));
    }
    progress
}

fn enter(entry: &mut Entry) -> Progress {
    entry.input(Event::Key(Key::plain(KeyCode::Enter)))
}

fn saved(folder: &Folder) -> Option<String> {
    folder.store().get("openai").unwrap()
}

#[test]
fn refuses_unknown_and_custom_providers_without_repeating_them() {
    for given in ["local", "sk-fixture-typed-here", ""] {
        let message = refusal(Entry::new(given));
        assert_eq!(message, super::UNKNOWN);
        if !given.is_empty() {
            assert!(!message.contains(given));
        }
    }
}

#[test]
fn refuses_a_development_endpoint_or_an_environment_key() {
    let openai = &PROVIDERS[0];
    assert_eq!(super::usable(openai, Some(openai.variable), false), Ok(()));
    assert_eq!(
        super::usable(openai, Some("AXIO_DEV_KEY"), false),
        Err(super::DEVELOPMENT)
    );
    assert_eq!(
        super::usable(openai, Some(openai.variable), true),
        Err(super::FROM_ENVIRONMENT)
    );
}

#[test]
fn refuses_an_existing_key_or_unreadable_storage() {
    let folder = Folder::new("existing");
    folder.store().set("openai", KEY).unwrap();
    let message = refusal(Entry::open(
        &PROVIDERS[0],
        folder.store(),
        Instant::now() + Duration::from_secs(60),
    ));
    assert_eq!(message, super::EXISTING);
    assert!(!message.contains(KEY));

    let damaged = Folder::new("damaged");
    std::fs::create_dir_all(damaged.0.join("credentials")).unwrap();
    std::fs::write(damaged.0.join("credentials/keys.json"), "[1]").unwrap();
    let message = refusal(Entry::open(
        &PROVIDERS[0],
        damaged.store(),
        Instant::now() + Duration::from_secs(60),
    ));
    assert_eq!(message, super::UNREADABLE);
}

#[test]
fn typing_then_enter_saves_the_key() {
    let folder = Folder::new("typed");
    let mut entry = open(&folder);
    assert_eq!(typed(&mut entry, KEY), Progress::Pending);
    assert_eq!(saved(&folder), None, "nothing is saved before Enter");
    assert_eq!(enter(&mut entry), Progress::Saved);
    assert_eq!(saved(&folder).as_deref(), Some(KEY));
}

#[test]
fn a_bracketed_paste_is_trimmed_and_saved() {
    let folder = Folder::new("paste");
    let mut entry = open(&folder);
    assert_eq!(
        entry.input(Event::Paste(format!("{KEY}\n"))),
        Progress::Pending
    );
    assert_eq!(enter(&mut entry), Progress::Saved);
    assert_eq!(saved(&folder).as_deref(), Some(KEY));
}

#[test]
fn an_oversized_paste_or_typed_key_fails_without_saving() {
    let folder = Folder::new("oversized");
    let mut entry = open(&folder);
    let huge = "k".repeat(super::MAX_KEY + 3);
    let progress = entry.input(Event::Paste(huge.clone()));
    assert_eq!(progress, Progress::Failed("The key exceeds 4096 bytes."));
    assert_eq!(enter(&mut entry), progress, "the entry stays closed");
    assert_eq!(saved(&folder), None);

    let mut entry = open(&folder);
    assert_eq!(
        entry.input(Event::Paste("k".repeat(super::MAX_KEY))),
        Progress::Pending
    );
    assert_eq!(
        typed(&mut entry, "kkk"),
        Progress::Failed("The key exceeds 4096 bytes.")
    );
    assert_eq!(saved(&folder), None);
}

#[test]
fn backspace_and_ctrl_u_edit_the_key() {
    let folder = Folder::new("edit");
    let mut entry = open(&folder);
    typed(&mut entry, "discarded");
    assert_eq!(entry.input(Event::Key(Key::ctrl('u'))), Progress::Pending);
    typed(&mut entry, &format!("{KEY}xy"));
    entry.input(Event::Key(Key::plain(KeyCode::Backspace)));
    entry.input(Event::Key(Key::plain(KeyCode::Backspace)));
    // Keys with Ctrl or Alt held, and other keys, add nothing.
    entry.input(Event::Key(Key::new(KeyCode::Char('z'), Modifiers::ALT)));
    entry.input(Event::Key(Key::ctrl('z')));
    entry.input(Event::Key(Key::plain(KeyCode::Tab)));
    entry.input(Event::Key(Key::plain(KeyCode::Left)));
    assert_eq!(enter(&mut entry), Progress::Saved);
    assert_eq!(saved(&folder).as_deref(), Some(KEY));
}

#[test]
fn escape_and_ctrl_c_cancel_without_saving() {
    let folder = Folder::new("cancel");
    for cancel in [Key::plain(KeyCode::Escape), Key::ctrl('c')] {
        let mut entry = open(&folder);
        typed(&mut entry, KEY);
        assert_eq!(entry.input(Event::Key(cancel)), Progress::Cancelled);
        assert_eq!(
            enter(&mut entry),
            Progress::Cancelled,
            "the entry stays closed"
        );
        assert_eq!(saved(&folder), None);
    }
}

#[test]
fn an_empty_or_malformed_key_fails_without_echoing_it() {
    let folder = Folder::new("malformed");
    let mut entry = open(&folder);
    assert_eq!(enter(&mut entry), Progress::Failed("Expected a key."));

    let mut entry = open(&folder);
    entry.input(Event::Paste("fixture key".to_owned()));
    let Progress::Failed(message) = enter(&mut entry) else {
        panic!("expected a failure");
    };
    assert!(!message.contains("fixture"));

    let mut entry = open(&folder);
    typed(&mut entry, "fixture-é");
    let Progress::Failed(message) = enter(&mut entry) else {
        panic!("expected a failure");
    };
    assert!(!message.contains("fixture"));
    assert_eq!(saved(&folder), None);
}

#[test]
fn an_expired_entry_saves_nothing() {
    let folder = Folder::new("expired");
    let mut entry = open_until(&folder, Instant::now() + Duration::from_millis(50));
    assert_eq!(typed(&mut entry, KEY), Progress::Pending);
    std::thread::sleep(Duration::from_millis(60));
    assert!(entry.expired());
    assert_eq!(enter(&mut entry), Progress::Failed(super::TIMED_OUT));
    assert_eq!(saved(&folder), None);

    assert!(!open(&folder).expired());
}

#[test]
fn a_saved_entry_ignores_further_input() {
    let folder = Folder::new("after");
    let mut entry = open(&folder);
    typed(&mut entry, KEY);
    assert_eq!(enter(&mut entry), Progress::Saved);
    folder.store().remove("openai").unwrap();
    typed(&mut entry, "more");
    assert_eq!(enter(&mut entry), Progress::Saved);
    assert_eq!(saved(&folder), None, "nothing is saved twice");
}
