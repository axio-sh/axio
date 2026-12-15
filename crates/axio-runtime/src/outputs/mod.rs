//! Saved tool output: the whole output of a cut result, kept for the rest
//! of its session behind a handle that the model reads by line range or
//! searches with the `read_output` tool.
//!
//! A session's outputs live in a private folder beside its log. Only the
//! holder of the session's lock saves there, so a resumed run and every
//! branch share one sequence of handles, `out-1`, `out-2` and so on, and
//! a handle names the same bytes for the life of the session. A saved
//! file is written as `out-N.partial` and renamed once it is synced, so a
//! handle never names a partial file; partial files a killed run left are
//! removed before the next save. Each output and each session has a byte
//! budget, so a command that writes without end cannot fill the disk.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::ops::{ControlFlow, Range};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use axio_core::{Effect, Tool};
use serde_json::{Map, Value, json};

use crate::Cancel;
use crate::files::search::matcher::{Matcher, Scan};
use crate::files::{Class, Failure};
use crate::process::{Keep, Kept};
use crate::session::storage::{self, Access};

#[cfg(test)]
mod tests;

/// The tool's name in declarations and calls.
pub const NAME: &str = "read_output";
/// The most lines one read returns, and the default.
pub const READ_LINES: usize = 2000;
/// The most bytes one result holds.
pub const RESULT_BYTES: usize = 64 << 10;
// Leave room for the longest continuation notice, including line numbers.
const PAGE_BYTES: usize = RESULT_BYTES - 192;
/// The matching lines a search lists by default.
pub const SEARCH_LINES: usize = 100;
/// The most matching lines a search lists.
pub const SEARCH_MAX: usize = 500;
/// A longer line is shown shortened.
const LINE_BYTES: usize = 2000;
/// How much of each line a search looks at.
const SEARCHED_BYTES: usize = 64 << 10;
/// Text a search hands the matcher at a time, in whole lines.
const BLOCK_BYTES: usize = 1 << 20;
/// Bytes buffered before a write reaches the file.
const WRITE_BUFFER: usize = 64 << 10;
const PREFIX: &str = "out-";
const PARTIAL: &str = ".partial";

/// How much one session may save.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Budget {
    /// The most bytes saved of one output: its start, when it is longer.
    pub output: u64,
    /// The most bytes one session saves in all, earlier runs included.
    pub session: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Budget {
            output: 128 << 20,
            session: 1 << 30,
        }
    }
}

/// The saved outputs of one session. Clones share the handle sequence
/// and the budget.
#[derive(Clone, Debug)]
pub struct Outputs(Arc<Shared>);

#[derive(Debug)]
struct Shared {
    dir: PathBuf,
    budget: Budget,
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    /// The folder has been read for the next handle and the bytes saved.
    scanned: bool,
    next: u64,
    /// Bytes saved, and reserved by saves under way.
    used: u64,
}

impl Outputs {
    /// The outputs saved in `dir`, which is created privately with the
    /// first save. The caller makes sure no other process saves there,
    /// as the session lock does.
    pub fn new(dir: impl Into<PathBuf>, budget: Budget) -> Outputs {
        Outputs(Arc::new(Shared {
            dir: dir.into(),
            budget,
            state: Mutex::default(),
        }))
    }

    pub fn dir(&self) -> &Path {
        &self.0.dir
    }

    /// A keeper for one output. It creates nothing until it is written to.
    pub fn keeper(&self) -> Box<dyn Keep> {
        Box::new(Saving {
            outputs: self.clone(),
            stage: Stage::Idle,
        })
    }

    /// The declaration to offer the model.
    pub fn tool() -> Tool {
        let description = format!(
            "Reads the whole output of an earlier tool result that was cut, by the handle the \
             result named, such as out-1. Saved output belongs to this session and stays \
             readable after the session is continued or branched. Without a pattern, returns \
             numbered lines from `offset` (default 1), at most `limit` (default and at most \
             {READ_LINES}) and {} KiB, with each line over {LINE_BYTES} bytes shortened, and \
             says where to continue. With a pattern, lists the lines from `offset` on that \
             match it as N:line, at most `limit` (default {SEARCH_LINES}, at most \
             {SEARCH_MAX}), and says where to continue. The pattern is a regular expression \
             with search_files' syntax, or text as written with literal; ignore_case folds \
             ASCII letters. A search looks at the first {} KiB of each line.",
            RESULT_BYTES >> 10,
            SEARCHED_BYTES >> 10
        );
        let parameters = json!({
            "type": "object",
            "properties": {
                "handle": { "type": "string", "description": "The handle a cut result named, such as out-1." },
                "offset": { "type": "integer", "description": "The first line to read or search, counting from 1." },
                "limit": { "type": "integer", "description": "The most lines to return, or matching lines to list." },
                "pattern": { "type": "string", "description": "List the lines that match this instead of reading a range." },
                "literal": { "type": "boolean", "description": "Search for the pattern as written, not as a regular expression." },
                "ignore_case": { "type": "boolean", "description": "Match ASCII letters in either case." }
            },
            "required": ["handle"],
            "additionalProperties": false
        });
        Tool::new(NAME, description, parameters, Effect::ReadOnly)
            .expect("the declaration uses only what Core checks")
    }

