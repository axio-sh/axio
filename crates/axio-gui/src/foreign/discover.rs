//! List candidate sessions from file metadata and a short header.
//! The rest of a log is not read.

use super::io::{self, linked};
use super::{Candidate, Limits, Source, Transcript};
use serde_json::Value;
use std::path::Path;

pub(crate) const HEADER_BYTES: u64 = 16 * 1024;
const HEADER_RECORDS: usize = 64;

pub fn discover(root: &Path) -> Result<Vec<Candidate>, String> {
    discover_within(root, HEADER_BYTES)
}

pub(crate) fn discover_within(root: &Path, header_bytes: u64) -> Result<Vec<Candidate>, String> {
    let meta = std::fs::symlink_metadata(root).map_err(|e| format!("{}: {e}", root.display()))?;
    if linked(&meta) {
        return Err(format!("{}: not following a link", root.display()));
    }
    if !meta.is_dir() {
        return Err(format!("{}: not a directory", root.display()));
    }
    let mut found = Vec::new();
    walk(root, header_bytes, &mut found);
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

fn walk(dir: &Path, header_bytes: u64, found: &mut Vec<Candidate>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if linked(&meta) {
            continue;
        }
        if meta.is_dir() {
            walk(&path, header_bytes, found);
            continue;
        }
        if meta.is_file() && is_jsonl(&path) {
            if let Some(candidate) = candidate(&path, &meta, header_bytes) {
                found.push(candidate);
            }
        }
    }
}

fn is_jsonl(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"))
}

fn candidate(path: &Path, meta: &std::fs::Metadata, header_bytes: u64) -> Option<Candidate> {
    let loaded = io::load(
        path,
        Limits {
            max_bytes: header_bytes,
            max_records: HEADER_RECORDS,
        },
    )
    .ok()?;
    let mut source = None;
    let mut scratch = Transcript {
        source: Source::ClaudeCode,
        path: path.to_path_buf(),
        title: None,
        cwd: None,
        model: None,
        started: None,
        messages: Vec::new(),
        skipped: super::Skipped::default(),
        unsupported: Vec::new(),
        capped: false,
    };
    for line in loaded.lines {
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if !value.is_object() {
            continue;
        }
        if source.is_none() {
            source = classify(&value);
        }
        match source {
            Some(Source::ClaudeCode) => super::claude::peek(&value, &mut scratch),
            Some(Source::Codex) => super::codex::peek(&value, &mut scratch),
            None => {}
        }
    }
    Some(Candidate {
        source: source?,
        path: path.to_path_buf(),
        title: scratch.title,
        cwd: scratch.cwd,
        model: scratch.model,
        started: scratch.started,
        bytes: meta.len(),
        modified: meta.modified().ok(),
    })
}

fn classify(value: &Value) -> Option<Source> {
    match value.get("type").and_then(Value::as_str)? {
        "session_meta" | "event_msg" | "response_item" | "turn_context" | "compacted" => {
            Some(Source::Codex)
        }
        "user"
        | "assistant"
        | "summary"
        | "system"
        | "queue-operation"
        | "file-history-snapshot"
        | "progress"
        | "attachment" => Some(Source::ClaudeCode),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::foreign::{Temp, link_dir, link_file};

    #[test]
    fn lists_both_harnesses_and_skips_links() {
        let tmp = Temp::new();
        let claude = tmp.file(
            "real/claude/session.jsonl",
            "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hello\"},\"cwd\":\"/work\",\"timestamp\":\"2026-01-02T00:00:00Z\"}\n",
        );
        tmp.file(
            "real/codex/rollout-1.jsonl",
            concat!(
                "{\"type\":\"session_meta\",\"timestamp\":\"2026-04-03T10:30:00Z\",\"payload\":{\"cwd\":\"/repo\",\"timestamp\":\"2026-04-03T10:30:00Z\"}}\n",
                "{\"type\":\"turn_context\",\"payload\":{\"cwd\":\"/repo\",\"model\":\"gpt-5.2\"}}\n",
                "{\"type\":\"event_msg\",\"payload\":{\"type\":\"user_message\",\"message\":\"Ship it\"}}\n",
            ),
        );
        tmp.file("real/notes.txt", "hello\n");
        tmp.file("real/nope.jsonl", "{\"type\":\"nope\"}\n");
        link_file(&claude, &tmp.path.join("real/alias.jsonl"));
        link_dir(
            &tmp.path.join("real/claude"),
            &tmp.path.join("real/claude-link"),
        );
        let root_link = tmp.path.join("root-link");
        link_dir(&tmp.path.join("real"), &root_link);
        let err = discover(&root_link).unwrap_err();
        assert!(err.contains("not following a link"), "{err}");

        let found = discover(&tmp.path.join("real")).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(
            found
                .iter()
                .all(|item| item.path.components().any(|c| c.as_os_str() == "real"))
        );
        assert!(
            found
                .iter()
                .all(|item| !item.path.components().any(|c| c.as_os_str() == "alias"))
        );
        assert!(found.iter().all(|item| item.modified.is_some()));
        let claude = found
            .iter()
            .find(|item| item.source == Source::ClaudeCode)
            .unwrap();
        assert_eq!(claude.title.as_deref(), Some("hello"));
        assert_eq!(claude.cwd.as_deref(), Some("/work"));
        assert_eq!(claude.started.as_deref(), Some("2026-01-02T00:00:00Z"));
        assert_eq!(claude.bytes, std::fs::metadata(&claude.path).unwrap().len());
        let codex = found
            .iter()
            .find(|item| item.source == Source::Codex)
            .unwrap();
        assert_eq!(codex.title.as_deref(), Some("Ship it"));
        assert_eq!(codex.model.as_deref(), Some("gpt-5.2"));
        assert_eq!(codex.cwd.as_deref(), Some("/repo"));
    }

    #[test]
    fn a_title_past_the_header_is_not_read() {
        let tmp = Temp::new();
        let early = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"early\"},\"cwd\":\"/work\",\"timestamp\":\"2026-01-02T00:00:00Z\"}";
        let late = "{\"type\":\"summary\",\"summary\":\"LATE_TITLE\"}";
        let body = format!("{early}\n{}\n{late}\n", " ".repeat(80));
        tmp.file("late.jsonl", &body);
        let bound = (early.len() + 1) as u64;
        let found = discover_within(&tmp.path, bound).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title.as_deref(), Some("early"));
        assert!(!format!("{:?}", found[0].title).contains("LATE_TITLE"));
        assert_eq!(found[0].cwd.as_deref(), Some("/work"));
    }
}
