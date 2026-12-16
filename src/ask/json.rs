//! The experimental JSON Lines encoding of a run's events. The fields are
//! documented in `docs/architecture.md`; decoders ignore what they do not
//! know.

use std::fmt::Write;
use std::path::Path;

use axio_core::{Event, Item, Kind, Reason, Status, Stop};
use axio_runtime::files::ResumeSummary;
use axio_runtime::instructions::Instructions;
use axio_runtime::provider::{self, Retry};
use axio_runtime::settings::Entry;
use axio_runtime::usage::{Spent, Usage};
use serde_json::{Value, json};

use crate::compaction::{Context, Report, Uncompacted};
use crate::context;
use crate::session::display_path;

/// The stream's version, in its first event and in the result.
pub(super) const VERSION: u32 = 1;

/// One line of the stream. JSON escapes C0 controls but leaves DEL, C1
/// controls and bidirectional controls as they are, and a terminal acts
/// on C1 controls and reorders text around the others. They can only be
/// in strings, so they are escaped too, which changes no value.
pub(crate) fn line(value: &Value) -> Vec<u8> {
    let unsafe_char = |c: char| c.is_control() || axio_term::is_bidi_control(c);
    let mut text = value.to_string();
    if text.contains(unsafe_char) {
        let mut escaped = String::with_capacity(text.len() + 16);
        for c in text.chars() {
            if unsafe_char(c) {
                let _ = write!(escaped, "\\u{:04x}", u32::from(c));
            } else {
                escaped.push(c);
            }
        }
        text = escaped;
    }
    let mut line = text.into_bytes();
    line.push(b'\n');
    line
}

pub(super) fn stop_name(stop: Stop) -> &'static str {
    match stop {
        Stop::Cancelled => "cancelled",
        Stop::Input => "input",
        Stop::Provider => "provider",
        Stop::Output => "output",
        Stop::StepLimit => "step_limit",
        Stop::Tool => "tool",
    }
}

pub(super) fn outcome_name(outcome: Result<(), Stop>) -> &'static str {
    match outcome {
        Ok(()) => "completed",
        Err(Stop::Cancelled) => "interrupted",
        Err(_) => "failed",
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Steer => "steer",
        Kind::Message => "message",
        Kind::Reasoning => "reasoning",
        Kind::ToolCall => "tool_call",
        Kind::ToolResult => "tool_result",
        _ => "unknown",
    }
}

/// What the run says about settings files: its `notices`, as on stderr,
/// whether the project folder's settings apply, or null when it has none,
/// and those that wait for trust.
pub(super) fn settings<'e>(
    notices: &[String],
    trusted: bool,
    waiting: impl Iterator<Item = &'e Entry>,
) -> Value {
    let waiting: Vec<&Entry> = waiting.collect();
    let not_applied: Vec<Value> = waiting
        .iter()
        .filter(|_| !trusted)
        .map(|entry| json!({ "file": entry.file, "key": entry.key, "value": entry.value }))
        .collect();
    json!({
        "type": "settings",
        "notices": notices,
        "trusted": (!waiting.is_empty()).then_some(trusted),
        "not_applied": not_applied,
    })
}

/// The instruction files the run loaded and left out.
pub(super) fn instructions(found: &Instructions) -> Value {
    let files: Vec<Value> = found
        .files
        .iter()
        .map(|file| {
            json!({
                "name": file.name,
                "source": context::source(file.source),
                "bytes": file.text.len(),
                "size": file.size,
                "truncated": file.truncated,
            })
        })
        .collect();
    let skipped: Vec<Value> = found
        .skipped
        .iter()
        .map(|skipped| {
            json!({
                "name": skipped.name,
                "source": context::source(skipped.source),
                "reason": context::reason(skipped.reason),
            })
        })
        .collect();
    json!({"type": "instructions", "files": files, "skipped": skipped})
}

/// Token counts, or null when no reply reported any. A count no reply
/// reported is null.
pub(super) fn usage(usage: Option<Usage>) -> Value {
    serde_json::to_value(usage).unwrap_or(Value::Null)
}

