//! Terminal input without a terminal library: `stty` switches modes, a thread
//! reads raw bytes, and `parse` turns them into keys.

use axio_core::front_end::InputWake;
pub use axio_core::text::{char_width, clean, clean_value, text_width};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// How long a lone Escape waits for the rest of an escape sequence.
const ESC_WAIT: Duration = Duration::from_millis(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    AltEnter,
    Backspace,
    AltBackspace,
    Delete,
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    Home,
    End,
    Esc,
    Paste(String),
    Ctrl(char),
    /// Tab, distinct from Ctrl+I when the terminal speaks the kitty protocol.
    Tab,
    /// Shift+Tab.
    BackTab,
    /// A sequence axio has no use for, such as an F-key.
    Other,
}

/// Reads one key, pulling bytes from `next` (which waits up to the given time
/// and returns `None` when nothing arrived).
fn parse(next: &mut dyn FnMut(Option<Duration>) -> Option<u8>, esc_wait: Duration) -> Option<Key> {
    let b = next(None)?;
    Some(match b {
        0x1b => escape(next, esc_wait),
        0x00..=0x1f | 0x7f => control(b),
        _ => Key::Char(utf8(b, next)),
    })
}

/// A control byte, the way a terminal without the kitty protocol sends
/// Ctrl+letter. The kitty path maps Ctrl+letter here too, so the keys keep
/// one meaning either way.
fn control(b: u8) -> Key {
    match b {
        b'\r' | b'\n' => Key::Enter,
        0x7f | 0x08 => Key::Backspace,
        0x02 => Key::Left,
        0x06 => Key::Right,
        0x10 => Key::Up,
        0x0e => Key::Down,
        0x01 => Key::Home,
        0x05 => Key::End,
        _ => Key::Ctrl((b + b'a' - 1) as char),
    }
}

fn utf8(first: u8, next: &mut dyn FnMut(Option<Duration>) -> Option<u8>) -> char {
    let extra = match first {
        0xc0..=0xdf => 1,
        0xe0..=0xef => 2,
        0xf0..=0xf7 => 3,
        _ => 0,
    };
    let mut bytes = vec![first];
    for _ in 0..extra {
        match next(Some(ESC_WAIT)) {
            Some(b) => bytes.push(b),
            None => break,
        }
    }
    std::str::from_utf8(&bytes)
        .ok()
        .and_then(|s| s.chars().next())
        .unwrap_or('\u{fffd}')
}

fn escape(next: &mut dyn FnMut(Option<Duration>) -> Option<u8>, esc_wait: Duration) -> Key {
    let Some(b) = next(Some(esc_wait)) else {
        return Key::Esc;
    };
    match b {
        b'[' => csi(next),
        b'O' => match next(Some(ESC_WAIT)) {
            Some(b'A') => Key::Up,
            Some(b'B') => Key::Down,
            Some(b'C') => Key::Right,
            Some(b'D') => Key::Left,
            Some(b'H') => Key::Home,
            Some(b'F') => Key::End,
            _ => Key::Other,
        },
        b'\r' | b'\n' => Key::AltEnter,
        b'b' => Key::WordLeft,
        b'f' => Key::WordRight,
        0x7f => Key::AltBackspace,
        // A second Esc is still Esc; anything else (Alt+key) is not.
        0x1b => Key::Esc,
        _ => Key::Other,
    }
}

fn csi(next: &mut dyn FnMut(Option<Duration>) -> Option<u8>) -> Key {
    let mut params = String::new();
    let fin = loop {
        match next(Some(ESC_WAIT)) {
            Some(b @ 0x40..=0x7e) => break b,
            Some(b) => params.push(b as char),
            None => return Key::Other,
        }
    };
    match (params.as_str(), fin) {
        (_, b'A') => Key::Up,
        (_, b'B') => Key::Down,
        ("1;3" | "1;5", b'C') => Key::WordRight,
        ("1;3" | "1;5", b'D') => Key::WordLeft,
        (_, b'C') => Key::Right,
        (_, b'D') => Key::Left,
        (_, b'H') | ("1" | "7", b'~') => Key::Home,
        (_, b'F') | ("4" | "8", b'~') => Key::End,
        ("3", b'~') => Key::Delete,
        ("200", b'~') => paste(next),
        ("", b'Z') => Key::BackTab,
        (params, b'u') => kitty_key(params),
        // F-keys, Shift-Tab, focus events and the like: never a stop.
        _ => Key::Other,
    }
}

