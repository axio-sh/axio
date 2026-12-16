//! Keys, pastes and terminal replies, decoded from the bytes a terminal
//! sends.
//!
//! [`Decoder`] is pure: the host reads bytes however it likes and pushes
//! them in. It understands the legacy encodings, the kitty keyboard
//! protocol, xterm's modifyOtherKeys and bracketed paste, and keeps any
//! sequence split across reads until the rest arrives. Replies to the
//! host's queries come out as [`Reply`] events. Anything else, such as a
//! mouse report, an unknown sequence or invalid UTF-8, is dropped whole
//! and never becomes a key press.
//!
//! A paste whose end never arrives would hold every later byte,
//! Ctrl+C included. A paste keeps at most 1 MiB, and Ctrl+C next to a
//! pause of [`PASTE_TIMEOUT`], before or after it, ends an open paste:
//! the text so far is the paste and Ctrl+C then counts as a key. Within
//! a paste that keeps arriving, Ctrl+C is pasted text like any other
//! control, so pasted bytes only become keys if the clipboard holds a
//! Ctrl+C next to a stall in delivery.

use std::fmt;
use std::ops::BitOr;
use std::time::Duration;

use crate::inline::Size;

#[cfg(test)]
mod tests;

/// How long the host waits for more bytes before it calls
/// [`Decoder::timeout`], which turns a lone ESC into the Esc key. Without
/// the kitty keyboard protocol, that is the only way to tell the Esc key
/// from the start of a sequence.
pub const ESCAPE_TIMEOUT: Duration = Duration::from_millis(50);

/// Modifier keys held with a key.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct Modifiers(u8);

impl Modifiers {
    pub const NONE: Modifiers = Modifiers(0);
    pub const SHIFT: Modifiers = Modifiers(1);
    pub const ALT: Modifiers = Modifiers(2);
    pub const CTRL: Modifiers = Modifiers(4);
    pub const SUPER: Modifiers = Modifiers(8);

    pub const fn contains(self, other: Modifiers) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn union(self, other: Modifiers) -> Modifiers {
        Modifiers(self.0 | other.0)
    }

    pub const fn without(self, other: Modifiers) -> Modifiers {
        Modifiers(self.0 & !other.0)
    }
}

impl BitOr for Modifiers {
    type Output = Modifiers;

    fn bitor(self, other: Modifiers) -> Modifiers {
        self.union(other)
    }
}

/// A key, without its modifiers.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum KeyCode {
    /// A character key. Shift is part of the character: Shift+a is `A`.
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    /// A function key, F1 to F12.
    F(u8),
}

/// A key press.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Key {
    pub code: KeyCode,
    pub mods: Modifiers,
}

impl Key {
    pub const fn new(code: KeyCode, mods: Modifiers) -> Key {
        Key { code, mods }
    }

    /// A character typed without Ctrl or Alt.
    pub const fn char(c: char) -> Key {
        Key::new(KeyCode::Char(c), Modifiers::NONE)
    }

    /// Ctrl and a character key, such as Ctrl+c.
    pub const fn ctrl(c: char) -> Key {
        Key::new(KeyCode::Char(c), Modifiers::CTRL)
    }

    pub const fn plain(code: KeyCode) -> Key {
        Key::new(code, Modifiers::NONE)
    }

    const fn with(self, mods: Modifiers) -> Key {
        Key::new(self.code, self.mods.union(mods))
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (mods, name) in [
            (Modifiers::CTRL, "Ctrl+"),
            (Modifiers::ALT, "Alt+"),
            (Modifiers::SHIFT, "Shift+"),
            (Modifiers::SUPER, "Super+"),
        ] {
            if self.mods.contains(mods) {
                f.write_str(name)?;
            }
        }
        match self.code {
            KeyCode::Char(' ') => f.write_str("Space"),
            KeyCode::Char(c) => write!(f, "{c}"),
            KeyCode::F(n) => write!(f, "F{n}"),
            code => write!(f, "{code:?}"),
        }
    }
}

