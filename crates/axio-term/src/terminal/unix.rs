//! Terminal modes through termios. Everything a signal handler touches
//! is in statics written before the handlers can run, and the handlers
//! call only async-signal-safe functions.
//!
//! A restore first claims the terminal, then writes the restore sequence
//! and puts the settings back. A signal can arrive in between, on this
//! thread or another. Its handler then restores again rather than assume
//! the restore it interrupted will finish, since the signal's default
//! action may end the process first. Writing the sequence and settings
//! twice is harmless, and each sequence starts with CAN, which ends one
//! that the other write cut short. If the terminal reads none of its
//! output, the handler's write waits for it as the interrupted one did.

use std::cell::UnsafeCell;
use std::io;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, Ordering};

use libc::c_int;

use super::{RESTORE, RESTORE_KEYBOARD, RESUME, RESUME_KEYBOARD};
use crate::inline::Size;

const INPUT: c_int = libc::STDIN_FILENO;
const OUTPUT: c_int = libc::STDOUT_FILENO;

/// Signals that restore the terminal. All but SIGTSTP then take their
/// default action; SIGTSTP stops the process and re-enters raw mode
/// after it continues. A signal with a disposition other than the
/// default when the terminal is entered is left alone.
const SIGNALS: [c_int; 5] = [
    libc::SIGTERM,
    libc::SIGHUP,
    libc::SIGINT,
    libc::SIGQUIT,
    libc::SIGTSTP,
];

/// A Terminal exists.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Whether the terminal is in raw mode, being restored or restored.
static MODE: AtomicU8 = AtomicU8::new(COOKED);
const COOKED: u8 = 0;
/// In raw mode; the first restore claims it.
const RAW: u8 = 1;
/// A restore has claimed raw mode and not finished.
const RESTORING: u8 = 2;
/// The Terminal is leaving or a panic restored it, so a continue after a
/// stop does not enter raw mode again.
static CLOSING: AtomicBool = AtomicBool::new(false);
/// The kitty keyboard flags are pushed.
static KEYBOARD: AtomicBool = AtomicBool::new(false);
static RESUMED: AtomicBool = AtomicBool::new(false);
/// The descriptor flags to restore, and those the host set, to put back
/// after a suspend.
static INPUT_FLAGS: AtomicI32 = AtomicI32::new(0);
static OUTPUT_FLAGS: AtomicI32 = AtomicI32::new(0);
static HOST_INPUT_FLAGS: AtomicI32 = AtomicI32::new(0);
static HOST_OUTPUT_FLAGS: AtomicI32 = AtomicI32::new(0);
static INSTALLED: [AtomicBool; SIGNALS.len()] = [const { AtomicBool::new(false) }; SIGNALS.len()];

static ORIGINAL: Shared<libc::termios> = Shared::new();
static RAW_SETTINGS: Shared<libc::termios> = Shared::new();
static PREVIOUS: Shared<[libc::sigaction; SIGNALS.len()]> = Shared::new();

/// A value set while no handler can read it, then read by handlers.
struct Shared<T>(UnsafeCell<MaybeUninit<T>>);

// SAFETY: values are written only while MODE is COOKED and the handlers'
// INSTALLED flags are clear, and read only after those flags are set with
// release ordering.
unsafe impl<T> Sync for Shared<T> {}

impl<T: Copy> Shared<T> {
    const fn new() -> Self {
        Shared(UnsafeCell::new(MaybeUninit::uninit()))
    }

    /// # Safety
    /// Nothing may read the value concurrently.
    unsafe fn set(&self, value: T) {
        // SAFETY: the caller rules out concurrent access.
        unsafe { (*self.0.get()).write(value) };
    }

    /// # Safety
    /// The value must have been set.
    unsafe fn get(&self) -> T {
        // SAFETY: the caller guarantees it was set.
        unsafe { (*self.0.get()).assume_init() }
    }
}

