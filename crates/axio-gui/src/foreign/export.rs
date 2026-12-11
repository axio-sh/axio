//! A foreign transcript as Markdown. Secrets are covered, the home directory
//! is written as `~`, and a long tool result is marked where it was cut.

use super::{Message, ToolCall, Transcript};
use std::path::Path;

/// `output_bound` is how many characters of a tool result are kept.
pub fn markdown(transcript: &Transcript, home: &Path, output_bound: usize) -> String {
    let mut out = String::new();
    let title = transcript
        .title
        .as_deref()
        .filter(|title| !title.is_empty())
        .unwrap_or("Session");
    out.push_str("# ");
    out.push_str(title);
    out.push_str("\n\n");
    out.push_str(&facts(transcript));
    out.push_str("\n\n");
    for message in &transcript.messages {
        match message {
            Message::User { text, timestamp } => say(&mut out, "You", timestamp, text),
            Message::Assistant { text, timestamp } => say(&mut out, "Assistant", timestamp, text),
            Message::Thinking { text, timestamp } => say(&mut out, "Thinking", timestamp, text),
            Message::Tool(call) => tool(&mut out, call, output_bound),
        }
    }
    if let Some(line) = unsupported_line(&transcript.unsupported) {
        out.push_str(&line);
        out.push('\n');
    }
    if let Some(line) = skipped_line(&transcript.skipped) {
        out.push_str(&line);
        out.push('\n');
    }
    let folded = fold_home(&redact(&out), home);
    format!("{}\n", folded.trim_end())
}

fn facts(transcript: &Transcript) -> String {
    let mut parts = Vec::new();
    parts.push(transcript.source.as_str().to_string());
    parts.push(format!("`{}`", transcript.path.display()));
    if let Some(cwd) = &transcript.cwd {
        parts.push(format!("`{cwd}`"));
    }
    if let Some(model) = &transcript.model {
        parts.push(format!("`{model}`"));
    }
    if let Some(started) = &transcript.started {
        parts.push(started.clone());
    }
    parts.join(" · ")
}

fn say(out: &mut String, heading: &str, timestamp: &Option<String>, text: &str) {
    out.push_str("## ");
    out.push_str(heading);
    out.push_str("\n\n");
    if let Some(timestamp) = timestamp {
        out.push('_');
        out.push_str(timestamp);
        out.push_str("_\n\n");
    }
    out.push_str(text.trim_end());
    out.push_str("\n\n");
}

fn tool(out: &mut String, call: &ToolCall, bound: usize) {
    out.push_str("## ");
    out.push_str(&call.name);
    if call.is_error {
        out.push_str(" (failed)");
    }
    out.push_str("\n\n");
    if let Some(timestamp) = &call.timestamp {
        out.push('_');
        out.push_str(timestamp);
        out.push_str("_\n\n");
    }
    let input =
        serde_json::to_string_pretty(&call.input).unwrap_or_else(|_| call.input.to_string());
    out.push_str(&fence("json", &input));
    if let Some(output) = &call.output {
        out.push('\n');
        out.push_str(&fence("text", &bound_output(output, bound)));
    }
    out.push('\n');
}

fn fence(kind: &str, text: &str) -> String {
    let longest = text
        .split(|c| c != '`')
        .map(|run: &str| run.len())
        .max()
        .unwrap_or(0);
    let ticks = "`".repeat((longest + 1).max(3));
    format!("{ticks}{kind}\n{}\n{ticks}\n", text.trim_end_matches('\n'))
}

fn bound_output(text: &str, bound: usize) -> String {
    if text.chars().count() <= bound {
        return text.to_string();
    }
    let kept: String = text.chars().take(bound).collect();
    if kept.is_empty() {
        "[truncated]".into()
    } else if kept.ends_with('\n') {
        format!("{kept}[truncated]")
    } else {
        format!("{kept}\n[truncated]")
    }
}

fn unsupported_line(notes: &[super::Unsupported]) -> Option<String> {
    if notes.is_empty() {
        return None;
    }
    let parts = notes
        .iter()
        .map(|note| format!("{} ({})", note.kind, note.count))
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!("_Unsupported: {parts}._"))
}

