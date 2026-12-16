use super::*;
use crate::input::{KeyCode, Modifiers};

fn typed(text: &str) -> Editor {
    let mut editor = Editor::new();
    for c in text.chars() {
        if c == '\n' {
            editor.newline();
        } else {
            assert!(editor.key(Key::char(c)));
        }
    }
    editor
}

fn press(editor: &mut Editor, keys: &[Key]) {
    for &key in keys {
        editor.key(key);
    }
}

fn plain(code: KeyCode) -> Key {
    Key::plain(code)
}

fn alt(c: char) -> Key {
    Key::new(KeyCode::Char(c), Modifiers::ALT)
}

/// The draft with `|` at the cursor.
fn shown(editor: &Editor) -> String {
    let mut text = editor.text().to_owned();
    text.insert(editor.cursor(), '|');
    text
}

/// Each row of a view as text, with `|` at the cursor.
fn rows(view: &View) -> Vec<String> {
    let mut rows: Vec<String> = view
        .rows()
        .iter()
        .map(|spans| spans.iter().map(|span| span.text).collect())
        .collect();
    let cursor = view.cursor();
    let row = &mut rows[cursor.row];
    let mut column = 0;
    let mut at = row.len();
    for (index, cluster) in
        unicode_segmentation::UnicodeSegmentation::grapheme_indices(row.as_str(), true)
    {
        if column == cursor.column {
            at = index;
            break;
        }
        column += crate::text::cell_width(cluster);
    }
    if column < cursor.column {
        row.extend(std::iter::repeat_n(' ', cursor.column - column));
    }
    row.insert(at, '|');
    rows
}

#[test]
fn typing_inserts_at_the_cursor_and_moves_by_grapheme_cluster() {
    let mut editor = typed("ae\u{301}🙂b");
    press(&mut editor, &[plain(KeyCode::Left), plain(KeyCode::Left)]);
    assert_eq!(shown(&editor), "ae\u{301}|🙂b");
    press(&mut editor, &[Key::ctrl('b')]);
    assert_eq!(shown(&editor), "a|e\u{301}🙂b");
    press(&mut editor, &[Key::char('x')]);
    assert_eq!(shown(&editor), "ax|e\u{301}🙂b");
    press(&mut editor, &[plain(KeyCode::Delete), Key::ctrl('f')]);
    assert_eq!(shown(&editor), "ax🙂|b");
    press(&mut editor, &[plain(KeyCode::Backspace)]);
    assert_eq!(shown(&editor), "ax|b");
    press(&mut editor, &[Key::ctrl('h'), Key::ctrl('d')]);
    assert_eq!(shown(&editor), "a|");
}

#[test]
fn controls_are_never_inserted_and_bidi_controls_show_as_escapes() {
    let mut editor = Editor::new();
    assert!(!editor.key(Key::ctrl('t')));
    assert!(!editor.key(plain(KeyCode::F(5))));
    editor.key(Key::char('\u{85}'));
    editor.key(Key::char('\u{202e}'));
    assert_eq!(editor.text(), "<U+202E>");
}

#[test]
fn words_and_lines_have_their_own_motions() {
    let mut editor = typed("one two_2 three\nfour five");
    press(&mut editor, &[alt('b')]);
    assert_eq!(shown(&editor), "one two_2 three\nfour |five");
    press(&mut editor, &[Key::new(KeyCode::Left, Modifiers::CTRL); 2]);
    assert_eq!(shown(&editor), "one two_2 |three\nfour five");
    press(&mut editor, &[alt('b')]);
    assert_eq!(shown(&editor), "one |two_2 three\nfour five");
    press(&mut editor, &[alt('f')]);
    assert_eq!(shown(&editor), "one two_2| three\nfour five");
    press(&mut editor, &[Key::new(KeyCode::Right, Modifiers::ALT)]);
    assert_eq!(shown(&editor), "one two_2 three|\nfour five");
    press(&mut editor, &[Key::ctrl('a')]);
    assert_eq!(shown(&editor), "|one two_2 three\nfour five");
    press(&mut editor, &[plain(KeyCode::End)]);
    assert_eq!(shown(&editor), "one two_2 three|\nfour five");
    press(&mut editor, &[plain(KeyCode::Right), Key::ctrl('e')]);
    assert_eq!(shown(&editor), "one two_2 three\nfour five|");
    press(&mut editor, &[plain(KeyCode::Home)]);
    assert_eq!(shown(&editor), "one two_2 three\n|four five");
}

