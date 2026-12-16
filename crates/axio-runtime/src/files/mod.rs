//! Built-in file tools: read a file by line range, replace exact
//! text, write a whole file, find files by glob and search their contents.
//!
//! [`Files`] holds a working directory and the change ledger. Every change
//! goes through the ledger: it applies only while the file still has the
//! content the model last read or wrote, it is written to a temporary file
//! in the same folder and renamed into place, and the SHA-256 of the
//! content before and after is recorded. A refused change leaves the file
//! and its folder as they were.
//!
//! A search runs on [`walk`], the bounded walk that skips what Git
//! ignores, in this process, and leaves out what the host's deny rules
//! withhold ([`Withheld`]).

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use axio_core::permission::Rules;
use axio_core::{Batch, Effect, Stop, Tool};
use serde_json::{Map, Value, json};

use crate::Cancel;

mod diff;
mod edit;
mod find;
mod glob;
mod ignore;
mod ledger;
pub mod mention;
pub(crate) mod search;
mod snapshot;
pub(crate) mod text;
mod undo;
pub mod walk;
mod withheld;

pub use diff::{LineEnding, ReviewDiff};
pub use ledger::digest;
use ledger::{Ledger, fail};
pub use snapshot::{CommandDiff, Snapshot};
use text::Ending;
pub use undo::{
    ResumeSummary, UndoChoice, UndoItem, UndoOutcome, UndoPlan, UndoStatus, apply_undo,
    conflict_diff, inspect_undo, summarize_resume,
};
pub use withheld::{Withheld, rule_path};

/// The tool names, as the model calls them.
pub const READ: &str = "read_file";
pub const EDIT: &str = "edit_file";
pub const WRITE: &str = "write_file";
pub const FIND: &str = "find_files";
pub const SEARCH: &str = "search_files";

/// The largest file the tools read or change, and the largest content a
/// write accepts. Files are held whole while a tool runs.
pub const FILE_LIMIT: usize = 8 << 20;
/// The most lines one read returns.
pub const READ_LINES: usize = 2000;
/// The most bytes of numbered lines one read returns.
pub const READ_BYTES: usize = 64 << 10;
/// The most paths one search lists. It also lists at most [`READ_BYTES`].
pub const FIND_PATHS: usize = 500;
/// The most items one content search lists unless asked for more, up to
/// [`FIND_PATHS`]: matching lines, or files.
pub const SEARCH_LINES: usize = 100;
/// The most lines of context a content search shows on each side of a
/// match.
pub const SEARCH_CONTEXT: usize = 10;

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

/// A file change that succeeded, carrying the exact bytes before and after
/// the write so the host can store them durably for `/undo` and diffs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Applied {
    pub path: PathBuf,
    /// `None` when the file was created.
    pub before: Option<Digest>,
    pub after: Digest,
    /// Exact bytes of the file before the change, or `None` when created.
    pub prior: Option<Vec<u8>>,
    /// Exact bytes written to the file.
    pub written: Vec<u8>,
}

/// A file call that succeeded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Done {
    /// What the model is told.
    pub output: String,
    /// What the ledger now holds for the file the call read or changed. A
    /// search reads no file, so it has none.
    pub seen: Option<Seen>,
    /// What a search found.
    pub found: Option<Found>,
    /// The change applied by `edit_file` or `write_file`, if any.
    pub change: Option<Applied>,
}