/// A terminal's answer to one of the host's queries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reply {
    /// Default foreground (10), background (11) or a base palette entry (1–6).
    Colour { slot: u8, rgb: [u8; 3] },
    /// A mode 2031 colour scheme change.
    Scheme { light: bool },
    /// The kitty keyboard protocol's current flags, in answer to `CSI ? u`.
    /// Only terminals that support the protocol send it.
    Keyboard(u16),
    /// Primary device attributes, which nearly every terminal sends. Sent
    /// last in a batch of queries, it shows that the earlier ones have
    /// all been answered.
    DeviceAttributes,
    /// A private mode's state, in answer to DECRQM: 0 unknown, 1 set,
    /// 2 reset, 3 permanently set, 4 permanently reset.
    Mode { mode: u16, state: u8 },
}

/// What the terminal sent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    /// True when the terminal reports gaining focus, false on loss.
    Focus(bool),
    WheelUp,
    WheelDown,
    Key(Key),
    /// Text pasted with bracketed paste. Line endings are line feeds and
    /// control characters and escape sequences are removed, so it is
    /// safe to show and is never a key press.
    Paste(String),
    /// An in-band resize report (mode 2048).
    Resize(Size),
    Reply(Reply),
}

/// Bytes of a sequence's parameters and intermediates that are kept. A
/// longer sequence is still consumed to its end, then dropped.
const MAX_SEQUENCE: usize = 32;

/// The end of a bracketed paste.
const PASTE_END: &[u8] = b"\x1b[201~";

/// Bytes of one paste that are kept.
pub(crate) const PASTE_LIMIT: usize = 1 << 20;

/// How long an open paste may go without input before it counts as
/// stalled.
pub const PASTE_TIMEOUT: Duration = Duration::from_millis(500);

/// Decodes terminal input. See the [module](self) documentation.
#[derive(Debug, Default)]
pub struct Decoder {
    colours: bool,
    osc: bool,
    state: State,
    /// Parameters and intermediates of a sequence, or the bytes of a
    /// character so far.
    seq: Vec<u8>,
    /// Whether the sequence outgrew `seq` and will be dropped.
    overflow: bool,
    paste: Vec<u8>,
    /// Bytes of the paste's end marker seen so far, held back from it.
    matched: usize,
    /// The open paste went [`PASTE_TIMEOUT`] without input.
    stalled: bool,
    /// The open paste's latest byte was Ctrl+C, held back from it.
    interrupted: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum State {
    #[default]
    Ground,
    /// Inside a UTF-8 character that needs this many more bytes, with Alt
    /// if ESC came first.
    Utf8 { need: u8, alt: bool },
    /// After ESC.
    Escape,
    /// After `ESC [`.
    Csi,
    /// After `ESC O`.
    Ss3,
    /// Inside a control string (OSC, DCS, SOS, PM or APC), until BEL or
    /// ST. Its contents are not kept.
    String,
    /// After ESC inside a control string.
    StringEscape,
    /// Inside a bracketed paste.
    Paste,
}

fn colour(bytes: &[u8]) -> Option<Reply> {
    let (slot, channels) = match bytes {
        [b'1', n @ b'0'..=b'1', b';', rest @ ..] => (10 + n - b'0', rest),
        [b'4', b';', n @ b'1'..=b'6', b';', rest @ ..] => (n - b'0', rest),
        _ => return None,
    };
    let mut parts = channels.strip_prefix(b"rgb:")?.split(|&b| b == b'/');
    let mut rgb = [0; 3];
    for component in &mut rgb {
        let digits = parts.next()?;
        if !(1..=4).contains(&digits.len()) || !digits.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        let value = u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?;
        let max = (1u32 << (4 * digits.len())) - 1;
        *component = ((value * 255 + max / 2) / max) as u8;
    }
    parts
        .next()
        .is_none()
        .then_some(Reply::Colour { slot, rgb })
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder::default()
    }

    /// Recognise palette replies while the host is tracking terminal colours.
    pub fn with_colours(mut self) -> Self {
        self.colours = true;
        self
    }

    fn finish_string(&mut self, events: &mut Vec<Event>) {
        if self.osc
            && !self.overflow
            && let Some(reply) = colour(&self.seq)
        {
            events.push(Event::Reply(reply));
        }
        self.reset();
    }

