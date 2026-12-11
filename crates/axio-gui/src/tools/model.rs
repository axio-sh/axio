use axio_core::message::{Block, Message};
use axio_core::session::Entry;
use axio_core::{text, tools::STOPPED};
use serde_json::Value;
use std::{collections::HashMap, path::Path, time::Duration};

const PREVIEW_LINES: usize = 8;
const INTERRUPTED: &str = "interrupted before the tool ran";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Read,
    Search,
    Write,
    Edit,
    Bash,
    Agent,
    Mcp,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolStatus {
    Running,
    Done,
    Failed,
    Denied,
    Cancelled,
}

impl ToolStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Denied => "denied",
            Self::Cancelled => "cancelled",
        }
    }
}

/// The requested change. A replay has the replacement text for a write,
/// but only a live caller with a captured original can supply its before text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub before: Option<String>,
    pub after: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolOutput {
    text: String,
    pub summary: String,
    pub exit_code: Option<i32>,
}

impl ToolOutput {
    pub fn output(&self) -> &str {
        &self.text
    }

    /// The first eight lines and how many more the card can reveal.
    pub fn preview(&self) -> (&str, usize) {
        let Some((cut, _)) = self.text.match_indices('\n').nth(PREVIEW_LINES - 1) else {
            return (&self.text, 0);
        };
        (&self.text[..cut], self.text[cut + 1..].split('\n').count())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCard {
    pub id: String,
    pub kind: ToolKind,
    pub title: String,
    pub target: String,
    pub status: ToolStatus,
    pub duration: Option<Duration>,
    pub result: Option<ToolOutput>,
    pub change: Option<FileChange>,
    input: Value,
    accessible_target: String,
}

impl ToolCard {
    /// Starts a card from a recorded or live tool call.
    pub fn from_call(call: &Block, cwd: &Path) -> Option<Self> {
        let Block::ToolCall { id, name, input } = call else {
            return None;
        };
        let kind = match name.as_str() {
            "Read" => ToolKind::Read,
            "Grep" | "Glob" => ToolKind::Search,
            "Write" => ToolKind::Write,
            "Edit" => ToolKind::Edit,
            "Bash" => ToolKind::Bash,
            "Agent" => ToolKind::Agent,
            _ if name.starts_with("mcp__") => ToolKind::Mcp,
            _ => ToolKind::Other,
        };
        let (title, detail) = text::tool_title(name, input, cwd);
        let arg = |key: &str| input[key].as_str();
        let full_target = match kind {
            ToolKind::Bash => arg("command"),
            ToolKind::Read | ToolKind::Write | ToolKind::Edit => arg("file_path"),
            ToolKind::Agent => arg("description").or_else(|| arg("prompt")),
            ToolKind::Other => ["file_path", "command", "path", "query", "url"]
                .iter()
                .find_map(|key| arg(key)),
            _ => None,
        };
        let (title, target) = match kind {
            ToolKind::Mcp => ("MCP".into(), title),
            ToolKind::Agent | ToolKind::Other if detail.is_empty() => {
                (title, full_target.unwrap_or("").into())
            }
            _ => (title, detail),
        };
        let change = match kind {
            ToolKind::Write => arg("content").map(|after| FileChange {
                before: None,
                after: after.into(),
            }),
            ToolKind::Edit => arg("new_string").map(|after| FileChange {
                before: arg("old_string").map(String::from),
                after: after.into(),
            }),
            _ => None,
        };
        let target = text::clean(&target);
        let accessible_target = match kind {
            ToolKind::Bash => full_target.map_or_else(|| target.clone(), text::clean),
            ToolKind::Read | ToolKind::Write | ToolKind::Edit => {
                // Keep the short relative spelling unless the path was clipped.
                if target.starts_with("…/") {
                    full_target.map_or_else(|| target.clone(), text::clean)
                } else {
                    target.clone()
                }
            }
            _ => target.clone(),
        };
        Some(Self {
            id: id.clone(),
            kind,
            title: text::clip(&text::clean(&title), 48),
            target: text::clip(&target, 90),
            status: ToolStatus::Running,
            duration: None,
            result: None,
            change,
            input: input.clone(),
            accessible_target,
        })
    }

    /// Applies the result of this call. Session messages carry no call timing.
    pub fn finish(&mut self, output: &str, is_error: bool, duration: Option<Duration>) {
        let text = text::clean(output);
        let text = text.strip_suffix('\n').unwrap_or(&text);
        self.status = if is_error {
            failure_status(text)
        } else {
            ToolStatus::Done
        };
        self.duration = duration;
        let exit_code = if self.kind == ToolKind::Bash && self.status == ToolStatus::Failed {
            text.lines().next_back().and_then(|line| {
                line.strip_prefix("[exit code ")?
                    .strip_suffix(']')?
                    .parse()
                    .ok()
            })
        } else {
            None
        };
        let summary = text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map_or_else(|| "No output".into(), |line| text::clip(line, 90));
        self.result = Some(ToolOutput {
            text: text.into(),
            summary,
            exit_code,
        });
    }

    pub(super) fn input_preview(&self) -> String {
        serde_json::to_string_pretty(&text::clean_value(&self.input))
            .expect("a JSON value serializes as JSON")
    }

    pub fn accessible_label(&self) -> String {
        let target = self
            .accessible_target
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let mut label = if target.is_empty() {
            format!("{}, {}", self.title, self.status.label())
        } else {
            format!("{} {target}, {}", self.title, self.status.label())
        };
        if let Some(duration) = self.duration_label() {
            label.push_str(&format!(", {duration}"));
        }
        if let Some(result) = &self.result {
            if let Some(code) = result.exit_code {
                label.push_str(&format!(", exit {code}"));
            }
            label.push_str(&format!(", {}", result.summary));
        }
        label
    }

    pub(super) fn duration_label(&self) -> Option<String> {
        self.duration.map(|duration| {
            if duration < Duration::from_secs(1) {
                format!("{} ms", duration.as_millis())
            } else {
                format!("{:.1} s", duration.as_secs_f64())
            }
        })
    }
}

fn failure_status(output: &str) -> ToolStatus {
    let first = output.lines().next().unwrap_or("");
    if first == INTERRUPTED
        || first == "not run: the user stopped the turn"
        || first.starts_with("not run: a hook ended the turn (")
        || output.ends_with(STOPPED)
        || output
            .split_once("\n\n")
            .is_some_and(|(result, _)| result.ends_with(STOPPED))
    {
        ToolStatus::Cancelled
    } else if first == "the user declined this call"
        || first.starts_with("the user declined this call (")
        || first.starts_with("denied by the rule ")
        || first.starts_with("blocked by a hook: ")
        || first.starts_with("plan mode: files and commands are read-only;")
        || first.starts_with("Refused by axio work's scope: ")
        || first.starts_with("not run: ")
            && first.contains(" needs permission and there is no one to ask;")
    {
        ToolStatus::Denied
    } else {
        ToolStatus::Failed
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolRow {
    /// The (entry, block) position of the first call in the row.
    pub at: (usize, usize),
    cards: Vec<ToolCard>,
}

impl ToolRow {
    pub fn cards(&self) -> &[ToolCard] {
        &self.cards
    }

    pub(super) fn into_cards(self) -> Vec<ToolCard> {
        self.cards
    }

    pub fn read_summary(&self) -> Option<String> {
        if self.cards.len() < 2 {
            return None;
        }
        let files = self
            .cards
            .iter()
            .filter(|card| card.kind == ToolKind::Read)
            .count();
        let searches = self.cards.len() - files;
        let read = || format!("Read {files} file{}", if files == 1 { "" } else { "s" });
        let searched = |verb| {
            format!(
                "{verb} {searches} time{}",
                if searches == 1 { "" } else { "s" }
            )
        };
        Some(match (files, searches) {
            (0, _) => searched("Searched"),
            (_, 0) => read(),
            _ => format!("{}, {}", read(), searched("searched")),
        })
    }
}

/// Projects tool rows at their original call positions. A result counts
/// only for a call in the preceding assistant message, as in session replay.
/// The transcript can emit a row at each `at` and skip the original tool blocks.
pub fn tool_rows(entries: &[Entry], cwd: &Path) -> Vec<ToolRow> {
    let mut rows: Vec<ToolRow> = Vec::new();
    let mut read_run = false;
    for (entry_index, entry) in entries.iter().enumerate() {
        let Entry::Said(message) = entry else {
            read_run = false;
            continue;
        };
        let content = match message {
            Message::Assistant { content } | Message::User { content } => content,
        };
        let mut results = match entries.get(entry_index + 1) {
            Some(Entry::Said(Message::User { content }))
                if matches!(message, Message::Assistant { .. }) =>
            {
                content
                    .iter()
                    .filter_map(|block| match block {
                        Block::ToolResult {
                            id,
                            output,
                            is_error,
                        } => Some((id.as_str(), (output.as_str(), *is_error))),
                        _ => None,
                    })
                    .collect::<HashMap<_, _>>()
            }
            _ => HashMap::new(),
        };
        for (block_index, block) in content.iter().enumerate() {
            match block {
                Block::ToolCall { .. } if matches!(message, Message::Assistant { .. }) => {
                    let Some(mut card) = ToolCard::from_call(block, cwd) else {
                        continue;
                    };
                    let (output, is_error) = results
                        .remove(card.id.as_str())
                        .unwrap_or((INTERRUPTED, true));
                    card.finish(output, is_error, None);
                    let joins = matches!(card.kind, ToolKind::Read | ToolKind::Search)
                        && card.status == ToolStatus::Done;
                    if read_run && joins {
                        rows.last_mut()
                            .expect("a run starts with a row")
                            .cards
                            .push(card);
                    } else {
                        rows.push(ToolRow {
                            at: (entry_index, block_index),
                            cards: vec![card],
                        });
                    }
                    read_run = joins;
                }
                Block::Text { text } if !text.trim().is_empty() => read_run = false,
                Block::Opaque { .. } | Block::Image { .. } => read_run = false,
                _ => {}
            }
        }
    }
    rows
}
