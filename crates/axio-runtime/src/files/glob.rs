//! Glob patterns, as file search and ignore files use them.
//!
//! A pattern is split into folder segments at each `/`. A segment that is
//! only `**` matches any number of folders: zero or more when another
//! segment follows, one or more at the end. Within a segment, `*` matches
//! any run of characters, `?` one character and `[...]` one character
//! from a set of characters, ranges such as `a-z` and classes such as
//! `[:digit:]`, negated by a leading `!` or `^`; `\` makes the next
//! character literal. Other runs of stars act as one `*`. These are Git's
//! rules for ignore files. Search patterns also take `{a,b}` alternatives,
//! which ignore files read as literal text.
//!
//! Names are matched as bytes. `?` and a set take one UTF-8 character, or
//! one byte of a name that is not valid UTF-8. Git takes one byte, which
//! differs only for non-ASCII names. Matching is case sensitive.

use std::fmt;

/// The longest pattern, which bounds the work of reading one.
pub(crate) const PATTERN_BYTES: usize = 4096;
/// The most alternatives `{a,b}` may expand to.
const ALTERNATIVES: usize = 64;
/// The most folder segments a pattern may have, so its matching state fits
/// in one word.
const SEGMENTS: usize = 127;

/// A compiled pattern.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Glob {
    alternatives: Vec<Vec<Segment>>,
}

