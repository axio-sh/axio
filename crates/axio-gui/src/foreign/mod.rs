//! Read-only Claude Code and Codex transcripts, and a redacted Markdown export.
//!
//! Nothing here writes Axio's session store, and nothing here is called when
//! the app starts. The types stay free of GPUI so a later screen can render
//! them, or not.

mod claude;
mod codex;
mod discover;
mod export;
mod io;

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub use claude::read as read_claude;
pub use codex::read as read_codex;
pub use discover::discover;
pub use export::markdown;

/// Which harness wrote the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    ClaudeCode,
    Codex,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::ClaudeCode => "claude-code",
            Source::Codex => "codex",
        }
    }
}

/// How far a reader will go. Past either cap it stops and reports the cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_bytes: u64,
    pub max_records: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: 32 * 1024 * 1024,
            max_records: 100_000,
        }
    }
}

/// Records that were not kept, and why.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    pub malformed: u64,
    pub truncated: u64,
    pub duplicate: u64,
}

/// A record type this reader does not turn into a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported {
    pub kind: String,
    pub count: u64,
}

/// One step of a foreign transcript.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    User {
        text: String,
        timestamp: Option<String>,
    },
    Assistant {
        text: String,
        timestamp: Option<String>,
    },
    Thinking {
        text: String,
        timestamp: Option<String>,
    },
    Tool(ToolCall),
}

/// A tool call and, once the log has it, the result.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
    pub output: Option<String>,
    pub is_error: bool,
    pub timestamp: Option<String>,
}

/// A foreign session, read from one file.
#[derive(Clone, Debug, PartialEq)]
pub struct Transcript {
    pub source: Source,
    pub path: PathBuf,
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub model: Option<String>,
    pub started: Option<String>,
    pub messages: Vec<Message>,
    pub skipped: Skipped,
    pub unsupported: Vec<Unsupported>,
    /// The byte or record cap stopped the read before the file ended.
    pub capped: bool,
}

/// A session found from its name, file metadata, and a short header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub source: Source,
    pub path: PathBuf,
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub model: Option<String>,
    pub started: Option<String>,
    pub bytes: u64,
    pub modified: Option<std::time::SystemTime>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextKind {
    User,
    Assistant,
    Thinking,
}

impl TextKind {
    fn tag(self) -> &'static str {
        match self {
            TextKind::User => "user",
            TextKind::Assistant => "assistant",
            TextKind::Thinking => "thinking",
        }
    }
}

pub(crate) struct Builder {
    pub transcript: Transcript,
    lines: HashSet<String>,
    ids: HashSet<String>,
    event_text: HashSet<String>,
    item_text: HashSet<String>,
    tools: HashMap<String, usize>,
}

impl Builder {
    pub(crate) fn new(source: Source, path: &Path, skipped: Skipped, capped: bool) -> Self {
        Self {
            transcript: Transcript {
                source,
                path: path.to_path_buf(),
                title: None,
                cwd: None,
                model: None,
                started: None,
                messages: Vec::new(),
                skipped,
                unsupported: Vec::new(),
                capped,
            },
            lines: HashSet::new(),
            ids: HashSet::new(),
            event_text: HashSet::new(),
            item_text: HashSet::new(),
            tools: HashMap::new(),
        }
    }

    /// `false` when this exact line was already kept or counted.
    pub(crate) fn observe_line(&mut self, line: &str) -> bool {
        self.lines.insert(line.to_string())
    }

    /// `false` when this identity (a Claude uuid, or a Codex ordinal) repeated.
    pub(crate) fn observe_id(&mut self, id: &str) -> bool {
        if id.is_empty() {
            return true;
        }
        self.ids.insert(id.to_string())
    }

    pub(crate) fn duplicate(&mut self) {
        self.transcript.skipped.duplicate += 1;
    }

    pub(crate) fn malformed(&mut self) {
        self.transcript.skipped.malformed += 1;
    }

    pub(crate) fn note(&mut self, kind: &str) {
        let kind = note_kind(kind);
        if let Some(found) = self
            .transcript
            .unsupported
            .iter_mut()
            .find(|note| note.kind == kind)
        {
            found.count += 1;
            return;
        }
        self.transcript
            .unsupported
            .push(Unsupported { kind, count: 1 });
    }