    /// Decodes `bytes`, appending each complete event to `events`.
    pub fn push(&mut self, bytes: &[u8], events: &mut Vec<Event>) {
        for &byte in bytes {
            self.byte(byte, events);
        }
    }

    /// Whether an unfinished sequence waits for more bytes. The host then
    /// calls [`timeout`](Self::timeout) once [`ESCAPE_TIMEOUT`] passes
    /// with no input. [`wait_for`](Self::wait_for) covers pastes too.
    pub fn is_waiting(&self) -> bool {
        !matches!(self.state, State::Ground | State::Paste)
    }

    /// How long the host waits for more bytes before it calls
    /// [`timeout`](Self::timeout), or None to wait for the next byte:
    /// [`ESCAPE_TIMEOUT`] inside a sequence and [`PASTE_TIMEOUT`] inside a
    /// paste that has not stalled.
    pub fn wait_for(&self) -> Option<Duration> {
        match self.state {
            State::Ground => None,
            State::Paste if self.stalled => None,
            State::Paste => Some(PASTE_TIMEOUT),
            _ => Some(ESCAPE_TIMEOUT),
        }
    }

    /// Ends an unfinished sequence after [`ESCAPE_TIMEOUT`]. A lone ESC
    /// becomes the Esc key; anything longer is dropped. After
    /// [`PASTE_TIMEOUT`], a paste whose latest byte was Ctrl+C ends with
    /// that key, and any other paste stalls: it keeps waiting for its end,
    /// and Ctrl+C next ends it.
    pub fn timeout(&mut self, events: &mut Vec<Event>) {
        match self.state {
            State::Escape => events.push(Event::Key(Key::plain(KeyCode::Escape))),
            State::Paste if self.interrupted => return self.end_paste(true, events),
            State::Paste => {
                self.stalled = true;
                return;
            }
            _ => {}
        }
        self.reset();
    }

    /// Ends the open paste with what it holds, then Ctrl+C if `interrupt`.
    fn end_paste(&mut self, interrupt: bool, events: &mut Vec<Event>) {
        self.keep_held();
        if !self.paste.is_empty() {
            events.push(Event::Paste(paste_text(&self.paste)));
        }
        self.paste.clear();
        self.stalled = false;
        self.interrupted = false;
        self.state = State::Ground;
        if interrupt {
            events.push(Event::Key(Key::ctrl('c')));
        }
    }

    /// Adds the end marker's bytes held back so far to the paste.
    fn keep_held(&mut self) {
        let held = std::mem::take(&mut self.matched);
        self.keep(&PASTE_END[..held]);
    }

    /// Adds bytes to the paste, up to its limit.
    fn keep(&mut self, bytes: &[u8]) {
        let room = PASTE_LIMIT.saturating_sub(self.paste.len());
        self.paste
            .extend_from_slice(&bytes[..bytes.len().min(room)]);
    }

    fn paste_byte(&mut self, byte: u8, events: &mut Vec<Event>) {
        if byte == PASTE_END[self.matched] {
            self.matched += 1;
            if self.matched == PASTE_END.len() {
                self.matched = 0;
                self.end_paste(false, events);
            }
            return;
        }
        self.keep_held();
        if byte == PASTE_END[0] {
            self.matched = 1;
        } else if byte == 0x03 {
            if self.stalled {
                return self.end_paste(true, events);
            }
            self.interrupted = true;
            return;
        } else {
            self.keep(&[byte]);
        }
        self.stalled = false;
        self.interrupted = false;
    }

    fn reset(&mut self) {
        self.state = State::Ground;
        self.seq.clear();
        self.overflow = false;
    }

