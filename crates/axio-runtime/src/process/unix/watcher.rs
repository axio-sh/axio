//! The watcher ends a run's command groups when Axio cannot, because it
//! was killed outright, crashed or exited without shutting its runtime
//! down.
//!
//! It is a process of its own, forked from the I/O thread without exec,
//! so it works in any program that hosts the runtime and needs no hidden
//! command or second executable. A child forked from a multithreaded
//! process may make only async-signal-safe calls until it execs, so
//! [`watch`] allocates nothing, takes no lock and calls only such
//! functions. It is forked through a short-lived child that exits at
//! once, so the system, not Axio, reaps it.
//!
//! The I/O thread holds one end of a socket and the watcher the other.
//! Each child sends its group id before it runs its program, so the
//! watcher knows the group even if Axio dies before the spawn returns.
//! The I/O thread says when it has forgotten a group: once the group is
//! known to be empty or has been killed. The watcher never signals a
//! group after that, so a reused id is never signalled. When Axio dies,
//! the system closes its end, and the watcher ends each group it still
//! holds as the I/O thread would: SIGTERM and SIGCONT, up to [`GRACE`]
//! for the group to empty, then SIGKILL. It then exits.
//!
//! The first command starts a watcher and every command running at the
//! same time shares it. When the last of them is forgotten the I/O
//! thread closes its end, and the watcher, holding nothing, exits. A run
//! that starts no command never forks one.
//!
//! The watcher leaves Axio's session, so neither Axio's terminal nor a
//! signal sent to Axio's process group reaches it, and it ignores the
//! signals that ask a process to stop. It closes every descriptor it
//! inherited except its socket.

use std::cell::RefCell;
use std::io;
use std::mem::{MaybeUninit, zeroed};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use libc::{c_int, pid_t};

use super::super::{GRACE, POLL};

/// The most groups one watcher holds. More running at once start another.
const CAPACITY: usize = 256;
/// A token and a group id, or 0 for a group the I/O thread forgot.
const RECORD: usize = 8;
/// What a terminal, `kill` or `pkill` sends to ask a process to stop.
const IGNORED: [c_int; 8] = [
    libc::SIGHUP,
    libc::SIGINT,
    libc::SIGQUIT,
    libc::SIGTERM,
    libc::SIGTSTP,
    libc::SIGTTIN,
    libc::SIGTTOU,
    libc::SIGPIPE,
];
/// Sending to a watcher that has gone fails rather than raising SIGPIPE;
/// on Apple platforms the socket itself says so.
#[cfg(target_vendor = "apple")]
const QUIET: c_int = 0;
#[cfg(not(target_vendor = "apple"))]
const QUIET: c_int = libc::MSG_NOSIGNAL;

thread_local! {
    /// This I/O thread's watcher, while a command it started is held.
    /// Every child of a runtime starts on its I/O thread, so each run has
    /// a watcher of its own.
    static CURRENT: RefCell<Weak<Watcher>> = const { RefCell::new(Weak::new()) };
}

/// The I/O thread's end of a watcher's socket. Closing it with no group
/// held lets the watcher exit.
struct Watcher {
    socket: OwnedFd,
    tokens: AtomicU32,
}

/// A command's place with the watcher. Dropping it tells the watcher to
/// forget the command's group, and the last ticket closes the socket.
pub(in super::super) struct Ticket {
    watcher: Arc<Watcher>,
    token: u32,
}

/// What a child sends to have its group held, before it runs its program.
#[derive(Clone, Copy)]
pub(super) struct Registration {
    socket: RawFd,
    token: u32,
}

impl Ticket {
    /// A ticket with this thread's watcher, starting one if none is
    /// running, it is full or it was killed.
    pub(super) fn new() -> io::Result<Ticket> {
        CURRENT.with_borrow_mut(|current| {
            let watcher = match current.upgrade() {
                // The count includes this reference as well as each ticket.
                Some(watcher) if Arc::strong_count(&watcher) <= CAPACITY && watcher.listening() => {
                    watcher
                }
                _ => {
                    let watcher = Arc::new(Watcher::start()?);
                    *current = Arc::downgrade(&watcher);
                    watcher
                }
            };
            let token = watcher.tokens.fetch_add(1, Ordering::Relaxed);
            Ok(Ticket { watcher, token })
        })
    }