    /// Runs one call's arguments and describes the result for the model.
    /// Both range reads and searches observe cancellation.
    pub fn call(&self, arguments: &str, cancel: &Cancel) -> Result<String, String> {
        self.answer(arguments, cancel)
            .map_err(|failure| failure.to_string())
    }

    fn answer(&self, arguments: &str, cancel: &Cancel) -> Result<String, Failure> {
        let arguments = match serde_json::from_str(arguments) {
            Ok(Value::Object(map)) => map,
            _ => return Err(invalid("the arguments must be a JSON object")),
        };
        let handle = match arguments.get("handle") {
            Some(Value::String(handle)) => handle.as_str(),
            _ => return Err(invalid("handle must be a string")),
        };
        if number(handle).is_none() {
            return Err(invalid(
                "a handle is out- and a number, as a cut result names it",
            ));
        }
        let offset = count(&arguments, "offset")?.unwrap_or(1);
        let limit = count(&arguments, "limit")?;
        if offset == 0 || limit == Some(0) {
            return Err(invalid("offset and limit count from 1"));
        }
        let pattern = match arguments.get("pattern") {
            None | Some(Value::Null) => None,
            Some(Value::String(pattern)) => Some(pattern.as_str()),
            Some(_) => return Err(invalid("pattern must be a string")),
        };
        let literal = flag(&arguments, "literal")?;
        let ignore_case = flag(&arguments, "ignore_case")?;
        let reader = self.open(handle)?;
        match pattern {
            None => read(
                reader,
                handle,
                offset,
                limit.unwrap_or(READ_LINES).min(READ_LINES),
                cancel,
            ),
            Some(pattern) => {
                let matcher = Matcher::new(pattern, literal, ignore_case).map_err(invalid)?;
                let limit = limit.unwrap_or(SEARCH_LINES).min(SEARCH_MAX);
                search(reader, handle, &matcher, offset, limit, cancel)
            }
        }
    }

    /// The saved output `handle` names, for reading.
    fn open(&self, handle: &str) -> Result<BufReader<File>, Failure> {
        let missing = || {
            fail(
                Class::Missing,
                format!("no output is saved as {handle} in this session"),
            )
        };
        let unusable = |error: io::Error| {
            fail(
                Class::Io,
                format!("the folder of saved output cannot be used: {error}"),
            )
        };
        match self.folder(false) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(missing()),
            Err(error) => return Err(unusable(error)),
            Ok(()) => {}
        }
        match storage::open(&self.0.dir.join(handle), Access::Read) {
            Ok(file) => Ok(BufReader::with_capacity(WRITE_BUFFER, file)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Err(missing()),
            Err(error) if error.kind() == io::ErrorKind::InvalidInput => Err(fail(
                Class::Link,
                format!("{handle} is a link or not a regular file, so it is not read"),
            )),
            Err(error) => Err(fail(Class::Io, format!("could not open {handle}: {error}"))),
        }
    }

