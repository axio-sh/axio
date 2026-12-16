//! Raw mode, the modes the editor needs, and putting everything back.
//!
//! [`Terminal::enter`] saves the terminal's settings, switches standard
//! input to raw mode, enables focus reports and bracketed paste and asks whether the
//! terminal supports the kitty keyboard protocol. It enables the protocol
//! only once the terminal confirms it ([`Terminal::reply`]). One restore
//! sequence, prepared before raw mode, is written in a single write when
//! the [`Terminal`] is dropped, on panic, and on SIGTERM, SIGHUP, SIGINT,
//! SIGQUIT and SIGTSTP, and the saved settings and descriptor flags are
//! put back. The enter sequence first resets the modes a killed earlier
//! run may have left on, since SIGKILL allows no cleanup.
//!
//! On Unix this uses termios on standard input and writes to standard
//! output. On Windows it sets console modes with virtual terminal input
//! and output and UTF-8 code pages, and restores them and the code pages.

use std::io;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};

static VIEW: AtomicBool = AtomicBool::new(false);

fn leave_view() -> io::Result<()> {
    if VIEW.load(Ordering::Acquire) {
        sys::write_all(b"\x18\x1b[0m\x1b[?7h\x1b[?1000l\x1b[?1006l\x1b[?1049l\x1b[?25h")?;
        VIEW.store(false, Ordering::Release);
    }
    Ok(())
}

use crate::inline::Size;
use crate::input::Reply;

#[cfg(unix)]
#[path = "terminal/unix.rs"]
mod sys;
#[cfg(windows)]
#[path = "terminal/windows.rs"]
mod sys;
#[cfg(test)]
mod tests;

/// Written on entry: reset synchronized output, autowrap, the cursor and
/// styles that a killed run may have left, enable focus reports and bracketed paste, then
/// ask for the
/// kitty keyboard flags, fenced by a primary device attributes request
/// that every terminal answers.
pub(crate) const ENTER: &[u8] =
    b"\x1b[?2026l\x1b[?7h\x1b[?25h\x1b[0m\x1b[?1004h\x1b[?2004h\x1b[?u\x1b[c";
/// Pushes kitty keyboard flags that disambiguate escape codes, so Esc,
/// Shift+Enter and Alt keys each have their own sequence.
pub(crate) const PUSH_KEYBOARD: &[u8] = b"\x1b[>1u";
/// Clears flags a killed run left pushed, then pushes Axio's.
pub(crate) const RESET_KEYBOARD: &[u8] = b"\x1b[=0;1u\x1b[>1u";
/// Written on exit. CAN first ends any sequence a signal interrupted.
pub(crate) const RESTORE: &[u8] =
    b"\x18\x1b[0m\x1b[?2026l\x1b[?7h\x1b[?25h\x1b[?2031l\x1b[?1004l\x1b[?2004l";
/// Written on exit after the keyboard flags were pushed.
pub(crate) const RESTORE_KEYBOARD: &[u8] =
    b"\x18\x1b[<u\x1b[0m\x1b[?2026l\x1b[?7h\x1b[?25h\x1b[?2031l\x1b[?1004l\x1b[?2004l";
/// Written when resuming after a suspend.
#[cfg(unix)]
pub(crate) const RESUME: &[u8] = b"\x1b[?1004h\x1b[?2004h";
#[cfg(unix)]
pub(crate) const RESUME_KEYBOARD: &[u8] = b"\x1b[?1004h\x1b[?2004h\x1b[>1u";

/// Restores the terminal before the panic message prints, whichever
/// thread panics. Installed once and kept, since a later hook may wrap it.
fn panic_hook(restore: fn()) {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            previous(info);
        }));
    });
}

/// Whether the terminal supports the kitty keyboard protocol, from its
/// replies to the queries [`ENTER`] sends.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Negotiation {
    flags: Option<u16>,
    done: bool,
}

impl Negotiation {
    /// The bytes to write once the replies settle it, if any.
    pub(crate) fn reply(&mut self, reply: Reply) -> Option<&'static [u8]> {
        if self.done {
            return None;
        }
        match reply {
            Reply::Keyboard(flags) => {
                self.flags = Some(flags);
                None
            }
            Reply::DeviceAttributes => {
                self.done = true;
                match self.flags? {
                    0 => Some(PUSH_KEYBOARD),
                    _ => Some(RESET_KEYBOARD),
                }
            }
            Reply::Mode { .. } | Reply::Colour { .. } | Reply::Scheme { .. } => None,
        }
    }
}

