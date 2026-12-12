use std::fs::File;
use std::io::{self, PipeReader, PipeWriter, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr::null_mut;
use std::time::Instant;
use windows_sys::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
};
use windows_sys::Win32::System::Pipes::{GetNamedPipeInfo, PIPE_SERVER_END, PeekNamedPipe};
use windows_sys::Win32::System::Threading::{
    GetCurrentThreadId, GetThreadIOPendingFlag, OpenThread, THREAD_QUERY_INFORMATION,
};

pub(super) fn fill(reader: &PipeReader, writer: &mut PipeWriter) {
    let (mut flags, mut outbound, mut inbound) = (0, 0, 0);
    let ok = unsafe {
        GetNamedPipeInfo(
            reader.as_raw_handle(),
            &mut flags,
            &mut outbound,
            &mut inbound,
            null_mut(),
        )
    };
    assert_ne!(ok, 0, "{}", io::Error::last_os_error());
    // Pipe quotas are named from the server's point of view.
    let quota = if flags & PIPE_SERVER_END != 0 {
        inbound
    } else {
        outbound
    };
    assert_ne!(quota, 0);
    writer.write_all(&vec![b'x'; quota as usize]).unwrap();
    assert_eq!(available(reader), quota);
}

pub(super) fn available(reader: &PipeReader) -> u32 {
    let mut available = 0;
    let ok = unsafe {
        PeekNamedPipe(
            reader.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            &mut available,
            null_mut(),
        )
    };
    assert_ne!(ok, 0, "{}", io::Error::last_os_error());
    available
}

pub(super) fn redirect(writer: &PipeWriter, stderr: bool) {
    let stream = if stderr {
        STD_ERROR_HANDLE
    } else {
        STD_OUTPUT_HANDLE
    };
    // SetStdHandle borrows the handle. The fixture keeps the writer until exit.
    let ok = unsafe { SetStdHandle(stream, writer.as_raw_handle()) };
    assert_ne!(ok, 0, "{}", io::Error::last_os_error());
}

pub(super) fn monitor(terminal: bool) -> impl FnOnce() + Send + 'static {
    let handle = unsafe { OpenThread(THREAD_QUERY_INFORMATION, 0, GetCurrentThreadId()) };
    assert!(!handle.is_null(), "{}", io::Error::last_os_error());
    let issuer = unsafe { OwnedHandle::from_raw_handle(handle) };
    move || {
        let deadline = Instant::now() + super::WATCHDOG;
        loop {
            let mut pending = 0;
            let ok = unsafe { GetThreadIOPendingFlag(issuer.as_raw_handle(), &mut pending) };
            assert_ne!(ok, 0, "{}", io::Error::last_os_error());
            if pending != 0 {
                if terminal {
                    eprintln!("pending");
                }
                super::generate_interrupt();
                return;
            }
            assert!(
                Instant::now() < deadline,
                "no pending I/O on fixture thread"
            );
            std::thread::yield_now();
        }
    }
}

pub(super) struct ConsoleRedirect {
    stream: u32,
    original: RawHandle,
    _console: File,
}

impl ConsoleRedirect {
    pub(super) fn install(stream: u32, console: File) -> Self {
        let original = unsafe { GetStdHandle(stream) };
        assert_ne!(unsafe { SetStdHandle(stream, console.as_raw_handle()) }, 0);
        Self {
            stream,
            original,
            _console: console,
        }
    }
}

impl Drop for ConsoleRedirect {
    fn drop(&mut self) {
        // Restore the borrowed standard handle before closing the console.
        let restored = unsafe { SetStdHandle(self.stream, self.original) };
        assert_ne!(restored, 0);
        assert_eq!(unsafe { GetStdHandle(self.stream) }, self.original);
    }
}

pub(super) fn verify_console_output() {
    use windows_sys::Win32::System::Console::{
        CONSOLE_SCREEN_BUFFER_INFO, GetConsoleMode, GetConsoleScreenBufferInfo,
        ReadConsoleOutputCharacterW,
    };

    let output = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("CONOUT$")
        .unwrap();
    let handle = output.as_raw_handle();
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    let mut before = 0;
    unsafe {
        assert_ne!(GetConsoleMode(handle, &mut before), 0);
        assert_ne!(GetConsoleScreenBufferInfo(handle, &mut info), 0);
    }
    let _redirect = ConsoleRedirect::install(STD_OUTPUT_HANDLE, output);
    let (stopped, cancel) = axio_core::turn();
    cancel.request();
    let mut rejected = crate::stdio::Output(&stopped.stop_token());
    assert!(crate::write_fragment(&mut rejected, "X").is_err());
    let (turn, _) = axio_core::turn();
    let token = turn.stop_token();
    crate::write_fragment(&mut crate::stdio::Output(&token), "one").unwrap();
    let (mut text, mut count, mut after) = ([0; 3], 0, 0);
    unsafe {
        let pos = info.dwCursorPosition;
        let read = ReadConsoleOutputCharacterW(handle, text.as_mut_ptr(), 3, pos, &mut count);
        assert_ne!(read, 0);
        assert_ne!(GetConsoleMode(handle, &mut after), 0);
    }
    assert_eq!(count, 3);
    assert_eq!(String::from_utf16(&text).unwrap(), "one");
    assert_eq!(before, after);
}
