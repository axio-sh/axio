//! `search_files`: the lines of the files below a folder, or of one file,
//! that match a regular expression or literal text, found by a
//! [walk](super::walk) in this process.
//!
//! - **Files.** The walk's rules apply: ignored paths are skipped, hidden
//!   files are searched and every path stays inside the working
//!   directory. A file named in `path` is searched even when ignored. A
//!   file whose first 8 KiB hold a NUL byte is binary, and it and any file
//!   over [`FILE_LIMIT`] are skipped and counted. Text that is not valid
//!   UTF-8 is searched with each invalid sequence read as U+FFFD, and the
//!   result says so, since `read_file` refuses such a file.
//! - **Rules.** A file that a `read_file` or `search_files` deny rule
//!   [withholds](Withheld) is never read, listed or counted as a match;
//!   a `find_files` deny rule does not apply. The result says only how
//!   many files and folders were withheld. A file whose read a `read_file`
//!   ask rule guards is not read either, since its lines are its
//!   content, and the result counts it.
//! - **Results.** Matching lines, the files that hold them or each file's
//!   count, in walk order, so `offset` continues an earlier search. At
//!   most `limit` items and [`READ_BYTES`] are listed, and the result says
//!   how many matched in all. A long line is cut around its match.

use std::borrow::Cow;
use std::fs;
use std::io::Read;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axio_core::permission::Rules;

use super::find::compile;
use super::glob::Glob;
use super::ledger::{self, fail};
use super::walk::{self, Ended, File, Limits, Stopped, Walk};
use super::{
    Arguments, Class, Done, FILE_LIMIT, FIND_PATHS, Failure, Found, READ_BYTES, SEARCH_CONTEXT,
    SEARCH_LINES, Withheld, text,
};
use crate::Cancel;

pub(crate) mod matcher;

use matcher::{Line, Matcher, Scan};

/// How much of a file's start is checked for a NUL byte.
const SNIFF_BYTES: usize = 8 << 10;
/// Longest line shown whole; a longer one is cut around its match.
const LINE_BYTES: usize = 500;
const BOM: &[u8] = b"\xef\xbb\xbf";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    /// Matching lines, with context.
    Lines,
    /// The files that hold a match.
    Files,
    /// Each file's number of matching lines.
    Counts,
}

pub(super) fn search(
    root: &Path,
    arguments: &Arguments,
    cancel: &Cancel,
    rules: &Rules,
) -> Result<Done, Failure> {
    let pattern = arguments.text("pattern")?;
    let literal = arguments.flag("literal")?.unwrap_or(false);
    let ignore_case = arguments.flag("ignore_case")?.unwrap_or(false);
    let mode = match (
        arguments.flag("files_only")?.unwrap_or(false),
        arguments.flag("count_only")?.unwrap_or(false),
    ) {
        (false, false) => Mode::Lines,
        (true, false) => Mode::Files,
        (false, true) => Mode::Counts,
        (true, true) => {
            return Err(fail(
                Class::Invalid,
                "files_only and count_only cannot both be true",
            ));
        }
    };
    let context = arguments.count("context")?.unwrap_or(0);
    if context > SEARCH_CONTEXT {
        return Err(fail(
            Class::Invalid,
            format!("context is at most {SEARCH_CONTEXT} lines"),
        ));
    }
    let limit = arguments
        .count("limit")?
        .unwrap_or(SEARCH_LINES)
        .min(FIND_PATHS);
    if limit == 0 {
        return Err(fail(Class::Invalid, "limit counts from 1"));
    }
    let offset = arguments.count("offset")?.unwrap_or(0);
    let glob = match arguments.optional("glob")? {
        Some(glob) => Some(compile(glob, "glob", "search_files searches files")?),
        None => None,
    };
    let matcher = Matcher::new(pattern, literal, ignore_case)
        .map_err(|reason| fail(Class::Invalid, reason))?;
    let argument = arguments.optional("path")?.unwrap_or("");
    let named = named(root, argument)?;
    let walk = match named {
        Some(_) => None,
        None => Some(Walk::new(root, argument, Limits::SEARCH)?),
    };
    let withheld = Withheld::new(rules, root, super::SEARCH);
    let mut search = Search {
        matcher,
        mode,
        context,
        limit,
        offset,
        cancel,
        withheld: &withheld,
        glob: glob.as_ref(),
        listed: String::new(),
        shown: 0,
        full: false,
        lines: 0,
        files: 0,
        counts: Counts::default(),
        cancelled: false,
        buffer: Vec::new(),
        folded: String::new(),
        hits: Vec::new(),
    };
    let mut withheld_folders = 0;
    let (scope, ended) = match (&named, &walk) {
        (Some(file), _) => {
            let file = File::named(&file.path, &file.full, file.link, file.exact);
            let _ = search.file(&file);
            (file.path().to_owned(), finished())
        }
        (None, Some(walk)) if withheld.folder(walk.folder()) => {
            withheld_folders = 1;
            (walk.folder().to_owned(), finished())
        }
        (None, Some(walk)) => {
            let ended = walk.run(
                cancel,
                |folder| {
                    if let Some(glob) = &glob
                        && !glob.may_hold(folder.within().split('/').map(str::as_bytes))
                    {
                        return false;
                    }
                    if withheld.folder(folder.path()) {
                        withheld_folders += 1;
                        return false;
                    }
                    true
                },
                |file| search.file(file),
            );
            (walk.folder().to_owned(), ended)
        }
        (None, None) => unreachable!("a search covers a file or a folder"),
    };
    search.counts.withheld_folders = withheld_folders;
    // A scan that saw the cancellation stops the walk as its visitor.
    let stopped = match search.cancelled {
        true => Some(Stopped::Cancelled),
        false => ended.stopped,
    };
    Ok(search.finish(pattern, literal, &scope, stopped, ended.unreadable))
}

