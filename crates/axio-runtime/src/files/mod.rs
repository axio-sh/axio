//! Built-in file tools: read a file by line range, replace exact unique
//! text and write a whole file.
//!
//! [`Files`] holds a working directory and the change ledger. Every change
//! goes through the ledger: it applies only while the file still has the
//! content the model last read or wrote, it is written to a temporary file
//! in the same folder and renamed into place, and the SHA-256 of the
//! content before and after is recorded. A refused change leaves the file
//! and its folder as they were.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use axio_core::{Batch, Effect, Stop, Tool};
use serde_json::{Map, Value, json};

mod diff;
mod ledger;
mod text;

use ledger::{Ledger, fail};
use text::Ending;

/// The tool names, as the model calls them.
pub const READ: &str = "read_file";
pub const EDIT: &str = "edit_file";
pub const WRITE: &str = "write_file";

/// The largest file the tools read or change, and the largest content a
/// write accepts. Files are held whole while a tool runs.
pub const FILE_LIMIT: usize = 8 << 20;
/// The most lines one read returns.
pub const READ_LINES: usize = 2000;
/// The most bytes of numbered lines one read returns.
pub const READ_BYTES: usize = 64 << 10;

/// Why a file tool refused or failed. The model sees the class first.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Class {
    /// The old text does not occur in the file.
    NotFound,
    /// The old text occurs more than once.
    SeveralMatches,
    /// The file changed since the model last read or wrote it.
    Stale,
    /// The file exists but the model has not read it.
    Unread,
    /// The path is inside version-control internals.
    Protected,
    /// The path is a symbolic link, or a file with more than one hard link.
    Link,
    TooLarge,
    /// The file is not UTF-8 text.
    Binary,
    /// The file does not exist.
    Missing,
    /// The arguments cannot be carried out as given.
    Invalid,
    /// The operating system refused.
    Io,
}

impl Class {
    pub fn as_str(self) -> &'static str {
        match self {
            Class::NotFound => "not-found",
            Class::SeveralMatches => "several-matches",
            Class::Stale => "stale",
            Class::Unread => "unread",
            Class::Protected => "protected",
            Class::Link => "link",
            Class::TooLarge => "too-large",
            Class::Binary => "binary",
            Class::Missing => "missing",
            Class::Invalid => "invalid",
            Class::Io => "io",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Failure {
    pub class: Class,
    pub message: String,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.class.as_str(), self.message)
    }
}

impl std::error::Error for Failure {}

/// A SHA-256 content hash.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Digest(pub [u8; 32]);

/// A file the model read or changed, by its resolved path, and the hash
/// of the content it last saw there. The ledger holds one for each such
/// file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Seen {
    pub path: PathBuf,
    pub digest: Digest,
}

/// A file call that succeeded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Done {
    /// What the model is told.
    pub output: String,
    /// What the ledger now holds for the file the call read or changed.
    pub seen: Seen,
}

/// One applied change. `before` is `None` when the file was created.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change {
    pub path: PathBuf,
    pub before: Option<Digest>,
    pub after: Digest,
}

impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// Longest line a read returns before shortening it.
const LINE_BYTES: usize = 2000;
/// The most text a not-found failure quotes from the file.
const QUOTE_BYTES: usize = 4096;

/// The file tools for one working directory, with their change ledger.
/// The ledger lives as long as this value: a host keeps one per turn or
/// session so the model's reads guard its later changes, and restores it
/// from the session log when it continues a session.
pub struct Files {
    root: PathBuf,
    ledger: Ledger,
}

impl Files {
    /// Relative paths resolve against `root`, which must exist.
    pub fn new(root: impl Into<PathBuf>) -> io::Result<Files> {
        Ok(Files {
            root: fs::canonicalize(root.into())?,
            ledger: Ledger::default(),
        })
    }