/// An estimated cost in US dollars, or null when it is unknown.
pub(super) fn cost(picodollars: Option<u64>) -> Value {
    match picodollars {
        Some(picodollars) => json!({
            "usd": picodollars as f64 / 1e12,
            "source": "estimate",
        }),
        None => Value::Null,
    }
}

/// Summary of changed files when resuming an existing session.
pub(super) fn resume_files(root: &Path, summary: &ResumeSummary) -> Value {
    let map = |paths: &[std::path::PathBuf]| -> Vec<String> {
        paths.iter().map(|path| display_path(root, path)).collect()
    };
    json!({
        "type": "resume.files",
        "intact": map(&summary.intact),
        "changed_outside": map(&summary.changed_outside),
        "removed_outside": map(&summary.removed_outside),
        "command_paths": map(&summary.command_paths),
        "command_incomplete": summary.command_incomplete,
    })
}

/// One reply's usage and cost, after the items of its step.
pub(super) fn step_usage(step: u32, spent: &Spent) -> Value {
    json!({
        "type": "step.usage",
        "step": step,
        "purpose": spent.purpose,
        "usage": usage(spent.usage),
        "cost": cost(spent.cost),
    })
}

/// A request sent again after a wait: whether it is the step's own or an
/// automatic compaction's summary request, as in `step.usage`, the attempt
/// that comes next and the most there can be, why, the failed attempt's
/// status, or null when no response came, and whether that attempt may
/// have been sent, and so billed. `broken` says the failed attempt's reply
/// broke off once it may have begun, and `discarded` lists the ids of the
/// items it had started: they are void, and every earlier event about
/// them is superseded.
pub(super) fn step_retrying(step: u32, purpose: &str, retry: &Retry, discarded: &[u32]) -> Value {
    json!({
        "type": "step.retrying",
        "step": step,
        "purpose": purpose,
        "attempt": retry.attempt,
        "attempts": retry.attempts,
        "delay_ms": u64::try_from(retry.delay.as_millis()).unwrap_or(u64::MAX),
        "reason": match retry.reason {
            provider::Reason::RateLimit => "rate_limit",
            provider::Reason::Overloaded => "overloaded",
            provider::Reason::Server => "server_error",
            provider::Reason::Network => "network",
            provider::Reason::Truncated => "ended_early",
            provider::Reason::ContextLength => "context_length",
        },
        "status": retry.status,
        "sent": retry.sent,
        "broken": retry.broken,
        "discarded": discarded,
    })
}

/// How an automatic compaction ended. `items` is how many it replaced,
/// `after` the estimated context use after it, and `over` whether that is
/// still over the threshold, so the turn compacts automatically no more.
pub(super) fn compaction(report: &Report) -> Value {
    let (outcome, reason, error) = match (&report.result, &report.unrecorded) {
        (_, Some(problem)) => (
            "failed",
            None,
            Some(format!("Could not record the session: {problem}.")),
        ),
        (Ok(_), None) => ("compacted", None, None),
        (Err(Uncompacted::Nothing), None) => ("unchanged", Some("nothing"), None),
        (Err(Uncompacted::Larger), None) => ("unchanged", Some("larger"), None),
        (Err(Uncompacted::Failed(error)), None) => ("failed", None, Some(error.clone())),
        (Err(Uncompacted::Stopped), None) => ("interrupted", None, None),
    };
    json!({
        "type": "compaction.completed",
        "step": report.step,
        "automatic": true,
        "trigger": report.trigger.name(),
        "outcome": outcome,
        "reason": reason,
        "items": report.result.as_ref().map_or(0, |dropped| *dropped),
        "before": report.before,
        "after": report.after,
        "over": report.over(),
        "error": error,
    })
}

/// The status, and the reason a call was not run, as the session log
/// names them.
pub(super) fn status_names(status: Status) -> (&'static str, Option<&'static str>) {
    match status {
        Status::Running => ("running", None),
        Status::Done => ("done", None),
        Status::Failed => ("failed", None),
        Status::Interrupted => ("interrupted", None),
        Status::NotRun(reason) => (
            "not_run",
            Some(match reason {
                Reason::Truncated => "truncated",
                Reason::Unknown => "unknown",
                Reason::Invalid => "invalid",
                Reason::Refused => "refused",
                Reason::Stopped(_) => "stopped",
                _ => "other",
            }),
        ),
        _ => ("unknown", None),
    }
}