/// How a walk ends when there is none.
fn finished() -> Ended {
    Ended {
        stopped: None,
        entries: 0,
        unreadable: 0,
        elapsed: Duration::ZERO,
    }
}

/// The folder or file a search's `path` argument reaches, resolved
/// through links, so an approval check can judge it.
pub(super) fn reach(root: &Path, argument: &str) -> Result<PathBuf, Failure> {
    match named(root, argument)? {
        Some(file) => Ok(fs::canonicalize(&file.full).unwrap_or(file.full)),
        None => walk::resolve(root, argument),
    }
}

/// A file named in `path`.
struct Named {
    /// From the working directory, with `/` between names.
    path: String,
    full: PathBuf,
    link: bool,
    exact: bool,
}

/// The file `argument` names, checked as the walk checks the files it
/// finds, or `None` when it names a folder or nothing, which the walk
/// then judges.
fn named(root: &Path, argument: &str) -> Result<Option<Named>, Failure> {
    if argument.is_empty() || !fs::metadata(root.join(argument)).is_ok_and(|meta| meta.is_file()) {
        return Ok(None);
    }
    let full = ledger::resolve(root, argument)?;
    let outside = || {
        fail(
            Class::Invalid,
            format!("{argument} is outside the working directory, and searches stay inside it"),
        )
    };
    let inside = full.strip_prefix(root).map_err(|_| outside())?;
    if walk::protected(inside) {
        return Err(fail(
            Class::Protected,
            format!("{argument} is inside version-control internals, which searches skip"),
        ));
    }
    let link = fs::symlink_metadata(&full).is_ok_and(|meta| meta.is_symlink());
    if link && !walk::reaches_file(root, &full) {
        return Err(outside());
    }
    let names: Vec<_> = inside.iter().collect();
    Ok(Some(Named {
        path: names
            .iter()
            .map(|name| name.to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
        exact: names.iter().all(|name| name.to_str().is_some()),
        full,
        link,
    }))
}

/// What a search counted besides its matches.
#[derive(Default)]
struct Counts {
    withheld_files: usize,
    withheld_folders: usize,
    /// Files not read because reading them needs approval.
    guarded: usize,
    binary: usize,
    large: usize,
    unreadable: usize,
    /// Files with a match whose text is not valid UTF-8.
    invalid: usize,
    /// Whether a listed path is not exact.
    inexact: bool,
}

struct Search<'s> {
    matcher: Matcher,
    mode: Mode,
    context: usize,
    limit: usize,
    offset: usize,
    cancel: &'s Cancel,
    withheld: &'s Withheld<'s>,
    glob: Option<&'s Glob>,
    listed: String,
    /// Items listed: lines, or files with `files_only` or `count_only`.
    shown: usize,
    /// Whether the listing is full, though counting goes on.
    full: bool,
    /// Matching lines in all; with `files_only`, at least one per file.
    lines: usize,
    /// Files with a match.
    files: usize,
    counts: Counts,
    /// Whether a scan ended because the search was cancelled.
    cancelled: bool,
    buffer: Vec<u8>,
    folded: String,
    hits: Vec<Line>,
}