    fn byte(&mut self, byte: u8, events: &mut Vec<Event>) {
        match self.state {
            State::Ground => self.ground(byte, false, events),
            State::Utf8 { need, alt } => {
                if byte & 0xc0 != 0x80 {
                    // Not a continuation: the character is invalid.
                    self.reset();
                    return self.byte(byte, events);
                }
                self.seq.push(byte);
                if need > 1 {
                    self.state = State::Utf8 {
                        need: need - 1,
                        alt,
                    };
                    return;
                }
                if let Some(c) = std::str::from_utf8(&self.seq)
                    .ok()
                    .and_then(|text| text.chars().next())
                {
                    let mods = if alt { Modifiers::ALT } else { Modifiers::NONE };
                    events.push(Event::Key(Key::new(KeyCode::Char(c), mods)));
                }
                self.reset();
            }
            State::Escape => match byte {
                0x1b => events.push(Event::Key(Key::plain(KeyCode::Escape))),
                b'[' => self.state = State::Csi,
                b'O' => self.state = State::Ss3,
                b']' | b'P' | b'X' | b'^' | b'_' => {
                    self.osc = self.colours && byte == b']';
                    self.state = State::String;
                }
                _ => {
                    self.state = State::Ground;
                    self.ground(byte, true, events);
                }
            },
            State::Csi | State::Ss3 => match byte {
                0x20..=0x3f => {
                    if self.seq.len() < MAX_SEQUENCE {
                        self.seq.push(byte);
                    } else {
                        self.overflow = true;
                    }
                }
                0x40..=0x7e => {
                    let ss3 = self.state == State::Ss3;
                    let seq = std::mem::take(&mut self.seq);
                    let overflow = self.overflow;
                    self.reset();
                    if !overflow {
                        if ss3 {
                            ss3_key(&seq, byte, events);
                        } else {
                            self.csi(&seq, byte, events);
                        }
                    }
                    // Keep the allocation for the next sequence.
                    self.seq = seq;
                    self.seq.clear();
                }
                _ => {
                    // A control interrupts the sequence, which is dropped;
                    // the control itself still counts.
                    self.reset();
                    self.byte(byte, events);
                }
            },
            State::String => match byte {
                0x07 => self.finish_string(events),
                0x18 | 0x1a => self.reset(),
                0x1b => self.state = State::StringEscape,
                _ if self.osc && self.seq.len() < MAX_SEQUENCE => self.seq.push(byte),
                _ => self.overflow = true,
            },
            State::StringEscape => {
                if byte == b'\\' {
                    self.finish_string(events);
                } else {
                    self.reset();
                    self.state = State::Escape;
                    self.byte(byte, events);
                }
            }
            State::Paste => self.paste_byte(byte, events),
        }
    }

    /// A byte with nothing before it, or after ESC when `alt` is set.
    fn ground(&mut self, byte: u8, alt: bool, events: &mut Vec<Event>) {
        let alt_mods = if alt { Modifiers::ALT } else { Modifiers::NONE };
        let code = match byte {
            0x1b => {
                self.state = State::Escape;
                return;
            }
            b'\r' => KeyCode::Enter,
            b'\t' => KeyCode::Tab,
            0x7f => KeyCode::Backspace,
            0x00 => {
                events.push(Event::Key(Key::ctrl(' ').with(alt_mods)));
                return;
            }
            0x01..=0x1a => {
                let c = char::from(b'a' + byte - 1);
                events.push(Event::Key(Key::ctrl(c).with(alt_mods)));
                return;
            }
            0x1c..=0x1f => {
                let c = char::from(b"\\]^_"[usize::from(byte - 0x1c)]);
                events.push(Event::Key(Key::ctrl(c).with(alt_mods)));
                return;
            }
            0x20..=0x7e => KeyCode::Char(char::from(byte)),
            0xc2..=0xf4 => {
                let need = match byte {
                    0xc2..=0xdf => 1,
                    0xe0..=0xef => 2,
                    _ => 3,
                };
                self.seq.clear();
                self.seq.push(byte);
                self.state = State::Utf8 { need, alt };
                return;
            }
            // A continuation byte without a lead, or a byte UTF-8 never uses.
            _ => return,
        };
        events.push(Event::Key(Key::new(code, alt_mods)));
    }

