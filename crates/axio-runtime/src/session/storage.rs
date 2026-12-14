//! Private, link-safe files and the default location.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::DIR_VARIABLE;

#[derive(Clone, Copy)]
pub(super) enum Access {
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
        "refusing a session path that is a symbolic link or not a regular file",
    )
}

/// Opens a file without following a symbolic link in its final component.
/// New files are private to the owner.
pub(super) fn open(path: &Path, access: Access) -> io::Result<File> {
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
pub(super) fn directory(dir: &Path, create: bool) -> io::Result<()> {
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
            "refusing a session directory that is a symbolic link or not a directory",
        ));
    }
    Ok(())
}

/// Makes a newly created entry in `dir` durable.
pub(super) fn sync_directory(dir: &Path) -> io::Result<()> {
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

/// A fresh session id: milliseconds since the epoch, then 64 random bits.
pub(super) fn new_id() -> String {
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

/// The sessions directory for the given environment. The override
/// variable moves all of Axio's user data into one directory. Otherwise
/// sessions live in the platform data directory. An earlier release's
/// variable and directory are never consulted.
pub(super) fn locate(var: &dyn Fn(&str) -> Option<OsString>) -> io::Result<PathBuf> {
    let absolute = |name: &str| {
        var(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    if let Some(dir) = var(DIR_VARIABLE).filter(|value| !value.is_empty()) {
        let dir = PathBuf::from(dir);
        if !dir.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{DIR_VARIABLE} must be an absolute path"),
            ));
        }
        return Ok(dir.join("sessions"));
    }
    let data = if cfg!(windows) {
        absolute("LOCALAPPDATA")
    } else {
        absolute("XDG_DATA_HOME").or_else(|| absolute("HOME").map(|home| home.join(".local/share")))
    };
    data.map(|data| data.join("axio").join("sessions"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("no data directory was found; set {DIR_VARIABLE} to an absolute path"),
            )
        })
}
