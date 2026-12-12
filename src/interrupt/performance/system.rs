use std::io;
use std::process::Child;
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::io::AsRawHandle;
#[cfg(windows)]
use windows_sys::Win32::Foundation::{FILETIME, HANDLE};
#[cfg(windows)]
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};

#[cfg(unix)]
fn sysconf(name: libc::c_int) -> io::Result<u64> {
    let value = unsafe { libc::sysconf(name) };
    if value <= 0 {
        return Err(io::Error::other("unavailable system counter units"));
    }
    Ok(value as u64)
}

#[cfg(target_os = "linux")]
pub(super) fn cpu(child: &Child) -> io::Result<Duration> {
    let stat = std::fs::read_to_string(format!("/proc/{}/stat", child.id()))?;
    // The command in field 2 can contain spaces and closing parentheses.
    let (_, rest) = stat
        .rsplit_once(')')
        .ok_or_else(|| io::Error::other("missing process name"))?;
    let mut fields = rest.split_ascii_whitespace().skip(11);
    let mut ticks = || {
        fields
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(|| io::Error::other("missing process CPU ticks"))
    };
    let total = ticks()? + ticks()?;
    let hz = sysconf(libc::_SC_CLK_TCK)?;
    Ok(Duration::from_nanos(total * 1_000_000_000 / hz))
}

#[cfg(target_os = "linux")]
pub(super) fn resident() -> io::Result<u64> {
    std::fs::read_to_string("/proc/self/smaps_rollup")?
        .lines()
        .find_map(|line| line.strip_prefix("Rss:"))
        .and_then(|rss| rss.trim().strip_suffix(" kB"))
        .and_then(|kib| kib.parse::<u64>().ok())
        .map(|kib| kib * 1024)
        .ok_or_else(|| io::Error::other("missing resident memory in KiB"))
}

#[cfg(target_os = "linux")]
pub(super) fn precision() -> io::Result<String> {
    let page = sysconf(libc::_SC_PAGESIZE)?;
    let hz = sysconf(libc::_SC_CLK_TCK)?;
    Ok(format!("page_bytes={page} cpu_hz={hz}"))
}

#[cfg(target_os = "macos")]
fn task_info(pid: u32) -> io::Result<libc::proc_taskinfo> {
    let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::uninit();
    let size = size_of::<libc::proc_taskinfo>() as i32;
    let read = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTASKINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if read != size {
        return Err(io::Error::other("incomplete process task information"));
    }
    Ok(unsafe { info.assume_init() })
}

#[cfg(target_os = "macos")]
#[expect(deprecated, reason = "use the existing libc binding for Mach time")]
fn timebase() -> io::Result<(u64, u64)> {
    let mut base = libc::mach_timebase_info { numer: 0, denom: 0 };
    if unsafe { libc::mach_timebase_info(&mut base) } != 0 || base.numer == 0 || base.denom == 0 {
        return Err(io::Error::other("invalid Mach timebase"));
    }
    Ok((u64::from(base.numer), u64::from(base.denom)))
}

#[cfg(target_os = "macos")]
pub(super) fn cpu(child: &Child) -> io::Result<Duration> {
    let info = task_info(child.id())?;
    let ticks = info.pti_total_user + info.pti_total_system;
    let (numer, denom) = timebase()?;
    Ok(Duration::from_nanos(ticks * numer / denom))
}

#[cfg(target_os = "macos")]
pub(super) fn resident() -> io::Result<u64> {
    Ok(task_info(std::process::id())?.pti_resident_size)
}

#[cfg(target_os = "macos")]
pub(super) fn precision() -> io::Result<String> {
    let page = sysconf(libc::_SC_PAGESIZE)?;
    let (numer, denom) = timebase()?;
    Ok(format!(
        "page_bytes={page} cpu_ns_numer={numer} cpu_ns_denom={denom}"
    ))
}

