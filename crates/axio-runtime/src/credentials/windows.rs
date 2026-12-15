//! Keys as generic credentials in the Windows Credential Manager.

use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
use windows_sys::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};

use super::Error;

const STORE: &str = "Windows Credential Manager";

/// The credential's target name as a null-terminated UTF-16 string.
fn target(scope: &str, provider: &str) -> Vec<u16> {
    format!("axio/api-key/{provider}/{scope}")
        .encode_utf16()
        .chain([0])
        .collect()
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn last_error() -> u32 {
    // SAFETY: GetLastError has no preconditions.
    unsafe { GetLastError() }
}

fn failed(code: u32) -> Error {
    Error::Native {
        store: STORE,
        code: code.into(),
    }
}

pub(super) fn get(scope: &str, provider: &str) -> Result<Option<String>, Error> {
    let target = target(scope, provider);
    let mut credential: *mut CREDENTIALW = ptr::null_mut();
    // SAFETY: `target` is null-terminated and outlives the call, which
    // stores a buffer owned by the system in `credential` on success.
    if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) } == 0 {
        return match last_error() {
            ERROR_NOT_FOUND => Ok(None),
            code => Err(failed(code)),
        };
    }
    // SAFETY: on success `credential` points to a valid CREDENTIALW whose
    // blob holds `CredentialBlobSize` bytes, until CredFree releases it.
    let bytes = unsafe {
        let blob = &*credential;
        let bytes = match blob.CredentialBlob.is_null() {
            true => Vec::new(),
            false => {
                std::slice::from_raw_parts(blob.CredentialBlob, blob.CredentialBlobSize as usize)
                    .to_vec()
            }
        };
        CredFree(credential.cast());
        bytes
    };
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| Error::Damaged)
}

pub(super) fn set(scope: &str, provider: &str, key: &str) -> Result<(), Error> {
    let mut target = target(scope, provider);
    let mut user = wide("axio");
    let mut blob = key.as_bytes().to_vec();
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: user.as_mut_ptr(),
        ..CREDENTIALW::default()
    };
    // SAFETY: every pointer in `credential` refers to a live buffer that
    // outlives the call, and the strings are null-terminated.
    let written = unsafe { CredWriteW(&credential, 0) };
    blob.fill(0);
    match written {
        0 => Err(failed(last_error())),
        _ => Ok(()),
    }
}

pub(super) fn remove(scope: &str, provider: &str) -> Result<bool, Error> {
    let target = target(scope, provider);
    // SAFETY: `target` is null-terminated and outlives the call.
    if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
        return match last_error() {
            ERROR_NOT_FOUND => Ok(false),
            code => Err(failed(code)),
        };
    }
    Ok(true)
}
