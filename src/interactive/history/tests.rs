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
fn selecting_history_twice_preserves_the_initial_cursor_and_paste() {
    let prompts = prompts();
    let mut history = History::default();
    let mut editor = Editor::new();
    let paste = "long\n".repeat(32);
    editor.paste(&paste);
    editor.key(Key::char('a'));
    editor.key(Key::plain(KeyCode::Left));
    let cursor = editor.cursor();
    history.select(&prompts, 1, &mut editor);
    assert_eq!(editor.text(), prompts[1]);
    history.select(&prompts, 2, &mut editor);
    assert!(history.newer(&prompts, &mut editor));
    assert_eq!(editor.cursor(), cursor);
    assert!(editor.text().starts_with("[Pasted text"));
    assert_eq!(editor.take(), format!("{paste}a"));
}

#[test]
fn search_shows_the_line_that_matched() {
    let mut search = Search::new(1);
    let prompt = "unrelated\nFind My File\nmore";
    assert_eq!(search.preview(prompt), "unrelated");
    for c in "my file".chars() {
        search.edit(Some(c));
    }
    assert_eq!(search.preview(prompt), "Find My File");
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
    let mut search = Search::new(prompts.len());
    for c in "PARSER".chars() {
        search.edit(Some(c));
    }
    assert!(std::ptr::eq(
        search.matches(&prompts),
        search.matches(&prompts)
    ));
    assert_eq!(search.matches(&prompts), [2, 0]);
    assert_eq!(Search::new(prompts.len()).matches(&prompts), [2, 1, 0]);
}

#[test]
fn finishing_a_turn_does_not_move_an_open_search() {
    let mut prompts = prompts();
    let mut search = Search::new(prompts.len());
    let selected = search.matches(&prompts)[search.picked];
    prompts.push("just completed".into());
    assert_eq!(search.matches(&prompts)[search.picked], selected);
    search.edit(Some('j'));
    assert!(search.matches(&prompts).is_empty());
    search.edit(None);
    assert_eq!(search.matches(&prompts), [2, 1, 0]);
    assert_eq!(Search::new(prompts.len()).matches(&prompts), [3, 2, 1, 0]);
}
