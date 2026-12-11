//! The cursor every lexer reads a line with, the frames a line leaves open,
//! and the scans several languages share.

use super::{Kind, Lang, Token};

/// The most frames a state holds; a lexer that would open more goes on
/// without them.
const STACK_CAP: usize = 32;
/// Rust and Swift raw strings with more hashes than this are not raw strings.
pub(super) const MAX_HASHES: u8 = 32;

/// One frame of what a line leaves open. Frames stack: a string inside a
/// `${…}` inside a template literal, or a fence's language over Markdown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    /// A block comment, nested this deep.
    Comment(u16),
    /// A string closed by `q` (three of them when `triple`) and `hashes` `#`.
    Str {
        q: u8,
        triple: bool,
        esc: bool,
        hashes: u8,
    },
    /// A C++ raw string, closed by this text.
    RawDelim(Box<str>),
    /// A JavaScript template literal's text.
    Template,
    /// Code inside `${…}` or a JSX `{…}`, with this many braces open.
    Interp(u16),
    /// Inside a JSX tag, among its attributes.
    JsxTag,
    /// A JSX element's children.
    JsxText,
    /// A shell double-quoted string.
    ShDouble,
    /// Shell `$(…)`, with this many parentheses open.
    ShSubst(u16),
    /// Shell backticks.
    ShBacktick,
    /// A heredoc's body, up to the line that is `word`.
    Heredoc {
        word: Box<str>,
        tabs: bool,
        literal: bool,
    },
    /// A console command continued with a backslash.
    Cont,
    /// Open brackets: a TOML array or a CSS block.
    Nest(u16),
    /// A YAML block scalar under a key at this column.
    YamlBlock(u16),
    /// A Markdown code fence of `len` `ch`, its body in `lang`.
    Fence { ch: u8, len: u16, lang: Lang },
    /// An HTML comment.
    HtmlComment,
    /// Inside an HTML tag; a `<script>` or `<style>` tag names its body's language.
    HtmlTag(Option<Lang>),
    /// The body of `<script>` or `<style>`.
    Embed(Lang),
    /// A diff hunk with lines still to come; `counted` when its header gave counts.
    Hunk { old: u32, new: u32, counted: bool },
}

/// The frame on top of `stack`, if it belongs to the language at `base`.
pub(super) fn top(stack: &[Mode], base: usize) -> Option<&Mode> {
    if stack.len() > base {
        stack.last()
    } else {
        None
    }
}

pub(super) fn push(stack: &mut Vec<Mode>, mode: Mode) {
    if stack.len() < STACK_CAP {
        stack.push(mode);
    }
}

/// A cursor over one line, and the tokens found so far.
#[derive(Default)]
pub(super) struct Lx<'a> {
    pub s: &'a [u8],
    pub i: usize,
    /// Where this lexer stops: the line's end, or an embedded body's.
    pub end: usize,
    off: usize,
    cap: usize,
    pub out: Vec<Token>,
    /// Bytes looked at, for the throughput tests.
    pub steps: u64,
}

impl<'a> Lx<'a> {
    pub fn start_line(&mut self, line: &'a str, off: usize, cap: usize) {
        self.s = line.as_bytes();
        self.i = 0;
        self.end = line.len();
        self.off = off;
        self.cap = cap;
    }

    pub fn eof(&self) -> bool {
        self.i >= self.end
    }

    /// The byte under the cursor, or 0 at the end.
    pub fn peek(&self) -> u8 {
        if self.i < self.end { self.s[self.i] } else { 0 }
    }

    /// The byte `k` past the cursor, or 0 past the end.
    pub fn peek_at(&mut self, k: usize) -> u8 {
        self.steps += 1;
        let at = self.i + k;
        if at < self.end { self.s[at] } else { 0 }
    }

    /// The byte before the cursor, or 0 at the line's start.
    pub fn prev(&self) -> u8 {
        if self.i > 0 { self.s[self.i - 1] } else { 0 }
    }

    pub fn count(&mut self, n: usize) {
        self.steps += n as u64;
    }

    /// Moves past one whole character.
    pub fn bump(&mut self) {
        self.steps += 1;
        if self.i < self.end {
            self.i += 1;
            while self.i < self.end && self.s[self.i] & 0xC0 == 0x80 {
                self.i += 1;
            }
        }
    }

    pub fn bump_n(&mut self, n: usize) {
        for _ in 0..n {
            self.bump();
        }
    }

    pub fn eat(&mut self, b: u8) -> bool {
        if self.peek() == b && !self.eof() {
            self.bump();
            true
        } else {
            false
        }
    }

