//! Change ledger v1: content hashes, the stale-read guard and atomic
//! replacement.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest as _, Sha256};

use super::{Change, Class, Digest, FILE_LIMIT, Failure, Seen};

/// Folders whose contents the tools never change.
const PROTECTED: [&str; 4] = [".git", ".hg", ".jj", ".svn"];

pub fn digest(bytes: &[u8]) -> Digest {
    Digest(Sha256::digest(bytes).into())
}

pub fn fail(class: Class, message: impl Into<String>) -> Failure {
    Failure {
        class,
        message: message.into(),
    }
}

fn io(shown: &str, doing: &str, error: &io::Error) -> Failure {
    fail(Class::Io, format!("could not {doing} {shown}: {error}"))
}

/// What the model last saw of each file, by resolved path, and every
/// change applied.
#[derive(Default)]
pub struct Ledger {
    seen: HashMap<PathBuf, Digest>,
    changes: Vec<Change>,
}

/// A file as it stands before a change. `current` is `None` when it does
/// not exist yet.
pub struct Target {
    pub path: PathBuf,
    pub current: Option<Current>,
}

pub struct Current {
    pub bytes: Vec<u8>,
    pub digest: Digest,
    pub(super) permissions: Permissions,
}

impl Ledger {
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    pub fn restore(&mut self, seen: &[Seen]) {
        self.seen = seen
            .iter()
            .map(|seen| (seen.path.clone(), seen.digest))
            .collect();
    }

    pub fn saw(&mut self, path: &Path, digest: Digest) -> Seen {
        self.seen.insert(path.to_owned(), digest);
        Seen {
            path: path.to_owned(),
            digest,
        }
    }

    /// Removes `path` from what the model last saw, so after `/undo`
    /// restores or removes a file the model must read it again before
    /// editing it (or may recreate a removed file).
    pub fn forget(&mut self, path: &Path) {
        self.seen.remove(path);
    }

    /// Every file the model has seen, sorted by path.
    pub fn seen_paths(&self) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = self.seen.keys().cloned().collect();
        paths.sort();
        paths
    }

    /// Refuses a change unless the file is exactly what the model last
    /// read or wrote, or it never saw the file and the file is absent.
    pub fn guard(&self, shown: &str, target: &Target) -> Result<(), Failure> {
        let seen = self.seen.get(&target.path);
        match (seen, &target.current) {
            (Some(seen), Some(current)) if *seen == current.digest => Ok(()),
            (Some(_), Some(_)) => Err(fail(
                Class::Stale,
                format!(
                    "{shown} changed since it was last read, so nothing was written; \
                     read it again and redo the change"
                ),
            )),
            (Some(_), None) => Err(fail(
                Class::Stale,
                format!(
                    "{shown} was removed since it was last read, so nothing was written; \
                     read it again before changing it"
                ),
            )),
            (None, Some(_)) => Err(fail(
                Class::Unread,
                format!("{shown} exists but has not been read; read it before changing it"),
            )),
            (None, None) => Ok(()),
        }
    }

    /// Writes `bytes` in place of the target through a temporary file in
    /// the same folder, then records the change and returns what the
    /// model now knows of the file along with the applied change's exact
    /// prior and written bytes. The file keeps its permissions.
    /// Nothing is left behind on failure.
    pub fn replace(
        &mut self,
        shown: &str,
        target: Target,
        bytes: Vec<u8>,
    ) -> Result<(Seen, super::Applied), Failure> {
        let path = &target.path;
        let parent = path
            .parent()
            .ok_or_else(|| fail(Class::Invalid, "no folder"))?;
        if target.current.is_none() {
            fs::create_dir_all(parent)
                .map_err(|error| io(shown, "create the folder of", &error))?;
        }
        let temp = Temp::create(parent, target.current.is_some())
            .map_err(|error| io(shown, "create a file beside", &error))?;
        temp.fill(&bytes, target.current.as_ref().map(|c| &c.permissions))
            .map_err(|error| io(shown, "write", &error))?;
        #[cfg(test)]
        tests::fault();
        // Narrow the window for a change made since the file was loaded.
        let before = target.current.as_ref().map(|current| current.digest);
        let now = load(shown, path)?;
        if now.current.map(|current| current.digest) != before {
            return Err(fail(
                Class::Stale,
                format!("{shown} changed while it was being written, so nothing was written"),
            ));
        }
        temp.commit(path)
            .map_err(|error| io(shown, "replace", &error))?;
        sync_folder(parent);
        let after = digest(&bytes);
        self.seen.insert(path.clone(), after);
        self.changes.push(Change {
            path: target.path.clone(),
            before,
            after,
        });
        let seen = Seen {
            path: target.path.clone(),
            digest: after,
        };
        let applied = super::Applied {
            path: target.path,
            before,
            after,
            prior: target.current.map(|current| current.bytes),
            written: bytes,
        };
        Ok((seen, applied))
    }
}

