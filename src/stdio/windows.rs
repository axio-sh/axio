use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::System::IO::CancelSynchronousIo;
use windows_sys::Win32::System::Threading::{GetCurrentThreadId, OpenThread, THREAD_TERMINATE};

mod console;
pub(super) use console::Reader;

pub(super) struct Target(OwnedHandle);

impl Target {
    pub(super) fn current() -> io::Result<(Self, ())> {
        // A pseudo-handle would refer to the dispatcher there. Retain the
        // issuing thread's real handle until the last wake has returned.
        let handle = unsafe { OpenThread(THREAD_TERMINATE, 0, GetCurrentThreadId()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok((Self(unsafe { OwnedHandle::from_raw_handle(handle) }), ()))
    }

    pub(super) fn interrupt(&self) {
        // A request can see no pending I/O on either side of the call.
        // The caller reissues until this exact operation acknowledges.
        unsafe {
            CancelSynchronousIo(self.0.as_raw_handle());
        }
    }
}

fn read(bytes: &mut [u8]) -> io::Result<usize> {
    synchronous(io::stdin().as_raw_handle())?;
    io::stdin().lock().read(bytes)
}

impl super::Destination<'_> {
    pub(super) fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        self.admit(|| {
            // Cover handle queries too. A console send replaces this wake
            // with a fresh one for each attempt, including short writes.
            let handle = match self {
                Self::Diagnostic(_) => io::stderr().as_handle().try_clone_to_owned()?,
                Self::Output(_) | Self::Final(_) => {
                    io::stdout().as_handle().try_clone_to_owned()?
                }
            };
            if console::console(handle.as_raw_handle()) {
                return console::write(self, handle.as_raw_handle(), bytes);
            }
            synchronous(handle.as_raw_handle())?;
            File::from(handle).write(bytes)
        })
    }
}

fn synchronous(handle: std::os::windows::io::RawHandle) -> io::Result<()> {
    use windows_sys::Wdk::Storage::FileSystem::{
        FILE_MODE_INFORMATION, FILE_SYNCHRONOUS_IO_ALERT, FILE_SYNCHRONOUS_IO_NONALERT,
        FileModeInformation, NtQueryInformationFile,
    };
    use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

    let mut mode = FILE_MODE_INFORMATION::default();
    let mut status = IO_STATUS_BLOCK::default();
    // FileModeInformation queries the open file's mode without transferring
    // any data. The caller keeps the handle alive through this query.
    let result = unsafe {
        NtQueryInformationFile(
            handle,
            &mut status,
            std::ptr::from_mut(&mut mode).cast(),
            size_of_val(&mode) as u32,
            FileModeInformation,
        )
    };
    let sync = FILE_SYNCHRONOUS_IO_ALERT | FILE_SYNCHRONOUS_IO_NONALERT;
    if result != 0 || mode.Mode & sync == 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(())
}

#[test]
fn reject_overlapped_handles_before_transferring_data() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OVERLAPPED;

    let file = File::open(std::env::current_exe().unwrap()).unwrap();
    synchronous(file.as_raw_handle()).unwrap();
    let asynchronous = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OVERLAPPED)
        .open(std::env::current_exe().unwrap())
        .unwrap();
    let error = synchronous(asynchronous.as_raw_handle()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Unsupported);
}