#[test]
fn up_and_down_move_between_rows_and_keep_the_column() {
    let mut editor = typed("first line\nab\nthird line");
    editor.view(80, 10);
    assert!(editor.key(plain(KeyCode::Up)));
    assert_eq!(shown(&editor), "first line\nab|\nthird line");
    assert!(editor.key(plain(KeyCode::Up)));
    assert_eq!(shown(&editor), "first line|\nab\nthird line");
    assert!(!editor.key(plain(KeyCode::Up)), "the top row");
    editor.key(Key::ctrl('n'));
    editor.key(plain(KeyCode::Down));
    assert_eq!(shown(&editor), "first line\nab\nthird line|");
    assert!(!editor.key(plain(KeyCode::Down)), "the bottom row");

    // Wrapped rows count as rows; wide characters as two columns.
    let mut editor = typed("漢字漢字漢字 ab");
    assert_eq!(rows(&editor.view(10, 10)), ["› 漢字漢字", "  漢字 ab|"]);
    editor.key(plain(KeyCode::Up));
    assert_eq!(rows(&editor.view(10, 10)), ["› 漢字漢|字", "  漢字 ab"]);
    editor.key(plain(KeyCode::Left));
    editor.key(plain(KeyCode::Down));
    assert_eq!(rows(&editor.view(10, 10)), ["› 漢字漢字", "  漢字| ab"]);
}

#[test]
fn kills_are_yanked_back_in_the_order_they_were_killed() {
    let mut editor = typed("alpha beta gamma");
    // Consecutive kills join into one entry.
    press(&mut editor, &[Key::ctrl('w'), Key::ctrl('w')]);
    assert_eq!(shown(&editor), "alpha |");
    press(&mut editor, &[Key::ctrl('a'), Key::ctrl('k')]);
    assert_eq!(shown(&editor), "|");
    press(&mut editor, &[Key::ctrl('y')]);
    assert_eq!(shown(&editor), "alpha |");
    press(&mut editor, &[alt('y')]);
    assert_eq!(shown(&editor), "beta gamma|");
    press(&mut editor, &[alt('y')]);
    assert_eq!(shown(&editor), "alpha |", "the ring wraps around");

    let mut editor = typed("one two\nthree");
    press(&mut editor, &[Key::ctrl('u')]);
    assert_eq!(shown(&editor), "one two\n|");
    press(&mut editor, &[Key::ctrl('u')]);
    assert_eq!(shown(&editor), "one two|", "joins the line above");
    press(&mut editor, &[Key::ctrl('a'), alt('d'), alt('d')]);
    assert_eq!(shown(&editor), "|");
    press(&mut editor, &[Key::ctrl('y')]);
    assert_eq!(shown(&editor), "one two|");
    press(&mut editor, &[Key::new(KeyCode::Backspace, Modifiers::ALT)]);
    press(&mut editor, &[Key::ctrl('e'), Key::ctrl('y')]);
    assert_eq!(shown(&editor), "one two|");
}

#[test]
fn undo_reverts_each_edit_back_to_an_empty_draft() {
    let mut editor = typed("hello world");
    press(&mut editor, &[Key::ctrl('w')]);
    editor.paste("pasted");
    press(&mut editor, &[plain(KeyCode::Backspace)]);
    assert_eq!(shown(&editor), "hello paste|");
    let mut seen = Vec::new();
    while !editor.is_empty() {
        assert!(editor.key(Key::ctrl('_')));
        seen.push(shown(&editor));
    }
    assert_eq!(
        seen,
        ["hello pasted|", "hello |", "hello world|", "hello|", "|"]
    );
    // Other undo keys and nothing left to undo.
    assert!(editor.key(Key::ctrl('/')));
    assert!(editor.key(Key::new(
        KeyCode::Char('-'),
        Modifiers::CTRL | Modifiers::SHIFT
    )));
    assert_eq!(shown(&editor), "|");
}

#[test]
fn a_pasted_newline_is_a_line_break() {
    let mut editor = Editor::new();
    editor.paste("y\nnext");
    assert_eq!(shown(&editor), "y\nnext|");
    assert_eq!(editor.take(), "y\nnext");
    assert!(editor.is_empty());
}