#[cfg(windows)]
pub(super) fn cpu(child: &Child) -> io::Result<Duration> {
    use windows_sys::Win32::System::Threading::GetProcessTimes;

    let handle = child.as_raw_handle();
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    let ok = unsafe { GetProcessTimes(handle, &mut start, &mut end, &mut kernel, &mut user) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Ok(Duration::from_nanos((ticks(kernel) + ticks(user)) * 100))
}

#[cfg(windows)]
fn memory(handle: HANDLE) -> io::Result<PROCESS_MEMORY_COUNTERS> {
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut info = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..Default::default()
    };
    if unsafe { K32GetProcessMemoryInfo(handle, &mut info, size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info)
}

#[cfg(windows)]
pub(super) fn resident() -> io::Result<u64> {
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    Ok(memory(unsafe { GetCurrentProcess() })?.WorkingSetSize as u64)
}

#[cfg(windows)]
pub(super) fn peak(child: &Child) -> io::Result<u64> {
    Ok(memory(child.as_raw_handle())?.PeakWorkingSetSize as u64)
}

#[cfg(windows)]
pub(in crate::interrupt) fn counter() -> io::Result<u64> {
    use windows_sys::Win32::System::Performance::QueryPerformanceCounter;

    let mut ticks = 0;
    if unsafe { QueryPerformanceCounter(&mut ticks) } == 0 {
        return Err(io::Error::last_os_error());
    }
    u64::try_from(ticks).map_err(io::Error::other)
}

#[cfg(windows)]
pub(super) fn frequency() -> io::Result<u64> {
    use windows_sys::Win32::System::Performance::QueryPerformanceFrequency;

    let mut hz = 0;
    if unsafe { QueryPerformanceFrequency(&mut hz) } == 0 || hz <= 0 {
        return Err(io::Error::other("invalid performance counter frequency"));
    }
    Ok(hz as u64)
}

#[cfg(windows)]
pub(super) fn precision() -> io::Result<String> {
    use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};

    let mut info = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut info) };
    let page = info.dwPageSize;
    let hz = frequency()?;
    Ok(format!("page_bytes={page} cpu_hz=10000000 qpc_hz={hz}"))
}

#[cfg(unix)]
pub(super) fn signal(child: &Child, signal: libc::c_int) {
    let pid = libc::pid_t::try_from(child.id()).unwrap();
    assert!(pid > 0);
    assert_eq!(unsafe { libc::kill(pid, signal) }, 0);
}

#[cfg(unix)]
pub(super) fn terminate(child: &Child) {
    signal(child, libc::SIGKILL);
}

#[cfg(windows)]
pub(super) fn terminate(child: &Child) {
    use windows_sys::Win32::System::Threading::TerminateProcess;

    if unsafe { TerminateProcess(child.as_raw_handle(), 1) } == 0 {
        let error = io::Error::last_os_error();
        assert!(exited(child, false), "could not stop fixture: {error}");
    }
}

// Leave the PID owned until the watchdog is disarmed.
#[cfg(unix)]
pub(super) fn exited(child: &Child, block: bool) -> bool {
    let mut info = unsafe { std::mem::zeroed::<libc::siginfo_t>() };
    let flags = libc::WEXITED | libc::WNOWAIT | if block { 0 } else { libc::WNOHANG };
    loop {
        if unsafe { libc::waitid(libc::P_PID, child.id(), &mut info, flags) } == 0 {
            return unsafe { info.si_pid() } != 0;
        }
        assert_eq!(
            io::Error::last_os_error().kind(),
            io::ErrorKind::Interrupted
        );
    }
}

#[cfg(windows)]
pub(super) fn exited(child: &Child, block: bool) -> bool {
    use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};

    let timeout = if block { INFINITE } else { 0 };
    match unsafe { WaitForSingleObject(child.as_raw_handle(), timeout) } {
        WAIT_OBJECT_0 => true,
        WAIT_TIMEOUT => false,
        _ => panic!("failed to wait on child handle"),
    }
}

#[cfg(unix)]
pub(super) fn reap(child: &mut Child) -> (std::process::ExitStatus, u64) {
    use std::os::unix::process::ExitStatusExt;

    let pid = libc::pid_t::try_from(child.id()).unwrap();
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    let mut status = 0;
    loop {
        let result = unsafe { libc::wait4(pid, &mut status, 0, usage.as_mut_ptr()) };
        if result == pid {
            break;
        }
        assert_eq!(
            io::Error::last_os_error().kind(),
            io::ErrorKind::Interrupted
        );
    }
    let peak = unsafe { usage.assume_init() }.ru_maxrss as u64;
    #[cfg(target_os = "linux")]
    let peak = peak * 1024;
    (std::process::ExitStatus::from_raw(status), peak)
}
