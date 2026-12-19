//! Session logs: one append-only log of checksummed, sequenced records per
//! session, written by a single locked writer.
//!
//! A log is line-delimited JSON. Each line is one record with a sequence
//! number, a parent link, a kind, a body and a CRC-32C checksum, and the
//! first record is a header that carries the format version. The session
//! log section of `docs/architecture.md` documents the format well enough
//! to read a log without Axio.
//!
//! [`Store::create`] and [`Store::open`] return a [`Writer`] that holds an
//! exclusive lock on the session until it is dropped. [`Writer::commit`]
//! syncs everything written so far before it returns, and
//! [`Writer::record`] commits at each step boundary of a Core turn and
//! before tools run. Opening repairs a torn final record, refuses damage
//! before it without changing the file, and refuses to write to a log in a
//! newer format, which [`Store::read`] can still read.
//!
//! Records form a tree: each names the record it follows. A record that
//! follows an earlier one than the record before it starts a branch, and
//! [`Log::branch`] rebuilds the branch that ends at the last record as
//! the conversation a resumed session continues, with each compaction
//! checkpoint on that branch applied, and as the change ledger its file
//! tools restore: each `done` file call records the file and content
//! hash it left the model knowing, noted with [`Writer::seen`].

use std::fmt;
use std::fs::{File, TryLockError};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use axio_core::{Event, Item, ItemId, Status, Stop};
use serde::{Deserialize, Serialize};

mod blobs;
#[cfg(test)]
mod fault;
mod format;
mod history;
pub(crate) mod storage;
#[cfg(test)]
mod tests;

use crate::files::{Digest, Seen};
use crate::outputs::{Budget, Outputs};
use crate::reasoning::Level;
use crate::usage::Spent;
use format::Entry;
pub use history::{Branch, Ending, FileEdit, Point, SETTLED, TurnChanges};
use storage::Access;

/// The format version this build writes. A log whose header names a
/// higher version opens read-only.
pub const FORMAT: u32 = 1;

pub use crate::places::DIR_VARIABLE;

/// The first record of every log.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Header {
    pub format: u32,
    pub id: String,
    /// Milliseconds since the Unix epoch.
    pub created: u64,
    /// The workspace the session was created in.
    pub workspace: String,
    /// What the model is told about where the session works, gathered
    /// when it was created and sent unchanged with each of its requests.
    /// `None` for a session recorded without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
}

/// One record after the header.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Record {
    pub seq: u64,
    /// The record this one follows. Within one branch it is the previous
    /// record.
    pub parent: Option<u64>,
    pub body: Body,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Body {
    /// The user's prompt for a turn.
    Prompt {
        text: String,
        model: Option<String>,
        attachments: String,
        reads: Vec<Seen>,
    },
    /// A finished item, in transcript order. A `done` result of a file
    /// call also names the file and the content the call left the model
    /// knowing.
    Item(Item, Option<Seen>),
    /// The turn stopped early for this reason.
    Interrupted(Stop),
    /// The instruction files the session loaded, and those it left out.
    Instructions(Vec<Listed>),
    /// Earlier prompts and items were compacted into a summary.
    Compaction(Checkpoint),
    /// The reasoning level changed from the next request on.
    Reasoning(Reasoning),
    /// One reply of a model: its purpose, usage and estimated cost. It
    /// belongs to the session, not the conversation: no branch rebuilds
    /// it, and the session's totals count it on every branch.
    Usage(Spent),
    /// A file-tool write (`edit_file` or `write_file`) applied to disk,
    /// recording the content hashes before and after. Prior bytes live in
    /// the session store's blob directory under `before`.
    FileChange(FileChange),
    /// Workspace paths changed by a shell command. Listed as untracked
    /// and never restored automatically.
    CommandChanges(CommandChanges),
    /// A turn's file changes reverted by `/undo`.
    Undo(UndoRecord),
    /// Every earlier record was synced before anything after this one was
    /// written.
    Commit,
    /// A record this build does not understand, written by a newer Axio.
    Unknown { kind: String },
}