    /// Checks that the folder is a real directory only its owner can
    /// change, creating it privately when `create` is set.
    fn folder(&self, create: bool) -> io::Result<()> {
        storage::directory(&self.0.dir, create)?;
        storage::private(&self.0.dir, &fs::symlink_metadata(&self.0.dir)?)
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reserves a handle and the bytes one output may take, and creates
    /// its partial file.
    fn begin(&self) -> Result<Open, String> {
        let mut state = self.state();
        self.folder(true)
            .map_err(|error| format!("its folder could not be used ({error})"))?;
        if !state.scanned {
            self.scan(&mut state)
                .map_err(|error| format!("its folder could not be read ({error})"))?;
            state.scanned = true;
        }
        let budget = self.0.budget;
        let left = budget.session.saturating_sub(state.used);
        if left == 0 {
            return Err(format!(
                "this session has already saved {} bytes of output, its limit",
                state.used
            ));
        }
        let limit = left.min(budget.output);
        let number = state.next;
        let next = number
            .checked_add(1)
            .ok_or("saved output handles are exhausted")?;
        let partial = self.0.dir.join(format!("{PREFIX}{number}{PARTIAL}"));
        let file = storage::open(&partial, Access::New)
            .map_err(|error| format!("it could not be written ({error})"))?;
        state.next = next;
        state.used += limit;
        Ok(Open {
            number,
            limit,
            file: BufWriter::with_capacity(WRITE_BUFFER, file),
            written: 0,
            complete: true,
        })
    }

    /// Finds the next handle and the bytes already saved, and removes the
    /// partial files of a run that stopped while saving.
    fn scan(&self, state: &mut State) -> io::Result<()> {
        state.next = 1;
        state.used = 0;
        for entry in fs::read_dir(&self.0.dir)? {
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if let Some(number) = name.strip_suffix(PARTIAL).and_then(number) {
                state.next = state.next.max(number.saturating_add(1));
                fs::remove_file(entry.path())?;
            } else if let Some(number) = number(&name) {
                state.next = state.next.max(number.saturating_add(1));
                state.used = state.used.saturating_add(entry.metadata()?.len());
            }
        }
        Ok(())
    }

    /// Returns what a save reserved and did not use.
    fn settle(&self, reserved: u64, used: u64) {
        let mut state = self.state();
        state.used = state.used - reserved + used;
    }

    fn partial(&self, number: u64) -> PathBuf {
        self.0.dir.join(format!("{PREFIX}{number}{PARTIAL}"))
    }

    /// Syncs a finished output, closes it and gives it its handle.
    fn complete(
        &self,
        number: u64,
        file: BufWriter<File>,
        sync: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let file = file.into_inner().map_err(io::IntoInnerError::into_error)?;
        file.sync_data()?;
        // Windows renames a file only once no handle holds it.
        drop(file);
        let saved = self.0.dir.join(format!("{PREFIX}{number}"));
        fs::rename(self.partial(number), &saved)?;
        if let Err(error) = sync(&self.0.dir) {
            fs::remove_file(saved)?;
            return Err(error);
        }
        Ok(())
    }
}

/// One output being saved.
struct Saving {
    outputs: Outputs,
    stage: Stage,
}

enum Stage {
    /// Nothing written yet, so nothing created.
    Idle,
    Open(Open),
    Failed(String),
    Done,
}

struct Open {
    number: u64,
    /// Bytes reserved for this output.
    limit: u64,
    file: BufWriter<File>,
    written: u64,
    complete: bool,
}

impl Saving {
    /// Removes the partial file and returns its reservation.
    fn abandon(&mut self, reason: String) {
        if let Stage::Open(open) = std::mem::replace(&mut self.stage, Stage::Failed(reason)) {
            let number = open.number;
            drop(open.file);
            let _ = fs::remove_file(self.outputs.partial(number));
            self.outputs.settle(open.limit, 0);
        }
    }
}

impl Keep for Saving {
    fn write(&mut self, bytes: &[u8]) {
        if let Stage::Idle = self.stage {
            self.stage = match self.outputs.begin() {
                Ok(open) => Stage::Open(open),
                Err(reason) => Stage::Failed(reason),
            };
        }
        let Stage::Open(open) = &mut self.stage else {
            return;
        };
        let room = usize::try_from(open.limit - open.written).unwrap_or(usize::MAX);
        let taken = &bytes[..bytes.len().min(room)];
        if taken.len() < bytes.len() {
            open.complete = false;
        }
        if taken.is_empty() {
            return;
        }
        match open.file.write_all(taken) {
            Ok(()) => open.written += taken.len() as u64,
            Err(error) => self.abandon(format!("it could not be written ({error})")),
        }
    }