fn skipped_line(skipped: &super::Skipped) -> Option<String> {
    let mut parts = Vec::new();
    if skipped.malformed > 0 {
        parts.push(format!("{} malformed", skipped.malformed));
    }
    if skipped.truncated > 0 {
        parts.push(format!("{} truncated", skipped.truncated));
    }
    if skipped.duplicate > 0 {
        parts.push(format!("{} duplicate", skipped.duplicate));
    }
    if parts.is_empty() {
        None
    } else {
        Some(format!("_Skipped: {}._", parts.join(", ")))
    }
}

/// axio-core records secret field names and never their values. It has no
/// check for secret-shaped text that is already in a transcript, so the
/// export covers the shapes a log can carry by accident.
fn redact(text: &str) -> String {
    let text = redact_pem(text);
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if text.is_char_boundary(i) {
            if let Some(end) = secret_at(&text, i) {
                out.push_str("[redacted]");
                i = end;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

struct Shape {
    prefix: &'static str,
    min_body: usize,
    aws: bool,
}

const SHAPES: &[Shape] = &[
    Shape {
        prefix: "github_pat_",
        min_body: 20,
        aws: false,
    },
    Shape {
        prefix: "xoxb-",
        min_body: 10,
        aws: false,
    },
    Shape {
        prefix: "xoxp-",
        min_body: 10,
        aws: false,
    },
    Shape {
        prefix: "xoxa-",
        min_body: 10,
        aws: false,
    },
    Shape {
        prefix: "xoxr-",
        min_body: 10,
        aws: false,
    },
    Shape {
        prefix: "xoxs-",
        min_body: 10,
        aws: false,
    },
    Shape {
        prefix: "xoxc-",
        min_body: 10,
        aws: false,
    },
    Shape {
        prefix: "Bearer ",
        min_body: 8,
        aws: false,
    },
    Shape {
        prefix: "bearer ",
        min_body: 8,
        aws: false,
    },
    Shape {
        prefix: "ghp_",
        min_body: 16,
        aws: false,
    },
    Shape {
        prefix: "gho_",
        min_body: 16,
        aws: false,
    },
    Shape {
        prefix: "ghu_",
        min_body: 16,
        aws: false,
    },
    Shape {
        prefix: "ghs_",
        min_body: 16,
        aws: false,
    },
    Shape {
        prefix: "ghr_",
        min_body: 16,
        aws: false,
    },
    Shape {
        prefix: "AKIA",
        min_body: 16,
        aws: true,
    },
    Shape {
        prefix: "ASIA",
        min_body: 16,
        aws: true,
    },
    Shape {
        prefix: "AIza",
        min_body: 20,
        aws: false,
    },
    Shape {
        prefix: "sk-",
        min_body: 20,
        aws: false,
    },
];

fn secret_at(text: &str, index: usize) -> Option<usize> {
    if !token_boundary(text, index) {
        return None;
    }
    let rest = &text[index..];
    SHAPES
        .iter()
        .find_map(|shape| shape.match_rest(rest).map(|len| index + len))
}

impl Shape {
    fn match_rest(&self, rest: &str) -> Option<usize> {
        let bytes = rest.as_bytes();
        let prefix = self.prefix.as_bytes();
        if !bytes.starts_with(prefix) {
            return None;
        }
        let mut body = 0usize;
        let mut j = prefix.len();
        while j < bytes.len() && body_byte(bytes[j], self.aws) {
            body += 1;
            j += 1;
        }
        if body >= self.min_body { Some(j) } else { None }
    }
}

fn body_byte(byte: u8, aws: bool) -> bool {
    if aws {
        byte.is_ascii_uppercase() || byte.is_ascii_digit()
    } else {
        byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
    }
}

fn token_boundary(text: &str, index: usize) -> bool {
    if index == 0 {
        return true;
    }
    match text[..index].chars().next_back() {
        Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '-' => false,
        _ => true,
    }
}

fn redact_pem(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("-----BEGIN ") {
        let after = &rest[start..];
        let line_end = after.find('\n').unwrap_or(after.len());
        let header = &after[..line_end];
        if !header.contains("PRIVATE KEY") {
            out.push_str(&rest[..start + line_end]);
            rest = &after[line_end..];
            continue;
        }
        out.push_str(&rest[..start]);
        let Some(end_rel) = after.find("-----END ") else {
            out.push_str("[redacted]");
            return out;
        };
        let end_line = after[end_rel..]
            .find('\n')
            .map(|n| end_rel + n)
            .unwrap_or(after.len());
        out.push_str("[redacted]");
        rest = &after[end_line..];
    }
    out.push_str(rest);
    out
}

fn fold_home(text: &str, home: &Path) -> String {
    let keys = home_keys(home);
    if keys.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if text.is_char_boundary(i) {
            if let Some(end) = fold_at(text, i, &keys) {
                out.push('~');
                i = end;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn home_keys(home: &Path) -> Vec<String> {
    let raw = home.to_string_lossy();
    let trimmed = raw.trim_end_matches(['/', '\\']);
    if trimmed.len() < 3 || !(trimmed.contains('/') || trimmed.contains('\\')) {
        return Vec::new();
    }
    let mut keys = vec![trimmed.to_string()];
    let slash = trimmed.replace('\\', "/");
    let back = trimmed.replace('/', "\\");
    if slash != keys[0] {
        keys.push(slash);
    }
    if back != keys[0] && !keys.iter().any(|key| key == &back) {
        keys.push(back);
    }
    keys.sort_by_key(|key| std::cmp::Reverse(key.len()));
    keys
}

fn fold_at(text: &str, index: usize, keys: &[String]) -> Option<usize> {
    if !path_boundary(text, index) {
        return None;
    }
    let rest = text[index..].as_bytes();
    for key in keys {
        let bytes = key.as_bytes();
        if rest.starts_with(bytes) && path_after(rest, bytes.len()) {
            return Some(index + bytes.len());
        }
    }
    None
}

fn path_boundary(text: &str, index: usize) -> bool {
    if index == 0 {
        return true;
    }
    match text[..index].chars().next_back() {
        Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '~' => false,
        _ => true,
    }
}

fn path_after(rest: &[u8], len: usize) -> bool {
    matches!(rest.get(len), None | Some(b'/') | Some(b'\\'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::foreign::{Message, Skipped, Source, ToolCall, Unsupported};
    use serde_json::json;
    use std::path::PathBuf;

    fn bare() -> Transcript {
        Transcript {
            source: Source::ClaudeCode,
            path: PathBuf::from("s.jsonl"),
            title: None,
            cwd: None,
            model: None,
            started: None,
            messages: Vec::new(),
            skipped: Skipped::default(),
            unsupported: Vec::new(),
            capped: false,
        }
    }

    #[test]
    fn export_matches_exactly() {
        let mut transcript = bare();
        transcript.source = Source::ClaudeCode;
        transcript.path = PathBuf::from("/Users/me/proj/s.jsonl");
        transcript.title = Some("Greeting".into());
        transcript.cwd = Some("/Users/me/proj".into());
        transcript.model = Some("claude-sonnet".into());
        transcript.started = Some("2026-01-02T03:04:05Z".into());
        transcript.messages = vec![
            Message::User {
                text: "look at /Users/me/proj".into(),
                timestamp: Some("2026-01-02T03:04:05Z".into()),
            },
            Message::Thinking {
                text: "sk-abcdefghijklmnopqrstuvwxyz".into(),
                timestamp: None,
            },
            Message::Assistant {
                text: "done".into(),
                timestamp: None,
            },
            Message::Tool(ToolCall {
                id: "1".into(),
                name: "Bash".into(),
                input: json!({"command": "ls"}),
                output: Some("abcdefghij".into()),
                is_error: false,
                timestamp: None,
            }),
        ];
        let expected = concat!(
            "# Greeting\n\n",
            "claude-code · `~/proj/s.jsonl` · `~/proj` · `claude-sonnet` · 2026-01-02T03:04:05Z\n\n",
            "## You\n\n",
            "_2026-01-02T03:04:05Z_\n\n",
            "look at ~/proj\n\n",
            "## Thinking\n\n",
            "[redacted]\n\n",
            "## Assistant\n\n",
            "done\n\n",
            "## Bash\n\n",
            "```json\n",
            "{\n",
            "  \"command\": \"ls\"\n",
            "}\n",
            "```\n\n",
            "```text\n",
            "abcd\n",
            "[truncated]\n",
            "```\n",
        );
        assert_eq!(markdown(&transcript, Path::new("/Users/me"), 4), expected);
    }

    #[test]
    fn redacts_each_secret_shape() {
        let mut transcript = bare();
        transcript.source = Source::Codex;
        transcript.title = Some("Keys".into());
        transcript.messages = vec![Message::Assistant {
            text: "key sk-abcdefghijklmnopqrstuvwxyz token Bearer abcdefghijklmnop gh ghp_abcdefghijklmnopqrstuvwxyz aws AKIAABCDEFGHIJKLMNOP slack xoxb-1234567890-abcdef".into(),
            timestamp: None,
        }];
        let expected = concat!(
            "# Keys\n\n",
            "codex · `s.jsonl`\n\n",
            "## Assistant\n\n",
            "key [redacted] token [redacted] gh [redacted] aws [redacted] slack [redacted]\n",
        );
        assert_eq!(markdown(&transcript, Path::new(""), 1000), expected);
        assert_eq!(
            redact("sketch the sk-short plan"),
            "sketch the sk-short plan"
        );
    }

    #[test]
    fn redacts_a_private_key_and_leaves_a_public_key() {
        let mut transcript = bare();
        transcript.title = Some("Pem".into());
        transcript.messages = vec![Message::Assistant {
            text: "-----BEGIN RSA PRIVATE KEY-----\nMII\n-----END RSA PRIVATE KEY-----\nkeep\n-----BEGIN PUBLIC KEY-----\nAAA\n-----END PUBLIC KEY-----".into(),
            timestamp: None,
        }];
        let expected = concat!(
            "# Pem\n\n",
            "claude-code · `s.jsonl`\n\n",
            "## Assistant\n\n",
            "[redacted]\n",
            "keep\n",
            "-----BEGIN PUBLIC KEY-----\n",
            "AAA\n",
            "-----END PUBLIC KEY-----\n",
        );
        assert_eq!(markdown(&transcript, Path::new(""), 1000), expected);
    }

    #[test]
    fn folds_a_windows_home_and_marks_a_failed_tool() {
        let mut transcript = bare();
        transcript.path = PathBuf::from(r"C:\Users\me\note.jsonl");
        transcript.cwd = Some(r"C:\Users\me\work".into());
        transcript.messages = vec![
            Message::User {
                text: "see C:/Users/me/work".into(),
                timestamp: None,
            },
            Message::Tool(ToolCall {
                id: "1".into(),
                name: "Bash".into(),
                input: json!({}),
                output: Some("no".into()),
                is_error: true,
                timestamp: None,
            }),
        ];
        transcript.unsupported = vec![Unsupported {
            kind: "system".into(),
            count: 1,
        }];
        transcript.skipped = Skipped {
            malformed: 1,
            truncated: 0,
            duplicate: 2,
        };
        let expected = concat!(
            "# Session\n\n",
            "claude-code · `~\\note.jsonl` · `~\\work`\n\n",
            "## You\n\n",
            "see ~/work\n\n",
            "## Bash (failed)\n\n",
            "```json\n",
            "{}\n",
            "```\n\n",
            "```text\n",
            "no\n",
            "```\n\n",
            "_Unsupported: system (1)._\n",
            "_Skipped: 1 malformed, 2 duplicate._\n",
        );
        assert_eq!(
            markdown(&transcript, Path::new(r"C:\Users\me"), 100),
            expected
        );
    }
}