fn check(result: c_int) -> io::Result<c_int> {
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

pub(super) fn enter() -> io::Result<()> {
    if ACTIVE.swap(true, Ordering::AcqRel) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the terminal is already in raw mode",
        ));
    }
    let result = arm();
    if result.is_err() {
        let _ = leave();
    }
    result
}

fn arm() -> io::Result<()> {
    let mut original = MaybeUninit::<libc::termios>::uninit();
    // SAFETY: tcgetattr fills the struct when it succeeds.
    let original = unsafe {
        check(libc::tcgetattr(INPUT, original.as_mut_ptr()))?;
        original.assume_init()
    };
    // SAFETY: isatty only inspects the descriptor.
    if unsafe { libc::isatty(OUTPUT) } != 1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: F_GETFL only reads the descriptors' flags.
    let (input_flags, output_flags) = unsafe {
        (
            check(libc::fcntl(INPUT, libc::F_GETFL))?,
            check(libc::fcntl(OUTPUT, libc::F_GETFL))?,
        )
    };
    // SAFETY: no handler is installed and MODE is COOKED, so nothing reads
    // these yet.
    unsafe {
        ORIGINAL.set(original);
        RAW_SETTINGS.set(raw(original));
    }
    INPUT_FLAGS.store(input_flags, Ordering::Relaxed);
    OUTPUT_FLAGS.store(output_flags, Ordering::Relaxed);
    KEYBOARD.store(false, Ordering::Relaxed);
    RESUMED.store(false, Ordering::Relaxed);
    CLOSING.store(false, Ordering::Release);
    super::panic_hook(|| {
        CLOSING.store(true, Ordering::Release);
        let _ = restore();
    });
    install();
    MODE.store(RAW, Ordering::Release);
    // SAFETY: RAW_SETTINGS was set above. TCSANOW keeps keys already typed.
    check(unsafe { libc::tcsetattr(INPUT, libc::TCSANOW, &RAW_SETTINGS.get()) })?;
    write_all(super::ENTER)
}

/// The settings for raw mode: no echo, no line editing, no signals from
/// keys and no input translation. Output processing stays as it was, so
/// a line feed still starts a new line.
pub(crate) fn raw(mut termios: libc::termios) -> libc::termios {
    termios.c_iflag &= !(libc::IGNBRK
        | libc::BRKINT
        | libc::PARMRK
        | libc::ISTRIP
        | libc::INLCR
        | libc::IGNCR
        | libc::ICRNL
        | libc::IXON);
    termios.c_lflag &= !(libc::ECHO | libc::ECHONL | libc::ICANON | libc::ISIG | libc::IEXTEN);
    termios.c_cflag &= !(libc::CSIZE | libc::PARENB);
    termios.c_cflag |= libc::CS8;
    termios.c_cc[libc::VMIN] = 1;
    termios.c_cc[libc::VTIME] = 0;
    termios
}

pub(super) fn enable_keyboard(bytes: &[u8]) -> io::Result<()> {
    if MODE.load(Ordering::Acquire) != RAW {
        return Ok(());
    }
    // Set first, so a signal during the write still pops the flags.
    KEYBOARD.store(true, Ordering::Release);
    write_all(bytes)
}

pub(super) fn keyboard() -> bool {
    KEYBOARD.load(Ordering::Acquire)
}

pub(super) fn size() -> io::Result<Size> {
    let mut size = MaybeUninit::<libc::winsize>::uninit();
    // SAFETY: TIOCGWINSZ fills a winsize when it succeeds.
    let size = unsafe {
        check(libc::ioctl(OUTPUT, libc::TIOCGWINSZ, size.as_mut_ptr()))?;
        size.assume_init()
    };
    Ok(Size {
        cols: size.ws_col,
        rows: size.ws_row,
    })
}

pub(super) fn suspend() -> io::Result<bool> {
    let index = SIGNALS.len() - 1;
    if MODE.load(Ordering::Acquire) != RAW || !INSTALLED[index].load(Ordering::Acquire) {
        return Ok(false);
    }
    // The handler restores, stops and re-enters.
    // SAFETY: raise only sends a signal to this thread.
    check(unsafe { libc::raise(libc::SIGTSTP) })?;
    Ok(true)
}