#[test]
fn a_large_paste_is_one_placeholder_that_expands_on_take() {
    let paste: String = (1..=312).map(|n| format!("line {n}\n")).collect();
    let mut editor = typed("see ");
    editor.paste(&paste);
    editor.key(Key::char('!'));
    assert_eq!(shown(&editor), "see [Pasted text 1 · 312 lines]!|");
    // Motion and deletion treat it as one unit.
    press(&mut editor, &[plain(KeyCode::Left), plain(KeyCode::Left)]);
    assert_eq!(shown(&editor), "see |[Pasted text 1 · 312 lines]!");
    press(&mut editor, &[plain(KeyCode::Delete)]);
    assert_eq!(shown(&editor), "see |!");
    press(&mut editor, &[Key::ctrl('_')]);
    assert_eq!(shown(&editor), "see |[Pasted text 1 · 312 lines]!");
    // Killing and yanking keep the paste.
    press(&mut editor, &[Key::ctrl('k'), Key::ctrl('y')]);
    assert_eq!(shown(&editor), "see [Pasted text 1 · 312 lines]!|");
    // A single long line counts characters; typing the label is just text.
    editor.paste(&"x".repeat(1_500));
    editor.key(Key::char(' '));
    for c in "[Pasted text 1 · 312 lines]".chars() {
        editor.key(Key::char(c));
    }
    assert_eq!(
        editor.text(),
        "see [Pasted text 1 · 312 lines]![Pasted text 2 · 1,500 characters] [Pasted text 1 · 312 lines]"
    );
    let sent = editor.take();
    assert_eq!(
        sent,
        format!(
            "see {paste}!{} [Pasted text 1 · 312 lines]",
            "x".repeat(1_500)
        )
    );
    // Numbering starts again with the next draft.
    editor.paste(&paste);
    assert_eq!(editor.text(), "[Pasted text 1 · 312 lines]");
}

#[test]
fn backslash_then_enter_is_a_new_line() {
    let mut editor = typed("one\\");
    assert!(editor.backslash_newline());
    assert_eq!(shown(&editor), "one\n|");
    assert!(!editor.backslash_newline());
}

#[test]
fn a_cleared_draft_can_be_restored_once() {
    let mut editor = typed("draft");
    editor.clear();
    assert!(editor.is_empty());
    assert!(editor.restore());
    assert_eq!(shown(&editor), "draft|");
    assert!(!editor.restore());
    editor.clear();
    editor.key(Key::char('x'));
    assert!(!editor.restore(), "only into an empty draft");
}

#[test]
fn the_view_wraps_words_and_places_the_cursor() {
    let mut editor = Editor::new();
    assert_eq!(
        rows(&editor.view(40, 5)),
        ["› |Ask Axio · @ files · / commands"]
    );

    let mut editor = typed("the quick brown fox\n\tind");
    assert_eq!(
        rows(&editor.view(12, 10)),
        ["› the quick ", "  brown fox", "      ind|"]
    );
    // A full row puts the cursor at the start of the next.
    let mut editor = typed("0123456789");
    assert_eq!(rows(&editor.view(12, 10)), ["› 0123456789", "  |"]);
    editor.key(plain(KeyCode::Left));
    assert_eq!(rows(&editor.view(12, 10)), ["› 012345678|9"]);
    // A long word breaks between clusters.
    let mut editor = typed("ab 0123456789abc");
    assert_eq!(
        rows(&editor.view(12, 10)),
        ["› ab ", "  0123456789", "  abc|"]
    );
}

#[test]
fn the_view_scrolls_to_keep_the_cursor_visible() {
    let mut editor = typed("1\n2\n3\n4\n5");
    assert_eq!(rows(&editor.view(20, 3)), ["  3", "  4", "  5|"]);
    press(&mut editor, &[plain(KeyCode::Up); 4]);
    assert_eq!(rows(&editor.view(20, 3)), ["› 1|", "  2", "  3"]);
}

#[test]
fn placeholders_and_the_hint_are_dim() {
    let mut editor = Editor::new();
    let view = editor.view(40, 5);
    assert_eq!(view.rows()[0][1].style, theme::HINT);
    editor.paste(&"x\n".repeat(30));
    let view = editor.view(40, 5);
    assert_eq!(view.rows()[0][0].style, theme::PROMPT_MARK);
    assert_eq!(view.rows()[0][1].text, "[Pasted text 1 · 30 lines]");
    assert_eq!(view.rows()[0][1].style, theme::PLACEHOLDER);
}

