//! Each child starts suspended, joins a job object that kills every
//! process in it when its last handle closes, and only then runs. Its
//! descendants are born in the job and cannot leave it, because the job
//! does not allow breakaway. The child runs without a window: the tree
//! gets a hidden console of its own, so Ctrl+C in Axio's console never
//! reaches it, and Axio ends it through the job.
//!
//! Windows has no request to stop that a process tree without a shared
//! console can receive, so ending the job terminates it at once.

use std::io;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use tokio::process::{Child, Command};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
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
        // SAFETY: null attributes and name create an unnamed job with the
        // default security descriptor.
        let job = unsafe { CreateJobObjectW(null(), null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let group = Group { job };
        // SAFETY: the structure is plain data, for which zero is valid.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the pointer and size describe `limits`, which outlives the
        // call, and both handles are open.
        unsafe {
            check(SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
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
        queried != 0 && usage.ActiveProcesses == 0
    }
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