/// Kitty keyboard protocol, flags 1: `CSI <code> ; <mods> u`.
/// `mods` is `1 + shift + 2*alt + 4*ctrl`. Unmodified Enter, Tab and
/// Backspace stay legacy bytes, so only the ambiguous forms arrive here.
fn kitty_key(params: &str) -> Key {
    let mut parts = params.split(';');
    let Some(code) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return Key::Other;
    };
    let Some((bits, release)) = kitty_mods(parts.next()) else {
        return Key::Other;
    };
    if release {
        return Key::Other;
    }
    let shift = bits & 1 != 0;
    let alt = bits & 2 != 0;
    let ctrl = bits & 4 != 0;
    match (code, shift, alt, ctrl) {
        (27, false, false, false) => Key::Esc,
        (13, _, true, false) | (13, true, false, false) => Key::AltEnter,
        (13, false, false, false) => Key::Enter,
        (9, true, _, false) => Key::BackTab,
        (9, false, false, false) => Key::Tab,
        (127 | 8, _, true, false) => Key::AltBackspace,
        (127 | 8, false, false, false) => Key::Backspace,
        (98, false, true, false) => Key::WordLeft,
        (102, false, true, false) => Key::WordRight,
        (n @ 97..=122, false, false, true) => control((n - 96) as u8),
        _ => Key::Other,
    }
}

/// Modifier bits (the `1 + …` value, minus one) and whether this is a key
/// release. A release is ignored so a key is not handled twice.
fn kitty_mods(field: Option<&str>) -> Option<(u32, bool)> {
    let Some(field) = field else {
        return Some((0, false));
    };
    let mut sub = field.split(':');
    let mods: u32 = match sub.next().unwrap_or("") {
        "" => 1,
        s => s.parse().ok()?,
    };
    let release = sub.next() == Some("3");
    Some((mods.saturating_sub(1), release))
}

/// Bracketed paste: everything up to ESC [ 2 0 1 ~ is literal text.
fn paste(next: &mut dyn FnMut(Option<Duration>) -> Option<u8>) -> Key {
    const END: &[u8] = b"\x1b[201~";
    let mut bytes = Vec::new();
    while let Some(b) = next(Some(Duration::from_millis(500))) {
        bytes.push(b);
        if bytes.ends_with(END) {
            bytes.truncate(bytes.len() - END.len());
            break;
        }
    }
    Key::Paste(
        String::from_utf8_lossy(&bytes)
            .replace("\r\n", "\n")
            .replace('\r', "\n"),
    )
}

/// Keys from the terminal, read by a background thread so a running turn can
/// still notice Escape and Ctrl-C.
pub struct Keys {
    rx: Receiver<Vec<u8>>,
    pending: VecDeque<u8>,
    wake: Arc<Mutex<Option<InputWake>>>,
    /// Keys typed during a turn, replayed into the next prompt.
    typed_ahead: VecDeque<Key>,
    /// Lines sent with Enter during a turn, for the model mid-turn.
    steered: Vec<String>,
}

impl Keys {
    pub fn spawn() -> Keys {
        let (tx, rx) = channel();
        let wake = Arc::new(Mutex::new(None::<InputWake>));
        let reader_wake = wake.clone();
        std::thread::spawn(move || {
            let mut stdin = std::io::stdin();
            let mut buf = [0u8; 256];
            while let Ok(n) = stdin.read(&mut buf) {
                // Publish the whole read before Escape can be interpreted.
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
                if buf[..n]
                    .iter()
                    .any(|b| matches!(b, b'\r' | b'\n' | 0x1b | 0x03))
                    && let Some(wake) = &*reader_wake.lock().unwrap()
                {
                    wake();
                }
            }
        });
        Keys {
            rx,
            pending: VecDeque::new(),
            wake,
            typed_ahead: VecDeque::new(),
            steered: Vec::new(),
        }
    }

