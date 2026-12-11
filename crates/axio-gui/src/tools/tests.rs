use super::*;
use axio_core::{message::Block, session::Entry};
use serde_json::json;
use std::{path::Path, time::Duration};

pub(super) fn recorded(name: &str) -> Vec<Entry> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/sessions")
        .join(name);
    axio_core::session::history(&path).unwrap()
}

#[test]
fn a_recorded_call_and_result_make_one_row() {
    let rows = tool_rows(&recorded("small.jsonl"), Path::new("/work"));
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].at, (1, 1));
    let bash = &rows[0].cards()[0];
    assert_eq!(bash.kind, ToolKind::Bash);
    assert_eq!(bash.target, "cargo test -p parser");
    assert_eq!(bash.status, ToolStatus::Failed);
    assert_eq!(bash.duration, None);
    let result = bash.result.as_ref().unwrap();
    assert_eq!(result.summary, "line 1");
    assert_eq!(
        result.preview(),
        (
            "line 1\nline 2\nline 3\nline 4\nline 5\nline 6\nline 7\nline 8",
            2
        )
    );

    let edit = &rows[1].cards()[0];
    assert_eq!(edit.target, "src/parse.rs");
    assert_eq!(edit.status, ToolStatus::Done);
    let change = edit.change.as_ref().unwrap();
    assert_eq!(change.before.as_deref(), Some("a"));
    assert_eq!(change.after, "b");
}

#[test]
fn recorded_read_groups_stop_at_failure_text_and_mutation() {
    let rows = tool_rows(&recorded("tool-cards.jsonl"), Path::new("/work"));
    assert_eq!(rows[0].at, (1, 0));
    assert_eq!(
        rows[0].read_summary().as_deref(),
        Some("Read 1 file, searched 2 times")
    );
    let grouped: Vec<_> = rows[0]
        .cards()
        .iter()
        .map(|card| card.id.as_str())
        .collect();
    assert_eq!(grouped, ["one", "two", "three"]);
    assert_eq!(
        rows[0].cards()[0].result.as_ref().unwrap().output(),
        "fn main() {}"
    );
    assert_eq!(rows[1].cards()[0].status, ToolStatus::Failed);
    for (index, id) in [(1, "four"), (2, "five"), (3, "six"), (4, "seven")] {
        assert_eq!(rows[index].read_summary(), None);
        assert_eq!(rows[index].cards()[0].id, id);
    }
}

#[test]
fn recorded_cards_keep_request_text_and_distinguish_outcomes() {
    let rows = tool_rows(&recorded("tool-cards.jsonl"), Path::new("/work"));
    let cards: Vec<_> = rows.iter().flat_map(ToolRow::cards).collect();
    let write = cards.iter().find(|card| card.id == "seven").unwrap();
    assert_eq!(write.kind, ToolKind::Write);
    let change = write.change.as_ref().unwrap();
    assert_eq!(change.before, None);
    assert_eq!(change.after, "sample\r\n");

    let denied = cards.iter().find(|card| card.id == "eight").unwrap();
    assert_eq!(denied.status, ToolStatus::Denied);
    let change = denied.change.as_ref().unwrap();
    assert_eq!(change.before.as_deref(), Some("sample\r\n"));
    assert_eq!(change.after, "");

    let agent = cards.iter().find(|card| card.id == "nine").unwrap();
    assert_eq!(agent.kind, ToolKind::Agent);
    assert_eq!(agent.title, "Agent explore");
    assert_eq!(agent.target, "Find parser tests");
    let mcp = cards.iter().find(|card| card.id == "ten").unwrap();
    assert_eq!(mcp.kind, ToolKind::Mcp);
    assert_eq!(mcp.target, "docs · lookup");
    assert_eq!(mcp.result.as_ref().unwrap().output(), "Parser guide");
    let unknown = cards.iter().find(|card| card.id == "eleven").unwrap();
    assert_eq!(unknown.kind, ToolKind::Other);
    assert_eq!(unknown.title, "Inspect");
    assert!(unknown.target.starts_with("src/some/"));
    assert!(unknown.accessible_label().contains("Inspect src/some/"));

    for id in ["twelve", "thirteen", "fourteen"] {
        let stopped = cards.iter().find(|card| card.id == id).unwrap();
        assert_eq!(stopped.status, ToolStatus::Cancelled);
    }
    let reused_id = cards.iter().rev().find(|card| card.id == "one").unwrap();
    assert_eq!(reused_id.kind, ToolKind::Bash);
    assert_eq!(reused_id.status, ToolStatus::Failed);
    assert_eq!(reused_id.result.as_ref().unwrap().exit_code, Some(1));
}

#[test]
fn a_live_call_can_finish_with_measured_duration() {
    let call = Block::ToolCall {
        id: "live".into(),
        name: "Bash".into(),
        input: json!({"command": format!("echo {}\necho end", "é".repeat(180))}),
    };
    let mut card = ToolCard::from_call(&call, Path::new("/work")).unwrap();
    assert_eq!(card.status, ToolStatus::Running);
    assert!(card.result.is_none());
    assert!(card.target.chars().count() < 100);
    assert!(card.accessible_label().contains("echo end"));
    let duration = Duration::from_millis(280);
    card.finish("", false, Some(duration));
    assert_eq!(card.status, ToolStatus::Done);
    assert_eq!(card.duration, Some(duration));
    assert_eq!(card.result.as_ref().unwrap().summary, "No output");
}