/// One applied file-tool change recorded in the session log.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileChange {
    pub call_id: String,
    pub path: PathBuf,
    /// `None` when the file was created.
    pub before: Option<Digest>,
    pub after: Digest,
}

/// Workspace paths changed by one shell command.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandChanges {
    pub call_id: String,
    pub paths: Vec<PathBuf>,
    /// `true` if the snapshot walk hit its entry or time bound.
    pub incomplete: bool,
}

/// One `/undo` action recorded in the session log.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UndoRecord {
    /// Sequence number of the prompt (turn) whose change set was undone.
    pub turn: u64,
    /// Files reverted (restored or removed if created).
    pub restored: Vec<PathBuf>,
    /// Files skipped because they had changed since Axio wrote them.
    pub kept: Vec<PathBuf>,
}

/// A reasoning level as a session records it. The default, with neither
/// set, is what a branch without a record has: no level asked for and
/// none sent.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Reasoning {
    /// The level a flag, setting or command asked for.
    pub requested: Option<Level>,
    /// The level requests carry, or `None` when the model uses its own.
    pub level: Option<Level>,
}

/// One instruction file as a session lists it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Listed {
    pub path: String,
    /// `personal` or `project`.
    pub source: String,
    /// `loaded`, `truncated`, or why the file was left out: `link`,
    /// `total`, `text` or `unreadable`.
    pub state: String,
    /// Bytes of the file sent to the model.
    pub bytes: u64,
    /// The file's size, when it was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

/// A compaction: the model's view of the conversation before `boundary`
/// became the prompts and final answers there, followed by `summary`.
/// Every earlier record stays in the log. It belongs to the branch it was
/// written on, so a branch that starts before it is rebuilt from the
/// records themselves.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Checkpoint {
    /// The first record kept as it was. When it is the checkpoint's own
    /// sequence number, nothing was.
    pub boundary: u64,
    /// The estimated tokens of the conversation before compaction.
    pub before: u64,
    /// The estimated tokens of the conversation after it.
    pub after: u64,
    pub summary: String,
}

/// A session as a list of sessions shows it, read from the start of its
/// log up to [`Store::SUMMARY_BYTES`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Summary {
    pub id: String,
    /// When the log was last written.
    pub modified: std::time::SystemTime,
    /// The format the header names. A newer one opens read-only.
    pub format: u32,
    /// The first prompt, as written, when the part read holds one.
    pub first: Option<String>,
    /// The prompts on the active branch of the part read.
    pub turns: usize,
    /// Whether the log goes on past the part read, so `turns` may count
    /// fewer than the session has.
    pub cut: bool,
    /// Whether the part read holds damage, so the session opens read-only.
    pub damaged: bool,
    /// Whether another writer holds the session's lock.
    pub locked: bool,
}

/// The newest sessions of a workspace and how many older ones the limit
/// left out.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Listing {
    pub sessions: Vec<Summary>,
    pub more: usize,
}

/// The records of one log.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Log {
    pub header: Header,
    pub records: Vec<Record>,
    /// How many leading records the last commit covers. Later records
    /// belong to a step that may not have finished.
    pub committed: usize,
    /// Bytes of a torn final record: ignored by [`Store::read`] and
    /// removed by [`Store::open`].
    pub torn: u64,
    /// The first damaged line. Only [`Store::read`] returns a log with
    /// damage; it holds the records before it.
    pub damage: Option<Damage>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Damage {
    /// The damaged line, counting from 1.
    pub line: u64,
    /// The line's byte offset in the file.
    pub offset: u64,
    pub problem: &'static str,
}