    pub fn set_input_waker(&mut self, wake: Option<InputWake>) {
        *self.wake.lock().unwrap() = wake;
    }

    fn refill(&mut self, wait: Option<Duration>) -> Option<()> {
        if self.pending.is_empty() {
            let bytes = match wait {
                None => self.rx.recv().ok(),
                Some(d) if d.is_zero() => self.rx.try_recv().ok(),
                Some(d) => self.rx.recv_timeout(d).ok(),
            }?;
            self.pending = bytes.into();
        }
        Some(())
    }

    fn byte(&mut self, wait: Option<Duration>) -> Option<u8> {
        self.refill(wait)?;
        self.pending.pop_front()
    }

    /// The next key, or `Some(None)` if none arrives within `wait`. `None`
    /// means stdin closed.
    pub fn next_for(&mut self, wait: Duration) -> Option<Option<Key>> {
        if let Some(k) = self.typed_ahead.pop_front() {
            return Some(Some(k));
        }
        if self.pending.is_empty() {
            match self.rx.recv_timeout(wait) {
                Ok(bytes) => self.pending = bytes.into(),
                Err(RecvTimeoutError::Timeout) => return Some(None),
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
        Some(parse(&mut |w| self.byte(w), ESC_WAIT))
    }

    /// Blocks for the next key, typed-ahead keys first; `None` when stdin closed.
    pub fn next(&mut self) -> Option<Key> {
        if let Some(k) = self.typed_ahead.pop_front() {
            return Some(k);
        }
        parse(&mut |w| self.byte(w), ESC_WAIT)
    }

    /// The next key if one arrives within `wait`.
    pub fn next_within(&mut self, wait: Duration) -> Option<Key> {
        if let Some(k) = self.typed_ahead.pop_front() {
            return Some(k);
        }
        self.refill(Some(wait))?;
        parse(&mut |w| self.byte(w), ESC_WAIT)
    }

    /// During a turn: whether Esc or Ctrl-C was pressed. Other keys are kept
    /// for the next prompt.
    pub fn stop_requested(&mut self) -> bool {
        // Keep the first-byte wait on consoles whose read boundaries aren't
        // covered by the PTY suite. CSI, SS3 and paste still wait for their tails.
        let esc_wait = if cfg!(unix) { Duration::ZERO } else { ESC_WAIT };
        while self.refill(Some(Duration::ZERO)).is_some() {
            match parse(&mut |w| self.byte(w), esc_wait) {
                Some(Key::Esc | Key::Ctrl('c')) => {
                    self.typed_ahead.clear();
                    return true;
                }
                Some(Key::Enter) => {
                    let line = typed_text(self.typed_ahead.drain(..));
                    if !line.trim().is_empty() {
                        self.steered.push(line.trim().to_string());
                    }
                }
                Some(k) => self.typed_ahead.push_back(k),
                None => return false,
            }
        }
        false
    }
}

impl Keys {
    /// What the user has typed so far during this turn.
    pub fn typing(&self) -> String {
        typed_text(self.typed_ahead.iter().cloned())
    }

    /// Lines the user sent with Enter while a turn ran.
    pub fn take_steered(&mut self) -> Vec<String> {
        std::mem::take(&mut self.steered)
    }
}

/// The text a run of keys types, applying backspaces.
fn typed_text(keys: impl Iterator<Item = Key>) -> String {
    let mut s = String::new();
    for k in keys {
        match k {
            Key::Char(c) => s.push(c),
            Key::Paste(p) => s.push_str(&p),
            Key::AltEnter => s.push('\n'),
            Key::Backspace => {
                s.pop();
            }
            _ => {}
        }
    }
    s
}

static SAVED: OnceLock<String> = OnceLock::new();

fn stty(args: &[&str]) -> Option<String> {
    let out = Command::new("stty")
        .args(args)
        .stdin(Stdio::inherit())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Character-at-a-time input with signals off, so Ctrl-C reaches the editor
/// as a key. Output processing stays on, so `\n` still returns the carriage.
pub struct RawMode;

impl RawMode {
    #[cfg(windows)]
    pub fn enter() -> Option<RawMode> {
        win::enter()?;
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            previous(info);
        }));
        print!("\x1b[?2004h\x1b[>1u");
        let _ = std::io::stdout().flush();
        Some(RawMode)
    }

