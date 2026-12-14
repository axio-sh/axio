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
}

impl Trust {
    pub fn new(data: &Path) -> Trust {
        Trust {
            dir: data.to_path_buf(),
            path: data.join(TRUST_FILE),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The decision recorded for `folder`, a canonical path: trusted or
    /// not, or `None` when there is none. Reading creates nothing. A
    /// record that cannot be read or parsed is an error.
    pub fn get(&self, folder: &Path) -> io::Result<Option<bool>> {
        let record = self.read()?;
        Ok(folder
            .to_str()
            .and_then(|key| record["folders"].get(key)?.get("trusted")?.as_bool()))
    }

    /// Records the decision for `folder`, keeping every other one. Writers
    /// hold a lock, write a private temporary file and rename it over the
    /// record, so a reader sees the old record or the new one. A record
    /// that does not parse is refused, never overwritten.
    pub fn set(&self, folder: &Path, trusted: bool) -> io::Result<()> {
        let key = folder.to_str().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "the folder's path is not UTF-8, so it cannot be recorded",
            )
        })?;
        storage::directory(&self.dir, true)?;
        let lock = storage::open(&self.dir.join(LOCK_FILE), Access::Lock)?;
        lock.lock()?;
        let mut record = self.read()?;
        record["folders"][key] = json!({ "trusted": trusted });
        let mut text = serde_json::to_string_pretty(&record).map_err(io::Error::other)?;
        text.push('\n');
        let temporary = self
            .dir
            .join(format!("{TRUST_FILE}.{}.tmp", storage::new_id()));
        let written = storage::open(&temporary, Access::New).and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            fs::rename(&temporary, &self.path)?;
            storage::sync_directory(&self.dir)
        });
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        written
    }

    /// The record, or an empty one when there is none.
    fn read(&self) -> io::Result<Value> {
        let mut text = String::new();
        match storage::open(&self.path, Access::Read) {
            Ok(file) => file.take(LIMIT).read_to_string(&mut text)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(json!({ "format": 1, "folders": {} }));
            }
            Err(error) => return Err(error),
        };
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
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{TRUST_FILE} does not parse as a record of trusted folders"),
        ))
    }
}