#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    Io(io::Error),
    /// Another writer holds the session's lock.
    Locked,
    /// The log was written in a newer format and cannot be appended to.
    ReadOnly {
        format: u32,
    },
    /// A complete record failed its checks. The file was not changed.
    Damaged(Damage),
    /// An earlier write or sync failed. Reopen the session to repair it.
    Failed,
    /// The item has a kind or status this format cannot record.
    Unsupported,
    /// Session ids use ASCII letters, digits, `-` and `_`.
    InvalidId,
    /// A session with the chosen id already exists.
    Exists,
    /// A branch was to follow a record the session does not have.
    NoRecord,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(error) => write!(f, "session storage failed: {error}"),
            Error::Locked => f.write_str("the session is open for writing in another process"),
            Error::ReadOnly { format } => write!(
                f,
                "the session uses format {format}, newer than this version's {FORMAT}, \
                 so it opens read-only"
            ),
            Error::Damaged(damage) => write!(
                f,
                "the session log is damaged at line {} (byte {}): {}",
                damage.line, damage.offset, damage.problem
            ),
            Error::Failed => {
                f.write_str("an earlier session write failed; reopen the session to repair it")
            }
            Error::Unsupported => f.write_str("the session format cannot record this item"),
            Error::InvalidId => f.write_str("the session id is not valid"),
            Error::Exists => f.write_str("a session with this id already exists"),
            Error::NoRecord => f.write_str("the session has no such record"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error::Io(error)
    }
}

impl From<Error> for io::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::Io(error) => error,
            other => io::Error::other(other),
        }
    }
}

/// A directory of session logs. Nothing is created until a session is.
#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
    blobs: PathBuf,
    /// Tests of process death skip real syncs, which it cannot observe.
    #[cfg(test)]
    volatile: bool,
}

/// Where the writer's bytes go. Tests substitute a faulty layer.
enum Out {
    File(File),
    #[cfg(test)]
    Fault(fault::Faulty),
}

impl Out {
    fn write_all(&mut self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let written = match self {
                Out::File(file) => file.write(bytes),
                #[cfg(test)]
                Out::Fault(faulty) => faulty.write(bytes),
            };
            match written {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => bytes = &bytes[n..],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        match self {
            Out::File(file) => file.sync_data(),
            #[cfg(test)]
            Out::Fault(faulty) => faulty.sync(),
        }
    }
}

/// The only writer of one session. Dropping it releases the lock.
pub struct Writer {
    id: String,
    out: Out,
    _lock: File,
    next: u64,
    /// The record the next one follows: the latest, unless a branch
    /// started before it.
    head: u64,
    /// Records written since the last commit.
    pending: bool,
    failed: bool,
    /// Items completed since the last durability point, kept until then
    /// so they can be written in transcript order.
    done: Vec<(ItemId, Item)>,
    /// What file calls left the model knowing, by call id, to record with
    /// their `done` results.
    seen: Vec<(String, Seen)>,
    /// Replies' usage, written after the items of their step.
    spent: Vec<Spent>,
    /// The sequence numbers of the items written since the last prompt.
    items: Vec<u64>,
    line: Vec<u8>,
}

impl fmt::Debug for Writer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Writer")
            .field("id", &self.id)
            .field("next", &self.next)
            .field("failed", &self.failed)
            .finish_non_exhaustive()
    }
}