/// What loading a file found.
enum Load {
    Text,
    Binary,
    Large,
    Unreadable,
}

impl Search<'_> {
    fn file(&mut self, file: &File<'_>) -> ControlFlow<()> {
        if let Some(glob) = self.glob
            && !glob.matches(file.within().split('/').map(str::as_bytes))
        {
            return ControlFlow::Continue(());
        }
        if self.withheld.file(file) {
            self.counts.withheld_files += 1;
            return ControlFlow::Continue(());
        }
        if self.withheld.guarded(file) {
            self.counts.guarded += 1;
            return ControlFlow::Continue(());
        }
        let mut buffer = std::mem::take(&mut self.buffer);
        let flow = match load(file.full(), &mut buffer) {
            Load::Text => self.text(file, &buffer),
            Load::Binary => {
                self.counts.binary += 1;
                ControlFlow::Continue(())
            }
            Load::Large => {
                self.counts.large += 1;
                ControlFlow::Continue(())
            }
            Load::Unreadable => {
                self.counts.unreadable += 1;
                ControlFlow::Continue(())
            }
        };
        self.buffer = buffer;
        flow
    }

    fn text(&mut self, file: &File<'_>, bytes: &[u8]) -> ControlFlow<()> {
        let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
        let (text, valid) = match std::str::from_utf8(bytes) {
            Ok(text) => (Cow::Borrowed(text), true),
            Err(_) => (String::from_utf8_lossy(bytes), false),
        };
        // Only the lines that may be listed are kept, with the one before
        // and the one after them, which bound their context; of the rest,
        // only the count.
        let (skip, keep) = match self.mode {
            Mode::Lines if !self.full => {
                let first = self.offset.saturating_sub(self.lines);
                let skip = first.saturating_sub(1);
                (skip, first - skip + self.limit - self.shown + 1)
            }
            _ => (0, 0),
        };
        let mut hits = std::mem::take(&mut self.hits);
        let mut folded = std::mem::take(&mut self.folded);
        hits.clear();
        let mut count = 0;
        let files_only = self.mode == Mode::Files;
        let cancel = self.cancel;
        let scan = self
            .matcher
            .scan(&text, &mut folded, &mut || cancel.is_cancelled(), |line| {
                count += 1;
                if count > skip && hits.len() < keep {
                    hits.push(line);
                }
                match files_only {
                    true => ControlFlow::Break(()),
                    false => ControlFlow::Continue(()),
                }
            });
        self.folded = folded;
        let flow = if scan == Scan::Cancelled {
            self.cancelled = true;
            ControlFlow::Break(())
        } else {
            if count > 0 {
                self.matched(file, &text, (skip, &hits), count, valid);
            }
            ControlFlow::Continue(())
        };
        self.hits = hits;
        flow
    }

    /// Counts and lists the matches of one file. `hits` are the ones kept,
    /// after the number of earlier ones that were not.
    fn matched(
        &mut self,
        file: &File<'_>,
        text: &str,
        hits: (usize, &[Line]),
        count: usize,
        valid: bool,
    ) {
        self.files += 1;
        if !valid {
            self.counts.invalid += 1;
        }
        let listed = self.shown;
        match self.mode {
            Mode::Lines => self.list_lines(file.path(), text, hits),
            Mode::Files => self.list(self.files - 1, &format!("{}\n", file.path())),
            Mode::Counts => self.list(self.files - 1, &format!("{}:{count}\n", file.path())),
        }
        if self.shown > listed {
            self.counts.inexact |= !file.is_exact();
        }
        self.lines += count;
    }

    /// Lists one file or count, the `index`th from 0, unless it comes
    /// before the offset or the listing is full.
    fn list(&mut self, index: usize, entry: &str) {
        if index < self.offset || self.full {
            return;
        }
        if self.shown == self.limit || self.listed.len() + entry.len() > READ_BYTES {
            self.full = true;
            return;
        }
        self.listed.push_str(entry);
        self.shown += 1;
    }

    /// Lists a file's matching lines, under its path, each with the
    /// context lines around it that hold no other match. With context,
    /// `--` separates lines that do not follow one another.
    fn list_lines(&mut self, path: &str, text: &str, (skipped, hits): (usize, &[Line])) {
        // The last line number written for this file.
        let mut written: Option<usize> = None;
        for (index, hit) in hits.iter().enumerate() {
            if self.lines + skipped + index < self.offset {
                continue;
            }
            if self.full {
                return;
            }
            if self.shown == self.limit {
                self.full = true;
                return;
            }
            let previous = index.checked_sub(1).map(|index| hits[index].number);
            let floor = previous.max(written).map_or(1, |line| line + 1);
            let first = hit.number.saturating_sub(self.context).max(floor);
            let next = hits.get(index + 1).map(|next| next.number);
            let mut entry = String::new();
            match written {
                None => {
                    entry.push_str(path);
                    entry.push('\n');
                }
                Some(written) if self.context > 0 && first > written + 1 => {
                    entry.push_str("--\n");
                }
                Some(_) => {}
            }
            for (number, line) in before(text, hit, hit.number - first) {
                push_line(&mut entry, number, '-', line, None);
            }
            let found = hit.found.start - hit.start..hit.found.end - hit.start;
            push_line(
                &mut entry,
                hit.number,
                ':',
                &text[hit.start..hit.end],
                Some(found),
            );
            let mut last = hit.number;
            let room = match next {
                Some(next) => self.context.min(next - hit.number - 1),
                None => self.context,
            };
            for (number, line) in after(text, hit, room) {
                push_line(&mut entry, number, '-', line, None);
                last = number;
            }
            if self.listed.len() + entry.len() > READ_BYTES {
                self.full = true;
                return;
            }
            self.listed.push_str(&entry);
            self.shown += 1;
            written = Some(last);
        }
    }

    fn finish(
        self,
        pattern: &str,
        literal: bool,
        folder: &str,
        stopped: Option<Stopped>,
        unreadable_folders: usize,
    ) -> Done {
        let Search {
            mode,
            limit,
            offset,
            listed,
            shown,
            lines,
            files,
            counts,
            ..
        } = self;
        let scope = match folder {
            "" => String::new(),
            folder => format!(" in {folder}"),
        };
        let finished = if stopped.is_some() {
            " before the search stopped"
        } else {
            ""
        };
        let matched = format!("{pattern}{scope}{finished}");
        let (noun, total) = match mode {
            Mode::Lines => (("line", "lines"), lines),
            Mode::Files | Mode::Counts => (("file", "files"), files),
        };
        let all = match mode {
            Mode::Lines => format!(
                "the {} in {} that match {matched}",
                plural(lines, "line", "lines"),
                plural(files, "file", "files")
            ),
            Mode::Files => format!(
                "the {} with lines that match {matched}",
                plural(files, "file", "files")
            ),
            Mode::Counts => format!(
                "the {} with the {} that match {matched}",
                plural(files, "file", "files"),
                plural(lines, "line", "lines")
            ),
        };
        let mut notes = Vec::new();
        if total == 0 {
            notes.push(format!("No lines match {matched}."));
        } else if offset == 0 && shown == total {
            notes.push(match mode {
                Mode::Lines | Mode::Counts => format!(
                    "{} in {} {} {matched}.",
                    plural(lines, "line", "lines"),
                    plural(files, "file", "files"),
                    if lines == 1 { "matches" } else { "match" }
                ),
                Mode::Files => format!(
                    "{} {} lines that match {matched}.",
                    plural(files, "file", "files"),
                    if files == 1 { "has" } else { "have" }
                ),
            });
        } else if offset >= total {
            notes.push(format!(
                "Offset {offset} is past the end of {all}; nothing is listed."
            ));
        } else {
            // The items listed, counted from 1.
            let first = offset + 1;
            let last = offset + shown;
            let range = match shown {
                0 => format!("no {}", noun.1),
                1 => format!("{} {first}", noun.0),
                _ => format!("{} {first}-{last}", noun.1),
            };
            if last == total {
                notes.push(format!("Listed {range} of {all}, the last of them."));
            } else {
                let rest = total - last;
                let wider = if shown == limit && limit < FIND_PATHS {
                    format!(", raise limit (at most {FIND_PATHS})")
                } else {
                    String::new()
                };
                notes.push(format!(
                    "Listed {range} of {all}; {rest} more {} not listed. To see {}, call again \
                     with offset {last}{wider} or narrow the pattern, path or glob.",
                    if rest == 1 { "is" } else { "are" },
                    them(rest)
                ));
            }
        }
        if counts.withheld_files + counts.withheld_folders > 0 {
            let mut parts = Vec::new();
            if counts.withheld_files > 0 {
                parts.push(plural(counts.withheld_files, "file", "files"));
            }
            if counts.withheld_folders > 0 {
                parts.push(plural(counts.withheld_folders, "folder", "folders"));
            }
            notes.push(format!(
                "{} withheld by deny rules {} not searched.",
                parts.join(" and "),
                if counts.withheld_files + counts.withheld_folders == 1 {
                    "was"
                } else {
                    "were"
                }
            ));
        }
        if counts.guarded > 0 {
            notes.push(format!(
                "{} not searched, since reading {} needs approval; read {} with read_file.",
                were(counts.guarded),
                them(counts.guarded),
                them(counts.guarded)
            ));
        }
        if counts.binary > 0 {
            notes.push(format!(
                "{} skipped.",
                were(counts.binary).replacen("file", "binary file", 1)
            ));
        }
        if counts.large > 0 {
            notes.push(format!(
                "{} over {} MiB {} skipped.",
                plural(counts.large, "file", "files"),
                FILE_LIMIT >> 20,
                if counts.large == 1 { "was" } else { "were" }
            ));
        }
        if counts.invalid > 0 {
            notes.push(format!(
                "{} with matches {} not valid UTF-8: invalid bytes show as \u{fffd}, and \
                 read_file cannot open {}.",
                plural(counts.invalid, "file", "files"),
                if counts.invalid == 1 { "is" } else { "are" },
                them(counts.invalid)
            ));
        }
        match stopped {
            Some(Stopped::Entries) => notes.push(format!(
                "The search stopped at its limit of {} entries, so more lines may match; search \
                 a narrower path.",
                Limits::SEARCH.entries
            )),
            Some(Stopped::Time) => notes.push(format!(
                "The search stopped at its limit of {} s, so more lines may match; search a \
                 narrower path.",
                Limits::SEARCH.time.as_secs()
            )),
            Some(Stopped::Cancelled | Stopped::Visitor) => {
                notes.push("The search was stopped, so more lines may match.".into());
            }
            None => {}
        }
        if total == 0 && stopped.is_none() {
            notes.push(
                "Ignored paths are skipped; name an ignored folder in path to search it.".into(),
            );
            if !literal && pattern.contains(|c: char| "\\.+*?()|[]{}^$".contains(c)) {
                notes.push(
                    "The pattern is a regular expression; set literal to true to search for \
                     it as written."
                        .into(),
                );
            }
        }
        if unreadable_folders > 0 {
            let folders = plural(unreadable_folders, "folder", "folders");
            notes.push(format!("{folders} could not be read."));
        }
        if counts.unreadable > 0 {
            let files = plural(counts.unreadable, "file", "files");
            notes.push(format!("{files} could not be read."));
        }
        if counts.inexact {
            notes.push(
                "Paths with \u{fffd} have names that are not valid UTF-8, so file tools cannot \
                 open them by these paths."
                    .into(),
            );
        }
        Done {
            output: format!("{listed}[{}]", notes.join(" ")),
            seen: None,
            found: Some(Found {
                matched: files,
                listed: shown,
                lines: (mode != Mode::Files).then_some(lines),
                stopped,
            }),
            change: None,
        }
    }
}

