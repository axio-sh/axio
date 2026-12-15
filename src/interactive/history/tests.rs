use axio_term::{Key, KeyCode};

use super::*;

fn prompts() -> Vec<String> {
    ["fix the parser", "add a test\nfor it", "rename Parser"]
        .map(String::from)
        .to_vec()
}

#[test]
fn up_recalls_older_prompts_and_down_returns_to_the_draft() {
    let prompts = prompts();
    let mut history = History::default();
    let mut editor = Editor::new();
    editor.paste(&"x\n".repeat(30));
    for c in " draft".chars() {
        editor.key(Key::plain(KeyCode::Char(c)));
    }
    assert!(history.older(&prompts, &mut editor));
    assert_eq!(editor.text(), "rename Parser");
    assert!(history.older(&prompts, &mut editor));
    assert!(history.older(&prompts, &mut editor));
    assert_eq!(editor.text(), "fix the parser");
    assert!(!history.older(&prompts, &mut editor));
    assert!(history.newer(&prompts, &mut editor));
    assert_eq!(editor.text(), "add a test\nfor it");
    assert!(history.newer(&prompts, &mut editor));
    assert!(history.newer(&prompts, &mut editor));
    assert!(!history.browsing());
    assert!(editor.text().starts_with("[Pasted text 1"));
    assert_eq!(editor.take(), format!("{} draft", "x\n".repeat(30)));
    assert!(!history.newer(&prompts, &mut editor));
}

#[test]
fn no_prompts_leave_the_draft_alone() {
    let mut history = History::default();
    let mut editor = Editor::new();
    editor.set_text("draft");
    assert!(!history.older(&[], &mut editor));
    assert_eq!(editor.text(), "draft");
}

#[test]
fn a_shorter_history_after_a_switch_stops_browsing() {
    let prompts = prompts();
    let mut history = History::default();
    let mut editor = Editor::new();
    editor.set_text("original");
    history.older(&prompts, &mut editor);
    assert!(!history.older(&prompts[..1], &mut editor));
    assert_eq!(editor.text(), "original");
    assert!(!history.browsing());
}

#[test]
fn search_finds_prompts_by_substring_newest_first() {
    let prompts = prompts();
    let search = Search {
        query: "PARSER".into(),
        picked: 0,
    };
    assert_eq!(search.matches(&prompts), [2, 0]);
    assert_eq!(Search::default().matches(&prompts), [2, 1, 0]);
}