impl Store {
    /// A store in `dir`, which is created privately with the first session.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        let blobs = blobs::dir_for(&dir);
        Self {
            dir,
            blobs,
            #[cfg(test)]
            volatile: false,
        }
    }

    fn durable(&self) -> bool {
        #[cfg(test)]
        if self.volatile {
            return false;
        }
        true
    }

    fn output(&self, file: File) -> Out {
        #[cfg(test)]
        if self.volatile {
            return Out::Fault(fault::Faulty::new(
                file,
                fault::Fault::None,
                fault::Journal::default(),
            ));
        }
        Out::File(file)
    }

    /// The store at the default location for this platform and environment.
    /// It is refused when others could change the data folder or the
    /// store's folder in it.
    pub fn locate() -> io::Result<Self> {
        Self::located(&|name| std::env::var_os(name))
    }

    pub(crate) fn located(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> io::Result<Self> {
        let dir = storage::locate(var)?;
        let blobs = blobs::dir_for(&dir);
        if let Some(data) = dir.parent() {
            storage::private_if_present(data)?;
        }
        storage::private_if_present(&dir)?;
        storage::private_if_present(&blobs)?;
        Ok(Self::new(dir))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Directory holding content-addressed prior file blobs.
    pub fn blobs_dir(&self) -> &Path {
        &self.blobs
    }

    /// Stores `bytes` durably under their SHA-256 `digest`.
    pub fn put_blob(&self, digest: Digest, bytes: &[u8]) -> Result<(), Error> {
        blobs::put(&self.blobs, digest, bytes, self.durable()).map_err(Error::from)
    }

    /// Loads and verifies the bytes for `digest`, or returns `Ok(None)` if absent.
    pub fn get_blob(&self, digest: Digest) -> Result<Option<Vec<u8>>, Error> {
        blobs::get(&self.blobs, digest).map_err(Error::from)
    }

    /// The saved tool output of the session `writer` writes, in a private
    /// folder beside its log, `<id>.outputs`. Only the holder of the
    /// session's lock saves there, so the session's branches and later
    /// runs share one sequence of handles.
    pub fn outputs(&self, writer: &Writer) -> Outputs {
        Outputs::new(
            self.dir.join(format!("{}.outputs", writer.id())),
            Budget::default(),
        )
    }

    fn path(&self, id: &str, extension: &str) -> Result<PathBuf, Error> {
        if !storage::valid_id(id) {
            return Err(Error::InvalidId);
        }
        Ok(self.dir.join(format!("{id}.{extension}")))
    }

    fn lock(&self, id: &str) -> Result<File, Error> {
        let file = storage::open(&self.path(id, "lock")?, Access::Lock)?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(TryLockError::WouldBlock) => Err(Error::Locked),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }

    /// Starts a new session and returns its writer once the header is
    /// durable.
    pub fn create(&self, workspace: &str) -> Result<Writer, Error> {
        self.create_with(&storage::new_id(), workspace, None, |file| {
            self.output(file)
        })
    }

    /// Starts a new session with a chosen id, which must be unused.
    pub fn create_named(&self, id: &str, workspace: &str) -> Result<Writer, Error> {
        self.create_with(id, workspace, None, |file| self.output(file))
    }

    /// Starts a new session, with the chosen id when one is given, whose
    /// header records `environment`, the text that tells the model where
    /// the session works.
    pub fn create_with_environment(
        &self,
        id: Option<&str>,
        workspace: &str,
        environment: &str,
    ) -> Result<Writer, Error> {
        let id = id.map_or_else(storage::new_id, str::to_owned);
        self.create_with(&id, workspace, Some(environment), |file| self.output(file))
    }

    fn create_with(
        &self,
        id: &str,
        workspace: &str,
        environment: Option<&str>,
        out: impl FnOnce(File) -> Out,
    ) -> Result<Writer, Error> {
        let path = self.path(id, "jsonl")?;
        storage::directory(&self.dir, true)?;
        let lock = self.lock(id)?;
        let file = match storage::open(&path, Access::New) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                return Err(Error::Exists);
            }
            file => file?,
        };
        let header = Header {
            format: FORMAT,
            id: id.into(),
            created: storage::now_millis(),
            workspace: workspace.into(),
            environment: environment.map(str::to_owned),
        };
        let mut writer = Writer {
            id: id.into(),
            out: out(file),
            _lock: lock,
            next: 0,
            head: 0,
            pending: false,
            failed: false,
            done: Vec::new(),
            seen: Vec::new(),
            spent: Vec::new(),
            items: Vec::new(),
            line: Vec::new(),
        };
        writer.append(&Entry::Header(&header))?;
        writer.sync()?;
        if self.durable() {
            storage::sync_directory(&self.dir)?;
        }
        Ok(writer)
    }

    /// Opens a session for writing: takes the lock, verifies every record
    /// and removes a torn final record. Damage before the final record, or
    /// a newer format, is reported without changing the file.
    pub fn open(&self, id: &str) -> Result<(Log, Writer), Error> {
        let path = self.path(id, "jsonl")?;
        storage::directory(&self.dir, false)?;
        let mut file = storage::open(&path, Access::Existing)?;
        let lock = self.lock(id)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let (log, valid) = Self::log(&bytes)?;
        if log.header.format > FORMAT {
            return Err(Error::ReadOnly {
                format: log.header.format,
            });
        }
        if let Some(damage) = log.damage {
            return Err(Error::Damaged(damage));
        }
        if log.torn > 0 {
            file.set_len(valid)?;
            if self.durable() {
                file.sync_data()?;
            }
        }
        file.seek(SeekFrom::Start(valid))?;
        let writer = Writer {
            id: id.into(),
            out: self.output(file),
            _lock: lock,
            next: log.records.len() as u64 + 1,
            head: log.records.len() as u64,
            pending: log.committed < log.records.len(),
            failed: false,
            done: Vec::new(),
            seen: Vec::new(),
            spent: Vec::new(),
            items: Vec::new(),
            line: Vec::new(),
        };
        Ok((log, writer))
    }

    /// Reads a session without the lock and without changing it. A torn
    /// final record is ignored, and damage ends the records early.
    pub fn read(&self, id: &str) -> Result<Log, Error> {
        let path = self.path(id, "jsonl")?;
        storage::directory(&self.dir, false)?;
        let mut bytes = Vec::new();
        storage::open(&path, Access::Read)?.read_to_end(&mut bytes)?;
        Self::log(&bytes).map(|(log, _)| log)
    }

    /// The workspace a session's header records, read without the lock
    /// and without changing anything. `None` if the header cannot be read.
    pub fn workspace(&self, id: &str) -> Option<String> {
        let path = self.path(id, "jsonl").ok()?;
        storage::header(&path).map(|(header, _)| header.workspace)
    }

    /// The session in this store, written in `workspace`, whose log was
    /// written last. Logs whose header cannot be read are passed over.
    /// Nothing is created.
    pub fn latest(&self, workspace: &str) -> Result<Option<String>, Error> {
        let mut latest: Option<(std::time::SystemTime, String)> = None;
        for id in self.ids()? {
            let Ok(path) = self.path(&id, "jsonl") else {
                continue;
            };
            let Some((header, modified)) = storage::header(&path) else {
                continue;
            };
            let newer = latest
                .as_ref()
                .is_none_or(|(time, known)| (modified, &id) > (*time, known));
            if header.workspace == workspace && newer {
                latest = Some((modified, id));
            }
        }
        Ok(latest.map(|(_, id)| id))
    }

    /// The most bytes of one log that [`Store::sessions`] reads.
    pub const SUMMARY_BYTES: u64 = 128 * 1024;

    /// The sessions written in `workspace`, newest first, at most `limit`
    /// of them. Every header is read, as for [`Store::latest`], and then
    /// at most [`Store::SUMMARY_BYTES`] of each session listed. Logs whose
    /// header cannot be read are passed over. Nothing is created or
    /// changed, and no lock is held when it returns.
    pub fn sessions(&self, workspace: &str, limit: usize) -> Result<Listing, Error> {
        self.session_page_matching(workspace, 0, limit, |_| true)
    }

    /// Filter IDs before opening logs. Skip the newest matching sessions
    /// in this workspace before reading summaries. Ties use the session ID.
    pub fn session_page_matching(
        &self,
        workspace: &str,
        offset: usize,
        limit: usize,
        include: impl Fn(&str) -> bool,
    ) -> Result<Listing, Error> {
        let mut found = Vec::new();
        for id in self.ids()? {
            if !include(&id) {
                continue;
            }
            let Ok(path) = self.path(&id, "jsonl") else {
                continue;
            };
            if let Some((header, modified)) = storage::header(&path)
                && header.workspace == workspace
            {
                found.push((modified, id, header));
            }
        }
        found.sort_by(|a, b| (b.0, &b.1).cmp(&(a.0, &a.1)));
        let more = found.len().saturating_sub(offset).saturating_sub(limit);
        let sessions = found
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(modified, id, header)| self.summary(id, header, modified))
            .collect();
        Ok(Listing { sessions, more })
    }

    fn summary(&self, id: String, header: Header, modified: std::time::SystemTime) -> Summary {
        let mut summary = Summary {
            format: header.format,
            modified,
            first: None,
            turns: 0,
            cut: false,
            damaged: false,
            locked: self.locked(&id),
            id,
        };
        let Some((bytes, size)) = self
            .path(&summary.id, "jsonl")
            .ok()
            .and_then(|path| storage::head(&path, Self::SUMMARY_BYTES))
        else {
            summary.damaged = true;
            return summary;
        };
        summary.cut = size > bytes.len() as u64;
        // A record cut by the bound reads as a torn tail, not as damage.
        let parsed = format::parse(&bytes);
        let log = Log {
            header,
            records: parsed.records,
            committed: parsed.committed,
            torn: parsed.torn,
            damage: parsed.damage,
        };
        summary.damaged = log.damage.is_some();
        summary.first = log.records.iter().find_map(|record| match &record.body {
            Body::Prompt { text, .. } => Some(text.clone()),
            _ => None,
        });
        summary.turns = log.branch().prompts.len();
        summary
    }

    /// Whether a writer holds the session's lock. Taking a shared lock
    /// for a moment, without creating the lock file, tells.
    fn locked(&self, id: &str) -> bool {
        let Ok(file) = self
            .path(id, "lock")
            .and_then(|path| Ok(storage::open(&path, Access::Read)?))
        else {
            return false;
        };
        match file.try_lock_shared() {
            // Windows may release a lock some time after its handle
            // closes, so it is released first, to keep from refusing a
            // writer that opens the session next.
            Ok(()) => {
                let _ = file.unlock();
                false
            }
            Err(TryLockError::WouldBlock) => true,
            Err(TryLockError::Error(_)) => false,
        }
    }

    /// The ids that start with `prefix`, sorted. An id equal to the
    /// prefix is the only match.
    pub fn find(&self, prefix: &str) -> Result<Vec<String>, Error> {
        if !storage::valid_id(prefix) {
            return Err(Error::InvalidId);
        }
        let mut ids: Vec<String> = self
            .ids()?
            .into_iter()
            .filter(|id| id.starts_with(prefix))
            .collect();
        if ids.iter().any(|id| id == prefix) {
            return Ok(vec![prefix.to_owned()]);
        }
        ids.sort();
        Ok(ids)
    }

    /// The ids of every log in the directory, which may not exist yet.
    fn ids(&self) -> Result<Vec<String>, Error> {
        let entries = match std::fs::read_dir(&self.dir) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            entries => {
                storage::directory(&self.dir, false)?;
                entries?
            }
        };
        let mut ids = Vec::new();
        for entry in entries {
            let name = entry?.file_name();
            if let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".jsonl"))
                && storage::valid_id(id)
            {
                ids.push(id.to_owned());
            }
        }
        Ok(ids)
    }

    /// The log and the length of its verified lines.
    fn log(bytes: &[u8]) -> Result<(Log, u64), Error> {
        let parsed = format::parse(bytes);
        let Some(header) = parsed.header else {
            return Err(Error::Damaged(parsed.damage.unwrap_or(Damage {
                line: 1,
                offset: 0,
                problem: "the log has no complete session header",
            })));
        };
        let log = Log {
            header,
            records: parsed.records,
            committed: parsed.committed,
            torn: parsed.torn,
            damage: parsed.damage,
        };
        Ok((log, parsed.valid))
    }

    /// A store whose syncs are recorded but not performed.
    #[cfg(test)]
    fn volatile(dir: impl Into<PathBuf>) -> Self {
        Self {
            volatile: true,
            ..Self::new(dir)
        }
    }

    #[cfg(test)]
    fn create_faulty(
        &self,
        id: &str,
        fault: fault::Fault,
        journal: fault::Journal,
    ) -> Result<Writer, Error> {
        self.create_with(id, "/w", None, |file| {
            Out::Fault(fault::Faulty::new(file, fault, journal))
        })
    }
}