    /// Dispatches `CSI seq final`.
    fn csi(&mut self, seq: &[u8], last: u8, events: &mut Vec<Event>) {
        let (private, seq) = match seq.first() {
            Some(&marker @ b'<'..=b'?') => (Some(marker), &seq[1..]),
            _ => (None, seq),
        };
        let split = seq
            .iter()
            .position(|byte| (0x20..=0x2f).contains(byte))
            .unwrap_or(seq.len());
        let (params, intermediates) = seq.split_at(split);
        let Some(params) = Params::parse(params) else {
            return;
        };
        let event = match (private, intermediates, last) {
            (None, [], b'I' | b'O') if seq.is_empty() => Some(Event::Focus(last == b'I')),
            (Some(b'<'), [], b'M')
                if seq.iter().filter(|&&b| b == b';').count() == 2 && !seq.contains(&b':') =>
            {
                match (params.get(0, 0), params.get(1, 0), params.get(2, 0)) {
                    (Some(64), Some(1..), Some(1..)) => Some(Event::WheelUp),
                    (Some(65), Some(1..), Some(1..)) => Some(Event::WheelDown),
                    _ => None,
                }
            }
            (None, [], b'~') => match params.get(0, 0) {
                Some(200) => {
                    self.state = State::Paste;
                    self.paste.clear();
                    self.matched = 0;
                    self.stalled = false;
                    self.interrupted = false;
                    return;
                }
                Some(27) => params
                    .get(2, 0)
                    .and_then(|code| code_key(code, None, params.mods(1))),
                Some(number) => tilde_key(number).map(|code| Key::new(code, params.mods(1))),
                None => None,
            }
            .map(Event::Key),
            (None, [], b'u') => {
                // Releases are not presses; repeats are.
                if params.get(1, 1) == Some(3) {
                    return;
                }
                params
                    .get(0, 0)
                    .and_then(|code| code_key(code, params.get(0, 1), params.mods(1)))
                    .map(Event::Key)
            }
            (None, [], b'Z') => Some(Event::Key(Key::new(
                KeyCode::Tab,
                params.mods(1) | Modifiers::SHIFT,
            ))),
            (None, [], b't') if params.get(0, 0) == Some(48) => {
                match (params.get(1, 0), params.get(2, 0)) {
                    (Some(rows), Some(cols)) => Some(Event::Resize(Size {
                        cols: clamp(cols),
                        rows: clamp(rows),
                    })),
                    _ => None,
                }
            }
            (None, [], last) => {
                letter_key(last).map(|code| Event::Key(Key::new(code, params.mods(1))))
            }
            (Some(b'?'), [], b'n') if self.colours && matches!(seq, b"997;1" | b"997;2") => {
                Some(Event::Reply(Reply::Scheme {
                    light: seq == b"997;2",
                }))
            }
            (Some(b'?'), [], b'u') => Some(Event::Reply(Reply::Keyboard(clamp(
                params.get(0, 0).unwrap_or(0),
            )))),
            (Some(b'?'), [], b'c') => Some(Event::Reply(Reply::DeviceAttributes)),
            (Some(b'?'), [b'$'], b'y') => match (params.get(0, 0), params.get(1, 0)) {
                (Some(mode), Some(state)) => Some(Event::Reply(Reply::Mode {
                    mode: clamp(mode),
                    state: state.min(u32::from(u8::MAX)) as u8,
                })),
                _ => None,
            },
            _ => None,
        };
        events.extend(event);
    }
}

/// `ESC O` followed by an optional modifier and a letter.
fn ss3_key(seq: &[u8], last: u8, events: &mut Vec<Event>) {
    let Some(params) = Params::parse(seq) else {
        return;
    };
    let code = match last {
        b'M' => Some(KeyCode::Enter),
        b'R' => Some(KeyCode::F(3)),
        _ => letter_key(last),
    };
    if let Some(code) = code {
        events.push(Event::Key(Key::new(code, params.mods(0))));
    }
}

/// The key a CSI or SS3 sequence ending in a letter names. `CSI R` is
/// left out: it is also a cursor position report.
fn letter_key(last: u8) -> Option<KeyCode> {
    Some(match last {
        b'A' => KeyCode::Up,
        b'B' => KeyCode::Down,
        b'C' => KeyCode::Right,
        b'D' => KeyCode::Left,
        b'H' => KeyCode::Home,
        b'F' => KeyCode::End,
        b'P' => KeyCode::F(1),
        b'Q' => KeyCode::F(2),
        b'S' => KeyCode::F(4),
        _ => return None,
    })
}

