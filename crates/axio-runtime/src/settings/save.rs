//! Saving individual defaults in the user's settings file.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{FILE_LIMIT, MAX_STEPS_KEY, MODEL, REASONING, USER_FILE, steps, valid_model};
use crate::reasoning::{self, Level};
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
    save_user(config, MODEL, Some(model))
}

/// Sets or removes one supported user default under the same lock as
/// [`save_model`]. The caller resolves provider names before saving a model.
pub fn save_user(config: &Path, key: &str, value: Option<&str>) -> io::Result<PathBuf> {
    let invalid = |message| io::Error::new(io::ErrorKind::InvalidInput, message);
    let value = match (key, value) {
        (MODEL | REASONING | MAX_STEPS_KEY, None) => None,
        (MODEL, Some(model)) if valid_model(model) => Some(Value::from(model)),
        (MODEL, _) => {
            return Err(invalid(
                "a model id is 1 to 256 visible ASCII characters".into(),
            ));
        }
        (REASONING, Some(level)) if Level::parse(level).is_some() => Some(Value::from(level)),
        (REASONING, _) => {
            return Err(invalid(format!(
                "choose a reasoning level of {}",
                reasoning::listed(&Level::ALL)
            )));
        }
        (MAX_STEPS_KEY, Some(count)) => Some(Value::from(steps(count).map_err(invalid)?)),
        _ => return Err(invalid("choose model, reasoning or turn.max_steps".into())),
    };
    storage::directory(config, true)?;
    let path = config.join(USER_FILE);
    let lock = storage::open(&config.join(LOCK_FILE), Access::Lock)?;
    lock.lock()?;
    sweep(config);
    let mut settings = read(&path)?;
    // The reader accepts both spellings. Preserve the existing one, and
    // never leave a second value that could override the requested change.
    let nested = key == MAX_STEPS_KEY && !settings.contains_key(MAX_STEPS_KEY);
    if key == MAX_STEPS_KEY
        && settings.contains_key(MAX_STEPS_KEY)
        && settings
            .get("turn")
            .and_then(|turn| turn.get("max_steps"))
            .is_some()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "turn.max_steps appears twice. Keep one spelling before editing",
        ));
    }
    let (object, leaf) = if nested {
        let turn = settings
            .entry("turn")
            .or_insert_with(|| Value::Object(Default::default()));
        (
            turn.as_object_mut().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "turn must be an object. The file was left unchanged",
                )
            })?,
            "max_steps",
        )
    } else {
        (&mut settings, key)
    };
    if let Some(value) = value {
        object.insert(leaf.into(), value);
    } else if object.remove(leaf).is_none() {
        return Ok(path);
    } else if nested && object.is_empty() {
        settings.remove("turn");
    }
    let mut text =
        serde_json::to_string_pretty(&Value::Object(settings)).map_err(io::Error::other)?;
    text.push('\n');
    if text.len() as u64 > FILE_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "saving this setting would exceed 256 KiB, so the file was left unchanged",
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

/// Read the user theme catalogue with the settings size and file checks.
pub fn themes(config: &Path) -> io::Result<serde_json::Map<String, Value>> {
    read(&config.join("themes.json"))
}

/// Read only user-owned appearance profiles. Projects never supply them.
pub fn appearance(config: &Path) -> io::Result<serde_json::Map<String, Value>> {
    read(&config.join("appearance.json"))
}

/// Index folder preferences without recording the canonical path in the file.
pub fn workspace_key(workspace: &Path) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(workspace.as_os_str().as_encoded_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn workspace_appearance(config: &Path) -> io::Result<serde_json::Map<String, Value>> {
    read(&config.join("workspace-appearance.json"))
}

pub fn save_workspace_appearance(
    config: &Path,
    before: &serde_json::Map<String, Value>,
    after: &serde_json::Map<String, Value>,
) -> io::Result<()> {
    replace_profiles(config, "workspace-appearance.json", before, after)
}

/// Replace only a profile set that still matches what the picker opened.
pub fn save_appearance(
    config: &Path,
    before: &serde_json::Map<String, Value>,
    after: &serde_json::Map<String, Value>,
) -> io::Result<()> {
    replace_profiles(config, "appearance.json", before, after)
}

fn replace_profiles(
    config: &Path,
    filename: &str,
    before: &serde_json::Map<String, Value>,
    after: &serde_json::Map<String, Value>,
) -> io::Result<()> {
    storage::directory(config, true)?;
    let lock = storage::open(&config.join(LOCK_FILE), Access::Lock)?;
    lock.try_lock().map_err(io::Error::other)?;
    let path = config.join(filename);
    if &read(&path)? != before {
        return Err(io::Error::other("Appearance changed in another session"));
    }
    let text = serde_json::to_vec_pretty(after).map_err(io::Error::other)?;
    if text.len() as u64 > FILE_LIMIT {
        return Err(io::Error::other("Too many profiles"));
    }
    let temporary = config.join(format!("appearance.{}.tmp", storage::new_id()));
    let mut file = storage::open(&temporary, Access::New)?;
    let result = (|| {
        file.write_all(&text)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)?;
        storage::sync_directory(config)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}
