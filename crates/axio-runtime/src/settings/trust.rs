//! Trust decisions for project folders, in one record in the data folder.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::session::storage::{self, Access};

/// The record's name in the data folder. A working name.
pub const TRUST_FILE: &str = "trusted-folders.json";
const LOCK_FILE: &str = "trusted-folders.lock";
/// The most bytes of the record that are read.
const LIMIT: u64 = 16 * 1024 * 1024;

/// The decisions in a data folder, keyed by each folder's canonical path.
#[derive(Clone, Debug)]
pub struct Trust {
    dir: PathBuf,
    path: PathBuf,
    #[cfg(test)]
    interrupt: Option<Interrupt>,
}

/// A decision as recorded for one folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recorded {
    pub trusted: bool,
    /// The digest of the project settings the decision was made for, or
    /// `None` for a decision recorded without one.
    pub digest: Option<String>,
}

/// Where a test stops a write.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// Half the temporary file is written.
    Partial,
    /// The temporary file is written and synced, not yet renamed.
    Written,
    /// The record is replaced, and its folder not yet synced.
    Renamed,
}

/// How a test interrupts a write: as an error the writer sees and cleans
/// up after, or as a crash that leaves everything where it was.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) enum Interrupt {
    Fail(Stop),
    Crash(Stop),
}

impl Trust {
    pub fn new(data: &Path) -> Trust {
        Trust {
            dir: data.to_path_buf(),
            path: data.join(TRUST_FILE),
            #[cfg(test)]
            interrupt: None,
        }
    }

    /// A record whose next write stops as `interrupt` says.
    #[cfg(test)]
    pub(crate) fn interrupted(data: &Path, interrupt: Interrupt) -> Trust {
        Trust {
            interrupt: Some(interrupt),
            ..Trust::new(data)
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The decision recorded for `folder`, a canonical path, or `None`
    /// when there is none. Reading creates nothing. A record that cannot
    /// be read or parsed, or that others could have changed, is an error.
    pub fn get(&self, folder: &Path) -> io::Result<Option<Recorded>> {
        let record = self.read()?;
        let Some(entry) = folder.to_str().and_then(|key| record["folders"].get(key)) else {
            return Ok(None);
        };
        Ok(entry["trusted"].as_bool().map(|trusted| Recorded {
            trusted,
            digest: entry["digest"].as_str().map(str::to_owned),
        }))
    }

    /// Records the decision for `folder`, made for project settings with
    /// `digest`, keeping every other one. Writers hold a lock, write a
    /// private temporary file and rename it over the record, so a reader
    /// sees the old record or the new one. A record that does not parse,
    /// or that others could change, is refused, never overwritten.
    pub fn set(&self, folder: &Path, trusted: bool, digest: &str) -> io::Result<()> {
        let key = folder.to_str().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "the folder's path is not UTF-8, so it cannot be recorded",
            )
        })?;
        storage::directory(&self.dir, true)?;
        storage::private_if_present(&self.dir)?;
        let lock = storage::open(&self.dir.join(LOCK_FILE), Access::Lock)?;
        lock.lock()?;
        self.sweep();
        let mut record = self.read()?;
        record["folders"][key] = json!({ "trusted": trusted, "digest": digest });
        let mut text = serde_json::to_string_pretty(&record).map_err(io::Error::other)?;
        text.push('\n');
        let temporary = self
            .dir
            .join(format!("{TRUST_FILE}.{}.tmp", storage::new_id()));
        let written = storage::open(&temporary, Access::New).and_then(|mut file| {
            #[cfg(test)]
            if self.stops(Stop::Partial) {
                file.write_all(&text.as_bytes()[..text.len() / 2])?;
                return Err(Self::interruption());
            }
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            #[cfg(test)]
            if self.stops(Stop::Written) {
                return Err(Self::interruption());
            }
            fs::rename(&temporary, &self.path)?;
            #[cfg(test)]
            if self.stops(Stop::Renamed) {
                return Err(Self::interruption());
            }
            storage::sync_directory(&self.dir)
        });
        #[cfg(test)]
        if matches!(self.interrupt, Some(Interrupt::Crash(_))) {
            return written;
        }
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        written
    }

    /// Removes temporary files that a writer which crashed left behind.
    /// Every writer holds the lock while its own file exists, so under the
    /// lock any that remain are stale.
    fn sweep(&self) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        let prefix = format!("{TRUST_FILE}.");
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name
                .to_str()
                .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(".tmp"))
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    #[cfg(test)]
    fn stops(&self, at: Stop) -> bool {
        matches!(self.interrupt, Some(Interrupt::Fail(stop) | Interrupt::Crash(stop)) if stop == at)
    }

    #[cfg(test)]
    fn interruption() -> io::Error {
        io::Error::other("the write was interrupted")
    }

    /// The record, or an empty one when there is none.
    fn read(&self) -> io::Result<Value> {
        storage::private_if_present(&self.dir)?;
        let unusable = |why: String| {
            let shown = self.path.display();
            io::Error::new(io::ErrorKind::InvalidData, format!("{shown} {why}"))
        };
        let file = match storage::open(&self.path, Access::Read) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(json!({ "format": 1, "folders": {} }));
            }
            Err(error) => return Err(unusable(format!("could not be opened: {error}"))),
        };
        storage::private(&self.path, &file.metadata()?)?;
        let mut text = String::new();
        file.take(LIMIT)
            .read_to_string(&mut text)
            .map_err(|error| unusable(format!("could not be read: {error}")))?;
        match serde_json::from_str::<Value>(&text) {
            Ok(mut record) if record.is_object() => {
                let folders = record
                    .as_object_mut()
                    .expect("an object")
                    .entry("folders")
                    .or_insert_with(|| json!({}));
                if folders.is_object() {
                    return Ok(record);
                }
            }
            _ => {}
        }
        Err(unusable(
            "does not parse as a record of trusted folders".into(),
        ))
    }
}
