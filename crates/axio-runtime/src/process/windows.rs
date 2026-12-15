//! Each child starts suspended, joins a job object that kills every
//! process in it when its last handle closes, and only then runs. Its
//! descendants are born in the job and cannot leave it, because the job
//! does not allow breakaway. The child runs without a window: the tree
//! gets a hidden console of its own, so Ctrl+C in Axio's console never
//! reaches it, and Axio ends it through the job.
//!
//! Windows has no request to stop that a process tree without a shared
//! console can receive, so ending the job terminates it at once.
//!
//! A process leaves the job's count of active processes, and closes its
//! handles, before its process object signals that it has ended. So the
//! job also posts a message to a completion port as each process joins,
//! and the group holds each one's process object until it has signalled.
//! A process id stays reserved while any handle to its process is open,
//! so a process that can no longer be opened by id has ended.

use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};

use tokio::process::{Child, Command};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::IO::{CreateIoCompletionPort, GetQueuedCompletionStatus};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_ASSOCIATE_COMPLETION_PORT, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectAssociateCompletionPortInformation,
    JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::SystemServices::JOB_OBJECT_MSG_NEW_PROCESS;
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenProcess, OpenThread, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, ResumeThread, THREAD_SUSPEND_RESUME, WaitForSingleObject,
};

/// The exit code of every process Axio ends.
const ENDED: u32 = 1;

/// Nothing to register: the job kills every process in it when its last
/// handle closes, which the system does when Axio exits, however it exits.
pub(super) struct Ticket;

pub(super) fn prepare(command: &mut Command) -> io::Result<Ticket> {
    command.creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW);
    Ok(Ticket)
}

/// A job object that holds the child and every process it starts.
pub(super) struct Group {
    job: HANDLE,
    /// Receives a message, with its process id, as each process joins.
    port: OwnedHandle,
    /// The processes seen to join, by id, until each has ended.
    members: Vec<(u32, OwnedHandle)>,
}

// SAFETY: a job handle may be used and closed from any thread.
unsafe impl Send for Group {}

impl Group {
    /// Places the suspended child in a new job, then lets it run. On
    /// failure the caller must end the child, which has not run yet.
    pub(super) fn adopt(child: &Child, _: Ticket) -> io::Result<Group> {
        let process = child
            .raw_handle()
            .ok_or_else(|| io::Error::other("the child has no handle"))?;
        let id = child
            .id()
            .ok_or_else(|| io::Error::other("the child has no process id"))?;
        // SAFETY: an invalid file handle and no existing port create a
        // port of its own; a successful call transfers one handle.
        let port = unsafe {
            let port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, null_mut(), 0, 1);
            if port.is_null() {
                return Err(io::Error::last_os_error());
            }
            OwnedHandle::from_raw_handle(port)
        };
        // SAFETY: null attributes and name create an unnamed job with the
        // default security descriptor.
        let job = unsafe { CreateJobObjectW(null(), null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let group = Group {
            job,
            port,
            members: Vec::new(),
        };
        let notify = JOBOBJECT_ASSOCIATE_COMPLETION_PORT {
            CompletionKey: null_mut(),
            CompletionPort: group.port.as_raw_handle(),
        };
        // SAFETY: the structure is plain data, for which zero is valid.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: each pointer and size describe a structure that outlives
        // its call, and every handle is open. The port is associated before
        // the child joins, so it hears of every process.
        unsafe {
            check(SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ))?;
            check(SetInformationJobObject(
                job,
                JobObjectAssociateCompletionPortInformation,
                (&raw const notify).cast(),
                size_of::<JOBOBJECT_ASSOCIATE_COMPLETION_PORT>() as u32,
            ))?;
            check(AssignProcessToJobObject(job, process as HANDLE))?;
        }
        resume(id)?;
        Ok(group)
    }

    pub(super) fn terminate(&mut self) {
        self.kill();
    }

    pub(super) fn kill(&mut self) {
        // SAFETY: the job handle is open until drop.
        unsafe { TerminateJobObject(self.job, ENDED) };
    }

    /// True once no process of the job is active and every process seen
    /// to join has ended.
    pub(super) fn is_empty(&mut self) -> bool {
        // SAFETY: the structure is plain data, for which zero is valid.
        let mut usage: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { zeroed() };
        // SAFETY: the pointer and size describe `usage`, and the job handle
        // is open until drop.
        let queried = unsafe {
            QueryInformationJobObject(
                self.job,
                JobObjectBasicAccountingInformation,
                (&raw mut usage).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                null_mut(),
            )
        };
        let idle = queried != 0 && usage.ActiveProcesses == 0;
        // Counted before the messages are read: with no process active none
        // can join, so every process that joined has posted its message.
        self.tend();
        idle && self.members.is_empty()
    }

    /// Holds each process that has joined since the last call, and lets go
    /// of those that have ended, so ended processes are not kept.
    pub(super) fn tend(&mut self) {
        let (mut message, mut key, mut detail) = (0, 0, null_mut());
        // SAFETY: the port is open and the out pointers are valid. A zero
        // wait returns at once when no message is queued.
        while unsafe {
            GetQueuedCompletionStatus(
                self.port.as_raw_handle(),
                &mut message,
                &mut key,
                &mut detail,
                0,
            )
        } != 0
        {
            if message == JOB_OBJECT_MSG_NEW_PROCESS {
                // The message carries the process id in place of a pointer.
                self.hold(detail as usize as u32);
            }
        }
        self.members.retain(|(_, process)| !ended(process));
    }

    fn hold(&mut self, id: u32) {
        // A held process keeps its id, so the id names the same process.
        if self.members.iter().any(|&(held, _)| held == id) {
            return;
        }
        // SAFETY: a successful open transfers one handle.
        let process = unsafe {
            let raw = OpenProcess(
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                id,
            );
            // Without a process to open, the one that joined has ended. One
            // Axio may not open still counts as active until it ends.
            if raw.is_null() {
                return;
            }
            OwnedHandle::from_raw_handle(raw)
        };
        let mut inside = 0;
        // SAFETY: both handles are open and `inside` is a valid out pointer.
        let checked = unsafe { IsProcessInJob(process.as_raw_handle(), self.job, &mut inside) };
        // Another process may have taken the id once the one that joined
        // ended. A later member that took it is held for itself.
        if checked != 0 && inside != 0 {
            self.members.push((id, process));
        }
    }
}

/// True once the process has ended and closed its handles.
fn ended(process: &OwnedHandle) -> bool {
    // SAFETY: the handle is open with synchronize access, and a zero wait
    // does not block.
    unsafe { WaitForSingleObject(process.as_raw_handle(), 0) == WAIT_OBJECT_0 }
}

impl Drop for Group {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed only here. Closing the last
        // handle also kills anything left in the job.
        unsafe {
            TerminateJobObject(self.job, ENDED);
            CloseHandle(self.job);
        }
    }
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Resumes the threads of a process created suspended: only its first
/// thread, as nothing else has run in it.
fn resume(process: u32) -> io::Result<()> {
    // SAFETY: the snapshot handle is checked and closed below, and each
    // entry is initialised with its size as the API requires.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut entry: THREADENTRY32 = zeroed();
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut resumed = false;
        let mut more = Thread32First(snapshot, &mut entry) != 0;
        while more {
            if entry.th32OwnerProcessID == process {
                let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                if !thread.is_null() {
                    resumed |= ResumeThread(thread) != u32::MAX;
                    CloseHandle(thread);
                }
            }
            more = Thread32Next(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        if resumed {
            Ok(())
        } else {
            Err(io::Error::other("the new process could not be resumed"))
        }
    }
}