impl Writer {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The record the next one follows.
    pub fn head(&self) -> u64 {
        self.head
    }

    /// Starts a branch: the next record follows `parent`, an earlier
    /// record, instead of the latest. Records not yet committed are
    /// committed first, so they stay on the branch they belong to.
    pub fn branch(&mut self, parent: u64) -> Result<(), Error> {
        if parent >= self.next {
            return Err(Error::NoRecord);
        }
        self.commit()?;
        self.head = parent;
        Ok(())
    }

    /// Records an interrupted result for each call of the latest turn the
    /// log had no result for, and commits them. Nothing is run again.
    pub fn settle(&mut self, branch: &mut Branch) -> Result<(), Error> {
        for item in std::mem::take(&mut branch.missing) {
            self.item(&item)?;
        }
        self.commit()
    }

    /// Appends one record. A failed write leaves at most a torn final
    /// record, so the writer refuses everything after it.
    fn append(&mut self, entry: &Entry<'_>) -> Result<u64, Error> {
        if self.failed {
            return Err(Error::Failed);
        }
        let seq = self.next;
        let parent = (seq > 0).then_some(self.head);
        format::encode(seq, parent, entry, &mut self.line)?;
        if let Err(error) = self.out.write_all(&self.line) {
            self.failed = true;
            return Err(error.into());
        }
        self.head = seq;
        self.next += 1;
        self.pending = true;
        Ok(seq)
    }

