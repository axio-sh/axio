use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::path::{Component, Path, PathBuf};

#[derive(Clone)]
pub(crate) struct ProjectRoot(PathBuf);

impl ProjectRoot {
    pub(crate) fn new(path: &Path) -> io::Result<Self> {
        let path = path.canonicalize()?;
        if !fs::metadata(&path)?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok(Self(path))
    }

    pub(super) fn directory(&self, path: &Path) -> io::Result<PathBuf> {
        let (path, meta) = self.checked(path)?;
        if is_link(&meta) || !meta.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok(path)
    }

    pub(super) fn open_file(&self, path: &Path) -> io::Result<(PathBuf, File)> {
        let (absolute, meta) = self.checked(path)?;
        if is_link(&meta) || !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a regular file",
            ));
        }

        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(target_os = "macos")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // O_NOFOLLOW_ANY | O_NONBLOCK
            options.custom_flags(0x2000_0000 | 4);
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // O_NOFOLLOW has a different value on arm. O_NONBLOCK avoids waiting on a FIFO.
            let no_follow = if cfg!(any(target_arch = "arm", target_arch = "aarch64")) {
                0x8000
            } else {
                0x20000
            };
            options.custom_flags(no_follow | 0x800);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
        }
        let file = options.open(&absolute)?;
        let opened = file.metadata()?;
        if is_link(&opened) || !opened.is_file() {
            return Err(path_changed());
        }
        self.check_file(path, &opened)?;
        Ok((absolute, file))
    }

    pub(super) fn check_file(&self, path: &Path, opened: &Metadata) -> io::Result<()> {
        let (path, current) = self.checked(path)?;
        if is_link(&current) || !current.is_file() || !path.canonicalize()?.starts_with(&self.0) {
            return Err(path_changed());
        }
        if !same_file(opened, &current) {
            return Err(path_changed());
        }
        Ok(())
    }

    fn checked(&self, path: &Path) -> io::Result<(PathBuf, Metadata)> {
        let relative = relative(path)?;
        if self.0.canonicalize()? != self.0 {
            return Err(path_changed());
        }
        let mut absolute = self.0.clone();
        let mut meta = fs::symlink_metadata(&absolute)?;
        for part in relative.components() {
            if is_link(&meta) || !meta.is_dir() {
                return Err(io::ErrorKind::NotADirectory.into());
            }
            absolute.push(part);
            meta = fs::symlink_metadata(&absolute)?;
        }
        Ok((absolute, meta))
    }
}

pub(super) fn relative(path: &Path) -> io::Result<PathBuf> {
    let mut relative = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(name) => {
                // A Windows alternate data stream is not a directory entry.
                #[cfg(windows)]
                if name.as_encoded_bytes().contains(&b':') {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                relative.push(name);
            }
            Component::CurDir => {}
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        }
    }
    Ok(relative)
}

pub(super) fn is_link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junctions and other reparse points are leaves too.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

#[cfg(unix)]
fn same_file(opened: &Metadata, current: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    opened.dev() == current.dev() && opened.ino() == current.ino()
}

#[cfg(not(unix))]
fn same_file(opened: &Metadata, current: &Metadata) -> bool {
    opened.created().ok() == current.created().ok()
        && opened.modified().ok() == current.modified().ok()
        && opened.len() == current.len()
}

pub(super) fn path_changed() -> io::Error {
    io::Error::new(
        io::ErrorKind::Interrupted,
        "project path changed during access",
    )
}