pub(super) fn resumed() -> bool {
    RESUMED.swap(false, Ordering::AcqRel)
}

/// Restores the terminal and removes the handlers.
pub(super) fn leave() -> io::Result<()> {
    CLOSING.store(true, Ordering::Release);
    let result = restore();
    uninstall();
    ACTIVE.store(false, Ordering::Release);
    result
}

/// Writes the restore sequence, then puts back the settings and
/// descriptor flags: once, unless a signal interrupts it, when the
/// handler does it again. Async-signal-safe.
fn restore() -> io::Result<()> {
    match MODE.compare_exchange(RAW, RESTORING, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) | Err(RESTORING) => {}
        Err(_) => return Ok(()),
    }
    let bytes = if KEYBOARD.load(Ordering::Acquire) {
        RESTORE_KEYBOARD
    } else {
        RESTORE
    };
    let written = super::leave_view().and(write_all(bytes));
    // SAFETY: MODE was RAW, so ORIGINAL was set; tcsetattr and fcntl are
    // async-signal-safe.
    let settings = check(unsafe { libc::tcsetattr(INPUT, libc::TCSANOW, &ORIGINAL.get()) });
    // SAFETY: fcntl on the standard descriptors is async-signal-safe.
    unsafe {
        HOST_INPUT_FLAGS.store(libc::fcntl(INPUT, libc::F_GETFL), Ordering::Relaxed);
        HOST_OUTPUT_FLAGS.store(libc::fcntl(OUTPUT, libc::F_GETFL), Ordering::Relaxed);
        libc::fcntl(INPUT, libc::F_SETFL, INPUT_FLAGS.load(Ordering::Relaxed));
        libc::fcntl(OUTPUT, libc::F_SETFL, OUTPUT_FLAGS.load(Ordering::Relaxed));
    }
    MODE.store(COOKED, Ordering::Release);
    written.and(settings.map(drop))
}

/// Enters raw mode again after the process continues. Async-signal-safe.
fn reenter() {
    if !ACTIVE.load(Ordering::Acquire) || CLOSING.load(Ordering::Acquire) {
        return;
    }
    MODE.store(RAW, Ordering::Release);
    // SAFETY: RAW_SETTINGS was set on entry; these calls are
    // async-signal-safe.
    unsafe {
        libc::fcntl(
            INPUT,
            libc::F_SETFL,
            HOST_INPUT_FLAGS.load(Ordering::Relaxed),
        );
        libc::fcntl(
            OUTPUT,
            libc::F_SETFL,
            HOST_OUTPUT_FLAGS.load(Ordering::Relaxed),
        );
        libc::tcsetattr(INPUT, libc::TCSANOW, &RAW_SETTINGS.get());
    }
    let bytes = if KEYBOARD.load(Ordering::Acquire) {
        RESUME_KEYBOARD
    } else {
        RESUME
    };
    let _ = write_all(bytes);
    RESUMED.store(true, Ordering::Release);
}

/// Writes all of `bytes` to standard output, waiting a little if the
/// host made it nonblocking. Async-signal-safe.
pub(super) fn write_all(mut bytes: &[u8]) -> io::Result<()> {
    let mut waits = 0;
    while !bytes.is_empty() {
        // SAFETY: the pointer and length describe `bytes`.
        let written = unsafe { libc::write(OUTPUT, bytes.as_ptr().cast(), bytes.len()) };
        if written >= 0 {
            bytes = &bytes[written as usize..];
            continue;
        }
        let error = io::Error::last_os_error();
        match error.kind() {
            io::ErrorKind::Interrupted => {}
            io::ErrorKind::WouldBlock if waits < 20 => {
                waits += 1;
                let mut poll = libc::pollfd {
                    fd: OUTPUT,
                    events: libc::POLLOUT,
                    revents: 0,
                };
                // SAFETY: one valid pollfd.
                unsafe { libc::poll(&mut poll, 1, 50) };
            }
            _ => return Err(error),
        }
    }
    Ok(())
}