/// Why a pattern cannot be used.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Invalid(String);

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Segment {
    /// `**`: any number of folders.
    Folders,
    Name(Vec<Token>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Token {
    Star,
    One,
    Set { negated: bool, items: Vec<Item> },
    Byte(u8),
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Item {
    Char(char),
    Range(char, char),
    Class(Class),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Class {
    Alnum,
    Alpha,
    Blank,
    Cntrl,
    Digit,
    Graph,
    Lower,
    Print,
    Punct,
    Space,
    Upper,
    Xdigit,
}

impl Glob {
    /// A search pattern, with `{a,b}` alternatives.
    pub(crate) fn search(pattern: &str) -> Result<Glob, Invalid> {
        check_length(pattern)?;
        let alternatives = expand(pattern)?
            .iter()
            .map(|alternative| segments(alternative))
            .collect::<Result<_, _>>()?;
        Ok(Glob { alternatives })
    }

    /// A pattern from an ignore file, already stripped of its `!`, its
    /// leading and trailing `/` and its trailing spaces. Braces are
    /// literal.
    pub(crate) fn ignore(pattern: &str) -> Result<Glob, Invalid> {
        check_length(pattern)?;
        Ok(Glob {
            alternatives: vec![segments(pattern)?],
        })
    }

    /// Whether the pattern matches a whole path, given as its segments.
    pub(crate) fn matches<'a>(&self, parts: impl Iterator<Item = &'a [u8]> + Clone) -> bool {
        self.alternatives.iter().any(|segments| {
            let end = segments.len();
            run(segments, parts.clone()) & (1 << end) != 0
        })
    }

    /// Whether a path inside a folder with these segments could match,
    /// so a walk can skip folders that cannot hold a match.
    pub(crate) fn may_hold<'a>(&self, parts: impl Iterator<Item = &'a [u8]> + Clone) -> bool {
        self.alternatives.iter().any(|segments| {
            let end = segments.len();
            run(segments, parts.clone()) & ((1 << end) - 1) != 0
        })
    }

    /// Whether the pattern is a plain name with no folders, such as
    /// `*.rs`, which matches only directly inside the searched folder.
    pub(crate) fn is_name(&self) -> bool {
        self.alternatives
            .iter()
            .all(|segments| matches!(segments[..], [Segment::Name(_)]))
    }
}

/// The states a matcher is in after `parts`: bit `i` means the segments
/// before `i` matched, and bit `segments.len()` that all did.
fn run<'a>(segments: &[Segment], parts: impl Iterator<Item = &'a [u8]>) -> u128 {
    let end = segments.len();
    let mut states = close(segments, 1);
    for part in parts {
        let mut next = 0u128;
        for (index, segment) in segments.iter().enumerate() {
            if states & (1 << index) == 0 {
                continue;
            }
            match segment {
                Segment::Folders => {
                    next |= 1 << index;
                    if index + 1 == end {
                        next |= 1 << end;
                    }
                }
                Segment::Name(tokens) => {
                    if name(tokens, part) {
                        next |= 1 << (index + 1);
                    }
                }
            }
        }
        if next == 0 {
            return 0;
        }
        states = close(segments, next);
    }
    states
}

/// Adds the states reached by letting `**` match no folders. A trailing
/// `**` must match at least one.
fn close(segments: &[Segment], mut states: u128) -> u128 {
    for (index, segment) in segments.iter().enumerate() {
        if states & (1 << index) != 0 && *segment == Segment::Folders && index + 1 < segments.len()
        {
            states |= 1 << (index + 1);
        }
    }
    states
}

/// Whether one name matches one segment's tokens. A star remembers where
/// it started, and a mismatch retries from there one character later.
fn name(tokens: &[Token], text: &[u8]) -> bool {
    let (mut token, mut at) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    loop {
        match tokens.get(token) {
            Some(Token::Star) => {
                star = Some((token + 1, at));
                token += 1;
                continue;
            }
            Some(next) => {
                if let Some(width) = next.width(&text[at..]) {
                    token += 1;
                    at += width;
                    continue;
                }
            }
            None if at == text.len() => return true,
            None => {}
        }
        match star {
            Some((resume, from)) if from < text.len() => {
                let from = from + width(&text[from..]);
                star = Some((resume, from));
                token = resume;
                at = from;
            }
            _ => return false,
        }
    }
}

impl Token {
    /// How many bytes of `text` the token matches, if it matches its start.
    fn width(&self, text: &[u8]) -> Option<usize> {
        let first = *text.first()?;
        match self {
            Token::Byte(byte) => (first == *byte).then_some(1),
            Token::One => Some(width(text)),
            Token::Set { negated, items } => {
                let hit = decode(text).is_some_and(|c| items.iter().any(|item| item.holds(c)));
                (hit != *negated).then(|| width(text))
            }
            Token::Star => None,
        }
    }
}

impl Item {
    fn holds(&self, c: char) -> bool {
        match *self {
            Item::Char(item) => c == item,
            Item::Range(low, high) => low <= c && c <= high,
            Item::Class(class) => c.is_ascii() && class.holds(c),
        }
    }
}

impl Class {
    fn named(name: &str) -> Option<Class> {
        Some(match name {
            "alnum" => Class::Alnum,
            "alpha" => Class::Alpha,
            "blank" => Class::Blank,
            "cntrl" => Class::Cntrl,
            "digit" => Class::Digit,
            "graph" => Class::Graph,
            "lower" => Class::Lower,
            "print" => Class::Print,
            "punct" => Class::Punct,
            "space" => Class::Space,
            "upper" => Class::Upper,
            "xdigit" => Class::Xdigit,
            _ => return None,
        })
    }

    fn holds(self, c: char) -> bool {
        match self {
            Class::Alnum => c.is_ascii_alphanumeric(),
            Class::Alpha => c.is_ascii_alphabetic(),
            Class::Blank => c == ' ' || c == '\t',
            Class::Cntrl => c.is_ascii_control(),
            Class::Digit => c.is_ascii_digit(),
            Class::Graph => c.is_ascii_graphic(),
            Class::Lower => c.is_ascii_lowercase(),
            Class::Print => c.is_ascii_graphic() || c == ' ',
            Class::Punct => c.is_ascii_punctuation(),
            Class::Space => c.is_ascii_whitespace() || c == '\x0b',
            Class::Upper => c.is_ascii_uppercase(),
            Class::Xdigit => c.is_ascii_hexdigit(),
        }
    }
}

/// The character at the start of `text`, if it is valid UTF-8.
fn decode(text: &[u8]) -> Option<char> {
    let width = width(text);
    std::str::from_utf8(&text[..width]).ok()?.chars().next()
}

/// The length of the UTF-8 character at the start of `text`, or 1 for a
/// byte that does not start one.
fn width(text: &[u8]) -> usize {
    let width = match text.first() {
        Some(0xc0..=0xdf) => 2,
        Some(0xe0..=0xef) => 3,
        Some(0xf0..=0xf7) => 4,
        _ => 1,
    };
    match text.get(..width).map(std::str::from_utf8) {
        Some(Ok(_)) => width,
        _ => 1,
    }
}

fn invalid(message: impl Into<String>) -> Invalid {
    Invalid(message.into())
}

fn check_length(pattern: &str) -> Result<(), Invalid> {
    if pattern.len() > PATTERN_BYTES {
        return Err(invalid(format!(
            "the pattern is longer than {PATTERN_BYTES} bytes"
        )));
    }
    Ok(())
}

/// Splits a pattern into segments at each `/` outside brackets.
fn segments(pattern: &str) -> Result<Vec<Segment>, Invalid> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut segments: Vec<Segment> = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while at <= chars.len() {
        match chars.get(at) {
            Some('\\') => at = (at + 2).min(chars.len()),
            Some('[') => at = bracket_end(&chars, at).map_or(at + 1, |end| end + 1),
            Some('/') | None => {
                let text: String = chars[start..at.min(chars.len())].iter().collect();
                let segment = if text.len() >= 2 && text.chars().all(|c| c == '*') {
                    Segment::Folders
                } else {
                    Segment::Name(tokens(&text)?)
                };
                // `**/**` is the same as `**`.
                if !(segment == Segment::Folders && segments.last() == Some(&Segment::Folders)) {
                    segments.push(segment);
                }
                start = at + 1;
                at += 1;
            }
            Some(_) => at += 1,
        }
    }
    if segments.len() > SEGMENTS {
        return Err(invalid(format!(
            "the pattern has more than {SEGMENTS} folder levels"
        )));
    }
    Ok(segments)
}