/// Reads a file into `buffer`, checking its start for a NUL byte before
/// reading the rest.
fn load(path: &Path, buffer: &mut Vec<u8>) -> Load {
    buffer.clear();
    let Ok(file) = fs::File::open(path) else {
        return Load::Unreadable;
    };
    let mut file = file.take(SNIFF_BYTES as u64);
    if file.read_to_end(buffer).is_err() {
        return Load::Unreadable;
    }
    if buffer.contains(&0) {
        return Load::Binary;
    }
    if buffer.len() < SNIFF_BYTES {
        return Load::Text;
    }
    let mut file = file
        .into_inner()
        .take((FILE_LIMIT + 1 - SNIFF_BYTES) as u64);
    if file.read_to_end(buffer).is_err() {
        return Load::Unreadable;
    }
    if buffer.len() > FILE_LIMIT {
        return Load::Large;
    }
    Load::Text
}

/// The `count` lines before a hit's line, first to last, with their
/// numbers.
fn before<'t>(text: &'t str, hit: &Line, count: usize) -> Vec<(usize, &'t str)> {
    let bytes = text.as_bytes();
    let mut lines = Vec::with_capacity(count);
    let mut start = hit.start;
    for number in (hit.number - count..hit.number).rev() {
        // `start` follows a line ending, since an earlier line exists.
        let end = start - 1;
        start = bytes[..end]
            .iter()
            .rposition(|&byte| byte == b'\n')
            .map_or(0, |newline| newline + 1);
        lines.push((number, text::strip_ending(&text[start..end])));
    }
    lines.reverse();
    lines
}

