//! bash, zsh and POSIX sh, and console transcripts: shell after a prompt,
//! output plain.

use super::Kind;
use super::lexer::{Lx, Mode, is_space, push, string_body, top};

const KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "case", "esac", "for", "select", "while", "until", "do",
    "done", "function", "time", "coproc", "[[", "]]",
];

/// Keywords after which a command starts.
const LEAD: &[&str] = &[
    "if", "then", "else", "elif", "do", "while", "until", "time", "coproc",
];

/// What the lexer knows within one line.
struct Sh {
    /// The next word is a command.
    cmd: bool,
    /// Words left in which `in` is a keyword (`for x in`, `case $x in`).
    expect_in: u8,
    /// The next word names a function.
    next_fn: bool,
    /// Subshell parentheses open on this line; a `)` past them ends a
    /// `case` pattern.
    parens: u32,
    /// The heredoc that starts on the next line.
    heredoc: Option<Mode>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ctx {
    Code,
    Double,
    Heredoc,
}

pub(super) fn lex(lx: &mut Lx, st: &mut Vec<Mode>, base: usize, console: bool) {
    if let Some(Mode::Heredoc {
        word,
        tabs,
        literal,
    }) = top(st, base)
    {
        let (tabs, literal) = (*tabs, *literal);
        let body = lx.i;
        let at = if tabs {
            body + lx.rest().iter().take_while(|b| **b == b'\t').count()
        } else {
            body
        };
        lx.count(lx.end - body);
        if &lx.s[at..lx.end] == word.as_bytes() {
            lx.i = lx.end;
            lx.tok(at, Kind::Constant);
            st.pop();
        } else if literal {
            lx.finish(body, Kind::String);
        } else {
            heredoc_line(lx);
        }
        return;
    }
    // A line that starts inside quotes goes on with the command's words.
    let quoted = matches!(top(st, base), Some(Mode::Str { .. } | Mode::ShDouble));
    let mut sh = Sh {
        cmd: !quoted,
        expect_in: 0,
        next_fn: false,
        parens: 0,
        heredoc: None,
    };
    if console {
        let cont = matches!(top(st, base), Some(Mode::Cont));
        if cont {
            st.pop();
        }
        if st.len() == base {
            let prompted = prompt(lx);
            if !prompted && !cont {
                lx.i = lx.end;
                return;
            }
            sh.cmd = !cont;
        }
    }
    while !lx.eof() {
        let start = lx.i;
        match top(st, base) {
            Some(&Mode::Str { q, esc, .. }) => {
                let closed = string_body(lx, q, false, esc, 0);
                lx.tok(start, Kind::String);
                if closed {
                    st.pop();
                }
            }
            Some(Mode::ShDouble) => double(lx, st, &mut sh),
            None | Some(Mode::ShSubst(_) | Mode::ShBacktick) => code(lx, st, base, &mut sh),
            Some(_) => lx.i = lx.end,
        }
        debug_assert!(lx.i > start || lx.eof(), "no progress at {start}");
        if lx.i == start {
            lx.bump();
        }
    }
    if let Some(heredoc) = sh.heredoc {
        push(st, heredoc);
    }
    if console && st.len() == base && lx.s[..lx.end].ends_with(b"\\") {
        push(st, Mode::Cont);
    }
}

/// A console prompt at the line's start: `$`, `%`, `#`, `>`, `❯`, or a
/// word ending in `$` or `#` such as `~/src$`. Marks it and says whether
/// there was one.
fn prompt(lx: &mut Lx) -> bool {
    let rest = lx.rest();
    let len = rest.iter().position(|b| is_space(*b)).unwrap_or(rest.len());
    lx.count(len);
    let word = &rest[..len];
    let alone = matches!(word, b"$" | b"%" | b"#" | b">")
        || word == "❯".as_bytes()
        || word == "➜".as_bytes();
    let ends = len > 1 && len <= 64 && matches!(word[len - 1], b'$' | b'#');
    if !(alone || ends) {
        return false;
    }
    let start = lx.i;
    lx.i += len;
    lx.tok(start, Kind::Punctuation);
    true
}

fn word_byte(b: u8) -> bool {
    !is_space(b) && !b"|&;()<>\"'`$\\".contains(&b)
}

fn code(lx: &mut Lx, st: &mut Vec<Mode>, base: usize, sh: &mut Sh) {
    let start = lx.i;
    let b = lx.peek();
    match b {
        _ if is_space(b) => lx.skip_space(),
        b'#' if start == 0 || is_space(lx.prev()) || b";&|(){}".contains(&lx.prev()) => {
            lx.finish(start, Kind::Comment);
        }
        b'\\' => {
            lx.bump_n(2);
            sh.cmd = false;
        }
        b'\'' => {
            lx.bump();
            let closed = string_body(lx, b'\'', false, false, 0);
            lx.tok(start, Kind::String);
            if !closed {
                push(
                    st,
                    Mode::Str {
                        q: b'\'',
                        triple: false,
                        esc: false,
                        hashes: 0,
                    },
                );
            }
            sh.cmd = false;
        }
        b'"' => {
            lx.bump();
            lx.tok(start, Kind::String);
            push(st, Mode::ShDouble);
            sh.cmd = false;
        }
        b'`' => {
            lx.bump();
            lx.tok(start, Kind::Punctuation);
            if matches!(top(st, base), Some(Mode::ShBacktick)) {
                st.pop();
                sh.cmd = false;
            } else {
                push(st, Mode::ShBacktick);
                sh.cmd = true;
            }
        }
        b'$' => {
            let depth = st.len();
            if dollar(lx, st, Ctx::Code) {
                sh.cmd = st.len() > depth;
            } else {
                lx.bump();
                sh.cmd = false;
            }
        }
        b'(' => {
            lx.bump();
            lx.tok(start, Kind::Punctuation);
            match top(st, base) {
                Some(Mode::ShSubst(_)) => {
                    if let Some(Mode::ShSubst(depth)) = st.last_mut() {
                        *depth = depth.saturating_add(1);
                    }
                }
                _ => sh.parens += 1,
            }
            sh.cmd = true;
        }
        b')' => {
            lx.bump();
            lx.tok(start, Kind::Punctuation);
            match top(st, base) {
                Some(Mode::ShSubst(0)) => {
                    st.pop();
                }
                Some(Mode::ShSubst(_)) => {
                    if let Some(Mode::ShSubst(depth)) = st.last_mut() {
                        *depth -= 1;
                    }
                }
                _ if sh.parens == 0 => {
                    sh.cmd = true;
                    return;
                }
                _ => sh.parens -= 1,
            }
            sh.cmd = false;
        }
        b'<' if lx.at("<<") && !lx.at("<<<") => heredoc_start(lx, sh),
        b'<' | b'>' if lx.peek_at(1) == b'(' => {
            lx.bump_n(2);
            lx.tok(start, Kind::Punctuation);
            push(st, Mode::ShSubst(0));
            sh.cmd = true;
        }
        b'|' | b'&' | b';' => {
            lx.eat_while(|b| matches!(b, b'|' | b'&' | b';'));
            lx.tok(start, Kind::Operator);
            sh.cmd = true;
        }
        b'<' | b'>' => {
            lx.eat_while(|b| matches!(b, b'<' | b'>' | b'&'));
            lx.tok(start, Kind::Operator);
        }
        _ => {
            let subst = matches!(top(st, base), Some(Mode::ShSubst(_)));
            word(lx, sh, subst);
        }
    }
}

/// Whether a `case` pattern's `)` ends the words from the cursor, as in
/// `a|b)`; looks a short way only.
fn pattern_end(lx: &mut Lx) -> bool {
    let rest = lx.rest();
    let look = &rest[..rest.len().min(64)];
    lx.count(look.len());
    for &b in look {
        if b == b')' {
            return true;
        }
        if b != b'|' && !word_byte(b) {
            return false;
        }
    }
    false
}

fn word(lx: &mut Lx, sh: &mut Sh, subst: bool) {
    let start = lx.i;
    lx.eat_while(word_byte);
    if lx.i == start {
        lx.bump();
        return;
    }
    let w = lx.text(start);
    if sh.cmd
        && let Some(eq) = w.find('=')
        && eq > 0
        && !w.starts_with(|c: char| c.is_ascii_digit())
        && w[..eq]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        lx.mark(start, start + eq, Kind::Constant);
        lx.mark(start + eq, start + eq + 1, Kind::Operator);
        return;
    }
    if sh.cmd && !subst && sh.parens == 0 && pattern_end(lx) {
        return;
    }
    let expecting_in = sh.expect_in > 0;
    sh.expect_in = sh.expect_in.saturating_sub(1);
    let kind = if sh.next_fn {
        sh.next_fn = false;
        sh.cmd = false;
        Kind::Function
    } else if w == "{" || w == "}" {
        sh.cmd = w == "{";
        Kind::Punctuation
    } else if w == "]]" {
        Kind::Keyword
    } else if w == "!" && sh.cmd {
        Kind::Operator
    } else if sh.cmd && KEYWORDS.contains(&w) {
        sh.cmd = LEAD.contains(&w);
        match w {
            "for" | "select" | "case" => sh.expect_in = 2,
            "function" => sh.next_fn = true,
            _ => {}
        }
        Kind::Keyword
    } else if w == "in" && expecting_in {
        sh.expect_in = 0;
        Kind::Keyword
    } else if sh.cmd {
        sh.cmd = false;
        Kind::Function
    } else if w.bytes().all(|b| b.is_ascii_digit()) {
        Kind::Number
    } else {
        Kind::Plain
    };
    lx.tok(start, kind);
}