/// The index of the `]` that closes the bracket opened at `open`, read as
/// a set would read it: a `]` straight after `[`, `[!` or `[^` belongs to
/// the set, `\` escapes and `[:name:]` is a class.
fn bracket_end(chars: &[char], open: usize) -> Option<usize> {
    let mut at = open + 1;
    if matches!(chars.get(at), Some('!' | '^')) {
        at += 1;
    }
    let mut first = true;
    loop {
        match chars.get(at)? {
            ']' if !first => return Some(at),
            '\\' => at += 2,
            '[' if chars.get(at + 1) == Some(&':') => at = class_end(chars, at).unwrap_or(at) + 1,
            _ => at += 1,
        }
        first = false;
    }
}

/// The index of the `]` that ends a class `[:name:]` starting at `open`,
/// or `None` when the next `]` does not follow a `:`, so the `[` is
/// literal.
fn class_end(chars: &[char], open: usize) -> Option<usize> {
    let close = (open + 2..chars.len()).find(|&at| chars[at] == ']')?;
    (close >= open + 3 && chars[close - 1] == ':').then_some(close)
}

fn tokens(segment: &str) -> Result<Vec<Token>, Invalid> {
    let chars: Vec<char> = segment.chars().collect();
    let mut tokens = Vec::new();
    let mut at = 0;
    while let Some(&c) = chars.get(at) {
        at += 1;
        match c {
            '*' => {
                if tokens.last() != Some(&Token::Star) {
                    tokens.push(Token::Star);
                }
            }
            '?' => tokens.push(Token::One),
            '[' => {
                let (token, end) = set(&chars, at)?;
                tokens.push(token);
                at = end;
            }
            '\\' => {
                let Some(&escaped) = chars.get(at) else {
                    return Err(invalid("the pattern ends with an unpaired \\"));
                };
                at += 1;
                literal(&mut tokens, escaped);
            }
            c => literal(&mut tokens, c),
        }
    }
    Ok(tokens)
}