/// Installs the handler for each signal still at its default action.
fn install() {
    // SAFETY: sigaction with valid pointers; the handler only calls
    // async-signal-safe functions. PREVIOUS is read only by uninstall.
    unsafe {
        let mut previous: [libc::sigaction; SIGNALS.len()] = std::mem::zeroed();
        for (index, &signal) in SIGNALS.iter().enumerate() {
            let old = &mut previous[index];
            if libc::sigaction(signal, std::ptr::null(), old) == 0
                && old.sa_sigaction == libc::SIG_DFL
                && libc::sigaction(signal, &action(signal), std::ptr::null_mut()) == 0
            {
                INSTALLED[index].store(true, Ordering::Release);
            }
        }
        PREVIOUS.set(previous);
    }
}

/// The handler's disposition for `signal`. Other handled signals wait
/// while it runs, so two restores never interleave.
fn action(signal: c_int) -> libc::sigaction {
    // SAFETY: a zeroed sigaction is valid, and sigemptyset and sigaddset
    // initialise its mask.
    unsafe {
        let mut action = std::mem::zeroed::<libc::sigaction>();
        action.sa_sigaction = on_signal as extern "C" fn(c_int) as libc::sighandler_t;
        // The default action must follow a termination signal's restore.
        action.sa_flags = if signal == libc::SIGTSTP {
            0
        } else {
            libc::SA_RESETHAND
        };
        libc::sigemptyset(&mut action.sa_mask);
        for &other in &SIGNALS {
            libc::sigaddset(&mut action.sa_mask, other);
        }
        action
    }
}

fn uninstall() {
    for (index, &signal) in SIGNALS.iter().enumerate() {
        if INSTALLED[index].swap(false, Ordering::AcqRel) {
            // SAFETY: PREVIOUS holds the default disposition saved on entry.
            unsafe { libc::sigaction(signal, &PREVIOUS.get()[index], std::ptr::null_mut()) };
        }
    }
}

extern "C" fn on_signal(signal: c_int) {
    let errno = Errno::save();
    let _ = restore();
    if signal == libc::SIGTSTP {
        stop();
        reenter();
    } else {
        // SA_RESETHAND made the default action current. The signal is
        // blocked while this runs, so it ends the process on return.
        // SAFETY: raise is async-signal-safe.
        unsafe { libc::raise(signal) };
    }
    errno.restore();
}

/// Stops the process with SIGTSTP's default action, then installs the
/// handler again once it continues. Async-signal-safe.
fn stop() {
    // SAFETY: sigaction, sigprocmask and raise are async-signal-safe, and
    // every pointer is to a local.
    unsafe {
        let mut default = std::mem::zeroed::<libc::sigaction>();
        default.sa_sigaction = libc::SIG_DFL;
        libc::sigemptyset(&mut default.sa_mask);
        libc::sigaction(libc::SIGTSTP, &default, std::ptr::null_mut());
        let mut set = std::mem::zeroed::<libc::sigset_t>();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTSTP);
        libc::sigprocmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
        libc::raise(libc::SIGTSTP);
        libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        libc::sigaction(libc::SIGTSTP, &action(libc::SIGTSTP), std::ptr::null_mut());
    }
}

/// The calling thread's errno, which a handler must leave as it found it.
struct Errno(c_int);

impl Errno {
    fn save() -> Errno {
        Errno(io::Error::last_os_error().raw_os_error().unwrap_or(0))
    }

    fn restore(self) {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        // SAFETY: the location of this thread's errno.
        unsafe {
            *libc::__errno_location() = self.0
        };
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
        // SAFETY: the location of this thread's errno.
        unsafe {
            *libc::__error() = self.0
        };
    }
}
