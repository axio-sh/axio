//! Content-addressed, private, link-safe blob storage for byte-exact prior
//! file contents. Blobs live under `blobs/` beside `sessions/`, named by
//! their 64-character lowercase SHA-256 hex digest, and are written
//! atomically through a temporary file. Resuming never opens them.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::storage::{self, Access};
use crate::files::{self, Digest, FILE_LIMIT};

/// Resolves the blobs directory for a sessions store at `sessions_dir`.
pub(super) fn dir_for(sessions_dir: &Path) -> PathBuf {
    if sessions_dir.file_name() == Some(OsStr::new("sessions"))
        && let Some(parent) = sessions_dir.parent()
    {
        return parent.join("blobs");
    }
    sessions_dir.join("blobs")
}

/// Stores `bytes` under `digest`, atomically and privately. Returns an error
/// if `bytes` do not hash to `digest` or if the directory or target is a
/// symlink or exposed to other users.
pub(super) fn put(blobs: &Path, digest: Digest, bytes: &[u8], durable: bool) -> io::Result<()> {
    if files::digest(bytes) != digest {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "blob bytes do not match their digest",
        ));
    }
    storage::directory(blobs, true)?;
    storage::private_if_present(blobs)?;
    let target = blobs.join(digest.to_string());
    if let Ok(meta) = fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing a blob path that is a symbolic link or not a regular file",
            ));
        }
        storage::private(&target, &meta)?;
        if meta.len() == bytes.len() as u64 {
            // Verify existing blob matches before skipping write.
            let file = storage::open(&target, Access::Read)?;
            let mut existing = Vec::with_capacity(bytes.len());
            file.take(FILE_LIMIT as u64 + 1)
                .read_to_end(&mut existing)?;
            if existing == bytes {
                return Ok(());
            }
        }
    }

    let mut temp = TempBlob::create(blobs)?;
    {
        let file = temp.file.as_mut().expect("open temp blob");
        file.write_all(bytes)?;
        if durable {
            file.sync_all()?;
        }
    }
    temp.commit(&target)?;
    if durable {
        storage::sync_directory(blobs)?;
    }
    Ok(())
}

/// Loads and verifies the bytes for `digest`, or returns `Ok(None)` if the
/// blob does not exist. Refuses symlinks, exposed directories and checksum
/// mismatches.
pub(super) fn get(blobs: &Path, digest: Digest) -> io::Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(blobs) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
        Ok(_) => {}
    }
    storage::directory(blobs, false)?;
    storage::private_if_present(blobs)?;
    let target = blobs.join(digest.to_string());
    let file = match storage::open(&target, Access::Read) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
        Ok(file) => file,
    };
    let meta = file.metadata()?;
    storage::private(&target, &meta)?;
    let mut bytes = Vec::with_capacity((meta.len() as usize).min(FILE_LIMIT));
    file.take(FILE_LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > FILE_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "stored blob exceeds the file size limit",
        ));
    }
    if files::digest(&bytes) != digest {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "stored blob checksum does not match its digest",
        ));
    }
    Ok(Some(bytes))
}

struct TempBlob {
    path: PathBuf,
    file: Option<File>,
}

impl TempBlob {
    fn create(dir: &Path) -> io::Result<TempBlob> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let name = format!(
                ".axio-blob-{}-{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let path = dir.join(name);
            match storage::open(&path, Access::New) {
                Ok(file) => {
                    return Ok(TempBlob {
                        path,
                        file: Some(file),
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }

    fn commit(mut self, target: &Path) -> io::Result<()> {
        drop(self.file.take());
        fs::rename(&self.path, target)?;
        self.path = PathBuf::new();
        Ok(())
    }
}

impl Drop for TempBlob {
    fn drop(&mut self) {
        drop(self.file.take());
        if !self.path.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.path);
        }
    }
}