/// `$…` at the cursor: `$(…)`, `$((…))`, `${…}`, `$'…'`, `$name`, `$1`,
/// `$?`. Returns false, having moved nowhere, for a lone `$`.
fn dollar(lx: &mut Lx, st: &mut Vec<Mode>, ctx: Ctx) -> bool {
    let start = lx.i;
    match lx.peek_at(1) {
        b'(' if ctx != Ctx::Heredoc => {
            let arith = lx.peek_at(2) == b'(';
            lx.bump_n(if arith { 3 } else { 2 });
            lx.tok(start, Kind::Punctuation);
            push(st, Mode::ShSubst(u16::from(arith)));
        }
        b'{' => {
            lx.bump_n(2);
            let mut depth = 1u32;
            while !lx.eof() {
                match lx.peek() {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            lx.bump();
                            break;
                        }
                    }
                    _ => {}
                }
                lx.bump();
            }
            lx.tok(start, Kind::Constant);
        }
        b'\'' if ctx == Ctx::Code => {
            lx.bump_n(2);
            let closed = string_body(lx, b'\'', false, true, 0);
            lx.tok(start, Kind::String);
            if !closed {
                push(
                    st,
                    Mode::Str {
                        q: b'\'',
                        triple: false,
                        esc: true,
                        hashes: 0,
                    },
                );
            }
        }
        b if b.is_ascii_alphabetic() || b == b'_' => {
            lx.bump();
            lx.eat_while(|b| b.is_ascii_alphanumeric() || b == b'_');
            lx.tok(start, Kind::Constant);
        }
        b if b.is_ascii_digit() || b"@*#?$!-".contains(&b) => {
            lx.bump_n(2);
            lx.tok(start, Kind::Constant);
        }
        _ => return false,
    }
    true
}

