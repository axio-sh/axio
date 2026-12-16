//! Console modes and code pages. The console control handler runs on
//! its own thread, so the saved state is in atomics.

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Console::{
    CONSOLE_SCREEN_BUFFER_INFO, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
    ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
    GetConsoleCP, GetConsoleMode, GetConsoleOutputCP, GetConsoleScreenBufferInfo, GetStdHandle,
    STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleCP, SetConsoleCtrlHandler, SetConsoleMode,
    SetConsoleOutputCP, WriteConsoleA,
};
use windows_sys::core::BOOL;

use super::{RESTORE, RESTORE_KEYBOARD};
use crate::inline::Size;

const UTF8: u32 = 65001;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static ARMED: AtomicBool = AtomicBool::new(false);
static KEYBOARD: AtomicBool = AtomicBool::new(false);
static HANDLER: AtomicBool = AtomicBool::new(false);
static INPUT_MODE: AtomicU32 = AtomicU32::new(0);
static OUTPUT_MODE: AtomicU32 = AtomicU32::new(0);
static INPUT_CP: AtomicU32 = AtomicU32::new(0);
static OUTPUT_CP: AtomicU32 = AtomicU32::new(0);

fn check(result: BOOL) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn input() -> HANDLE {
    // SAFETY: GetStdHandle has no preconditions.
    unsafe { GetStdHandle(STD_INPUT_HANDLE) }
}

fn output() -> HANDLE {
    // SAFETY: GetStdHandle has no preconditions.
    unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }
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
    let (mut input_mode, mut output_mode) = (0, 0);
    // SAFETY: valid handles from GetStdHandle and pointers to locals.
    unsafe {
        check(GetConsoleMode(input(), &mut input_mode))?;
        check(GetConsoleMode(output(), &mut output_mode))?;
        INPUT_CP.store(GetConsoleCP(), Ordering::Relaxed);
        OUTPUT_CP.store(GetConsoleOutputCP(), Ordering::Relaxed);
    }
    INPUT_MODE.store(input_mode, Ordering::Relaxed);
    OUTPUT_MODE.store(output_mode, Ordering::Relaxed);
    KEYBOARD.store(false, Ordering::Relaxed);
    super::panic_hook(|| {
        let _ = restore();
    });
    ARMED.store(true, Ordering::Release);
    // SAFETY: the handler only restores saved modes.
    if unsafe { SetConsoleCtrlHandler(Some(on_control), 1) } != 0 {
        HANDLER.store(true, Ordering::Release);
    }
    let raw_input = (input_mode | ENABLE_VIRTUAL_TERMINAL_INPUT)
        & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT);
    let raw_output = output_mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
    // SAFETY: valid handles; the modes are documented flags.
    unsafe {
        check(SetConsoleCP(UTF8))?;
        check(SetConsoleOutputCP(UTF8))?;
        check(SetConsoleMode(input(), raw_input))?;
        check(SetConsoleMode(output(), raw_output))?;
    }
    write_all(super::ENTER)
}

pub(super) fn enable_keyboard(bytes: &[u8]) -> io::Result<()> {
    if !ARMED.load(Ordering::Acquire) {
        return Ok(());
    }
    KEYBOARD.store(true, Ordering::Release);
    write_all(bytes)
}

pub(super) fn keyboard() -> bool {
    KEYBOARD.load(Ordering::Acquire)
}

pub(super) fn size() -> io::Result<Size> {
    // SAFETY: a zeroed CONSOLE_SCREEN_BUFFER_INFO is valid to fill.
    let mut info: CONSOLE_SCREEN_BUFFER_INFO = unsafe { std::mem::zeroed() };
    // SAFETY: a valid handle and a pointer to a local.
    check(unsafe { GetConsoleScreenBufferInfo(output(), &mut info) })?;
    let window = info.srWindow;
    Ok(Size {
        cols: (window.Right - window.Left + 1).max(1) as u16,
        rows: (window.Bottom - window.Top + 1).max(1) as u16,
    })
}

/// The Windows console has no job control.
pub(super) fn suspend() -> io::Result<bool> {
    Ok(false)
}

pub(super) fn resumed() -> bool {
    false
}

pub(super) fn leave() -> io::Result<()> {
    let result = restore();
    if HANDLER.swap(false, Ordering::AcqRel) {
        // SAFETY: removes the handler added on entry.
        unsafe { SetConsoleCtrlHandler(Some(on_control), 0) };
    }
    ACTIVE.store(false, Ordering::Release);
    result
}

/// Writes the restore sequence, then puts back the console modes and
/// code pages, once.
fn restore() -> io::Result<()> {
    if !ARMED.swap(false, Ordering::AcqRel) {
        return Ok(());
    }
    let bytes = if KEYBOARD.load(Ordering::Acquire) {
        RESTORE_KEYBOARD
    } else {
        RESTORE
    };
    let written = super::leave_view().and(write_all(bytes));
    // SAFETY: valid handles and the values saved on entry.
    let modes = unsafe {
        check(SetConsoleMode(input(), INPUT_MODE.load(Ordering::Relaxed)))
            .and(check(SetConsoleMode(
                output(),
                OUTPUT_MODE.load(Ordering::Relaxed),
            )))
            .and(check(SetConsoleCP(INPUT_CP.load(Ordering::Relaxed))))
            .and(check(SetConsoleOutputCP(OUTPUT_CP.load(Ordering::Relaxed))))
    };
    written.and(modes)
}

pub(super) fn write_all(mut bytes: &[u8]) -> io::Result<()> {
    while !bytes.is_empty() {
        let mut written = 0;
        // SAFETY: the pointer and length describe `bytes`.
        check(unsafe {
            WriteConsoleA(
                output(),
                bytes.as_ptr(),
                bytes.len() as u32,
                &mut written,
                std::ptr::null(),
            )
        })?;
        if written == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        bytes = &bytes[written as usize..];
    }
    Ok(())
}

/// Restores the console on Ctrl+Break, closing the window, logoff and
/// shutdown, then lets the next handler end the process.
unsafe extern "system" fn on_control(_event: u32) -> BOOL {
    let _ = restore();
    0
}