    /// The registration to send from the child. The socket stays open as
    /// long as the ticket.
    pub(super) fn registration(&self) -> Registration {
        Registration {
            socket: self.watcher.socket.as_raw_fd(),
            token: self.token,
        }
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        // A watcher that has gone holds nothing to forget.
        let _ = send(self.watcher.socket.as_raw_fd(), &record(self.token, 0));
    }
}

impl Registration {
    /// Sends the calling process's group id, which is its process id once
    /// it leads a session. Async-signal-safe, for use between fork and exec.
    pub(super) fn send(self) -> io::Result<()> {
        // SAFETY: getpid has no preconditions.
        send(self.socket, &record(self.token, unsafe { libc::getpid() }))
    }
}

impl Watcher {
    fn start() -> io::Result<Watcher> {
        let (ours, theirs) = UnixStream::pair()?;
        let (ours, theirs) = (OwnedFd::from(ours), OwnedFd::from(theirs));
        #[cfg(target_vendor = "apple")]
        set_option(&ours, libc::SO_NOSIGPIPE)?;
        let socket = theirs.as_raw_fd();
        // SAFETY: the signal sets are initialised before use. Each child
        // makes only async-signal-safe calls and leaves through `_exit` or
        // `watch`, which never returns.
        let middle = unsafe {
            // No handler of Axio's may run in a child before the watcher
            // has replaced them, so every signal stays blocked until then.
            let mut all = MaybeUninit::uninit();
            let mut previous = MaybeUninit::uninit();
            libc::sigfillset(all.as_mut_ptr());
            libc::pthread_sigmask(libc::SIG_BLOCK, all.as_ptr(), previous.as_mut_ptr());
            let middle = libc::fork();
            if middle == 0 {
                let code = match libc::fork() {
                    0 => watch(socket),
                    -1 => errno(),
                    _ => 0,
                };
                libc::_exit(code);
            }
            let failed = io::Error::last_os_error();
            libc::pthread_sigmask(libc::SIG_SETMASK, previous.as_ptr(), null_mut());
            if middle == -1 {
                return Err(failed);
            }
            middle
        };
        drop(theirs);
        reap(middle)?;
        Ok(Watcher {
            socket: ours,
            tokens: AtomicU32::new(0),
        })
    }

    /// False once the watcher has closed its end, as when someone killed
    /// it. It never writes, so its end has nothing else to read.
    fn listening(&self) -> bool {
        let mut byte = 0u8;
        // SAFETY: the buffer is one byte, and the call does not wait.
        let peeked = unsafe {
            libc::recv(
                self.socket.as_raw_fd(),
                (&raw mut byte).cast(),
                1,
                libc::MSG_PEEK | libc::MSG_DONTWAIT,
            )
        };
        peeked == -1 && io::Error::last_os_error().kind() == io::ErrorKind::WouldBlock
    }
}

/// Waits for the child that forked the watcher, which exits at once.
fn reap(child: pid_t) -> io::Result<()> {
    let mut status = 0;
    // SAFETY: waitpid writes only the status, and the child is this
    // thread's to reap.
    while unsafe { libc::waitpid(child, &mut status, 0) } == -1 {
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
    match (libc::WIFEXITED(status), libc::WEXITSTATUS(status)) {
        (true, 0) => Ok(()),
        (true, code) => Err(io::Error::from_raw_os_error(code)),
        _ => Err(io::Error::other("the watcher could not start")),
    }
}

#[cfg(target_vendor = "apple")]
fn set_option(socket: &OwnedFd, option: c_int) -> io::Result<()> {
    let on: c_int = 1;
    // SAFETY: the pointer and size describe `on`.
    let set = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            option,
            (&raw const on).cast(),
            size_of::<c_int>() as libc::socklen_t,
        )
    };
    if set == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn record(token: u32, group: pid_t) -> [u8; RECORD] {
    let mut bytes = [0; RECORD];
    let (token_bytes, group_bytes) = bytes.split_at_mut(4);
    token_bytes.copy_from_slice(&token.to_ne_bytes());
    group_bytes.copy_from_slice(&group.to_ne_bytes());
    bytes
}