/// Up to `count` lines after a hit's line, with their numbers.
fn after<'t>(text: &'t str, hit: &Line, count: usize) -> Vec<(usize, &'t str)> {
    let bytes = text.as_bytes();
    let mut lines = Vec::with_capacity(count);
    let Some(newline) = bytes[hit.end..].iter().position(|&byte| byte == b'\n') else {
        return lines;
    };
    let mut start = hit.end + newline + 1;
    for number in hit.number + 1..=hit.number + count {
        if start >= bytes.len() {
            break;
        }
        let end = bytes[start..]
            .iter()
            .position(|&byte| byte == b'\n')
            .map_or(bytes.len(), |offset| start + offset);
        lines.push((number, text::strip_ending(&text[start..end])));
        start = end + 1;
    }
    lines
}

/// Writes one numbered line: `12:text` for a match and `12-text` for
/// context. A line over [`LINE_BYTES`] is cut around `found`, or from its
/// start when it holds no match.
fn push_line(
    entry: &mut String,
    number: usize,
    mark: char,
    line: &str,
    found: Option<std::ops::Range<usize>>,
) {
    entry.push_str(&number.to_string());
    entry.push(mark);
    if line.len() <= LINE_BYTES {
        entry.push_str(line);
    } else {
        let from = match found {
            // A quarter of the room goes before the match.
            Some(found) => floor(line, found.start.saturating_sub(LINE_BYTES / 4)),
            None => 0,
        };
        let to = floor(line, (from + LINE_BYTES).min(line.len()));
        if from > 0 {
            entry.push('…');
        }
        entry.push_str(&line[from..to]);
        if to < line.len() {
            entry.push('…');
        }
        entry.push_str(&format!(" [line shortened, {} bytes in all]", line.len()));
    }
    entry.push('\n');
}

/// The nearest character boundary at or before `at`.
fn floor(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// "1 file" or "3 files".
fn plural(count: usize, one: &str, many: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {many}"),
    }
}

/// "1 file was" or "3 files were".
fn were(count: usize) -> String {
    match count {
        1 => "1 file was".into(),
        count => format!("{count} files were"),
    }
}

fn them(count: usize) -> &'static str {
    if count == 1 { "it" } else { "them" }
}

#[cfg(test)]
mod tests;