/// The key `CSI number ~` names.
fn tilde_key(number: u32) -> Option<KeyCode> {
    Some(match number {
        1 | 7 => KeyCode::Home,
        2 => KeyCode::Insert,
        3 => KeyCode::Delete,
        4 | 8 => KeyCode::End,
        5 => KeyCode::PageUp,
        6 => KeyCode::PageDown,
        11..=15 => KeyCode::F((number - 10) as u8),
        17..=21 => KeyCode::F((number - 11) as u8),
        23 | 24 => KeyCode::F((number - 12) as u8),
        _ => return None,
    })
}

/// The key a kitty or modifyOtherKeys code names, with the shifted
/// character the terminal reported, if any.
fn code_key(code: u32, shifted: Option<u32>, mods: Modifiers) -> Option<Key> {
    let code = match code {
        13 | 57414 => KeyCode::Enter,
        9 => KeyCode::Tab,
        27 => KeyCode::Escape,
        8 | 127 => KeyCode::Backspace,
        57399..=57408 => KeyCode::Char(char::from_digit(code - 57399, 10)?),
        // Decimal, divide, multiply, subtract, add, (enter), equal, separator.
        57409..=57416 => KeyCode::Char(char::from(b"./*-+\0=,"[(code - 57409) as usize])),
        57417 => KeyCode::Left,
        57418 => KeyCode::Right,
        57419 => KeyCode::Up,
        57420 => KeyCode::Down,
        57421 => KeyCode::PageUp,
        57422 => KeyCode::PageDown,
        57423 => KeyCode::Home,
        57424 => KeyCode::End,
        57425 => KeyCode::Insert,
        57426 => KeyCode::Delete,
        // Other controls, lock and modifier keys and the rest of the
        // private-use area are not keys the editor knows.
        0..=31 | 57344..=63743 => return None,
        code => KeyCode::Char(char::from_u32(code)?),
    };
    if let (KeyCode::Char(c), true) = (code, mods == Modifiers::SHIFT) {
        let shifted = shifted
            .and_then(char::from_u32)
            .or_else(|| c.is_ascii_lowercase().then(|| c.to_ascii_uppercase()));
        if let Some(shifted) = shifted {
            return Some(Key::char(shifted));
        }
    }
    Some(Key::new(code, mods))
}

fn clamp(value: u32) -> u16 {
    value.min(u32::from(u16::MAX)) as u16
}

/// The parameters of a sequence: up to eight, each with up to three
/// sub-parameters separated by colons.
struct Params {
    values: [[Option<u32>; 3]; 8],
}

impl Params {
    /// None if the parameters are malformed or too many.
    fn parse(bytes: &[u8]) -> Option<Params> {
        let mut values = [[None; 3]; 8];
        let mut index = 0;
        let mut sub = 0;
        for &byte in bytes {
            match byte {
                b'0'..=b'9' => {
                    let value: &mut Option<u32> = &mut values[index][sub];
                    let digit = u32::from(byte - b'0');
                    *value = Some(value.unwrap_or(0).saturating_mul(10).saturating_add(digit));
                }
                b';' => {
                    index += 1;
                    sub = 0;
                    if index == values.len() {
                        return None;
                    }
                }
                b':' => {
                    sub += 1;
                    if sub == values[index].len() {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        Some(Params { values })
    }

    fn get(&self, index: usize, sub: usize) -> Option<u32> {
        self.values[index][sub]
    }

    /// The modifiers in parameter `index`, encoded as one plus a bit mask.
    /// Meta counts as Alt; Caps Lock and Num Lock are ignored.
    fn mods(&self, index: usize) -> Modifiers {
        let bits = self.get(index, 0).unwrap_or(1).saturating_sub(1);
        let mut mods = Modifiers((bits & 0x0f) as u8);
        if bits & 0x20 != 0 {
            mods = mods | Modifiers::ALT;
        }
        mods
    }
}

fn paste_text(bytes: &[u8]) -> String {
    clean_paste(&String::from_utf8_lossy(bytes))
}

/// Pasted text as the editor takes it: line endings become line feeds,
/// then control characters and escape sequences are removed.
pub(crate) fn clean_paste(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    crate::sanitize::sanitize(&text)
}
