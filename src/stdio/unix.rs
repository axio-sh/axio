use std::io;
use std::ptr;
use std::sync::{Mutex, MutexGuard};

// SIGURG is ignored by default. The empty handler deliberately omits SA_RESTART
// so even a blocking syscall entered after a readiness race returns EINTR.
extern "C" fn wake(_: libc::c_int) {}

pub(super) struct Target(libc::pthread_t);

// pthread_t can be an opaque pointer. Only pthread_kill uses it across threads,
// and the caller fences all wake attempts before releasing the issuing thread.
unsafe impl Send for Target {}
unsafe impl Sync for Target {}

pub(super) struct Guard {
    action: libc::sigaction,
    mask: libc::sigset_t,
    // The disposition is process-wide, but the mask must be restored here.
    _exclusive: MutexGuard<'static, ()>,
}

impl Target {
    pub(super) fn current() -> io::Result<(Self, Guard)> {
        static SIGNAL: Mutex<()> = Mutex::new(());
        let exclusive = SIGNAL.lock().unwrap_or_else(|error| error.into_inner());
        // All signal records are local, with a zeroed flags field and no
        // restorer. Only the issuing thread unblocks the wake signal.
        unsafe {
            let mut previous = std::mem::zeroed::<libc::sigaction>();
            if libc::sigaction(libc::SIGURG, ptr::null(), &mut previous) != 0 {
                return Err(io::Error::last_os_error());
            }
            if !matches!(previous.sa_sigaction, libc::SIG_DFL | libc::SIG_IGN) {
                return Err(io::Error::other("SIGURG already has a handler"));
            }
            let mut action = std::mem::zeroed::<libc::sigaction>();
            action.sa_sigaction = wake as *const () as libc::sighandler_t;
            let mut signal = std::mem::zeroed::<libc::sigset_t>();
            if libc::sigemptyset(&mut action.sa_mask) != 0
                || libc::sigemptyset(&mut signal) != 0
                || libc::sigaddset(&mut signal, libc::SIGURG) != 0
                || libc::sigaction(libc::SIGURG, &action, ptr::null_mut()) != 0
            {
                return Err(io::Error::last_os_error());
            }
            let mut mask = std::mem::zeroed::<libc::sigset_t>();
            let error = libc::pthread_sigmask(libc::SIG_UNBLOCK, &signal, &mut mask);
            if error != 0 {
                libc::sigaction(libc::SIGURG, &previous, ptr::null_mut());
                return Err(io::Error::from_raw_os_error(error));
            }
            let guard = Guard {
                action: previous,
                mask,
                _exclusive: exclusive,
            };
            Ok((Self(libc::pthread_self()), guard))
        }
    }

    pub(super) fn interrupt(&self) {
        // Disarm and wake are serialized while this pthread is still alive.
        unsafe { libc::pthread_kill(self.0, libc::SIGURG) };
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        // The non-Send guard stays on the thread that saved this mask.
        unsafe {
            libc::pthread_sigmask(libc::SIG_SETMASK, &self.mask, ptr::null_mut());
            libc::sigaction(libc::SIGURG, &self.action, ptr::null_mut());
        }
    }
}

fn ready(fd: libc::c_int, events: libc::c_short) -> io::Result<()> {
    // An inherited descriptor may already be nonblocking. Wait without
    // changing its shared flags. The caller handles EINTR from either call.
    let mut poll = libc::pollfd {
        fd,
        events,
        revents: 0,
    };
    // poll receives exactly one live pollfd and retains no pointer.
    if unsafe { libc::poll(&mut poll, 1, -1) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn transfer(
    call: impl FnOnce() -> libc::ssize_t,
    wait: impl FnOnce() -> io::Result<()>,
) -> io::Result<usize> {
    let n = call();
    if n >= 0 {
        return Ok(n as usize);
    }
    let error = io::Error::last_os_error();
    if error.kind() != io::ErrorKind::WouldBlock {
        return Err(error);
    }
    wait()?;
    // Readiness can race with cancellation. Let read_until, write_all or
    // the diagnostic loop retry through admission, just as for EINTR.
    Err(io::ErrorKind::Interrupted.into())
}

pub(super) fn read(bytes: &mut [u8]) -> io::Result<usize> {
    // Each synchronous call has exclusive access to the entire destination.
    transfer(
        || unsafe { libc::read(libc::STDIN_FILENO, bytes.as_mut_ptr().cast(), bytes.len()) },
        || ready(libc::STDIN_FILENO, libc::POLLIN),
    )
}

pub(super) fn write(stderr: bool, bytes: &[u8]) -> io::Result<usize> {
    let fd = if stderr {
        libc::STDERR_FILENO
    } else {
        libc::STDOUT_FILENO
    };
    // The slice outlives each write, including a blocked or interrupted one.
    transfer(
        || unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) },
        || ready(fd, libc::POLLOUT),
    )
}

#[test]
fn cancellation_at_readiness_leaves_the_next_byte_unread() {
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;

    let (mut reader, mut peer) = UnixStream::pair().unwrap();
    reader.set_nonblocking(true).unwrap();
    let fd = reader.as_raw_fd();
    let (turn, cancel) = axio_core::turn();
    let token = turn.stop_token();
    // Model a wake that arrived just after poll returned, missing the wait.
    let _admitted = token.register(|| {}).unwrap();
    let mut byte = [0u8];
    let result = transfer(
        || unsafe { libc::read(fd, byte.as_mut_ptr().cast(), 1) },
        || {
            peer.write_all(b"x")?;
            ready(fd, libc::POLLIN)?;
            cancel.request();
            Ok(())
        },
    );
    assert!(token.register(|| {}).is_err());
    assert!(result.is_err(), "retried after cancellation: {result:?}");
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
    reader.read_exact(&mut byte).unwrap();
    assert_eq!(&byte, b"x");
}