    /// The declarations to offer the model.
    pub fn tools() -> Vec<Tool> {
        let path = json!({
            "type": "string",
            "description": "The file's path, relative to the working directory or absolute."
        });
        let declare = |name, description, properties: Value, required: &[&str], effect| {
            let parameters = json!({
                "type": "object",
                "properties": properties,
                "required": required,
                "additionalProperties": false,
            });
            Tool::new(name, description, parameters, effect).expect("a supported schema")
        };
        vec![
            declare(
                READ,
                format!(
                    "Read a UTF-8 text file as numbered lines. Starts at line `offset` (default \
                     1) and returns at most `limit` lines (default and maximum {READ_LINES}) \
                     and {} KiB. Reading a file lets {EDIT} and {WRITE} change it.",
                    READ_BYTES >> 10
                ),
                json!({
                    "path": path,
                    "offset": { "type": "integer", "description": "The first line, counting from 1." },
                    "limit": { "type": "integer", "description": "The most lines to return." },
                }),
                &["path"],
                Effect::ReadOnly,
            ),
            declare(
                EDIT,
                "Replace old_text with new_text in a file. old_text must occur exactly once; \
                 include surrounding lines to make it unique. The edit applies only if the file \
                 is unchanged since you last read or changed it. New lines take the file's line \
                 endings."
                    .to_string(),
                json!({
                    "path": path,
                    "old_text": { "type": "string", "description": "The exact current text." },
                    "new_text": { "type": "string", "description": "The text to put in its place." },
                }),
                &["path", "old_text", "new_text"],
                Effect::Mutating,
            ),
            declare(
                WRITE,
                "Create a file, or replace a whole file you have read, with content. Missing \
                 folders are created. A replaced file keeps its line endings and byte-order mark."
                    .to_string(),
                json!({
                    "path": path,
                    "content": { "type": "string", "description": "The complete new content." },
                }),
                &["path", "content"],
                Effect::Mutating,
            ),
        ]
    }

    /// Every change applied so far, in order.
    pub fn changes(&self) -> &[Change] {
        self.ledger.changes()
    }

    /// Replaces what the ledger holds of the files the model saw with
    /// `seen`, as a session log recorded it, so a resumed session or a
    /// branch guards changes with the reads made on it. Each entry still
    /// lets a change apply only while its file has that content. Changes
    /// already applied stay listed.
    pub fn restore(&mut self, seen: &[Seen]) {
        self.ledger.restore(seen);
    }