    fn sync(&mut self) -> Result<(), Error> {
        if let Err(error) = self.out.sync() {
            self.failed = true;
            return Err(error.into());
        }
        self.pending = false;
        Ok(())
    }

    /// The sequence number the next record gets.
    pub fn next_seq(&self) -> u64 {
        self.next
    }

    /// Appends the user's prompt and returns its sequence number.
    pub fn prompt(&mut self, text: &str) -> Result<u64, Error> {
        self.prompt_with_reads(text, "", &[])
    }

    /// Record attached files with the prompt, before any subsequent edits.
    pub fn prompt_with_reads(
        &mut self,
        text: &str,
        attachments: &str,
        reads: &[Seen],
    ) -> Result<u64, Error> {
        self.prompt_with_model(text, attachments, reads, None)
    }

    /// Keep the model choice and the exact prompt suffix in the same
    /// record, so an interrupted write cannot leave a change on its own.
    pub fn prompt_with_model(
        &mut self,
        text: &str,
        attachments: &str,
        reads: &[Seen],
        model: Option<&str>,
    ) -> Result<u64, Error> {
        let seq = self.append(&Entry::Prompt(text, attachments, reads, model))?;
        self.items.clear();
        Ok(seq)
    }

    /// Notes what a file call left the model knowing, so the call's
    /// result records it. Only a `done` result records it: a note for a
    /// call that failed, or whose result came too late for a stopped
    /// turn, is dropped at the next durable point.
    pub fn seen(&mut self, call_id: &str, seen: &Seen) {
        self.seen.push((call_id.to_owned(), seen.clone()));
    }

