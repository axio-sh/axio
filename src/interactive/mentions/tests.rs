use axio_runtime::files::mention::{self, Index};
use axio_term::KeyCode;

use super::{Action, List, rows};

/// The draft and cursor after an insert.
fn applied(draft: &str, action: Action) -> (String, usize) {
    match action {
        Action::Insert { span, text } => {
            let mut out = draft.to_owned();
            out.replace_range(span.clone(), &text);
            (out, span.start + text.len())
        }
        other => panic!("expected an insert, got {other:?}"),
    }
}

fn index() -> Index {
    Index::from_listed(
        vec![
            ("notes/a.txt".into(), std::time::UNIX_EPOCH),
            ("notes/b.txt".into(), std::time::UNIX_EPOCH),
            ("secret/key.txt".into(), std::time::UNIX_EPOCH),
        ],
        None,
    )
}

#[test]
fn refresh_only_when_the_file_list_opens_or_reopens() {
    let mut list = List::default();
    assert!(!list.sync(None));
    assert!(list.sync(Some("")));
    assert!(!list.sync(Some("n")));
    let token = mention::token_at("@n", 2).unwrap();
    let hits = ["notes/a.txt"];
    assert_eq!(list.key(KeyCode::Escape, &token, &hits, "@n"), Action::Hide);
    assert!(!list.sync(Some("n")));
    assert!(list.hidden);
    assert!(list.sync(Some("no")));
    assert!(!list.hidden);
    let token = mention::token_at("@no", 3).unwrap();
    assert!(matches!(
        list.key(KeyCode::Enter, &token, &hits, "@no"),
        Action::Insert { .. }
    ));
    assert!(!list.sync(Some("notes/a.txt")));
    assert!(list.hidden);
    assert!(!list.sync(None));
    assert!(list.sync(Some("")));
}

#[test]
fn enter_inserts_the_highlighted_path_and_does_not_send_a_prefix() {
    let mut list = List::default();
    let draft = "@notes";
    let token = mention::token_at(draft, draft.len()).unwrap();
    let index = index();
    let hits = index.query(&token.query, 8);
    assert_eq!(hits, ["notes/a.txt", "notes/b.txt"]);
    list.key(KeyCode::Down, &token, &hits, draft);
    let (draft, cursor) = applied(draft, list.key(KeyCode::Enter, &token, &hits, draft));
    assert_eq!(draft, "@notes/b.txt");
    assert_eq!(cursor, draft.len());
    // The other file is not part of the draft, so it will not be read.
    assert!(!draft.contains("secret"));
    assert!(!draft.contains("notes/a.txt"));
    assert!(list.hidden);
}

#[test]
fn enter_sends_only_when_the_typed_path_is_the_highlighted_file() {
    let mut list = List::default();
    let index = index();
    let draft = "see @notes/a.txt:2-3";
    let token = mention::token_at(draft, draft.len()).unwrap();
    let hits = index.query(&token.query, 8);
    assert_eq!(list.key(KeyCode::Enter, &token, &hits, draft), Action::Send);
    // A highlighted file that was not typed is not a reason to send.
    let partial = "@n";
    let token = mention::token_at(partial, partial.len()).unwrap();
    let hits = index.query(&token.query, 8);
    assert!(matches!(
        list.key(KeyCode::Enter, &token, &hits, partial),
        Action::Insert { .. }
    ));
}

#[test]
fn paging_preserves_the_file_range_and_repeated_tab_is_inert() {
    let mut list = List::default();
    let hits = ["n/a", "n/b", "n/c", "n/d", "n/e", "n/f", "n/g"];
    let draft = "See @n:2-4";
    let token = mention::token_at(draft, draft.len()).unwrap();
    for (code, expected) in [
        (KeyCode::PageDown, 5),
        (KeyCode::PageDown, 6),
        (KeyCode::PageUp, 1),
    ] {
        assert_eq!(list.key(code, &token, &hits, draft), Action::Stay);
        assert_eq!(list.picked, expected);
    }
    let (completed, cursor) = applied(draft, list.key(KeyCode::Tab, &token, &hits, draft));
    assert_eq!(completed, "See @n/b:2-4");
    let token = mention::token_at(&completed, cursor).unwrap();
    assert_eq!(
        list.key(KeyCode::Tab, &token, &hits, &completed),
        Action::Stay
    );
}

#[test]
fn escape_hides_the_list_and_tab_completes_without_sending() {
    let mut list = List::default();
    let index = index();
    let draft = "@notes/a";
    let token = mention::token_at(draft, draft.len()).unwrap();
    let hits = index.query(&token.query, 8);
    let (completed, _) = applied(draft, list.key(KeyCode::Tab, &token, &hits, draft));
    assert_eq!(completed, "@notes/a.txt");
    assert_eq!(
        list.key(KeyCode::Escape, &token, &hits, draft),
        Action::Hide
    );
    assert!(list.hidden);
}

#[test]
fn an_unselected_prefix_is_not_an_attachment() {
    let found = mention::specs("@notes", &index());
    assert!(found.is_empty());
    let selected = mention::specs("@notes/a.txt", &index());
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].path, "notes/a.txt");
    assert!(mention::specs("@secret/key.txt", &index()).len() == 1);
}

#[test]
fn the_rows_name_the_matches_and_how_to_choose() {
    let lines = rows(
        0,
        &["notes/a.txt", "notes/b.txt"],
        4,
        80,
        false,
        false,
        false,
    );
    let text: Vec<String> = lines
        .iter()
        .map(|line| line.iter().map(|(text, _)| text.as_str()).collect())
        .collect();
    assert!(text.iter().any(|line| line.contains("notes/a.txt")));
    assert!(text.last().unwrap().contains("Enter inserts"));
    let exact = rows(0, &["notes/a.txt"], 4, 80, false, true, false);
    let hint = &exact.last().unwrap()[0].0;
    assert!(hint.contains("Enter sends"));
    let waiting = rows(0, &[], 4, 80, true, false, false);
    assert!(waiting[0][0].0.contains("Indexing"));
}

#[test]
fn a_path_that_needs_quotes_is_inserted_quoted_and_then_sends() {
    let index = Index::from_listed(
        vec![
            ("my notes/café plan.md".into(), std::time::UNIX_EPOCH),
            ("a.txt:3".into(), std::time::UNIX_EPOCH),
        ],
        None,
    );
    let mut list = List::default();
    let draft = "read @caf:2-3 now";
    let token = mention::token_at(draft, "read @caf".len()).unwrap();
    let hits = index.query(&token.query, 8);
    let (draft, cursor) = applied(draft, list.key(KeyCode::Tab, &token, &hits, draft));
    assert_eq!(draft, r#"read @"my notes/café plan.md":2-3 now"#);
    assert_eq!(&draft[..cursor], r#"read @"my notes/café plan.md":2-3"#);
    let token = mention::token_at(&draft, cursor - 1).unwrap();
    let hits = index.query(&token.query, 8);
    assert_eq!(
        list.key(KeyCode::Enter, &token, &hits, &draft),
        Action::Send
    );
    assert_eq!(
        mention::specs(&draft, &index)[0].path,
        "my notes/café plan.md"
    );
    let draft = "@a.txt";
    let token = mention::token_at(draft, draft.len()).unwrap();
    let (draft, _) = applied(draft, list.key(KeyCode::Tab, &token, &["a.txt:3"], draft));
    assert_eq!(draft, r#"@"a.txt:3""#);
}