    /// The working directory, resolved.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The file a call's `path` argument reaches: resolved as the tools
    /// resolve it, then through a final symbolic link, so an approval check
    /// judges a link by its target. The answer can go stale if the file
    /// system changes before the call runs.
    pub fn locate(&self, argument: &str) -> Result<PathBuf, Failure> {
        let path = ledger::resolve(&self.root, argument)?;
        if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_symlink()) {
            return Ok(fs::canonicalize(&path).unwrap_or(path));
        }
        Ok(path)
    }

    /// Runs one call. `None` when `name` is not a file tool.
    pub fn call(&mut self, name: &str, arguments: &str) -> Option<Result<Done, Failure>> {
        if ![READ, EDIT, WRITE].contains(&name) {
            return None;
        }
        Some(Arguments::parse(arguments).and_then(|arguments| {
            let path = arguments.text("path")?;
            match name {
                READ => self.read(path, arguments.count("offset")?, arguments.count("limit")?),
                EDIT => self.edit(
                    path,
                    arguments.text("old_text")?,
                    arguments.text("new_text")?,
                ),
                _ => self.write(path, arguments.text("content")?),
            }
        }))
    }

    /// An executor for [`axio_core::Turn::run_steps`]: runs each call of the
    /// batch in order and reports it. A call to another tool fails.
    pub fn execute(&mut self, batch: &mut Batch<'_>) -> Result<(), Stop> {
        for index in 0..batch.calls().len() {
            batch.check()?;
            let call = batch.calls()[index];
            let result = match self.call(call.name, call.arguments) {
                Some(result) => result
                    .map(|done| done.output)
                    .map_err(|failure| failure.to_string()),
                None => Err(format!("{} is not a file tool.", call.name)),
            };
            batch.report(index, result)?;
        }
        Ok(())
    }

    fn read(
        &mut self,
        shown: &str,
        offset: Option<usize>,
        limit: Option<usize>,
    ) -> Result<Done, Failure> {
        let offset = offset.unwrap_or(1);
        let limit = limit.unwrap_or(READ_LINES).min(READ_LINES);
        if offset == 0 || limit == 0 {
            return Err(fail(Class::Invalid, "offset and limit count from 1"));
        }
        let path = ledger::resolve(&self.root, shown)?;
        let path = match fs::canonicalize(&path) {
            Ok(path) => path,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(fail(Class::Missing, format!("{shown} does not exist")));
            }
            Err(error) => return Err(fail(Class::Io, format!("could not open {shown}: {error}"))),
        };
        let metadata = fs::metadata(&path)
            .map_err(|error| fail(Class::Io, format!("could not open {shown}: {error}")))?;
        ledger::check_regular(shown, &metadata)?;
        let bytes = ledger::read(shown, &path)?;
        let (_, body) = text::decode(&bytes).map_err(|reason| {
            fail(
                Class::Binary,
                format!(
                    "{shown} {reason}, so it is not shown ({} bytes)",
                    bytes.len()
                ),
            )
        })?;
        let total = text::lines(body).count();
        if body.is_empty() {
            return Ok(Done {
                output: "[The file is empty.]".into(),
                seen: self.ledger.saw(&path, ledger::digest(&bytes)),
            });
        }
        if offset > total {
            return Err(fail(
                Class::Invalid,
                format!("offset {offset} is past the end; {shown} has {total} lines"),
            ));
        }
        let mut output = String::new();
        let mut last = offset - 1;
        for (index, line) in text::lines(body).enumerate().skip(offset - 1).take(limit) {
            let shortened = text::cut(line, LINE_BYTES);
            let mut entry = format!("{:>6}\t{shortened}", index + 1);
            if shortened.len() < line.len() {
                entry.push_str(&format!(" … [line shortened, {} bytes in all]", line.len()));
            }
            entry.push('\n');
            if last >= offset && output.len() + entry.len() > READ_BYTES {
                break;
            }
            output.push_str(&entry);
            last = index + 1;
        }
        if last < total {
            output.push_str(&format!(
                "[Lines {offset}-{last} of {total}. {} more lines: read again with offset {}. \
                 Output past the caps is not kept, because there are no sessions to hold it \
                 yet, so read the rest from the file by range.]",
                total - last,
                last + 1
            ));
        } else {
            output.push_str(&format!(
                "[Lines {offset}-{last} of {total}, the end of the file.]"
            ));
        }
        Ok(Done {
            output,
            seen: self.ledger.saw(&path, ledger::digest(&bytes)),
        })
    }

    fn edit(&mut self, shown: &str, old: &str, new: &str) -> Result<Done, Failure> {
        let plan = self.plan_edit(shown, old, new)?;
        let seen = self.ledger.replace(shown, plan.target, &plan.bytes)?;
        Ok(Done {
            output: summary("Edited", shown, &plan.diff),
            seen,
        })
    }

    /// The change an edit would make, checked as the edit checks it.
    fn plan_edit(&self, shown: &str, old: &str, new: &str) -> Result<Plan, Failure> {
        if old.is_empty() {
            return Err(fail(Class::Invalid, "old_text is empty"));
        }
        if old == new {
            return Err(fail(Class::Invalid, "old_text and new_text are the same"));
        }
        let path = ledger::resolve(&self.root, shown)?;
        ledger::check_protected(shown, &path)?;
        let target = ledger::load(shown, &path)?;
        let Some(current) = &target.current else {
            return Err(fail(
                Class::Missing,
                format!("{shown} does not exist; use {WRITE} to create it"),
            ));
        };
        self.ledger.guard(shown, &target)?;
        let (bom, body) = decode(shown, &current.bytes)?;
        // Text as given first, then with the file's line endings, so a
        // model that saw lines without their endings still matches.
        let mut old = old.to_owned();
        let mut found = text::find_all(body, &old);
        if found.is_empty() && old.contains('\n') {
            let converted = Ending::of(body).apply(&old);
            if converted != old {
                found = text::find_all(body, &converted);
                old = converted;
            }
        }
        let start = match found[..] {
            [start] => start,
            [] => return Err(not_found(shown, body, &old)),
            _ => {
                let lines: Vec<String> = found
                    .iter()
                    .take(10)
                    .map(|&at| text::line_at(body, at).to_string())
                    .collect();
                return Err(fail(
                    Class::SeveralMatches,
                    format!(
                        "old_text occurs {} times in {shown} (lines {}); include more \
                         surrounding text so it occurs once",
                        found.len(),
                        lines.join(", ")
                    ),
                ));
            }
        };
        let ending = if old.contains("\r\n") {
            Ending::Crlf
        } else if old.contains('\n') {
            Ending::Lf
        } else {
            Ending::of(body)
        };
        let end = start + old.len();
        let after = [&body[..start], &ending.apply(new), &body[end..]].concat();
        let bytes = text::with_bom(bom, &after);
        if bytes.len() > FILE_LIMIT {
            return Err(ledger::too_large(shown, bytes.len() as u64));
        }
        let diff = diff::diff(shown, body, &after);
        Ok(Plan {
            target,
            bytes,
            diff,
        })
    }

    fn write(&mut self, shown: &str, content: &str) -> Result<Done, Failure> {
        let plan = self.plan_write(shown, content)?;
        let created = plan.target.current.is_none();
        let bytes = plan.bytes.len();
        let seen = self.ledger.replace(shown, plan.target, &plan.bytes)?;
        let output = if created {
            format!(
                "Created {shown}: {} lines, {bytes} bytes.",
                text::lines(content).count(),
            )
        } else {
            summary("Wrote", shown, &plan.diff)
        };
        Ok(Done { output, seen })
    }

    /// The change a write would make, checked as the write checks it.
    fn plan_write(&self, shown: &str, content: &str) -> Result<Plan, Failure> {
        if content.len() > FILE_LIMIT {
            return Err(ledger::too_large(shown, content.len() as u64));
        }
        let path = ledger::resolve(&self.root, shown)?;
        ledger::check_protected(shown, &path)?;
        let target = ledger::load(shown, &path)?;
        self.ledger.guard(shown, &target)?;
        let Some(current) = &target.current else {
            return Ok(Plan {
                diff: diff::diff(shown, "", content),
                bytes: content.as_bytes().to_vec(),
                target,
            });
        };
        let (bom, body) = decode(shown, &current.bytes)?;
        let content = content.strip_prefix('\u{feff}').unwrap_or(content);
        let after = Ending::of(body).apply(content);
        let bytes = text::with_bom(bom, &after);
        if bytes.len() > FILE_LIMIT {
            return Err(ledger::too_large(shown, bytes.len() as u64));
        }
        let diff = diff::diff(shown, body, &after);
        Ok(Plan {
            target,
            bytes,
            diff,
        })
    }

    /// What an edit or write call would change, checked as the call checks
    /// it but writing nothing, so a host can show the change for approval.
    /// `None` when `name` is not one of them. The file can change before
    /// the call runs; compare [`Preview::before`] with a fresh preview.
    pub fn preview(&self, name: &str, arguments: &str) -> Option<Result<Preview, Failure>> {
        if ![EDIT, WRITE].contains(&name) {
            return None;
        }
        Some(Arguments::parse(arguments).and_then(|arguments| {
            let path = arguments.text("path")?;
            let plan = match name {
                EDIT => self.plan_edit(
                    path,
                    arguments.text("old_text")?,
                    arguments.text("new_text")?,
                )?,
                _ => self.plan_write(path, arguments.text("content")?)?,
            };
            Ok(Preview {
                added: plan.diff.added,
                removed: plan.diff.removed,
                diff: plan.diff.text,
                before: plan.target.current.map(|current| current.digest),
            })
        }))
    }
}