/// What a search found, for a host to summarise.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Found {
    /// The files that matched, counted until the walk ended.
    pub matched: usize,
    /// How many items the result lists: paths, or for a content search
    /// lines, or files when it lists only files or counts.
    pub listed: usize,
    /// For a content search, the matching lines in all, unless it listed
    /// only files; `None` for a search by name.
    pub lines: Option<usize>,
    /// Why the walk ended early, if it did; then more files may match.
    pub stopped: Option<walk::Stopped>,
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
                "Edit a previously read file atomically. Give old_text and new_text or an array of 1–100 edits. Each old_text must match once unless replace_all is true. All matches refer to the original file and must not overlap. Give complete text without omission placeholders.".to_string(),
                json!({
                    "path": path,
                    "old_text": {"type":"string"},
                    "new_text": {"type":"string"},
                    "replace_all": {"type":"boolean"},
                    "edits":{"type":"array","items":{"type":"object","properties":{
                       "old_text":{"type":"string"},"new_text":{"type":"string"},"replace_all":{"type":"boolean"}
                    },"required":["old_text","new_text"],"additionalProperties":false}}
                }),
                &["path"],
                Effect::Mutating,
            ).require_one_of(&[&["old_text","new_text"], &["edits"]]),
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
            declare(
                FIND,
                format!(
                    "Find files whose paths match a glob, without running a command. The \
                     pattern matches paths below `path` (default the working directory): `*` \
                     and `?` stay within one name, `**` spans folders, `[a-z]` is one \
                     character from a set and `{{a,b}}` either choice. Use / between folders, \
                     as in src/**/*.rs. Hidden files are included; what .gitignore or \
                     .git/info/exclude ignores is skipped, but a folder named in `path` is \
                     searched even when ignored. Lists paths from the working directory in \
                     name order, at most `limit` (default and maximum {FIND_PATHS}), and says \
                     how many matched."
                ),
                json!({
                    "pattern": { "type": "string", "description": "The glob, such as **/*.rs or src/*.{ts,tsx}." },
                    "path": { "type": "string", "description": "The folder to search, relative to the working directory or absolute." },
                    "limit": { "type": "integer", "description": "The most paths to list." },
                    "count_only": { "type": "boolean", "description": "Return only how many files match." },
                }),
                &["pattern"],
                Effect::ReadOnly,
            ),
            declare(
                SEARCH,
                format!(
                    "Search the lines of files for a regular expression, or with literal true \
                     for text as written, without running a command. Searches the files below \
                     `path` (default the working directory), or the one file it names; `glob` \
                     keeps only the files whose paths below it match, as in {FIND}. Hidden \
                     files are searched; what .gitignore or .git/info/exclude ignores is \
                     skipped, but a folder named in `path` is searched even when ignored. \
                     Files with a NUL byte in their first 8 KiB are binary, and they and files \
                     over {} MiB are skipped and counted. Text that is not valid UTF-8 is \
                     searched with invalid bytes read as U+FFFD. Each line is matched on \
                     its own, without its line ending. Regular expressions use Rust regex \
                     syntax without Unicode support: \\w, \\d, \\s, \\b and classes such \
                     as [[:alpha:]] are ASCII only, \\p{{..}} classes are not supported, and \
                     there are no look-arounds or backreferences. ignore_case folds ASCII \
                     letters only. Lists each file with matches by its path from the working \
                     directory, then its matching lines as N:line, with up to `context` lines \
                     (at most {SEARCH_CONTEXT}) around each as N-line and -- between separate \
                     groups; a long line is cut around its match. files_only lists only the \
                     files and count_only each file's number of matching lines. Lists at most \
                     `limit` lines, or files (default {SEARCH_LINES}, at most {FIND_PATHS}), \
                     and {} KiB, starting after the first `offset`, and says how many matched \
                     in all.",
                    FILE_LIMIT >> 20,
                    READ_BYTES >> 10
                ),
                json!({
                    "pattern": { "type": "string", "description": "The regular expression, or the text when literal is true." },
                    "literal": { "type": "boolean", "description": "Search for the pattern as written, not as a regular expression." },
                    "ignore_case": { "type": "boolean", "description": "Match ASCII letters in either case." },
                    "path": { "type": "string", "description": "The folder or file to search, relative to the working directory or absolute." },
                    "glob": { "type": "string", "description": "Search only files whose paths below path match this glob, such as **/*.rs." },
                    "context": { "type": "integer", "description": "Lines to show before and after each matching line." },
                    "files_only": { "type": "boolean", "description": "List only the files with a matching line." },
                    "count_only": { "type": "boolean", "description": "List each file's number of matching lines." },
                    "limit": { "type": "integer", "description": "The most lines, or files, to list." },
                    "offset": { "type": "integer", "description": "How many lines, or files, to skip, to continue an earlier search." },
                }),
                &["pattern"],
                Effect::ReadOnly,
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

    /// Removes `path` from what the model last saw (e.g. after `/undo`
    /// restores or removes the file).
    pub fn forget(&mut self, path: &Path) {
        self.ledger.forget(path);
    }

    /// Canonical paths currently tracked in the read/write ledger.
    pub fn seen_paths(&self) -> Vec<PathBuf> {
        self.ledger.seen_paths()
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

    /// The folder a search's `path` argument names, resolved through
    /// links, so an approval check can judge it. It must be a folder inside
    /// the working directory and outside version-control internals; empty
    /// names the working directory.
    pub fn folder(&self, argument: &str) -> Result<PathBuf, Failure> {
        walk::resolve(&self.root, argument)
    }

    /// The folder or file a content search's `path` argument names,
    /// resolved through links, so an approval check can judge it. It must
    /// be inside the working directory and outside version-control
    /// internals; empty names the working directory.
    pub fn searched(&self, argument: &str) -> Result<PathBuf, Failure> {
        search::reach(&self.root, argument)
    }

    /// Runs one call. `None` when `name` is not a file tool. A search
    /// stops early when `cancel` is cancelled, and leaves out the paths
    /// that the deny rules among `rules` withhold; a content search also
    /// leaves unread the files whose read a `read_file` ask rule guards.
    /// Other calls finish, and the host checks them against its rules
    /// before it runs them.
    pub fn call(
        &mut self,
        name: &str,
        arguments: &str,
        cancel: &Cancel,
        rules: &Rules,
    ) -> Option<Result<Done, Failure>> {
        if ![READ, EDIT, WRITE, FIND, SEARCH].contains(&name) {
            return None;
        }
        Some(Arguments::parse(arguments).and_then(|arguments| {
            if name == FIND {
                return find::find(&self.root, &arguments, cancel, rules);
            }
            if name == SEARCH {
                return search::search(&self.root, &arguments, cancel, rules);
            }
            let path = arguments.text("path")?;
            match name {
                READ => self.read(path, arguments.count("offset")?, arguments.count("limit")?),
                EDIT => self.edit(path, &arguments),
                _ => self.write(path, arguments.text("content")?),
            }
        }))
    }

    /// An executor for [`axio_core::Turn::run_steps`]: runs each call of the
    /// batch in order, without approval rules, and reports it. A call to
    /// another tool fails, and stopping the turn stops a search.
    pub fn execute(&mut self, batch: &mut Batch<'_>) -> Result<(), Stop> {
        let cancel = Cancel::new();
        let _stop = batch.stop_token().register({
            let cancel = cancel.clone();
            move || cancel.cancel()
        })?;
        for index in 0..batch.calls().len() {
            batch.check()?;
            let call = batch.calls()[index];
            let result = match self.call(call.name, call.arguments, &cancel, &Rules::default()) {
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
                seen: Some(self.ledger.saw(&path, ledger::digest(&bytes))),
                found: None,
                change: None,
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
            seen: Some(self.ledger.saw(&path, ledger::digest(&bytes))),
            found: None,
            change: None,
        })
    }

    fn edit(&mut self, shown: &str, arguments: &Arguments) -> Result<Done, Failure> {
        let plan = self.plan_edit(shown, arguments)?;
        let (seen, applied) = self.ledger.replace(shown, plan.target, plan.bytes)?;
        Ok(Done {
            output: summary("Edited", shown, &plan.diff),
            seen: Some(seen),
            found: None,
            change: Some(applied),
        })
    }

    /// The change an edit would make, checked as the edit checks it.
    fn plan_edit(&self, shown: &str, arguments: &Arguments) -> Result<Plan, Failure> {
        let edits = edit::parse(arguments)?;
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
        let after = edit::apply(shown, body, &edits)?;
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
        let (seen, applied) = self.ledger.replace(shown, plan.target, plan.bytes)?;
        let output = if created {
            format!(
                "Created {shown}: {} lines, {bytes} bytes.",
                text::lines(content).count(),
            )
        } else if plan.diff.text.is_empty() {
            summary("Wrote", shown, &plan.diff)
        } else {
            format!(
                "{}\n{}",
                summary("Wrote", shown, &plan.diff),
                plan.diff.text
            )
        };
        Ok(Done {
            output,
            seen: Some(seen),
            found: None,
            change: Some(applied),
        })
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
        self.preview_inner(name, arguments, false)
            .map(|result| result.map(|(preview, _)| preview))
    }

    /// Include the complete hunk from the same snapshot with original line endings.
    pub fn review_preview(
        &self,
        name: &str,
        arguments: &str,
    ) -> Option<Result<(Preview, Option<ReviewDiff>), Failure>> {
        self.preview_inner(name, arguments, true)
    }

    fn preview_inner(
        &self,
        name: &str,
        arguments: &str,
        review: bool,
    ) -> Option<Result<(Preview, Option<ReviewDiff>), Failure>> {
        if ![EDIT, WRITE].contains(&name) {
            return None;
        }
        Some(Arguments::parse(arguments).and_then(|arguments| {
            let path = arguments.text("path")?;
            let plan = match name {
                EDIT => self.plan_edit(path, &arguments)?,
                _ => self.plan_write(path, arguments.text("content")?)?,
            };
            let full = if review && plan.diff.added + plan.diff.removed > diff::SHOWN {
                let (before, after) = match &plan.target.current {
                    Some(current) => (
                        decode(path, &current.bytes)?.1,
                        decode(path, &plan.bytes)?.1,
                    ),
                    None => ("", arguments.text("content")?),
                };
                let full = diff::render(path, before, after, usize::MAX);
                Some(ReviewDiff {
                    text: full.text,
                    endings: full.endings,
                })
            } else if review && !plan.diff.text.is_empty() {
                Some(ReviewDiff {
                    text: plan.diff.text.clone(),
                    endings: plan.diff.endings,
                })
            } else {
                None
            };
            Ok((
                Preview {
                    added: plan.diff.added,
                    removed: plan.diff.removed,
                    diff: plan.diff.text,
                    before: plan.target.current.map(|current| current.digest),
                },
                full,
            ))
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
        "{done} {shown}: +{} -{}, first changed line {}.",
        diff.added, diff.removed, diff.first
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

    /// A string, if given.
    fn optional(&self, name: &str) -> Result<Option<&str>, Failure> {
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(_) => self.text(name).map(Some),
        }
    }

    /// A boolean, if given.
    fn flag(&self, name: &str) -> Result<Option<bool>, Failure> {
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => value
                .as_bool()
                .map(Some)
                .ok_or_else(|| fail(Class::Invalid, format!("{name} must be true or false"))),
        }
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