    #[cfg(not(windows))]
    pub fn enter() -> Option<RawMode> {
        let saved = stty(&["-g"])?;
        stty(&[
            "-icanon", "-echo", "-isig", "-ixon", "-iexten", "min", "1", "time", "0",
        ])?;
        let _ = SAVED.set(saved);
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            previous(info);
        }));
        print!("\x1b[?2004h\x1b[>1u");
        let _ = std::io::stdout().flush();
        Some(RawMode)
    }
}

fn restore() {
    // Pop the kitty keyboard flags pushed in `enter`. Terminals that never
    // saw the push ignore the pop.
    print!("\x1b[?2004l\x1b[<u");
    let _ = std::io::stdout().flush();
    #[cfg(windows)]
    win::restore();
    if let Some(saved) = SAVED.get() {
        let _ = stty(&[saved]);
    }
}

/// The Windows console through kernel32, without a crate: virtual-terminal
/// input and output (Windows 10 and later) make the console speak the same
/// escape sequences as a Unix terminal, so the key parser and the drawing
/// code work unchanged.
#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::sync::OnceLock;

    type Handle = *mut c_void;
    const STD_INPUT_HANDLE: u32 = -10i32 as u32;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const ENABLE_PROCESSED_INPUT: u32 = 0x1;
    const ENABLE_LINE_INPUT: u32 = 0x2;
    const ENABLE_ECHO_INPUT: u32 = 0x4;
    const ENABLE_VIRTUAL_TERMINAL_INPUT: u32 = 0x200;
    const ENABLE_PROCESSED_OUTPUT: u32 = 0x1;
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x4;
    const CP_UTF8: u32 = 65001;

    #[repr(C)]
    #[derive(Default)]
    struct Coord {
        x: i16,
        y: i16,
    }
    #[repr(C)]
    #[derive(Default)]
    struct SmallRect {
        left: i16,
        top: i16,
        right: i16,
        bottom: i16,
    }
    #[repr(C)]
    #[derive(Default)]
    struct BufferInfo {
        size: Coord,
        cursor: Coord,
        attributes: u16,
        window: SmallRect,
        max_size: Coord,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> Handle;
        fn GetConsoleMode(console: Handle, mode: *mut u32) -> i32;
        fn SetConsoleMode(console: Handle, mode: u32) -> i32;
        fn SetConsoleCP(page: u32) -> i32;
        fn SetConsoleOutputCP(page: u32) -> i32;
        fn GetConsoleOutputCP() -> u32;
        fn GetConsoleCP() -> u32;
        fn GetConsoleScreenBufferInfo(console: Handle, info: *mut BufferInfo) -> i32;
    }

    /// The modes and code pages before axio changed them.
    static SAVED: OnceLock<(u32, u32, u32, u32)> = OnceLock::new();

    fn mode(h: Handle) -> Option<u32> {
        let mut m = 0;
        // SAFETY: GetConsoleMode writes one u32 to `m`.
        (unsafe { GetConsoleMode(h, &mut m) } != 0).then_some(m)
    }

    /// Characters as typed, with Ctrl-C a key, and escape sequences both ways.
    pub fn enter() -> Option<()> {
        // SAFETY: the calls take handles from GetStdHandle and plain flags.
        unsafe {
            let (input, output) = (
                GetStdHandle(STD_INPUT_HANDLE),
                GetStdHandle(STD_OUTPUT_HANDLE),
            );
            let (in_mode, out_mode) = (mode(input)?, mode(output)?);
            let _ = SAVED.set((in_mode, out_mode, GetConsoleCP(), GetConsoleOutputCP()));
            let raw_in = (in_mode
                & !(ENABLE_PROCESSED_INPUT | ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT))
                | ENABLE_VIRTUAL_TERMINAL_INPUT;
            if SetConsoleMode(input, raw_in) == 0 {
                return None;
            }
            SetConsoleMode(
                output,
                out_mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
            );
            SetConsoleCP(CP_UTF8);
            SetConsoleOutputCP(CP_UTF8);
        }
        Some(())
    }

    pub fn restore() {
        if let Some(&(in_mode, out_mode, cp, out_cp)) = SAVED.get() {
            // SAFETY: as in `enter`.
            unsafe {
                SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), in_mode);
                SetConsoleMode(GetStdHandle(STD_OUTPUT_HANDLE), out_mode);
                SetConsoleCP(cp);
                SetConsoleOutputCP(out_cp);
            }
        }
    }

    pub fn width() -> Option<usize> {
        let mut info = BufferInfo::default();
        // SAFETY: the call writes one CONSOLE_SCREEN_BUFFER_INFO to `info`.
        let ok = unsafe { GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut info) };
        let cols = i32::from(info.window.right) - i32::from(info.window.left) + 1;
        (ok != 0 && cols > 0).then_some(cols as usize)
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        restore();
    }
}

