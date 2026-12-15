//! Saving the default model in the user's settings file, the one setting
//! Axio writes there itself.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{FILE_LIMIT, USER_FILE, valid_model};
use crate::session::storage::{self, Access};

const LOCK_FILE: &str = "user-settings.lock";

/// Sets `model` as the `model` setting in the user's settings file in
/// `config`, keeping every other key, and returns the file's path.
/// Writers hold a lock, write a private temporary file and rename it over
/// the file, so a reader sees the old file or the new one. A file that is
/// not a JSON object, is too large or is a symbolic link is refused and
/// left unchanged. Keys come back in sorted order and the file's own
/// layout is not kept.
pub fn save_model(config: &Path, model: &str) -> io::Result<PathBuf> {
    if !valid_model(model) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a model id is 1 to 256 visible ASCII characters",
        ));
    }
    storage::directory(config, true)?;
    let path = config.join(USER_FILE);
    let lock = storage::open(&config.join(LOCK_FILE), Access::Lock)?;
    lock.lock()?;
    sweep(config);
    let mut settings = read(&path)?;
    settings.insert("model".into(), model.into());
    let mut text =
        serde_json::to_string_pretty(&Value::Object(settings)).map_err(io::Error::other)?;
    text.push('\n');
    if text.len() as u64 > FILE_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "saving the model would exceed 256 KiB, so the file was left unchanged",
        ));
    }
    let temporary = config.join(format!("{USER_FILE}.{}.tmp", storage::new_id()));
    let written = storage::open(&temporary, Access::New).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(&temporary, &path)?;
        storage::sync_directory(config)
    });
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written.map(|()| path)
}

/// The settings in the file at `path`, or none when there is no file.
fn read(path: &Path) -> io::Result<serde_json::Map<String, Value>> {
    let unchanged = |why: &str| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} {why}, so it was left unchanged", path.display()),
        )
    };
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(serde_json::Map::new());
        }
        Err(error) => return Err(error),
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(unchanged("is a symbolic link"));
        }
        Ok(metadata) if !metadata.is_file() => return Err(unchanged("is not a regular file")),
        Ok(_) => {}
    }
    let file = storage::open(path, Access::Read)?;
    let mut text = String::new();
    file.take(FILE_LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(|_| unchanged("could not be read as UTF-8 text"))?;
    if text.len() as u64 > FILE_LIMIT {
        return Err(unchanged("is larger than 256 KiB"));
    }
    match serde_json::from_str(&text) {
        Ok(Value::Object(settings)) => Ok(settings),
        _ => Err(unchanged("is not a JSON object of settings")),
    }
}

/// Removes temporary files that a writer which crashed left behind. Every
/// writer holds the lock while its own file exists, so under the lock any
/// that remain are stale.
fn sweep(config: &Path) {
    let Ok(entries) = fs::read_dir(config) else {
        return;
    };
    let prefix = format!("{USER_FILE}.");
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name
            .to_str()
            .and_then(|name| name.strip_prefix(&prefix)?.strip_suffix(".tmp"))
            .and_then(|id| id.split_once('-'))
            .is_some_and(|(time, nonce)| {
                time.len() == 12
                    && nonce.len() == 16
                    && time
                        .bytes()
                        .chain(nonce.bytes())
                        .all(|b| b.is_ascii_hexdigit())
            })
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}
