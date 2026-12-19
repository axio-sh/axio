// File handles stay local to this process. In particular, a Windows junction
// or alternate data stream must not expand a project's readable surface.
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
#[cfg(windows)]
use std::os::windows::{
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
};
use std::{
    fs::{File, Metadata, OpenOptions},
    io,
    path::Path,
};
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::*;

#[cfg(any(windows, test))]
pub fn windows_name(name: &str) -> bool {
    if name.contains([':', '\\', '/', '<', '>', '"', '|', '?', '*']) || name.ends_with([' ', '.']) {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))
}
pub fn plain(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
    }
    #[cfg(unix)]
    {
        !meta.is_symlink()
    }
}
pub fn read(path: &Path) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    o.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    #[cfg(windows)]
    o.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
    let file = o.open(path)?;
    let meta = file.metadata()?;
    if !plain(&meta) {
        return Err(io::Error::other("Refused linked file."));
    }
    // Check the opened handle so a replacement between listing and opening
    // cannot turn an ordinary file into an alias for another file.
    if meta.is_file() {
        #[cfg(unix)]
        let links = meta.nlink();
        #[cfg(windows)]
        let links = info(&file)?.2;
        if links != 1 {
            return Err(io::Error::other("Refused hard-linked file."));
        }
    }
    Ok(file)
}
pub fn create(path: &Path) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    o.mode(0o600);
    o.open(path)
}
#[cfg(windows)]
pub fn info(file: &File) -> io::Result<(u64, u64, u32)> {
    let mut out = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns this handle and the output lives through the call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut out) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        out.dwVolumeSerialNumber.into(),
        (u64::from(out.nFileIndexHigh) << 32) | u64::from(out.nFileIndexLow),
        out.nNumberOfLinks,
    ))
}
pub fn single(_path: &Path, m: &Metadata) -> bool {
    #[cfg(unix)]
    {
        m.is_file() && m.nlink() == 1
    }
    #[cfg(windows)]
    {
        m.is_file()
            && plain(m)
            && read(_path)
                .and_then(|f| f.metadata())
                .is_ok_and(|m| m.is_file())
    }
}
