//! The line format. Each record is one line of compact JSON that ends with
//! a fixed-size checksum field, so a reader can verify a line before
//! parsing it: `{"seq":N,"parent":P,"kind":K,"body":{...},"crc":"hhhhhhhh"}`.

use std::io::Write;

use axio_core::{Item, Reason, Status, Stop};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Body, Checkpoint, CommandChanges, Damage, Error, FileChange, Header, Listed, Reasoning, Record,
    Seen, UndoRecord,
};
use crate::files::Digest;
use crate::reasoning::Level;
use crate::usage::{Spent, Usage};

/// `,"crc":"` + eight hex digits + `"}`.
const SUFFIX: usize = 18;

/// CRC-32C (Castagnoli), as used by iSCSI and ext4.
pub(super) fn crc32c(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut index = 0;
        while index < 256 {
            let mut crc = index as u32;
            let mut bit = 0;
            while bit < 8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0x82f6_3b78
                } else {
                    crc >> 1
                };
                bit += 1;
            }
            table[index] = crc;
            index += 1;
        }
        table
    };
    let mut crc = !0u32;
    for &byte in bytes {
        crc = TABLE[((crc ^ u32::from(byte)) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}

/// A record to write, borrowing its content.
pub(super) enum Entry<'a> {
    Header(&'a Header),
    Prompt(&'a str, &'a str, &'a [Seen], Option<&'a str>),
    Item(&'a Item, Option<&'a Seen>),
    Interrupted(Stop),
    Instructions(&'a [Listed]),
    Compaction(&'a Checkpoint),
    Reasoning(Reasoning),
    Usage(&'a Spent),
    FileChange(&'a FileChange),
    CommandChanges(&'a CommandChanges),
    Undo(&'a UndoRecord),
    Commit,
}

#[derive(Serialize, Deserialize)]
struct Levels<T> {
    requested: Option<T>,
    level: Option<T>,
}

#[derive(Serialize, Deserialize)]
struct Files<T> {
    files: T,
}

#[derive(Serialize)]
struct Text<'a> {
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
    #[serde(skip_serializing_if = "str::is_empty")]
    attachments: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    reads: Vec<SeenOut<'a>>,
}

#[derive(Serialize)]
struct Stopped {
    stop: &'static str,
}

#[derive(Serialize)]
struct Empty {}

/// One reply's usage. The cost is in US dollars, from picodollars, and
/// marked as Axio's estimate.
#[derive(Serialize)]
struct SpentOut<'a> {
    purpose: &'a str,
    provider: &'a str,
    model: &'a str,
    usage: Option<&'a Usage>,
    cost: Option<CostOut>,
}

#[derive(Serialize)]
struct CostOut {
    usd: f64,
    source: &'static str,
}

#[derive(Deserialize)]
struct SpentIn {
    purpose: String,
    provider: String,
    model: String,
    #[serde(default)]
    usage: Option<Usage>,
    #[serde(default)]
    cost: Option<CostIn>,
}

/// A newer Axio may record another `source`; the amount counts the same.
#[derive(Deserialize)]
struct CostIn {
    usd: f64,
}

const PICODOLLARS: f64 = 1e12;

fn spent_in(body: Value) -> Option<Spent> {
    let spent: SpentIn = serde_json::from_value(body).ok()?;
    let cost = match spent.cost {
        Some(CostIn { usd }) => {
            let picodollars = (usd * PICODOLLARS).round();
            if !(0.0..=u64::MAX as f64).contains(&picodollars) {
                return None;
            }
            Some(picodollars as u64)
        }
        None => None,
    };
    Some(Spent {
        purpose: spent.purpose,
        provider: spent.provider,
        model: spent.model,
        usage: spent.usage,
        cost,
    })
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ItemOut<'a> {
    Steer {
        text: &'a str,
    },
    Message {
        text: &'a str,
    },
    Reasoning {
        text: &'a str,
    },
    ToolCall {
        call_id: &'a str,
        name: &'a str,
        arguments: &'a str,
    },
    ToolResult {
        call_id: &'a str,
        status: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<&'static str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        stop: Option<&'static str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        seen: Option<SeenOut<'a>>,
        output: &'a str,
    },
}

/// A file a call left the model knowing: its resolved path and the
/// SHA-256 of its content as lowercase hexadecimal.
#[derive(Serialize)]
struct SeenOut<'a> {
    path: &'a str,
    sha256: String,
}

/// `None` for a path that is not UTF-8, which the log cannot hold as
/// written.
fn seen_out(seen: &Seen) -> Option<SeenOut<'_>> {
    Some(SeenOut {
        path: seen.path.to_str()?,
        sha256: seen.digest.to_string(),
    })
}

/// Parses 64 lowercase hexadecimal ASCII digits into a SHA-256 [`Digest`].
fn parse_digest(hex: &str) -> Option<Digest> {
    let hex = hex.as_bytes();
    if hex.len() != 64 || !hex.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut digest = [0; 32];
    for (byte, pair) in digest.iter_mut().zip(hex.chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(Digest(digest))
}

/// A recorded file, or `None` unless it is well formed.
fn seen_in(value: &Value) -> Option<Seen> {
    let path = value.get("path")?.as_str()?;
    let digest = parse_digest(value.get("sha256")?.as_str()?)?;
    Some(Seen {
        path: path.into(),
        digest,
    })
}

#[derive(Serialize)]
struct FileChangeOut<'a> {
    call_id: &'a str,
    path: &'a str,
    before: Option<String>,
    after: String,
}

#[derive(Deserialize)]
struct FileChangeIn {
    call_id: String,
    path: String,
    before: Option<String>,
    after: String,
}

#[derive(Serialize)]
struct CommandChangesOut<'a> {
    call_id: &'a str,
    paths: Vec<&'a str>,
    incomplete: bool,
}

#[derive(Deserialize)]
struct CommandChangesIn {
    call_id: String,
    paths: Vec<String>,
    #[serde(default)]
    incomplete: bool,
}

#[derive(Serialize)]
struct UndoOut<'a> {
    turn: u64,
    restored: Vec<&'a str>,
    kept: Vec<&'a str>,
}

#[derive(Deserialize)]
struct UndoIn {
    turn: u64,
    restored: Vec<String>,
    #[serde(default)]
    kept: Vec<String>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ItemIn {
    Steer {
        text: String,
    },
    Message {
        text: String,
    },
    Reasoning {
        text: String,
    },
    ToolCall {
        call_id: String,
        name: String,
        arguments: String,
    },
    ToolResult {
        call_id: String,
        status: String,
        #[serde(default)]
        reason: Option<String>,
        #[serde(default)]
        stop: Option<String>,
        #[serde(default)]
        seen: Option<Value>,
        output: String,
    },
}

const STOPS: [(Stop, &str); 6] = [
    (Stop::Cancelled, "cancelled"),
    (Stop::Input, "input"),
    (Stop::Provider, "provider"),
    (Stop::Output, "output"),
    (Stop::StepLimit, "step_limit"),
    (Stop::Tool, "tool"),
];

fn stop_name(stop: Stop) -> &'static str {
    STOPS.iter().find(|(known, _)| *known == stop).unwrap().1
}

fn stop_named(name: &str) -> Option<Stop> {
    STOPS
        .iter()
        .find(|(_, known)| *known == name)
        .map(|(stop, _)| *stop)
}

type StatusNames = (&'static str, Option<&'static str>, Option<&'static str>);

fn status_names(status: Status) -> Option<StatusNames> {
    Some(match status {
        Status::Running => ("running", None, None),
        Status::Done => ("done", None, None),
        Status::Failed => ("failed", None, None),
        Status::Interrupted => ("interrupted", None, None),
        Status::NotRun(reason) => match reason {
            Reason::Truncated => ("not_run", Some("truncated"), None),
            Reason::Unknown => ("not_run", Some("unknown"), None),
            Reason::Invalid => ("not_run", Some("invalid"), None),
            Reason::Refused => ("not_run", Some("refused"), None),
            Reason::Stopped(stop) => ("not_run", Some("stopped"), Some(stop_name(stop))),
            _ => return None,
        },
        _ => return None,
    })
}

fn status_named(status: &str, reason: Option<&str>, stop: Option<&str>) -> Option<Status> {
    Some(match (status, reason) {
        ("running", None) => Status::Running,
        ("done", None) => Status::Done,
        ("failed", None) => Status::Failed,
        ("interrupted", None) => Status::Interrupted,
        ("not_run", Some("truncated")) => Status::NotRun(Reason::Truncated),
        ("not_run", Some("unknown")) => Status::NotRun(Reason::Unknown),
        ("not_run", Some("invalid")) => Status::NotRun(Reason::Invalid),
        ("not_run", Some("refused")) => Status::NotRun(Reason::Refused),
        ("not_run", Some("stopped")) => Status::NotRun(Reason::Stopped(stop_named(stop?)?)),
        _ => return None,
    })
}

fn item_out<'a>(item: &'a Item, seen: Option<&'a Seen>) -> Option<ItemOut<'a>> {
    Some(match item {
        Item::Steer { text } => ItemOut::Steer { text },
        Item::Message { text } => ItemOut::Message { text },
        Item::Reasoning { text } => ItemOut::Reasoning { text },
        Item::ToolCall {
            call_id,
            name,
            arguments,
        } => ItemOut::ToolCall {
            call_id,
            name,
            arguments,
        },
        Item::ToolResult {
            call_id,
            status,
            output,
        } => {
            let (status, reason, stop) = status_names(*status)?;
            ItemOut::ToolResult {
                call_id,
                status,
                reason,
                stop,
                seen: seen.and_then(seen_out),
                output,
            }
        }
        _ => return None,
    })
}

/// Replaces `line` with the encoded record, newline included.
pub(super) fn encode(
    seq: u64,
    parent: Option<u64>,
    entry: &Entry<'_>,
    line: &mut Vec<u8>,
) -> Result<(), Error> {
    line.clear();
    let kind = match entry {
        Entry::Header(_) => "session",
        Entry::Prompt(..) => "prompt",
        Entry::Item(..) => "item",
        Entry::Interrupted(_) => "interrupted",
        Entry::Instructions(_) => "instructions",
        Entry::Compaction(_) => "compaction",
        Entry::Reasoning(_) => "reasoning",
        Entry::Usage(_) => "usage",
        Entry::FileChange(_) => "file_change",
        Entry::CommandChanges(_) => "command_changes",
        Entry::Undo(_) => "undo",
        Entry::Commit => "commit",
    };
    let parent = match parent {
        Some(parent) => parent.to_string(),
        None => "null".into(),
    };
    write!(
        line,
        r#"{{"seq":{seq},"parent":{parent},"kind":"{kind}","body":"#
    )?;
    match entry {
        Entry::Header(header) => serde_json::to_writer(&mut *line, header),
        Entry::Prompt(text, attachments, reads, model) => serde_json::to_writer(
            &mut *line,
            &Text {
                text,
                model: *model,
                attachments,
                reads: reads.iter().filter_map(seen_out).collect(),
            },
        ),
        Entry::Item(item, seen) => {
            let out = item_out(item, *seen).ok_or(Error::Unsupported)?;
            serde_json::to_writer(&mut *line, &out)
        }
        Entry::Interrupted(stop) => serde_json::to_writer(
            &mut *line,
            &Stopped {
                stop: stop_name(*stop),
            },
        ),
        Entry::Instructions(files) => serde_json::to_writer(&mut *line, &Files { files }),
        Entry::Compaction(checkpoint) => serde_json::to_writer(&mut *line, checkpoint),
        Entry::Reasoning(reasoning) => serde_json::to_writer(
            &mut *line,
            &Levels {
                requested: reasoning.requested.map(Level::name),
                level: reasoning.level.map(Level::name),
            },
        ),
        Entry::Usage(spent) => serde_json::to_writer(
            &mut *line,
            &SpentOut {
                purpose: &spent.purpose,
                provider: &spent.provider,
                model: &spent.model,
                usage: spent.usage.as_ref(),
                cost: spent.cost.map(|picodollars| CostOut {
                    usd: picodollars as f64 / PICODOLLARS,
                    source: "estimate",
                }),
            },
        ),
        Entry::FileChange(change) => {
            let path = change.path.to_str().ok_or(Error::Unsupported)?;
            serde_json::to_writer(
                &mut *line,
                &FileChangeOut {
                    call_id: &change.call_id,
                    path,
                    before: change.before.map(|d| d.to_string()),
                    after: change.after.to_string(),
                },
            )
        }
        Entry::CommandChanges(changes) => {
            let paths: Vec<&str> = changes
                .paths
                .iter()
                .filter_map(|path| path.to_str())
                .collect();
            serde_json::to_writer(
                &mut *line,
                &CommandChangesOut {
                    call_id: &changes.call_id,
                    paths,
                    incomplete: changes.incomplete,
                },
            )
        }
        Entry::Undo(undo) => {
            let restored: Vec<&str> = undo
                .restored
                .iter()
                .filter_map(|path| path.to_str())
                .collect();
            let kept: Vec<&str> = undo.kept.iter().filter_map(|path| path.to_str()).collect();
            serde_json::to_writer(
                &mut *line,
                &UndoOut {
                    turn: undo.turn,
                    restored,
                    kept,
                },
            )
        }
        Entry::Commit => serde_json::to_writer(&mut *line, &Empty {}),
    }
    .map_err(std::io::Error::from)?;
    let crc = crc32c(line);
    write!(line, r#","crc":"{crc:08x}"}}"#)?;
    line.push(b'\n');
    Ok(())
}

#[derive(Deserialize)]
struct Envelope {
    seq: u64,
    parent: Option<u64>,
    kind: String,
    body: Value,
}

enum Decoded {
    Header(Header),
    Record(Record),
}

fn decode(line: &[u8], expected: u64) -> Result<Decoded, &'static str> {
    let split = line
        .len()
        .checked_sub(SUFFIX)
        .ok_or("the line is too short to hold a checksum")?;
    let (content, suffix) = line.split_at(split);
    let hex = suffix
        .strip_prefix(br#","crc":""#)
        .and_then(|rest| rest.strip_suffix(br#""}"#))
        .filter(|hex| hex.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .ok_or("the line does not end with a checksum field")?;
    let crc = u32::from_str_radix(std::str::from_utf8(hex).unwrap(), 16).unwrap();
    if crc32c(content) != crc {
        return Err("the checksum does not match");
    }
    let envelope: Envelope =
        serde_json::from_slice(line).map_err(|_| "the record is not a valid JSON object")?;
    if envelope.seq != expected {
        return Err("the sequence number is out of order");
    }
    match (envelope.seq, envelope.parent) {
        (0, None) => {}
        (seq, Some(parent)) if seq > 0 && parent < seq => {}
        _ => return Err("the parent link does not name an earlier record"),
    }
    let malformed = "the record body is malformed";
    if expected == 0 {
        if envelope.kind != "session" {
            return Err("the first record is not a session header");
        }
        let header: Header = serde_json::from_value(envelope.body).map_err(|_| malformed)?;
        if header.format == 0 {
            return Err(malformed);
        }
        return Ok(Decoded::Header(header));
    }
    let body = match envelope.kind.as_str() {
        "session" => return Err("a session header follows the first record"),
        "prompt" => {
            #[derive(Deserialize)]
            struct TextIn {
                text: String,
                model: Option<String>,
                #[serde(default)]
                attachments: String,
                #[serde(default)]
                reads: Vec<Value>,
            }
            let TextIn {
                text,
                model,
                attachments,
                reads,
            } = serde_json::from_value(envelope.body).map_err(|_| malformed)?;
            Body::Prompt {
                text,
                model,
                attachments,
                reads: reads
                    .iter()
                    .map(seen_in)
                    .collect::<Option<Vec<_>>>()
                    .ok_or(malformed)?,
            }
        }
        "item" => decode_item(envelope.body).ok_or(malformed)?,
        "interrupted" => {
            #[derive(Deserialize)]
            struct StopIn {
                stop: String,
            }
            let StopIn { stop } = serde_json::from_value(envelope.body).map_err(|_| malformed)?;
            match stop_named(&stop) {
                Some(stop) => Body::Interrupted(stop),
                None => Body::Unknown {
                    kind: envelope.kind,
                },
            }
        }
        "instructions" => {
            let Files { files } = serde_json::from_value(envelope.body).map_err(|_| malformed)?;
            Body::Instructions(files)
        }
        "compaction" => {
            Body::Compaction(serde_json::from_value(envelope.body).map_err(|_| malformed)?)
        }
        "reasoning" => {
            let levels: Levels<String> =
                serde_json::from_value(envelope.body).map_err(|_| malformed)?;
            let level = |name: Option<String>| match name {
                None => Some(None),
                Some(name) => Level::parse(&name).map(Some),
            };
            // A level this version does not know came from a newer Axio.
            match (level(levels.requested), level(levels.level)) {
                (Some(requested), Some(level)) => Body::Reasoning(Reasoning { requested, level }),
                _ => Body::Unknown {
                    kind: envelope.kind,
                },
            }
        }
        "usage" => Body::Usage(spent_in(envelope.body).ok_or(malformed)?),
        "file_change" => {
            let parsed: FileChangeIn =
                serde_json::from_value(envelope.body).map_err(|_| malformed)?;
            let before = match parsed.before {
                Some(hex) => Some(parse_digest(&hex).ok_or(malformed)?),
                None => None,
            };
            let after = parse_digest(&parsed.after).ok_or(malformed)?;
            Body::FileChange(FileChange {
                call_id: parsed.call_id,
                path: parsed.path.into(),
                before,
                after,
            })
        }
        "command_changes" => {
            let parsed: CommandChangesIn =
                serde_json::from_value(envelope.body).map_err(|_| malformed)?;
            Body::CommandChanges(CommandChanges {
                call_id: parsed.call_id,
                paths: parsed.paths.into_iter().map(Into::into).collect(),
                incomplete: parsed.incomplete,
            })
        }
        "undo" => {
            let parsed: UndoIn = serde_json::from_value(envelope.body).map_err(|_| malformed)?;
            Body::Undo(UndoRecord {
                turn: parsed.turn,
                restored: parsed.restored.into_iter().map(Into::into).collect(),
                kept: parsed.kept.into_iter().map(Into::into).collect(),
            })
        }
        "commit" => Body::Commit,
        _ => Body::Unknown {
            kind: envelope.kind,
        },
    };
    Ok(Decoded::Record(Record {
        seq: envelope.seq,
        parent: envelope.parent,
        body,
    }))
}

/// `None` for a malformed body of a known item type. An unknown type or
/// status, written by a newer Axio, becomes a placeholder. A recorded file
/// counts only on a `done` result and only when it is well formed;
/// otherwise the result stands without it.
fn decode_item(body: Value) -> Option<Body> {
    let known = matches!(
        body.get("type").and_then(Value::as_str),
        Some("steer" | "message" | "reasoning" | "tool_call" | "tool_result")
    );
    let unknown = Body::Unknown {
        kind: "item".into(),
    };
    if !known {
        return Some(unknown);
    }
    let mut seen = None;
    let item = match serde_json::from_value(body).ok()? {
        ItemIn::Steer { text } => Item::Steer { text },
        ItemIn::Message { text } => Item::Message { text },
        ItemIn::Reasoning { text } => Item::Reasoning { text },
        ItemIn::ToolCall {
            call_id,
            name,
            arguments,
        } => Item::ToolCall {
            call_id,
            name,
            arguments,
        },
        ItemIn::ToolResult {
            call_id,
            status,
            reason,
            stop,
            seen: file,
            output,
        } => match status_named(&status, reason.as_deref(), stop.as_deref()) {
            Some(status) => {
                if status == Status::Done {
                    seen = file.as_ref().and_then(seen_in);
                }
                Item::ToolResult {
                    call_id,
                    status,
                    output,
                }
            }
            None => return Some(unknown),
        },
    };
    Some(Body::Item(item, seen))
}

/// What a scan of a log's bytes found.
pub(super) struct Parsed {
    pub header: Option<Header>,
    pub records: Vec<Record>,
    pub committed: usize,
    /// The length of the complete, verified lines.
    pub valid: u64,
    /// Bytes after the last newline: a torn final record.
    pub torn: u64,
    pub damage: Option<Damage>,
}

/// Reads records until the first damaged line or the torn tail. Nothing
/// after damage is read, so nothing is skipped silently.
pub(super) fn parse(bytes: &[u8]) -> Parsed {
    let mut parsed = Parsed {
        header: None,
        records: Vec::new(),
        committed: 0,
        valid: 0,
        torn: 0,
        damage: None,
    };
    let mut offset = 0;
    let mut seq = 0;
    while offset < bytes.len() {
        let Some(length) = bytes[offset..].iter().position(|&b| b == b'\n') else {
            parsed.torn = (bytes.len() - offset) as u64;
            break;
        };
        match decode(&bytes[offset..offset + length], seq) {
            Ok(Decoded::Header(header)) => parsed.header = Some(header),
            Ok(Decoded::Record(record)) => {
                let commit = matches!(record.body, Body::Commit);
                parsed.records.push(record);
                if commit {
                    parsed.committed = parsed.records.len();
                }
            }
            Err(problem) => {
                parsed.damage = Some(Damage {
                    line: seq + 1,
                    offset: offset as u64,
                    problem,
                });
                break;
            }
        }
        offset += length + 1;
        parsed.valid = offset as u64;
        seq += 1;
    }
    parsed
}