/// Sends all of `bytes`. Async-signal-safe.
fn send(socket: RawFd, bytes: &[u8; RECORD]) -> io::Result<()> {
    let mut sent = 0;
    while sent < RECORD {
        // SAFETY: the pointer and length describe the unsent part of
        // `bytes`.
        let result = unsafe {
            libc::send(
                socket,
                bytes.as_ptr().add(sent).cast(),
                RECORD - sent,
                QUIET,
            )
        };
        if result > 0 {
            sent += result as usize;
            continue;
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
    Ok(())
}

fn errno() -> c_int {
    io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

/// A group the watcher still holds. An id of 0 marks a free slot.
#[derive(Clone, Copy)]
struct Held {
    token: u32,
    id: pid_t,
}

impl Held {
    /// Sends `signal` to the group, as `Group::signal` does: false, and
    /// forgotten, once no member is left.
    fn signal(&mut self, signal: c_int) -> bool {
        if self.id == 0 {
            return false;
        }
        // SAFETY: killpg only sends a signal.
        if unsafe { libc::killpg(self.id, signal) } == 0 {
            return true;
        }
        // EPERM means a member exists that the watcher may not signal.
        if errno() == libc::ESRCH {
            self.id = 0;
        }
        self.id != 0
    }
}

/// The watcher's whole life, in a child forked from the I/O thread.
///
/// # Safety
///
/// Call only in a child forked from the I/O thread with every signal
/// blocked, and with `socket` the watcher's end of its socket.
unsafe fn watch(socket: RawFd) -> ! {
    // SAFETY: every call below is async-signal-safe or a plain system
    // call, and every pointer refers to a local that outlives the call.
    unsafe {
        // Handlers inherited from Axio expect its threads and descriptors,
        // so restore the default action for each before unblocking.
        let mut action: libc::sigaction = zeroed();
        for signal in 1..65 {
            if libc::sigaction(signal, null(), &mut action) == 0
                && action.sa_sigaction != libc::SIG_DFL
                && action.sa_sigaction != libc::SIG_IGN
            {
                libc::signal(signal, libc::SIG_DFL);
            }
        }
        for signal in IGNORED {
            libc::signal(signal, libc::SIG_IGN);
        }
        libc::setsid();
        #[cfg(target_os = "linux")]
        libc::prctl(libc::PR_SET_NAME, c"axio-watcher".as_ptr());
        // Keep only the socket, as descriptor 0, so the watcher holds no
        // file, pipe, lock or terminal of Axio's.
        libc::dup2(socket, 0);
        close_from(1);
        let mut none = MaybeUninit::uninit();
        libc::sigemptyset(none.as_mut_ptr());
        libc::sigprocmask(libc::SIG_SETMASK, none.as_ptr(), null_mut());

        let mut groups = [Held { token: 0, id: 0 }; CAPACITY];
        listen(&mut groups);
        end(&mut groups);
        libc::_exit(0)
    }
}

/// Reads records from descriptor 0 until end of file.
fn listen(groups: &mut [Held; CAPACITY]) {
    let mut buffer = [0u8; RECORD * 32];
    let mut filled = 0;
    loop {
        let free = &mut buffer[filled..];
        // SAFETY: the pointer and length describe the free part of `buffer`.
        let read = unsafe { libc::read(0, free.as_mut_ptr().cast(), free.len()) };
        if read == 0 {
            return;
        }
        if read < 0 {
            if errno() == libc::EINTR {
                continue;
            }
            return;
        }
        filled += read as usize;
        let (records, part) = buffer[..filled].as_chunks::<RECORD>();
        for record in records {
            apply(groups, record);
        }
        // Keep the start of a record the next read completes.
        let part = part.len();
        buffer.copy_within(filled - part..filled, 0);
        filled = part;
    }
}

fn apply(groups: &mut [Held; CAPACITY], record: &[u8; RECORD]) {
    let [t0, t1, t2, t3, g0, g1, g2, g3] = *record;
    let token = u32::from_ne_bytes([t0, t1, t2, t3]);
    let id = pid_t::from_ne_bytes([g0, g1, g2, g3]);
    if id > 0 {
        // A ticket per held group is out at once, so a slot is free.
        if let Some(free) = groups.iter_mut().find(|held| held.id == 0) {
            *free = Held { token, id };
        }
    } else if let Some(held) = groups
        .iter_mut()
        .find(|held| held.id != 0 && held.token == token)
    {
        held.id = 0;
    }
}

/// Ends every group still held as the I/O thread would.
fn end(groups: &mut [Held; CAPACITY]) {
    for held in groups.iter_mut() {
        if held.signal(libc::SIGTERM) {
            held.signal(libc::SIGCONT);
        }
    }
    let deadline = now() + GRACE;
    while groups.iter().any(|held| held.id != 0) && now() < deadline {
        // SAFETY: poll with no descriptors only waits.
        unsafe { libc::poll(null_mut(), 0, POLL.as_millis() as c_int) };
        for held in groups.iter_mut() {
            held.signal(0);
        }
    }
    for held in groups.iter_mut() {
        held.signal(libc::SIGKILL);
    }
}

fn now() -> Duration {
    let mut time = MaybeUninit::<libc::timespec>::uninit();
    // SAFETY: clock_gettime fills `time`, and the monotonic clock exists
    // on every supported system.
    let time = unsafe {
        libc::clock_gettime(libc::CLOCK_MONOTONIC, time.as_mut_ptr());
        time.assume_init()
    };
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

/// Closes every descriptor from `first` up.
///
/// # Safety
///
/// Nothing may use those descriptors afterwards.
unsafe fn close_from(first: c_int) {
    // SAFETY: closing descriptors has no other effect on this process.
    unsafe {
        #[cfg(target_os = "linux")]
        if libc::syscall(
            libc::SYS_close_range,
            first as libc::c_uint,
            libc::c_uint::MAX,
            0,
        ) == 0
        {
            return;
        }
        #[cfg(target_os = "macos")]
        if close_listed(first) {
            return;
        }
        // An older kernel: try every descriptor the limit allows.
        let limit = libc::sysconf(libc::_SC_OPEN_MAX);
        let limit = c_int::try_from(limit).map_or(1 << 20, |limit| limit.clamp(1024, 1 << 20));
        for descriptor in first..limit {
            libc::close(descriptor);
        }
    }
}

/// Closes the open descriptors from `first` up that the system lists,
/// rather than every one the limit allows, which can be a quarter of a
/// million. False if the list is not available.
///
/// # Safety
///
/// As for [`close_from`]. `proc_pidinfo` is a plain system call.
#[cfg(target_os = "macos")]
unsafe fn close_listed(first: c_int) -> bool {
    const ENTRY: usize = size_of::<libc::proc_fdinfo>();
    let mut listed = [libc::proc_fdinfo {
        proc_fd: 0,
        proc_fdtype: 0,
    }; 64];
    loop {
        // SAFETY: the pointer and size describe `listed`.
        let filled = unsafe {
            libc::proc_pidinfo(
                libc::getpid(),
                libc::PROC_PIDLISTFDS,
                0,
                listed.as_mut_ptr().cast(),
                (listed.len() * ENTRY) as c_int,
            )
        };
        let Ok(filled) = usize::try_from(filled) else {
            return false;
        };
        if filled == 0 {
            return false;
        }
        let mut closed = false;
        for entry in listed.iter().take(filled / ENTRY) {
            if entry.proc_fd >= first {
                // SAFETY: as for the caller.
                unsafe { libc::close(entry.proc_fd) };
                closed = true;
            }
        }
        // A full list may have left some out, so list again until only
        // descriptors below `first` remain.
        if !closed {
            return true;
        }
    }
}