/// Resolves a path argument against the root without following a link in
/// its last component. Folders on the way are resolved, so the result
/// names where a change would land.
pub fn resolve(root: &Path, argument: &str) -> Result<PathBuf, Failure> {
    if argument.is_empty() {
        return Err(fail(Class::Invalid, "the path is empty"));
    }
    let mut joined = PathBuf::new();
    for component in root.join(argument).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                joined.pop();
            }
            other => joined.push(other),
        }
    }
    let name = joined
        .file_name()
        .ok_or_else(|| fail(Class::Invalid, format!("{argument} does not name a file")))?
        .to_owned();
    // The deepest folder that exists is resolved; the rest is appended.
    let mut folder = joined.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut rest = Vec::new();
    loop {
        match fs::canonicalize(&folder) {
            Ok(resolved) => {
                let mut path = resolved;
                path.extend(rest.iter().rev());
                path.push(name);
                // On a case-insensitive file system the stored spelling of
                // an existing file keys the ledger, whatever the argument's.
                if fs::symlink_metadata(&path).is_ok_and(|metadata| !metadata.is_symlink())
                    && let Ok(stored) = fs::canonicalize(&path)
                {
                    return Ok(stored);
                }
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(last) = folder.file_name() else {
                    return Err(io(argument, "resolve", &error));
                };
                rest.push(last.to_owned());
                folder.pop();
            }
            Err(error) => return Err(io(argument, "resolve", &error)),
        }
    }
}

pub fn check_protected(shown: &str, path: &Path) -> Result<(), Failure> {
    let protected = path.components().any(|component| match component {
        Component::Normal(name) => is_protected(name),
        _ => false,
    });
    if protected {
        return Err(fail(
            Class::Protected,
            format!("{shown} is inside version-control internals, which file tools never change"),
        ));
    }
    Ok(())
}

pub(super) fn is_protected(name: &OsStr) -> bool {
    let name = name.to_string_lossy();
    PROTECTED
        .iter()
        .any(|protected| name.eq_ignore_ascii_case(protected))
}

/// Loads a file for a change, refusing links, folders and files over the
/// size limit.
pub fn load(shown: &str, path: &Path) -> Result<Target, Failure> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Target {
                path: path.to_owned(),
                current: None,
            });
        }
        Err(error) => return Err(io(shown, "inspect", &error)),
    };
    if metadata.is_symlink() {
        return Err(fail(
            Class::Link,
            format!("{shown} is a symbolic link; change the file it points to by its own path"),
        ));
    }
    check_regular(shown, &metadata)?;
    if links(path, &metadata).map_err(|error| io(shown, "inspect", &error))? > 1 {
        return Err(fail(
            Class::Link,
            format!(
                "{shown} has more than one hard link, and replacing it would separate the links"
            ),
        ));
    }
    let bytes = read(shown, path)?;
    Ok(Target {
        path: path.to_owned(),
        current: Some(Current {
            digest: digest(&bytes),
            bytes,
            permissions: metadata.permissions(),
        }),
    })
}

pub fn check_regular(shown: &str, metadata: &fs::Metadata) -> Result<(), Failure> {
    if metadata.is_dir() {
        return Err(fail(
            Class::Invalid,
            format!("{shown} is a folder, not a file"),
        ));
    }
    if !metadata.is_file() {
        return Err(fail(
            Class::Invalid,
            format!("{shown} is not a regular file"),
        ));
    }
    if metadata.len() > FILE_LIMIT as u64 {
        return Err(too_large(shown, metadata.len()));
    }
    Ok(())
}

pub fn too_large(shown: &str, size: u64) -> Failure {
    fail(
        Class::TooLarge,
        format!("{shown} is {size} bytes; file tools handle at most {FILE_LIMIT} bytes"),
    )
}