pub fn width() -> usize {
    ioctl_width()
        .or_else(|| stty(&["size"]).and_then(|s| s.split_whitespace().nth(1)?.parse().ok()))
        .filter(|w: &usize| *w > 0)
        .or_else(|| std::env::var("COLUMNS").ok()?.parse().ok())
        .unwrap_or(80)
}

/// The terminal's columns straight from the kernel: cheap enough to ask on
/// every spinner frame, so a resized window is noticed at once.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn ioctl_width() -> Option<usize> {
    #[repr(C)]
    #[derive(Default)]
    struct WinSize {
        rows: u16,
        cols: u16,
        x_pixels: u16,
        y_pixels: u16,
    }
    unsafe extern "C" {
        fn ioctl(fd: i32, request: std::ffi::c_ulong, ...) -> i32;
    }
    #[cfg(target_os = "macos")]
    const TIOCGWINSZ: std::ffi::c_ulong = 0x4008_7468;
    #[cfg(target_os = "linux")]
    const TIOCGWINSZ: std::ffi::c_ulong = 0x5413;
    for fd in [2, 1, 0] {
        let mut size = WinSize::default();
        // SAFETY: TIOCGWINSZ only writes one `struct winsize`, which `size` is.
        if unsafe { ioctl(fd, TIOCGWINSZ, &mut size) } == 0 && size.cols > 0 {
            return Some(size.cols.into());
        }
    }
    None
}