    fn finish(mut self: Box<Self>) -> Kept {
        match std::mem::replace(&mut self.stage, Stage::Done) {
            Stage::Idle | Stage::Done => Kept::Failed("there was no output to save".into()),
            Stage::Failed(reason) => Kept::Failed(reason),
            Stage::Open(open) => {
                match self
                    .outputs
                    .complete(open.number, open.file, storage::sync_directory)
                {
                    Ok(()) => {
                        self.outputs.settle(open.limit, open.written);
                        Kept::Saved {
                            handle: format!("{PREFIX}{}", open.number),
                            bytes: open.written,
                            complete: open.complete,
                        }
                    }
                    Err(error) => {
                        let _ = fs::remove_file(self.outputs.partial(open.number));
                        // Keep the reservation if even cleanup failed.
                        let saved = self.outputs.dir().join(format!("{PREFIX}{}", open.number));
                        let retained = if saved.try_exists().unwrap_or(true) {
                            open.written
                        } else {
                            0
                        };
                        self.outputs.settle(open.limit, retained);
                        Kept::Failed(format!("it could not be written ({error})"))
                    }
                }
            }
        }
    }
}

impl Drop for Saving {
    fn drop(&mut self) {
        self.abandon(String::new());
    }
}

/// The number of a handle: `out-` and a number from 1, without leading
/// zeros.
fn number(handle: &str) -> Option<u64> {
    let digits = handle.strip_prefix(PREFIX)?;
    if digits.is_empty() || digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn fail(class: Class, message: impl Into<String>) -> Failure {
    Failure {
        class,
        message: message.into(),
    }
}

fn invalid(message: impl Into<String>) -> Failure {
    fail(Class::Invalid, message)
}

fn io_failure(handle: &str, error: io::Error) -> Failure {
    fail(Class::Io, format!("could not read {handle}: {error}"))
}

fn count(arguments: &Map<String, Value>, name: &str) -> Result<Option<usize>, Failure> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(|number| Some(usize::try_from(number).unwrap_or(usize::MAX)))
            .ok_or_else(|| invalid(format!("{name} must be a whole number"))),
    }
}

fn flag(arguments: &Map<String, Value>, name: &str) -> Result<bool, Failure> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(false),
        Some(value) => value
            .as_bool()
            .ok_or_else(|| invalid(format!("{name} must be true or false"))),
    }
}