    /// Notes one reply's usage, written after the items of its step at
    /// the next durable point, or by [`Writer::commit`] for a reply
    /// outside a turn, such as a compaction's.
    pub fn usage(&mut self, spent: &Spent) {
        self.spent.push(spent.clone());
    }

    /// Appends a finished item and returns its sequence number. A `done`
    /// result records what [`Writer::seen`] noted for its call.
    pub fn item(&mut self, item: &Item) -> Result<u64, Error> {
        let noted = match item {
            Item::ToolResult {
                call_id,
                status: Status::Done,
                ..
            } => self
                .seen
                .iter()
                .position(|(noted, _)| noted == call_id)
                .map(|index| self.seen.remove(index).1),
            _ => None,
        };
        let seq = self.append(&Entry::Item(item, noted.as_ref()))?;
        self.items.push(seq);
        Ok(seq)
    }

    /// The sequence numbers of the item records written since the latest
    /// prompt, in order, so a host can mark the turn's items as recorded.
    pub fn turn_items(&self) -> &[u64] {
        &self.items
    }

    /// Lists the instruction files the session loaded and left out.
    pub fn instructions(&mut self, files: &[Listed]) -> Result<u64, Error> {
        self.append(&Entry::Instructions(files))
    }

    /// Records a change of reasoning level, which applies from the next
    /// request.
    pub fn reasoning(&mut self, reasoning: Reasoning) -> Result<u64, Error> {
        self.append(&Entry::Reasoning(reasoning))
    }