#[cfg(windows)]
fn ioctl_width() -> Option<usize> {
    win::width()
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn ioctl_width() -> Option<usize> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(input: &[u8]) -> Vec<Key> {
        let mut bytes: VecDeque<u8> = input.iter().copied().collect();
        let mut out = Vec::new();
        while let Some(k) = parse(&mut |_| bytes.pop_front(), ESC_WAIT) {
            out.push(k);
        }
        out
    }

    /// With the protocol on, Ctrl and Alt keys arrive as CSI u. They must
    /// mean what the same keys mean on a terminal without it.
    #[test]
    fn kitty_ctrl_and_alt_keys_keep_their_legacy_meaning() {
        for b in 0x01u8..=0x1a {
            let letter = b + b'a' - 1;
            let csi = format!("\x1b[{letter};5u");
            assert_eq!(
                keys(csi.as_bytes()),
                keys(&[b]),
                "Ctrl+{} under the kitty protocol",
                letter as char
            );
        }
        assert_eq!(keys(b"\x1b[13;3u"), keys(b"\x1b\r"), "Alt+Enter");
    }

    #[test]
    fn kitty_keyboard_tells_shift_enter_tab_and_esc_apart() {
        // A terminal that does not speak the protocol still sends a bare tab.
        assert_eq!(keys(b"\t"), [Key::Ctrl('i')]);
        // CSI u with flags 1: Shift+Enter is a newline, Tab is not Ctrl+I,
        // and a lone Escape is not the start of a sequence.
        assert_eq!(keys(b"\x1b[13;2u"), [Key::AltEnter]);
        assert_eq!(keys(b"\x1b[9u"), [Key::Tab]);
        assert_eq!(keys(b"\x1b[105;5u"), [Key::Ctrl('i')]);
        assert_eq!(keys(b"\x1b[27u"), [Key::Esc]);
        // ctrl and alt letters move to CSI u when the protocol is on.
        assert_eq!(keys(b"\x1b[99;5u"), [Key::Ctrl('c')]);
        assert_eq!(keys(b"\x1b[98;3u"), [Key::WordLeft]);
        assert_eq!(keys(b"\x1b[102;3u"), [Key::WordRight]);
    }

    fn input() -> (std::sync::mpsc::Sender<Vec<u8>>, Keys) {
        let (tx, rx) = channel();
        let keys = Keys {
            rx,
            pending: VecDeque::new(),
            wake: Arc::default(),
            typed_ahead: VecDeque::new(),
            steered: Vec::new(),
        };
        (tx, keys)
    }

    #[test]
    fn parses_text_controls_and_sequences() {
        assert_eq!(
            keys("hé\r\x7f\x03\x1b[A\x1b[D\x1bOC\x1b[3~\x1b\r\x1b[1;5D".as_bytes()),
            [
                Key::Char('h'),
                Key::Char('é'),
                Key::Enter,
                Key::Backspace,
                Key::Ctrl('c'),
                Key::Up,
                Key::Left,
                Key::Right,
                Key::Delete,
                Key::AltEnter,
                Key::WordLeft,
            ]
        );
    }

    #[test]
    fn lone_escape_is_a_key() {
        assert_eq!(keys(b"\x1b"), [Key::Esc]);
        assert_eq!(
            keys(b"\x1b[Z\x1b[15~\x1bd\x1b[I\x1bOP"),
            [Key::BackTab, Key::Other, Key::Other, Key::Other, Key::Other],
            "Shift-Tab, F5, Alt-d, focus-in and F1 are not Esc"
        );
    }

    #[test]
    #[cfg(unix)]
    fn lone_escape_stops_without_waiting_for_more_input() {
        let (tx, mut keys) = input();
        tx.send(vec![0x1b]).unwrap();
        let start = std::time::Instant::now();
        assert!(keys.stop_requested());
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_millis(25),
            "Esc waited {elapsed:?}"
        );
    }

    #[test]
    fn turn_input_keeps_sequences_split_across_buffered_reads() {
        let (tx, mut keys) = input();
        for chunk in [b"\x1b".as_slice(), b"[A\x1b[1", b"5~\x1b[", b"Z"] {
            tx.send(chunk.to_vec()).unwrap();
        }
        assert!(!keys.stop_requested());
        assert_eq!(keys.next(), Some(Key::Up));
        assert_eq!(keys.next(), Some(Key::Other));
        assert_eq!(keys.next(), Some(Key::BackTab));

        tx.send(b"reply\r".to_vec()).unwrap();
        assert!(!keys.stop_requested());
        assert_eq!(keys.take_steered(), ["reply"]);
    }

    #[test]
    fn bracketed_paste_keeps_newlines_literal() {
        assert_eq!(
            keys(b"\x1b[200~a\r\nb\x1b[201~x"),
            [Key::Paste("a\nb".into()), Key::Char('x')]
        );
    }
}