fn item(item: &Item) -> Value {
    match item {
        Item::Steer { text } => json!({ "type": "steer", "text": text }),
        Item::Message { text } => json!({ "type": "message", "text": text }),
        Item::Reasoning { text } => json!({ "type": "reasoning", "text": text }),
        Item::ToolCall {
            call_id,
            name,
            arguments,
        } => json!({
            "type": "tool_call",
            "call_id": call_id,
            "name": name,
            "arguments": arguments,
        }),
        Item::ToolResult {
            call_id,
            status,
            output,
        } => {
            let (name, reason) = status_names(*status);
            let mut value = json!({
                "type": "tool_result",
                "call_id": call_id,
                "status": name,
                "output": output,
            });
            if let Some(reason) = reason {
                value["reason"] = reason.into();
            }
            if let Status::NotRun(Reason::Stopped(stop)) = status {
                value["stop"] = stop_name(*stop).into();
            }
            value
        }
        _ => json!({ "type": "unknown" }),
    }
}

/// One Core event as a line's object, or `None` for an event this
/// version does not encode.
pub(super) fn event(event: Event<'_>, session: &str) -> Option<Value> {
    Some(match event {
        Event::TurnStarted => json!({
            "type": "turn.started",
            "version": VERSION,
            "experimental": true,
            "session": session,
        }),
        Event::StepStarted { step } => json!({ "type": "step.started", "step": step }),
        Event::ItemStarted { id, item: started } => json!({
            "type": "item.started",
            "id": id.get(),
            "item": item(started),
        }),
        Event::ItemDelta { id, kind, delta } => json!({
            "type": "item.delta",
            "id": id.get(),
            "kind": kind_name(kind),
            "delta": delta,
        }),
        Event::ItemCompleted {
            id,
            item: completed,
            stop,
        } => json!({
            "type": "item.completed",
            "id": id.get(),
            "item": item(completed),
            "stop": stop.map(stop_name),
        }),
        Event::TurnEnded { outcome } => json!({
            "type": "turn.ended",
            "outcome": outcome_name(outcome),
            "stop": outcome.err().map(stop_name),
        }),
        _ => return None,
    })
}

/// Context use against the model's window: `tokens`, `window` and
/// `percent`, null when the window is unknown, and whether the count is
/// `estimated` rather than the latest reply's.
pub(super) fn context(context: &Context) -> Value {
    json!({
        "tokens": context.tokens,
        "window": context.window,
        "percent": context.percent(),
        "estimated": context.estimated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_escapes_c1_and_bidirectional_controls_and_keeps_every_value() {
        let text = "a\u{1b}]52;c;eA==\u{7} \u{9d}0;t\u{9c} \u{7f}\u{85} \u{202e}\u{2066} 漢字 😀\n";
        let value = json!({ "text": text, "key\u{9b}": [text] });
        let line = line(&value);
        let shown = String::from_utf8(line).unwrap();
        let (encoded, rest) = shown.split_once('\n').unwrap();
        assert_eq!(rest, "");
        assert!(!encoded.chars().any(char::is_control), "{encoded}");
        assert!(!encoded.contains(['\u{202e}', '\u{2066}']), "{encoded}");
        assert!(encoded.contains("\\u009d0;t\\u009c"), "{encoded}");
        assert!(encoded.contains("漢字 😀"), "{encoded}");
        assert_eq!(serde_json::from_str::<Value>(encoded).unwrap(), value);
    }

    #[test]
    fn a_line_without_controls_is_the_plain_encoding() {
        let value = json!({ "text": "plain 漢字\t\"quoted\"\n" });
        let mut plain = value.to_string().into_bytes();
        plain.push(b'\n');
        assert_eq!(line(&value), plain);
    }
}