    /// Appends a compaction checkpoint and returns its sequence number.
    pub fn compaction(&mut self, checkpoint: &Checkpoint) -> Result<u64, Error> {
        self.append(&Entry::Compaction(checkpoint))
    }

    /// Records that the turn stopped early.
    pub fn interrupted(&mut self, stop: Stop) -> Result<u64, Error> {
        self.append(&Entry::Interrupted(stop))
    }

    /// Records a file-tool change (`edit_file` or `write_file`).
    pub fn file_change(&mut self, change: &FileChange) -> Result<u64, Error> {
        self.append(&Entry::FileChange(change))
    }

    /// Records workspace files changed by a shell command.
    pub fn command_changes(&mut self, changes: &CommandChanges) -> Result<u64, Error> {
        self.append(&Entry::CommandChanges(changes))
    }

    /// Records a `/undo` action that reverted a turn's change set.
    pub fn undo(&mut self, undo: &UndoRecord) -> Result<u64, Error> {
        self.append(&Entry::Undo(undo))
    }

    /// Makes every record written so far durable. It appends a commit
    /// record and syncs the file, and does nothing when no record has been
    /// written since the last commit. If it fails, the records may or may
    /// not survive a power loss, and the writer accepts nothing more.
    pub fn commit(&mut self) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Failed);
        }
        self.write_usage()?;
        if !self.pending {
            return Ok(());
        }
        self.append(&Entry::Commit)?;
        self.sync()
    }

    /// Records one event of a Core turn. Items are written in transcript
    /// order, items of a reply Core discarded are never written, and a
    /// commit precedes each request and each batch of tool calls, so a step is durable before the next one starts and a call
    /// is durable before it runs. The turn's end appends an interruption
    /// marker when it stopped early, then commits. Core ignores errors
    /// from the final events, so a host checks [`Writer::commit`] after
    /// the turn.
    pub fn record(&mut self, event: Event<'_>) -> Result<(), Error> {
        match event {
            Event::ItemCompleted { id, item, .. } => {
                self.done.push((id, item.clone()));
                Ok(())
            }
            // A reply that broke off is sent again; nothing of it is kept.
            // Its items are still held, as no request or call followed.
            Event::ReplyDiscarded { ids } => {
                self.done.retain(|(id, _)| !ids.contains(id));
                Ok(())
            }
            Event::StepStarted { .. }
            | Event::ItemStarted {
                item:
                    Item::ToolResult {
                        status: Status::Running,
                        ..
                    },
                ..
            } => {
                self.flush()?;
                self.commit()
            }
            Event::TurnEnded { outcome } => {
                self.flush()?;
                if let Err(stop) = outcome {
                    self.interrupted(stop)?;
                }
                self.commit()
            }
            _ => Ok(()),
        }
    }

    /// Writes the completed items in start order, which is transcript
    /// order. Core finishes items in any order within a step.
    fn flush(&mut self) -> Result<(), Error> {
        self.done.sort_by_key(|(id, _)| *id);
        for (_, item) in std::mem::take(&mut self.done) {
            self.item(&item)?;
        }
        self.write_usage()?;
        // A host notes a call before reporting its result, so any note
        // left belongs to a result that was not done.
        self.seen.clear();
        Ok(())
    }

    fn write_usage(&mut self) -> Result<(), Error> {
        for spent in std::mem::take(&mut self.spent) {
            self.append(&Entry::Usage(&spent))?;
        }
        Ok(())
    }
}