/// Inside double quotes: text, escapes, expansions, and the closing quote.
fn double(lx: &mut Lx, st: &mut Vec<Mode>, sh: &mut Sh) {
    let start = lx.i;
    match lx.peek() {
        b'"' => {
            lx.bump();
            lx.tok(start, Kind::String);
            st.pop();
        }
        b'$' if dollar(lx, st, Ctx::Double) => sh.cmd = matches!(st.last(), Some(Mode::ShSubst(_))),
        b'`' => {
            lx.bump();
            lx.tok(start, Kind::Punctuation);
            push(st, Mode::ShBacktick);
            sh.cmd = true;
        }
        _ => {
            lx.bump();
            while !lx.eof() {
                match lx.peek() {
                    b'\\' => lx.bump_n(2),
                    b'"' | b'$' | b'`' => break,
                    _ => lx.bump(),
                }
            }
            lx.tok(start, Kind::String);
        }
    }
}

/// `<<WORD`, `<<-WORD`, `<<'WORD'`: the body starts on the next line.
fn heredoc_start(lx: &mut Lx, sh: &mut Sh) {
    let start = lx.i;
    lx.bump_n(2);
    let tabs = lx.eat(b'-');
    lx.tok(start, Kind::Operator);
    lx.eat_while(|b| b == b' ' || b == b'\t');
    let at = lx.i;
    let (from, to, literal) = match lx.peek() {
        q @ (b'\'' | b'"') => {
            lx.bump();
            let from = lx.i;
            lx.eat_while(|b| b != q);
            let to = lx.i;
            lx.eat(q);
            (from, to, true)
        }
        b'\\' => {
            lx.bump();
            let from = lx.i;
            lx.eat_while(word_byte);
            (from, lx.i, true)
        }
        _ => {
            lx.eat_while(word_byte);
            (at, lx.i, false)
        }
    };
    if to == from {
        return;
    }
    lx.tok(at, Kind::Constant);
    let word = std::str::from_utf8(&lx.s[from..to]).unwrap_or("");
    if sh.heredoc.is_none() {
        sh.heredoc = Some(Mode::Heredoc {
            word: word.into(),
            tabs,
            literal,
        });
    }
}

/// A heredoc body line that expands `$name` and `${…}`.
fn heredoc_line(lx: &mut Lx) {
    let mut none = Vec::new();
    while !lx.eof() {
        let start = lx.i;
        match lx.peek() {
            b'$' if dollar(lx, &mut none, Ctx::Heredoc) => {}
            b'\\' => {
                lx.bump_n(2);
                lx.tok(start, Kind::String);
            }
            _ => {
                lx.bump();
                lx.eat_while(|b| b != b'$' && b != b'\\');
                lx.tok(start, Kind::String);
            }
        }
    }
}