fn literal(tokens: &mut Vec<Token>, c: char) {
    tokens.extend(c.encode_utf8(&mut [0; 4]).bytes().map(Token::Byte));
}

/// Reads a set whose `[` is just before `at`, returning it and the index
/// after its `]`.
fn set(chars: &[char], mut at: usize) -> Result<(Token, usize), Invalid> {
    let unclosed = || invalid("a [ has no closing ]");
    let negated = matches!(chars.get(at), Some('!' | '^'));
    if negated {
        at += 1;
    }
    let mut items = Vec::new();
    let mut previous: Option<char> = None;
    let mut first = true;
    loop {
        let mut c = *chars.get(at).ok_or_else(unclosed)?;
        at += 1;
        if c == ']' && !first {
            break;
        }
        first = false;
        if c == '['
            && chars.get(at) == Some(&':')
            && let Some(close) = class_end(chars, at - 1)
        {
            let name: String = chars[at + 1..close - 1].iter().collect();
            let class = Class::named(&name)
                .ok_or_else(|| invalid(format!("[:{name}:] is not a character class")))?;
            items.push(Item::Class(class));
            previous = None;
            at = close + 1;
            continue;
        }
        if c == '-'
            && let Some(low) = previous
            && let Some(&next) = chars.get(at)
            && next != ']'
        {
            at += 1;
            let mut high = next;
            if high == '\\' {
                high = *chars.get(at).ok_or_else(unclosed)?;
                at += 1;
            }
            items.push(Item::Range(low, high));
            previous = None;
            continue;
        }
        if c == '\\' {
            c = *chars.get(at).ok_or_else(unclosed)?;
            at += 1;
        }
        items.push(Item::Char(c));
        previous = Some(c);
    }
    Ok((Token::Set { negated, items }, at))
}

/// Expands `{a,b}` alternatives, nested or in sequence, outside brackets
/// and escapes.
fn expand(pattern: &str) -> Result<Vec<String>, Invalid> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut at = 0;
    let open = loop {
        match chars.get(at) {
            None => return Ok(vec![pattern.to_owned()]),
            Some('\\') => at += 2,
            Some('[') => at = bracket_end(&chars, at).map_or(at + 1, |end| end + 1),
            Some('{') => break at,
            Some(_) => at += 1,
        }
    };
    let mut depth = 0;
    let mut commas = Vec::new();
    let mut at = open + 1;
    let close = loop {
        match chars.get(at) {
            None => return Err(invalid("a { has no closing }")),
            Some('\\') => at += 2,
            Some('[') => at = bracket_end(&chars, at).map_or(at + 1, |end| end + 1),
            Some('{') => {
                depth += 1;
                at += 1;
            }
            Some('}') if depth == 0 => break at,
            Some('}') => {
                depth -= 1;
                at += 1;
            }
            Some(',') if depth == 0 => {
                commas.push(at);
                at += 1;
            }
            Some(_) => at += 1,
        }
    };
    let text = |range: std::ops::Range<usize>| chars[range].iter().collect::<String>();
    let head = text(0..open);
    let tail = text(close + 1..chars.len());
    let mut bounds = vec![open];
    bounds.extend(&commas);
    bounds.push(close);
    let mut expanded = Vec::new();
    for pair in bounds.windows(2) {
        let choice = text(pair[0] + 1..pair[1]);
        for alternative in expand(&format!("{head}{choice}{tail}"))? {
            if expanded.len() == ALTERNATIVES {
                return Err(invalid(format!(
                    "the braces expand to more than {ALTERNATIVES} patterns"
                )));
            }
            expanded.push(alternative);
        }
    }
    Ok(expanded)
}

#[cfg(test)]
mod tests;