/// The terminal in raw mode. Dropping it restores the terminal. Only one
/// exists at a time.
#[derive(Debug)]
pub struct Terminal {
    negotiation: Negotiation,
}

impl Terminal {
    pub fn in_view(&self) -> bool {
        VIEW.load(Ordering::Acquire)
    }

    /// Show bounded rows on the alternate screen. Only the renderer owns escapes.
    pub fn show_view(&mut self, rows: &[String], size: Size) -> io::Result<()> {
        self.show_highlighted(rows, size, &[])
    }

    /// Apply inverse video to sorted, non-overlapping byte ranges in
    /// each sanitized row. Skip invalid ranges and clipped text.
    pub fn show_highlighted(
        &mut self,
        rows: &[String],
        size: Size,
        highlights: &[Vec<std::ops::Range<usize>>],
    ) -> io::Result<()> {
        let mut frame = String::new();
        if !VIEW.swap(true, Ordering::AcqRel) {
            frame.push_str("\x1b[?1049h\x1b[?1006h\x1b[?1000h");
        }
        frame.push_str("\x1b[?25l\x1b[?7l\x1b[H\x1b[2J");
        for (i, row) in rows.iter().take(usize::from(size.rows)).enumerate() {
            if i != 0 {
                frame.push_str("\r\n");
            }
            let clean = crate::sanitize(row).replace(['\n', '\t'], " ");
            let (visible, _) = crate::split_at_width(&clean, usize::from(size.cols));
            if i == 0 {
                frame.push_str("\x1b[1;7m");
            }
            let mut cursor = 0;
            if let Some(ranges) = highlights.get(i) {
                for range in ranges {
                    let Some(before) = visible.get(cursor..range.start) else {
                        continue;
                    };
                    let end = range.end.min(visible.len());
                    let Some(hit) = visible.get(range.start..end) else {
                        continue;
                    };
                    frame.push_str(before);
                    frame.push_str("\x1b[7m");
                    frame.push_str(hit);
                    frame.push_str("\x1b[0m");
                    cursor = end;
                }
            }
            frame.push_str(&visible[cursor..]);
            if i == 0 {
                frame.push_str("\x1b[0m");
            }
        }
        frame.push_str("\x1b[?7h");
        sys::write_all(frame.as_bytes())
    }

    pub fn close_view(&mut self) -> io::Result<()> {
        leave_view()
    }

    /// Enters raw mode on standard input and output, which must both be
    /// terminals, and writes the enter sequence. Keys typed before this
    /// stay in the input queue.
    pub fn enter() -> io::Result<Terminal> {
        sys::enter()?;
        Ok(Terminal {
            negotiation: Negotiation::default(),
        })
    }

    /// Passes the terminal's reply to a query. Once the replies show that
    /// the terminal supports the kitty keyboard protocol, this enables it,
    /// and the restore sequence then disables it.
    pub fn reply(&mut self, reply: Reply) -> io::Result<()> {
        match self.negotiation.reply(reply) {
            Some(bytes) => sys::enable_keyboard(bytes),
            None => Ok(()),
        }
    }

    /// Whether the kitty keyboard protocol is on.
    pub fn keyboard(&self) -> bool {
        sys::keyboard()
    }

    /// The window's size in cells.
    pub fn size(&self) -> io::Result<Size> {
        sys::size()
    }

    /// Restores the terminal and stops the process, as Ctrl+Z asks; after
    /// `fg`, enters raw mode again and returns true. The host then redraws
    /// from the cursor. Returns false without stopping where job control
    /// is not available, as on Windows. Erase the live region first with
    /// [`Inline::leave`](crate::Inline::leave).
    pub fn suspend(&mut self) -> io::Result<bool> {
        sys::suspend()
    }

    /// Whether the process was stopped and continued since the last call,
    /// by Ctrl+Z or a signal from another process, so the host must
    /// redraw.
    pub fn resumed(&self) -> bool {
        sys::resumed()
    }

    /// Lend the terminal to a foreground program. The host must stop
    /// reading input and flush its live region before calling this.
    pub fn with_restored<T>(&mut self, run: impl FnOnce() -> T) -> io::Result<T> {
        sys::leave()?;
        let result = run();
        sys::enter()?;
        self.negotiation = Negotiation::default();
        Ok(result)
    }

    /// Restores the terminal now, reporting any failure.
    pub fn restore(self) -> io::Result<()> {
        sys::leave()
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = sys::leave();
    }
}
