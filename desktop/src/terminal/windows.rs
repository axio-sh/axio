//! Windows pseudoconsole. Pipe I/O never blocks the window thread. The shell
//! starts suspended and cannot run until it belongs to this tab's private job.
use super::{Position, Selection};
use std::{
    ffi::OsStr,
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Console::*, JobObjects::*, Threading::*},
};

struct Console(HPCON);
impl Drop for Console {
    fn drop(&mut self) {
        // SAFETY: exactly one owner, the reader drains until the last close.
        unsafe { ClosePseudoConsole(self.0) }
    }
}
pub struct Terminal {
    pub anchor: Option<Position>,
    pub selection: Option<Selection>,
    pub parser: vt100::Parser,
    pub exit: Option<i32>,
    process: OwnedHandle,
    job: OwnedHandle,
    console: Console,
    input: SyncSender<Vec<u8>>,
    output: Receiver<Vec<u8>>,
}
fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}
fn coord(rows: u16, cols: u16) -> COORD {
    COORD {
        X: cols.clamp(1, 32767) as i16,
        Y: rows.clamp(1, 32767) as i16,
    }
}
fn start(console: HPCON, root: &Path, home: &Path) -> io::Result<(OwnedHandle, OwnedHandle)> {
    let system = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("Missing Windows system directory."))?;
    let bin = system.join("System32");
    let exe = bin.join("cmd.exe");
    let helper = crate::work::executable()?;
    let path = std::env::join_paths([
        helper.parent().unwrap(),
        &bin,
        &system,
        &home.join(".cargo/bin"),
    ])
    .map_err(io::Error::other)?;
    let mut env = Vec::new();
    for (key, value) in [
        ("ComSpec", exe.as_path()),
        ("HOME", home),
        ("PATH", Path::new(&path)),
        ("SystemRoot", &system),
        ("USERPROFILE", home),
    ] {
        env.extend(key.encode_utf16());
        env.push(b'=' as u16);
        env.extend(wide(value));
    }
    env.push(0);
    let mut cwd = root.to_owned();
    if let Some(name) = root.to_str().and_then(|s| s.strip_prefix(r"\\?\"))
        && name.as_bytes().get(1) == Some(&b':')
    {
        cwd = PathBuf::from(name);
    }
    // SAFETY: all pointers borrow local storage through CreateProcessW. Only
    // the pseudoconsole is attached, no handles are inherited by the shell.
    unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(job);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut bytes = 0;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes);
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let list = storage.as_mut_ptr().cast();
        if InitializeProcThreadAttributeList(list, 1, 0, &mut bytes) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of_val(&startup) as u32;
        startup.lpAttributeList = list;
        let mut info = PROCESS_INFORMATION::default();
        let result = UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
            console as *const _,
            size_of::<HPCON>(),
            null_mut(),
            null(),
        ) != 0
            && CreateProcessW(
                wide(exe).as_ptr(),
                wide("cmd.exe /D /Q").as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                env.as_ptr().cast(),
                wide(cwd).as_ptr(),
                &startup.StartupInfo,
                &mut info,
            ) != 0;
        let error = io::Error::last_os_error();
        DeleteProcThreadAttributeList(list);
        if !result {
            return Err(error);
        }
        let process = OwnedHandle::from_raw_handle(info.hProcess);
        let thread = OwnedHandle::from_raw_handle(info.hThread);
        if AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) == 0
            || ResumeThread(thread.as_raw_handle()) == u32::MAX
        {
            let error = io::Error::last_os_error();
            TerminateProcess(process.as_raw_handle(), 1);
            return Err(error);
        }
        Ok((process, job))
    }
}