#[test]
fn replacing_a_range_keeps_large_pastes_around_it() {
    let paste: String = (1..=40).map(|n| format!("row {n}\n")).collect();
    let mut editor = typed("see ");
    editor.paste(&paste);
    for c in " @no".chars() {
        editor.key(Key::char(c));
    }
    let label = "[Pasted text 1 · 40 lines]";
    let start = editor.text().find("@no").unwrap();
    assert!(editor.replace_range(start..editor.text().len(), "@notes/a.txt"));
    assert_eq!(shown(&editor), format!("see {label} @notes/a.txt|"));
    // A range that would cut the placeholder changes nothing.
    assert!(!editor.replace_range(5..9, "x"));
    press(&mut editor, &[Key::ctrl('_')]);
    assert_eq!(shown(&editor), format!("see {label} @no|"));
    editor.replace_range(start..editor.text().len(), "@notes/a.txt");
    assert_eq!(editor.take(), format!("see {paste} @notes/a.txt"));
}

#[test]
fn a_sent_draft_comes_back_with_its_pastes_as_placeholders() {
    let paste: String = (1..=40).map(|n| format!("row {n}\n")).collect();
    let mut editor = typed("see ");
    editor.paste(&paste);
    let label = "[Pasted text 1 · 40 lines]";
    let sent = editor.take();
    assert_eq!(sent, format!("see {paste}"));
    editor.set_text(&sent);
    assert_eq!(shown(&editor), format!("see {label}|"));
    assert_eq!(editor.take(), sent);
    // A draft typed while a turn ran keeps its own paste when earlier
    // drafts come back ahead of it.
    let other: String = (1..=30).map(|n| format!("col {n}\n")).collect();
    editor.key(Key::char('q'));
    editor.paste(&other);
    let first = editor.take();
    editor.key(Key::char('z'));
    editor.paste(&paste);
    editor.put_back(&[&sent, &first]);
    assert_eq!(
        editor.text(),
        format!("see {label}\nq[Pasted text 1 · 30 lines]\nz[Pasted text 1 · 40 lines]")
    );
    assert_eq!(editor.take(), format!("{sent}\n{first}\nz{paste}"));
    // Text that was never taken from this editor is plain text.
    editor.set_text("[Pasted text 1 · 40 lines]");
    assert_eq!(editor.take(), "[Pasted text 1 · 40 lines]");
}

#[test]
fn a_saved_draft_comes_back_with_its_placeholders() {
    let mut editor = Editor::new();
    editor.paste(&"x\n".repeat(30));
    let draft = editor.draft();
    editor.set_text("other");
    editor.set_draft(draft);
    assert!(editor.text().starts_with("[Pasted text 1"));
    assert_eq!(editor.take(), "x\n".repeat(30));
}

#[test]
fn decorated_composer_keeps_the_draft_and_cursor_inside_the_frame() {
    use crate::{Appearance, Composer};
    let mut editor = typed("first\n界e\u{301} text");
    for cols in 8..=42 {
        for rows in 1..=8 {
            for mode in [
                Composer::Bare,
                Composer::Rules,
                Composer::Box,
                Composer::Band,
            ] {
                let view = editor.composer(cols, rows, mode, Appearance::default());
                assert!(view.rows().len() <= rows);
                assert!(view.cursor().row < view.rows().len());
                assert!(view.cursor().column < cols);
                assert_eq!(editor.text(), "first\n界e\u{301} text");
            }
        }
    }
}

#[test]
fn framing_a_paste_preserves_the_payload_across_resizes() {
    use crate::{Appearance, Composer};
    let mut editor = Editor::new();
    let payload = "long 界 line\n".repeat(120);
    editor.paste(&payload);
    for cols in [8, 24, 100, 10] {
        for mode in [Composer::Band, Composer::Box, Composer::Rules] {
            let view = editor.composer(cols, 6, mode, Appearance::default());
            for row in view.rows() {
                assert_eq!(row.iter().map(|s| width(s.text)).sum::<usize>(), cols);
            }
        }
    }
    assert_eq!(editor.take(), payload);
}

#[test]
fn expand_adjacent_paste_edit_and_undo_without_losing_other_blocks() {
    let mut e = typed("start\n");
    let a = "界\n".repeat(24);
    let b = "other\n".repeat(25);
    e.paste(&a);
    e.paste(&b);
    let labels = e.text().to_owned();
    press(&mut e, &[plain(KeyCode::Left), plain(KeyCode::F(6))]);
    assert!(e.text().starts_with(&format!("start\n{a}")));
    assert!(e.text().contains("[Pasted text 2"));
    e.key(Key::ctrl('_'));
    assert_eq!(e.text(), labels);
    press(
        &mut e,
        &[
            Key::new(KeyCode::Home, CTRL),
            Key::char('A'),
            Key::new(KeyCode::End, CTRL),
            Key::char('Z'),
        ],
    );
    assert_eq!(e.take(), format!("Astart\n{a}{b}Z"));
}
