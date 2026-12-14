//! Private, link-safe files and the default location. The trust record
//! shares the file helpers.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::DIR_VARIABLE;

#[derive(Clone, Copy)]
pub(crate) enum Access {
    /// Read only.
    Read,
    /// Read and write an existing file.
    Existing,
    /// Create a file that must not exist yet.
    New,
    /// Open or create, for lock files.
    Lock,
}

fn unsafe_path() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "refusing a path that is a symbolic link or not a regular file",
    )
}

/// Opens a file without following a symbolic link in its final component.
/// New files are private to the owner.
pub(crate) fn open(path: &Path, access: Access) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    match access {
        Access::Read => {}
        Access::Existing => {
            options.write(true);
        }
        Access::New => {
            options.write(true).create_new(true);
        }
        Access::Lock => {
            options.write(true).create(true);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path);
    // O_NOFOLLOW reports a link in the final component as ELOOP, or as
    // EMLINK on some BSDs.
    #[cfg(unix)]
    let file = file.map_err(|error| {
        if matches!(error.raw_os_error(), Some(libc::ELOOP | libc::EMLINK)) {
            unsafe_path()
        } else {
            error
        }
    });
    let file = file?;
    let metadata = file.metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(unsafe_path());
        }
    }
    if !metadata.is_file() {
        return Err(unsafe_path());
    }
    Ok(file)
}

/// Checks that `dir` is a real directory, creating it and any missing
/// parents privately when `create` is set.
pub(crate) fn directory(dir: &Path, create: bool) -> io::Result<()> {
    if create {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        // A symbolic link to a directory satisfies a recursive create, so
        // the check below must follow it.
        builder.create(dir)?;
    }
    let metadata = fs::symlink_metadata(dir)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing a directory that is a symbolic link or not a directory",
        ));
    }
    Ok(())
}

/// Why others could change a file or folder with this `mode` and
/// `owner`, when the current user is `user`.
#[cfg(unix)]
pub(crate) fn exposed(mode: u32, owner: u32, user: u32) -> Option<&'static str> {
    if owner != user {
        Some("belongs to another user")
    } else if mode & 0o022 != 0 {
        Some("is writable by other users")
    } else {
        None
    }
}

/// Refuses `path`, described by `metadata`, when someone besides the
/// current user could change it. Only Unix modes and owners are checked;
/// Windows access control lists are not.
pub(crate) fn private(path: &Path, metadata: &fs::Metadata) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no preconditions and cannot fail.
        let user = unsafe { libc::geteuid() };
        if let Some(why) = exposed(metadata.mode(), metadata.uid(), user) {
            let shown = path.display();
            let fix = match metadata.uid() == user {
                true => format!(". Remove their access with chmod go-w {shown}"),
                false => String::new(),
            };
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{shown} {why}, so Axio does not use it{fix}"),
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = (path, metadata);
    Ok(())
}

/// Checks `path` with [`private`] when it exists, following links.
pub(crate) fn private_if_present(path: &Path) -> io::Result<()> {
    match fs::metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(metadata) => private(path, &metadata),
    }
}

/// Makes a newly created entry in `dir` durable.
pub(crate) fn sync_directory(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    // Windows has no portable way to sync a directory through the
    // standard library; NTFS journals the new entry itself.
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// The verified header of the log at `path` and when the log was last
/// written, reading only its first line.
pub(super) fn header(path: &Path) -> Option<(super::Header, std::time::SystemTime)> {
    use std::io::{BufRead, BufReader, Read};
    let file = open(path, Access::Read).ok()?;
    let modified = file.metadata().ok()?.modified().ok()?;
    let mut line = Vec::new();
    BufReader::new(file.take(64 * 1024))
        .read_until(b'\n', &mut line)
        .ok()?;
    super::format::parse(&line)
        .header
        .map(|header| (header, modified))
}

/// At most `limit` bytes from the start of the log at `path`, and the
/// log's length.
pub(super) fn head(path: &Path, limit: u64) -> Option<(Vec<u8>, u64)> {
    use std::io::Read;
    let file = open(path, Access::Read).ok()?;
    let size = file.metadata().ok()?.len();
    let mut bytes = Vec::with_capacity(size.min(limit) as usize);
    file.take(limit).read_to_end(&mut bytes).ok()?;
    Some((bytes, size))
}

/// A fresh session id: milliseconds since the epoch, then 64 random bits.
pub(crate) fn new_id() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let millis = now_millis();
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(millis);
    hasher.write_u32(std::process::id());
    hasher.write_u64(COUNT.fetch_add(1, Ordering::Relaxed));
    format!("{millis:012x}-{:016x}", hasher.finish())
}

pub(super) fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

/// Ids name files, so they are limited to a safe alphabet.
pub(super) fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The sessions directory for the given environment: `sessions` in the
/// data folder that [`Places`](crate::places::Places) resolves.
pub(super) fn locate(var: &dyn Fn(&str) -> Option<OsString>) -> io::Result<PathBuf> {
    crate::places::Places::from_lookup(var)?
        .data
        .map(|data| data.join("sessions"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("no data directory was found; set {DIR_VARIABLE} to an absolute path"),
            )
        })
}