    /// `from_event` is the Codex UI event. The matching model item is a repeat.
    pub(crate) fn add_text(
        &mut self,
        from_event: bool,
        kind: TextKind,
        text: &str,
        timestamp: Option<String>,
    ) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let key = format!("{}\n{text}", kind.tag());
        let repeated = if from_event {
            self.item_text.contains(&key)
        } else {
            self.event_text.contains(&key)
        };
        if repeated {
            self.duplicate();
            return;
        }
        if from_event {
            self.event_text.insert(key);
        } else {
            self.item_text.insert(key);
        }
        if kind == TextKind::User {
            set_title(&mut self.transcript, text, false);
        }
        let text = text.to_string();
        let message = match kind {
            TextKind::User => Message::User { text, timestamp },
            TextKind::Assistant => Message::Assistant { text, timestamp },
            TextKind::Thinking => Message::Thinking { text, timestamp },
        };
        self.transcript.messages.push(message);
    }

    pub(crate) fn begin_tool(
        &mut self,
        id: Option<String>,
        name: String,
        input: Value,
        timestamp: Option<String>,
    ) {
        let known = id
            .as_deref()
            .is_some_and(|id| !id.is_empty() && self.tools.contains_key(id));
        if known {
            self.duplicate();
            return;
        }
        self.push_tool(id.unwrap_or_default(), name, input, None, false, timestamp);
    }

    pub(crate) fn finish_tool(
        &mut self,
        id: &str,
        output: String,
        is_error: bool,
        name: Option<String>,
        input: Option<Value>,
        timestamp: Option<String>,
    ) {
        if !id.is_empty() && self.tools.contains_key(id) {
            let idx = self.tools[id];
            let already = matches!(
                self.transcript.messages.get(idx),
                Some(Message::Tool(call)) if call.output.is_some()
            );
            if already {
                self.duplicate();
                return;
            }
            if let Message::Tool(call) = &mut self.transcript.messages[idx] {
                call.output = Some(output);
                call.is_error = is_error;
            }
            return;
        }
        self.push_tool(
            id.to_string(),
            name.unwrap_or_else(|| "tool".into()),
            input.unwrap_or(Value::Null),
            Some(output),
            is_error,
            timestamp,
        );
    }

    fn push_tool(
        &mut self,
        id: String,
        name: String,
        input: Value,
        output: Option<String>,
        is_error: bool,
        timestamp: Option<String>,
    ) {
        if !id.is_empty() {
            self.tools
                .insert(id.clone(), self.transcript.messages.len());
        }
        self.transcript.messages.push(Message::Tool(ToolCall {
            id,
            name,
            input,
            output,
            is_error,
            timestamp,
        }));
    }

    pub(crate) fn finish(mut self) -> Transcript {
        self.transcript
            .unsupported
            .sort_by(|a, b| a.kind.cmp(&b.kind));
        self.transcript
    }
}

fn note_kind(raw: &str) -> String {
    let kind: String = raw.chars().filter(|c| !c.is_control()).take(80).collect();
    if kind.is_empty() {
        "unknown".into()
    } else {
        kind
    }
}

pub(crate) fn set_title(transcript: &mut Transcript, text: &str, replace: bool) {
    if !replace && transcript.title.is_some() {
        return;
    }
    let title = clip_title(text);
    if !title.is_empty() {
        transcript.title = Some(title);
    }
}

pub(crate) fn clip_title(text: &str) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    let mut chars = line.chars();
    let clipped: String = chars.by_ref().take(80).collect();
    if chars.next().is_some() {
        format!("{clipped}…")
    } else {
        clipped
    }
}

pub(crate) fn fill_started(slot: &mut Option<String>, value: &Value) {
    if slot.is_none() {
        *slot = timestamp(value);
    }
}

pub(crate) fn timestamp(value: &Value) -> Option<String> {
    stamp(value.get("timestamp")).or_else(|| {
        value
            .get("payload")
            .and_then(|payload| stamp(payload.get("timestamp")))
    })
}

fn stamp(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

pub(crate) fn json_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

pub(crate) fn flatten(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .map(flatten)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(map) => {
            if let Some(err) = map.get("Err") {
                return flatten(err);
            }
            if let Some(ok) = map.get("Ok") {
                return flatten(ok);
            }
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                return text.to_string();
            }
            if let Some(content) = map.get("content") {
                return flatten(content);
            }
            value.to_string()
        }
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

pub(crate) fn tool_output(value: &Value) -> (String, bool) {
    if let Some(err) = value.get("Err") {
        return (flatten(err), true);
    }
    if let Some(ok) = value.get("Ok") {
        return (flatten(ok), false);
    }
    (flatten(value), false)
}

#[cfg(test)]
mod support {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    pub struct Temp {
        pub path: PathBuf,
    }

    impl Temp {
        pub fn new() -> Self {
            static N: AtomicU64 = AtomicU64::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("axio-foreign-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        pub fn file(&self, rel: &str, body: &str) -> PathBuf {
            let path = self.path.join(rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&path, body).unwrap();
            path
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    pub fn link_file(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_file(target, link).unwrap();
    }

    pub fn link_dir(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(target, link).unwrap();
    }
}

#[cfg(test)]
pub(crate) use support::{Temp, link_dir, link_file};