impl Terminal {
    pub fn launch(root: &Path, home: &Path, rows: u16, cols: u16) -> io::Result<Self> {
        let (read, mut write) = io::pipe()?;
        let (mut reader, writer) = io::pipe()?;
        let size = coord(rows, cols);
        let mut console = 0;
        // SAFETY: both handles are valid for the creation call. ConPTY retains its own copies.
        let result = unsafe {
            CreatePseudoConsole(
                size,
                read.as_raw_handle(),
                writer.as_raw_handle(),
                0,
                &mut console,
            )
        };
        if result < 0 {
            return Err(io::Error::other(format!(
                "Could not create console ({result:#x})"
            )));
        }
        let console = Console(console);
        drop((read, writer));
        let (tx, output) = sync_channel(16);
        thread::Builder::new()
            .name("terminal-output".into())
            .spawn(move || {
                let mut bytes = [0; 8192];
                while let Ok(n) = reader.read(&mut bytes) {
                    if n == 0 || tx.send(bytes[..n].to_vec()).is_err() {
                        break;
                    }
                }
            })?;
        let (input, rx) = sync_channel::<Vec<u8>>(16);
        thread::Builder::new()
            .name("terminal-input".into())
            .spawn(move || {
                while let Ok(data) = rx.recv() {
                    if write.write_all(&data).is_err() {
                        break;
                    }
                }
            })?;
        let (process, job) = start(console.0, root, home)?;
        Ok(Self {
            anchor: None,
            selection: None,
            exit: None,
            parser: vt100::Parser::new(
                (size.Y as u16).try_into().unwrap(),
                (size.X as u16).try_into().unwrap(),
                2000,
            ),
            process,
            job,
            console,
            input,
            output,
        })
    }
    pub fn running(&self) -> bool {
        self.exit.is_none()
    }
    pub fn idle(&self) -> bool {
        // ConPTY doesn't expose the foreground process group. Never inject
        // a setup command into a process that could be reading a password.
        false
    }
    pub fn clear_selection(&mut self) {
        self.anchor = None;
        self.selection = None;
    }
    pub fn resize(&mut self, rows: u16, cols: u16) {
        let size = coord(rows, cols);
        let (r, c) = self.parser.screen().size();
        if !self.running() || (r.get(), c.get()) == (size.Y as u16, size.X as u16) {
            return;
        }
        // SAFETY: self owns the console for the lifetime of the call.
        let status = unsafe { ResizePseudoConsole(self.console.0, size) };
        // Some console hosts only provide a fixed-size backing buffer. Let
        // the local viewport follow the pane in that case. Other failures
        // retain the previous size so the next layout retries the operation.
        if status >= 0 || status == E_NOTIMPL {
            self.clear_selection();
            self.parser.set_size(
                (size.Y as u16).try_into().unwrap(),
                (size.X as u16).try_into().unwrap(),
            );
        }
    }
    pub fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        if !self.running() || bytes.len() > 65536 {
            return Err(io::Error::other("Shell closed or input too large."));
        }
        self.input
            .try_send(bytes.to_vec())
            .map_err(|_| io::Error::other("Shell input unavailable."))?;
        self.clear_selection();
        self.parser.screen_mut().set_scrollback(0);
        Ok(())
    }
    pub fn pump(&mut self) -> bool {
        let mut changed = false;
        for _ in 0..8 {
            let Ok(chunk) = self.output.try_recv() else {
                break;
            };
            self.clear_selection();
            self.parser.process(&chunk);
            changed = true;
        }
        // SAFETY: process is a live owned handle even after exit.
        if self.running()
            && !changed
            && unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } == WAIT_OBJECT_0
        {
            let mut code = 1;
            unsafe {
                GetExitCodeProcess(self.process.as_raw_handle(), &mut code);
            }
            self.exit = Some(code as i32);
            changed = true;
        }
        changed
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        // Release the bounded reader before ConPTY waits for final output.
        self.output = sync_channel(0).1;
        // SAFETY: this private job only contains descendants of our shell.
        unsafe {
            TerminateJobObject(self.job.as_raw_handle(), 1);
        }
    }
}
