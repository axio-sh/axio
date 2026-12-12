use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::System::IO::CancelSynchronousIo;
use windows_sys::Win32::System::Threading::{GetCurrentThreadId, OpenThread, THREAD_TERMINATE};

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

pub(super) fn read(bytes: &mut [u8]) -> io::Result<usize> {
    // Retain the standard library's UTF-16 console input conversion.
    io::stdin().lock().read(bytes)
}

pub(super) fn write(stderr: bool, bytes: &[u8]) -> io::Result<usize> {
    // All CLI fragments are ASCII. Avoid stdout's line buffer and any implicit
    // shutdown retry against a full pipe. Only the duplicate is ever closed.
    let handle = if stderr {
        io::stderr().as_handle().try_clone_to_owned()?
    } else {
        io::stdout().as_handle().try_clone_to_owned()?
    };
    File::from(handle).write(bytes)
}