    /// Whether the text at the cursor starts with `pat`.
    pub fn at(&mut self, pat: &str) -> bool {
        self.steps += pat.len() as u64;
        self.s[self.i.min(self.end)..self.end].starts_with(pat.as_bytes())
    }

    /// Moves past bytes that `f` takes. `f` takes all bytes from 0x80 up or
    /// none, so a character is never split.
    pub fn eat_while(&mut self, f: impl Fn(u8) -> bool) {
        while self.i < self.end {
            self.steps += 1;
            if !f(self.s[self.i]) {
                break;
            }
            self.i += 1;
        }
    }

    pub fn skip_space(&mut self) {
        self.eat_while(is_space);
    }

    /// The text from `start` to the cursor.
    pub fn text(&self, start: usize) -> &'a str {
        std::str::from_utf8(&self.s[start..self.i]).unwrap_or("")
    }

    /// The rest of this lexer's span.
    pub fn rest(&self) -> &'a [u8] {
        &self.s[self.i.min(self.end)..self.end]
    }

    /// Marks `start` to the cursor as `kind`, up to the line cap.
    pub fn tok(&mut self, start: usize, kind: Kind) {
        let end = self.i.min(self.cap);
        if start < end && kind != Kind::Plain {
            self.out.push((self.off + start..self.off + end, kind));
        }
    }

    /// Marks `start..end` as `kind`, wherever the cursor is.
    pub fn mark(&mut self, start: usize, end: usize, kind: Kind) {
        let i = self.i;
        self.i = end;
        self.tok(start, kind);
        self.i = i;
    }

    /// Moves to the end and marks what it passed as `kind`.
    pub fn finish(&mut self, start: usize, kind: Kind) {
        self.count(self.end.saturating_sub(self.i));
        self.i = self.end;
        self.tok(start, kind);
    }

    /// Runs `f` with the end moved in to `end`, for an embedded body.
    pub fn within(&mut self, end: usize, f: impl FnOnce(&mut Self)) {
        let outer = self.end;
        self.end = end.min(outer);
        f(self);
        self.i = self.i.min(self.end);
        self.end = outer;
    }
}

pub(super) fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | 0x0b | 0x0c)
}

pub(super) fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

pub(super) fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// `FOO_BAR`, `X2`: two or more characters, a capital, no small letter.
pub(super) fn all_caps(w: &str) -> bool {
    w.len() >= 2
        && w.bytes().any(|b| b.is_ascii_uppercase())
        && w.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// A block comment's body from the cursor: the depth still open at the
/// line's end, or 0 once it closes.
pub(super) fn comment_body(lx: &mut Lx, nested: bool, mut depth: u16) -> u16 {
    while !lx.eof() {
        let b = lx.peek();
        if b == b'*' && lx.peek_at(1) == b'/' {
            lx.bump_n(2);
            depth -= 1;
            if depth == 0 {
                return 0;
            }
        } else if nested && b == b'/' && lx.peek_at(1) == b'*' {
            lx.bump_n(2);
            depth = depth.saturating_add(1);
        } else {
            lx.bump();
        }
    }
    depth
}

/// A string's body from the cursor, past its closing quote: whether it
/// closed on this line.
pub(super) fn string_body(lx: &mut Lx, q: u8, triple: bool, esc: bool, hashes: u8) -> bool {
    while !lx.eof() {
        let b = lx.peek();
        if esc && b == b'\\' {
            lx.bump_n(2);
        } else if b == q && closes(lx, q, triple, hashes) {
            lx.bump_n(if triple { 3 } else { 1 } + hashes as usize);
            return true;
        } else {
            lx.bump();
        }
    }
    false
}

fn closes(lx: &mut Lx, q: u8, triple: bool, hashes: u8) -> bool {
    let quotes = if triple { 3 } else { 1 };
    (1..quotes).all(|k| lx.peek_at(k) == q)
        && (0..hashes as usize).all(|k| lx.peek_at(quotes + k) == b'#')
}

/// Numbers in the C family: `0x1F`, `1_000u32`, `1.5e-3`, `.5f`.
pub(super) fn number(lx: &mut Lx) {
    let hex = lx.peek() == b'0' && matches!(lx.peek_at(1), b'x' | b'X');
    let mut dot = false;
    loop {
        let b = lx.peek();
        if b.is_ascii_alphanumeric() || b == b'_' {
            lx.bump();
        } else if b == b'.' && !dot && lx.peek_at(1).is_ascii_digit() {
            dot = true;
            lx.bump();
        } else if matches!(b, b'+' | b'-')
            && !hex
            && matches!(lx.prev(), b'e' | b'E')
            && lx.peek_at(1).is_ascii_digit()
        {
            lx.bump();
        } else {
            break;
        }
    }
}