/// A change worked out and checked, not yet written.
struct Plan {
    target: ledger::Target,
    bytes: Vec<u8>,
    diff: diff::Diff,
}

/// The change an edit or write call would make. See [`Files::preview`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Preview {
    pub added: usize,
    pub removed: usize,
    /// A unified diff of the one region that changes, with three lines of
    /// context, or empty when nothing changes. A new file is all added.
    pub diff: String,
    /// The hash of the file's content the change was worked out from, or
    /// `None` when the file does not exist.
    pub before: Option<Digest>,
}

fn decode<'a>(shown: &str, bytes: &'a [u8]) -> Result<(bool, &'a str), Failure> {
    text::decode(bytes).map_err(|reason| {
        fail(
            Class::Binary,
            format!("{shown} {reason}, so file tools do not change it"),
        )
    })
}

fn not_found(shown: &str, body: &str, old: &str) -> Failure {
    let mut message = format!("old_text does not occur in {shown}");
    match text::closest(body, old) {
        Some((first, last, quote)) => {
            let range = if first == last {
                format!("line {first}")
            } else {
                format!("lines {first}-{last}")
            };
            message.push_str(&format!(
                ". The closest current text, {range}:\n{}",
                text::cut(&quote, QUOTE_BYTES)
            ));
        }
        None => message.push_str("; nothing in the file is close to it. Read the file again"),
    }
    fail(Class::NotFound, message)
}

fn summary(done: &str, shown: &str, diff: &diff::Diff) -> String {
    if diff.added + diff.removed == 0 {
        return format!("{done} {shown}: no lines changed.");
    }
    format!(
        "{done} {shown}: +{} -{}, first changed line {}.\n{}",
        diff.added, diff.removed, diff.first, diff.text
    )
}

/// The arguments of one call, already checked against the declaration.
struct Arguments(Map<String, Value>);

impl Arguments {
    fn parse(arguments: &str) -> Result<Arguments, Failure> {
        match serde_json::from_str(arguments) {
            Ok(Value::Object(map)) => Ok(Arguments(map)),
            _ => Err(fail(Class::Invalid, "the arguments must be a JSON object")),
        }
    }

    fn text(&self, name: &str) -> Result<&str, Failure> {
        self.0
            .get(name)
            .and_then(Value::as_str)
            .ok_or_else(|| fail(Class::Invalid, format!("{name} must be a string")))
    }

    /// A whole number of at least 0, if given.
    fn count(&self, name: &str) -> Result<Option<usize>, Failure> {
        let Some(value) = self.0.get(name) else {
            return Ok(None);
        };
        let number = value.as_u64().or_else(|| {
            value
                .as_f64()
                .filter(|number| *number >= 0.0 && number.fract() == 0.0)
                .map(|number| number as u64)
        });
        number
            .map(|number| Some(usize::try_from(number).unwrap_or(usize::MAX)))
            .ok_or_else(|| fail(Class::Invalid, format!("{name} must be a whole number")))
    }
}

#[cfg(test)]
mod tests;
