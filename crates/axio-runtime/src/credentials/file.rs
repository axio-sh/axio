//! The private key file: `credentials/keys.json` in the data folder.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::Error;
use crate::session::storage::{self, Access};

const FILE: &str = "keys.json";
const LOCK: &str = "keys.lock";
const LIMIT: u64 = 64 * 1024;

pub(super) fn folder(data_dir: &Path) -> PathBuf {
    data_dir.join("credentials")
}

pub(super) fn get(folder: &Path, provider: &str) -> Result<Option<String>, Error> {
    Ok(read(&folder.join(FILE))?.remove(provider))
}

pub(super) fn set(folder: &Path, provider: &str, key: &str) -> Result<(), Error> {
    change(folder, |keys| {
        keys.insert(provider.to_owned(), key.to_owned());
        true
    })
    .map(drop)
}

pub(super) fn remove(folder: &Path, provider: &str) -> Result<bool, Error> {
    match fs::symlink_metadata(folder.join(FILE)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
        Ok(_) => {}
    }
    change(folder, |keys| keys.remove(provider).is_some())
}

/// Applies `edit` to the saved keys under the lock and writes them back
/// when it reports a change, which is returned.
fn change(
    folder: &Path,
    edit: impl FnOnce(&mut BTreeMap<String, String>) -> bool,
) -> Result<bool, Error> {
    private_folder(folder)?;
    let lock = storage::open(&folder.join(LOCK), Access::Lock)?;
    lock.lock()?;
    sweep(folder);
    let path = folder.join(FILE);
    let mut keys = read(&path)?;
    if !edit(&mut keys) {
        return Ok(false);
    }
    let mut text = serde_json::to_string_pretty(&keys).map_err(io::Error::other)?;
    text.push('\n');
    let temporary = folder.join(format!("{FILE}.{}.tmp", storage::new_id()));
    let written = storage::open(&temporary, Access::New).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(&temporary, &path)?;
        storage::sync_directory(folder)
    });
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written?;
    Ok(true)
}

/// Creates `folder` privately, or makes an existing one private, refusing
/// a link or a folder that belongs to someone else.
fn private_folder(folder: &Path) -> io::Result<()> {
    storage::directory(folder, true)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let metadata = fs::symlink_metadata(folder)?;
        // SAFETY: geteuid has no preconditions and cannot fail.
        if metadata.uid() != unsafe { libc::geteuid() } {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{} belongs to another user", folder.display()),
            ));
        }
        if metadata.mode() & 0o077 != 0 {
            fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

/// The keys in the file at `path`, or none when there is no file.
fn read(path: &Path) -> Result<BTreeMap<String, String>, Error> {
    let file = match storage::open(path, Access::Read) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        result => result?,
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = file.metadata()?;
        // SAFETY: geteuid has no preconditions and cannot fail.
        let user = unsafe { libc::geteuid() };
        if metadata.uid() != user || metadata.mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "{} can be read or changed by other users, so Axio does not use it. \
                     Make it private with chmod 600",
                    path.display()
                ),
            )
            .into());
        }
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(Error::Damaged);
    }
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(object)) => object
            .into_iter()
            .map(|(provider, key)| match key {
                Value::String(key) => Ok((provider, key)),
                _ => Err(Error::Damaged),
            })
            .collect(),
        _ => Err(Error::Damaged),
    }
}

/// Removes temporary files that a writer which crashed left behind. Every
/// writer holds the lock while its own file exists, so under the lock any
/// that remain are stale.
fn sweep(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let prefix = format!("{FILE}.");
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name
            .to_str()
            .and_then(|name| name.strip_prefix(&prefix)?.strip_suffix(".tmp"))
            .is_some()
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}