/// Reads the next line into `line`, without its line feed, keeping at
/// most `keep` bytes of it, so memory stays bounded however long a line
/// is. Returns the line's whole length, or `None` at the end.
fn next_line(
    reader: &mut impl BufRead,
    line: &mut Vec<u8>,
    keep: usize,
) -> io::Result<Option<u64>> {
    line.clear();
    let mut length = 0;
    let mut started = false;
    loop {
        let buffer = match reader.fill_buf() {
            Ok(buffer) => buffer,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if buffer.is_empty() {
            return Ok(started.then_some(length));
        }
        started = true;
        let end = buffer.iter().position(|byte| *byte == b'\n');
        let piece = &buffer[..end.unwrap_or(buffer.len())];
        let room = keep.saturating_sub(line.len());
        line.extend_from_slice(&piece[..piece.len().min(room)]);
        length += piece.len() as u64;
        let used = end.map_or(buffer.len(), |end| end + 1);
        reader.consume(used);
        if end.is_some() {
            return Ok(Some(length));
        }
    }
}

/// Lines left in `reader`, which is at the start of a line.
fn lines_left(reader: &mut impl Read, cancel: &Cancel) -> io::Result<u64> {
    let mut buffer = vec![0; WRITE_BUFFER];
    let (mut lines, mut last) = (0, b'\n');
    loop {
        if cancel.is_cancelled() {
            return Err(io::Error::other("read cancelled"));
        }
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        lines += buffer[..read].iter().filter(|byte| **byte == b'\n').count() as u64;
        last = buffer[read - 1];
    }
    Ok(lines + u64::from(last != b'\n'))
}

/// A line as shown: its kept bytes as text, without a carriage return
/// that ends it.
fn shown(bytes: &[u8]) -> String {
    let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

fn read(
    mut reader: BufReader<File>,
    handle: &str,
    offset: usize,
    limit: usize,
    cancel: &Cancel,
) -> Result<String, Failure> {
    let failed = |error| io_failure(handle, error);
    let mut line = Vec::new();
    // Lines read so far, including any read but not shown.
    let mut read = 0;
    while read + 1 < offset {
        if cancel.is_cancelled() {
            return Err(failed(io::Error::other("read cancelled")));
        }
        match next_line(&mut reader, &mut line, 0).map_err(failed)? {
            Some(_) => read += 1,
            None => break,
        }
    }
    let mut output = String::new();
    let mut last = offset - 1;
    while last - (offset - 1) < limit {
        let Some(length) = next_line(&mut reader, &mut line, LINE_BYTES + 4).map_err(failed)?
        else {
            break;
        };
        read += 1;
        let visible = shown(&line);
        let text = crate::files::text::cut(&visible, LINE_BYTES);
        let mut entry = format!("{read:>6}\t{text}");
        if length > line.len() as u64 || text.len() < visible.len() {
            entry.push_str(&format!(" … [line shortened, {length} bytes in all]"));
        }
        entry.push('\n');
        if last >= offset && output.len() + entry.len() > PAGE_BYTES {
            break;
        }
        output.push_str(&entry);
        last = read;
    }
    let total = read as u64 + lines_left(&mut reader, cancel).map_err(failed)?;
    if last < offset {
        return Err(invalid(format!(
            "offset {offset} is past the end; {handle} has {total} lines"
        )));
    }
    if (last as u64) < total {
        output.push_str(&format!(
            "[Lines {offset}-{last} of {total} in {handle}. {} more lines: read again with \
             offset {}.]",
            total - last as u64,
            last + 1
        ));
    } else {
        output.push_str(&format!(
            "[Lines {offset}-{last} of {total} in {handle}, the end of the output.]"
        ));
    }
    Ok(output)
}

/// What a search found so far.
struct Found {
    output: String,
    listed: usize,
    /// The number of the last line looked at for the listing.
    last: usize,
    more: bool,
}

fn search(
    mut reader: BufReader<File>,
    handle: &str,
    matcher: &Matcher,
    offset: usize,
    limit: usize,
    cancel: &Cancel,
) -> Result<String, Failure> {
    let failed = |error| io_failure(handle, error);
    let mut line = Vec::new();
    let mut read = 0;
    while read + 1 < offset {
        match next_line(&mut reader, &mut line, 0).map_err(failed)? {
            Some(_) => read += 1,
            None => break,
        }
    }
    let mut found = Found {
        output: String::new(),
        listed: 0,
        last: read,
        more: false,
    };
    let mut block = String::new();
    let mut folded = String::new();
    let mut stopped = false;
    loop {
        // The block's first line.
        let first = read + 1;
        block.clear();
        let mut ended = false;
        while block.len() < BLOCK_BYTES {
            match next_line(&mut reader, &mut line, SEARCHED_BYTES).map_err(failed)? {
                Some(_) => {
                    block.push_str(&shown(&line));
                    block.push('\n');
                    read += 1;
                }
                None => {
                    ended = true;
                    break;
                }
            }
        }
        if read >= first {
            let scan = matcher.scan(
                &block,
                &mut folded,
                &mut || cancel.is_cancelled(),
                |matched| {
                    let number = first + matched.number - 1;
                    let entry = format!(
                        "{number}:{}\n",
                        excerpt(
                            &block[matched.start..matched.end],
                            matched.found.start - matched.start..matched.found.end - matched.start
                        )
                    );
                    if found.listed == limit
                        || (found.listed > 0 && found.output.len() + entry.len() > PAGE_BYTES)
                    {
                        found.more = true;
                        return ControlFlow::Break(());
                    }
                    found.output.push_str(&entry);
                    found.listed += 1;
                    found.last = number;
                    ControlFlow::Continue(())
                },
            );
            match scan {
                Scan::Done => found.last = read,
                Scan::Stopped => break,
                Scan::Cancelled => {
                    stopped = true;
                    break;
                }
            }
        }
        if ended {
            break;
        }
        if cancel.is_cancelled() {
            stopped = true;
            break;
        }
    }
    let lines = |count: usize| match count {
        1 => "1 matching line".to_owned(),
        count => format!("{count} matching lines"),
    };
    let mut output = found.output;
    if stopped {
        output.push_str("[The search was stopped before it finished.]");
    } else if found.more {
        output.push_str(&format!(
            "[{} listed, from line {offset} to line {}. More lines match after it: search \
             again with offset {}.]",
            lines(found.listed),
            found.last,
            found.last + 1
        ));
    } else if found.listed == 0 {
        output.push_str(&format!(
            "[No line matches from line {offset} to the end of {handle}.]"
        ));
    } else {
        output.push_str(&format!(
            "[{} from line {offset} to the end of {handle}.]",
            lines(found.listed)
        ));
    }
    Ok(output)
}

/// A matching line as listed: whole when short, otherwise cut around its
/// first match.
fn excerpt(line: &str, found: Range<usize>) -> String {
    if line.len() <= LINE_BYTES {
        return line.to_owned();
    }
    let mut start = found.start.saturating_sub(LINE_BYTES / 4);
    while !line.is_char_boundary(start) {
        start -= 1;
    }
    let cut = crate::files::text::cut(&line[start..], LINE_BYTES);
    let before = if start > 0 { "… " } else { "" };
    format!("{before}{cut} … [line shortened]")
}
