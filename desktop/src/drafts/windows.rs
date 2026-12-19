use super::*;
use crate::disk;
use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use windows_sys::Win32::{
    Foundation::LocalFree, Security::Cryptography::*, Storage::FileSystem::*,
};

// Windows locks byte ranges on files, not directories. Deny deletion of the
// directory and lease until the store is dropped. Never truncate a prior lease.
pub(super) fn lock(dir: &Path) -> io::Result<(File, File)> {
    let directory = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(dir)?;
    if !disk::plain(&directory.metadata()?) {
        return Err(reject());
    }
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(dir.join(".lease"))?;
    if !disk::plain(&lock.metadata()?) || disk::info(&lock)?.2 != 1 {
        return Err(reject());
    }
    lock.try_lock()
        .map_err(|_| io::Error::other("Another window is using these drafts."))?;
    Ok((directory, lock))
}

// DPAPI binds recovery to the interactive user even on an inherited, shared
// ACL. Never request a system dialog or fall back to plaintext.
pub(super) fn protect(mut bytes: Vec<u8>, encrypt: bool) -> io::Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into().map_err(|_| reject())?,
        pbData: bytes.as_mut_ptr(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: input borrows bytes for this call, output is LocalAlloc-owned.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 || out.pbData.is_null() {
            return Err(reject());
        }
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(result)
    }
}
#[test]
fn recovery_is_not_plaintext_and_rejects_tampering() {
    let text = b"sandstone notebook".to_vec();
    let mut sealed = protect(text.clone(), true).unwrap();
    assert!(!sealed.windows(text.len()).any(|v| v == text));
    assert_eq!(protect(sealed.clone(), false).unwrap(), text);
    sealed[0] ^= 1;
    assert!(protect(sealed, false).is_err());
}