/// Reads at most one byte past the limit, in case the file grew.
pub fn read(shown: &str, path: &Path) -> Result<Vec<u8>, Failure> {
    let file = File::open(path).map_err(|error| io(shown, "open", &error))?;
    let mut bytes = Vec::new();
    io::Read::read_to_end(&mut io::Read::take(file, FILE_LIMIT as u64 + 1), &mut bytes)
        .map_err(|error| io(shown, "read", &error))?;
    if bytes.len() > FILE_LIMIT {
        return Err(too_large(shown, bytes.len() as u64));
    }
    Ok(bytes)
}

#[cfg(unix)]
fn links(_: &Path, metadata: &fs::Metadata) -> io::Result<u64> {
    Ok(std::os::unix::fs::MetadataExt::nlink(metadata))
}

// Stable Rust exposes no link count on Windows, so it is read from the
// file's handle.
#[cfg(windows)]
fn links(path: &Path, _: &fs::Metadata) -> io::Result<u64> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let file = File::open(path)?;
    // SAFETY: the structure is plain data, for which zero is valid.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the handle stays open for the call and `info` outlives it.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(u64::from(info.nNumberOfLinks))
}

#[cfg(not(any(unix, windows)))]
fn links(_: &Path, _: &fs::Metadata) -> io::Result<u64> {
    Ok(1)
}

#[cfg(unix)]
pub(super) fn sync_folder(folder: &Path) {
    // Makes the rename durable. A failure leaves the change applied, so it
    // is not reported.
    if let Ok(folder) = File::open(folder) {
        let _ = folder.sync_all();
    }
}

#[cfg(not(unix))]
pub(super) fn sync_folder(_: &Path) {}

/// A temporary file that is removed unless it is renamed into place.
pub(super) struct Temp {
    path: PathBuf,
    file: Option<File>,
}

impl Temp {
    /// A temporary file replacing an existing one starts readable only by
    /// its owner, because its permissions are copied only after it is
    /// written. A new file gets the default permissions.
    pub(super) fn create(folder: &Path, replacing: bool) -> io::Result<Temp> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(
            &mut options,
            if replacing { 0o600 } else { 0o666 },
        );
        #[cfg(not(unix))]
        let _ = replacing;
        loop {
            let name = format!(
                ".axio-{}-{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let path = folder.join(name);
            match options.open(&path) {
                Ok(file) => {
                    return Ok(Temp {
                        path,
                        file: Some(file),
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }

    pub(super) fn fill(&self, bytes: &[u8], permissions: Option<&Permissions>) -> io::Result<()> {
        let mut file = self.file.as_ref().expect("an open temporary file");
        file.write_all(bytes)?;
        file.sync_all()?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions.clone())?;
        }
        Ok(())
    }

    pub(super) fn commit(mut self, path: &Path) -> io::Result<()> {
        // Windows cannot rename a file that is still open.
        drop(self.file.take());
        fs::rename(&self.path, path)?;
        self.path = PathBuf::new();
        Ok(())
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        drop(self.file.take());
        if !self.path.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::cell::RefCell;

    thread_local! {
        static FAULT: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(None);
    }

    /// Runs `fault` once on this thread, after the next temporary file is
    /// written and before it replaces the target.
    pub fn inject(fault: impl FnOnce() + 'static) {
        FAULT.with(|slot| *slot.borrow_mut() = Some(Box::new(fault)));
    }

    pub(super) fn fault() {
        if let Some(fault) = FAULT.with(|slot| slot.borrow_mut().take()) {
            fault();
        }
    }

    /// The new content of a private file must not be readable by others
    /// while it is being written, before the file's permissions are copied.
    #[cfg(unix)]
    #[test]
    fn a_temporary_file_for_an_existing_file_starts_private() {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::env::temp_dir().join(format!(
            "axio-ledger-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .subsec_nanos()
        ));
        std::fs::create_dir(&folder).unwrap();
        let temp = super::Temp::create(&folder, true).unwrap();
        let mode = std::fs::metadata(&temp.path).unwrap().permissions().mode();
        drop(temp);
        std::fs::remove_dir(&folder).unwrap();
        assert_eq!(mode & 0o077, 0, "mode {mode:o}");
    }
}
