use std::time::{Duration, SystemTime};

use super::{ago, one_line, turns};

#[test]
fn ago_names_the_largest_whole_unit() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000_000);
    let at = |seconds: u64| now - Duration::from_secs(seconds);
    assert_eq!(ago(now, at(0)), "just now");
    assert_eq!(ago(now, now + Duration::from_secs(30)), "just now");
    assert_eq!(ago(now, at(59)), "just now");
    assert_eq!(ago(now, at(60)), "1 min ago");
    assert_eq!(ago(now, at(3_599)), "59 min ago");
    assert_eq!(ago(now, at(3_600)), "1 h ago");
    assert_eq!(ago(now, at(86_399)), "23 h ago");
    assert_eq!(ago(now, at(86_400)), "1 day ago");
    assert_eq!(ago(now, at(3 * 86_400 + 5)), "3 days ago");
}

#[test]
fn turns_say_when_the_count_is_a_lower_bound() {
    assert_eq!(turns(0, false), "0 turns");
    assert_eq!(turns(1, false), "1 turn");
    assert_eq!(turns(12, false), "12 turns");
    assert_eq!(turns(1, true), "1+ turns");
}

#[test]
fn a_first_prompt_is_one_line_with_controls_escaped() {
    assert_eq!(one_line("Fix the test"), "Fix the test");
    assert_eq!(one_line("\n  Fix\tit\nthen more"), "Fix it …");
    assert_eq!(
        one_line("a\u{1b}[2Jb\u{7}c\u{9b}d\re"),
        "a<U+001B>[2Jb<U+0007>c<U+009B>d<U+000D>e"
    );
    let long = "x".repeat(500);
    let cut = one_line(&long);
    assert_eq!(cut, format!("{} …", "x".repeat(200)));
    assert_eq!(one_line(""), "");
}

#[test]
fn a_confirmed_branch_keeps_both_pastes_and_separates_typeahead() {
    let mut editor = axio_term::Editor::default();
    let original = "a".repeat(2000);
    editor.paste(&original);
    let mut prompts = vec!["earlier".to_owned(), editor.take(), "later".to_owned()];
    let incoming = "b".repeat(2100);
    editor.paste(&incoming);
    editor.paste("x");
    let prompt = super::restore_branch(&mut prompts, 1, &mut editor);
    assert_eq!(editor.text().matches("[Pasted text").count(), 2);
    assert!(editor.text().contains("]\n[Pasted text"));
    assert_eq!(editor.take(), format!("{original}\n{incoming}x"));
    assert_eq!(prompt, original);
    assert_eq!(prompts, ["earlier"]);
}

#[test]
fn closing_a_loading_picker_isolates_its_result_from_the_next_search() {
    let (old, stale) = super::Sessions::loading("old");
    drop(old);
    let (mut current, token) = super::Sessions::loading("current");
    current.listed(stale, Err("obsolete".into()));
    assert!(current.catalog.is_none());
    current.paste(" query");
    current.listed(token, Err("current error".into()));
    assert_eq!(current.query, "current query");
    assert!(matches!(current.catalog, Some(Err(message)) if message == "current error"));
}

#[test]
fn session_query_is_bounded_and_clears_before_the_listing_arrives() {
    use axio_term::{Key, KeyCode};
    let (mut picker, _) = super::Sessions::loading(&"雪".repeat(130));
    assert_eq!(picker.query.chars().count(), 128);
    assert!(picker.key(Key::plain(KeyCode::Enter)).is_none());
    picker.key(Key::ctrl('u'));
    picker.paste("two\nwords");
    assert_eq!(picker.query, "two words");
    let (_, cursor) = picker.rows(5, 8, SystemTime::UNIX_EPOCH);
    assert!(cursor < 8);
}
