//! What a content search looks for, and how it finds the matching lines
//! of one file's text.
//!
//! A search matches one line at a time, as if each line were searched on
//! its own without its line ending. Literal text is found with the
//! standard library's substring search and never compiles a regular
//! expression. A regular expression made only of literal characters is
//! searched the same way, after it is checked. Any other regular
//! expression is narrowed first by text that every match must contain,
//! when the pattern shows such text plainly: only the lines that hold it
//! are given to the regular expression. Without such text the regular
//! expression scans the file in blocks of lines.
//!
//! Ignoring case folds ASCII letters only, in both modes, which is what
//! the regular expression engine does.

use std::ops::{ControlFlow, Range};

use regex_lite::{Regex, RegexBuilder};

/// The longest pattern, which bounds the work of compiling one.
pub(super) const PATTERN_BYTES: usize = 4096;
/// The most memory a compiled regular expression may use, which also
/// bounds how long it takes to search each byte.
const REGEX_BYTES: usize = 1 << 20;
/// How much text a scan covers between checks for cancellation.
pub(super) const CHECK_BYTES: usize = 64 << 10;

pub(super) struct Matcher {
    kind: Kind,
    ignore_case: bool,
}

enum Kind {
    /// Text found as written; lowercased in ASCII when case is ignored.
    Literal(String),
    Regex {
        regex: Regex,
        /// Text that every match contains, lowercased in ASCII when case is
        /// ignored, so lines without it are never given to `regex`.
        required: Option<String>,
    },
}

/// One matching line of a text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Line {
    /// The line's number, counting from 1.
    pub(super) number: usize,
    /// Where the line starts in the text.
    pub(super) start: usize,
    /// Where the line ends, before `\n` or `\r\n`.
    pub(super) end: usize,
    /// The first match on the line, in the text.
    pub(super) found: Range<usize>,
}

/// How a scan ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Scan {
    /// Every line was looked at.
    Done,
    /// The caller stopped it.
    Stopped,
    /// `cancelled` said to stop.
    Cancelled,
}

impl Matcher {
    /// A matcher for `pattern`, as literal text or as a regular expression.
    /// Fails with a reason the model can act on.
    pub(super) fn new(pattern: &str, literal: bool, ignore_case: bool) -> Result<Matcher, String> {
        if pattern.is_empty() {
            return Err("the pattern is empty".into());
        }
        if pattern.len() > PATTERN_BYTES {
            return Err(format!(
                "the pattern is {} bytes, and at most {PATTERN_BYTES} are searched for",
                pattern.len()
            ));
        }
        let fold = |text: &str| match ignore_case {
            true => text.to_ascii_lowercase(),
            false => text.to_owned(),
        };
        if literal {
            if pattern.contains(['\n', '\r']) {
                return Err(
                    "the pattern holds a line break, but lines are searched one at a time, so \
                     it cannot match; search for one line of it"
                        .into(),
                );
            }
            return Ok(Matcher {
                kind: Kind::Literal(fold(pattern)),
                ignore_case,
            });
        }
        let regex = RegexBuilder::new(pattern)
            .case_insensitive(ignore_case)
            .multi_line(true)
            .crlf(true)
            .size_limit(REGEX_BYTES)
            .build()
            .map_err(|error| {
                format!(
                    "{pattern} is not a regular expression this search understands: {error}. To \
                     search for the text as written, set literal to true"
                )
            })?;
        let kind = match required(pattern) {
            Some(Required { text, whole: true }) => Kind::Literal(fold(&text)),
            Some(Required { text, .. }) => Kind::Regex {
                regex,
                required: Some(fold(&text)),
            },
            None => Kind::Regex {
                regex,
                required: None,
            },
        };
        Ok(Matcher { kind, ignore_case })
    }

    /// Whether the search runs without a regular expression.
    #[cfg(test)]
    pub(super) fn is_literal(&self) -> bool {
        matches!(self.kind, Kind::Literal(_))
    }

    /// The text that narrows a regular expression's search, if any.
    #[cfg(test)]
    pub(super) fn required(&self) -> Option<&str> {
        match &self.kind {
            Kind::Regex { required, .. } => required.as_deref(),
            Kind::Literal(_) => None,
        }
    }

    /// Calls `each` with every matching line of `text`, in order, until it
    /// breaks. `cancelled` is asked before each search for the next match
    /// and after each [`CHECK_BYTES`] of text a regular expression scans;
    /// once it says yes the scan ends. `folded` is scratch space for a text
    /// whose case is ignored.
    pub(super) fn scan(
        &self,
        text: &str,
        folded: &mut String,
        cancelled: &mut dyn FnMut() -> bool,
        mut each: impl FnMut(Line) -> ControlFlow<()>,
    ) -> Scan {
        let mut lines = Lines::new(text);
        let needle = match &self.kind {
            Kind::Literal(needle) => Some(needle.as_str()),
            Kind::Regex { required, .. } => required.as_deref(),
        };
        let Some(needle) = needle else {
            let Kind::Regex { regex, .. } = &self.kind else {
                unreachable!("a literal has a needle")
            };
            return blocks(regex, &mut lines, cancelled, each);
        };
        let haystack = if self.ignore_case {
            folded.clear();
            folded.push_str(text);
            folded.make_ascii_lowercase();
            folded.as_str()
        } else {
            text
        };
        let mut from = 0;
        loop {
            if cancelled() {
                return Scan::Cancelled;
            }
            let Some(at) = haystack[from..].find(needle).map(|at| from + at) else {
                return Scan::Done;
            };
            let (start, end, next) = lines.around(at);
            let found = match &self.kind {
                Kind::Literal(_) => Some(at..at + needle.len()),
                Kind::Regex { regex, .. } => regex
                    .find(&text[start..end])
                    .map(|found| start + found.start()..start + found.end()),
            };
            if let Some(found) = found {
                let line = Line {
                    number: lines.number(start),
                    start,
                    end,
                    found,
                };
                if each(line).is_break() {
                    return Scan::Stopped;
                }
            }
            match next {
                Some(next) => from = next,
                None => return Scan::Done,
            }
        }
    }
}

/// Scans with a regular expression alone, a block of whole lines at a
/// time, so cancellation is checked between blocks.
fn blocks(
    regex: &Regex,
    lines: &mut Lines<'_>,
    cancelled: &mut dyn FnMut() -> bool,
    mut each: impl FnMut(Line) -> ControlFlow<()>,
) -> Scan {
    let text = lines.text;
    let mut from = 0;
    while from < text.len() {
        if cancelled() {
            return Scan::Cancelled;
        }
        // The block ends before the line ending of the line that reaches
        // past CHECK_BYTES, so anchors see a whole line at its end.
        let reach = (from + CHECK_BYTES).min(text.len());
        let stop = match text.as_bytes()[reach..]
            .iter()
            .position(|&byte| byte == b'\n')
        {
            Some(offset) => reach + offset,
            None => text.len(),
        };
        let block = &text[..stop];
        let mut at = from;
        while at <= stop {
            let Some(found) = regex.find_at(block, at) else {
                break;
            };
            // A match past the final line ending is on no line.
            if found.start() == text.len() && (text.is_empty() || text.ends_with('\n')) {
                return Scan::Done;
            }
            let (start, end, next) = lines.around(found.start());
            let found = if found.end() <= end {
                Some(found.range())
            } else {
                // The match ran past its line, so the line is judged alone.
                regex
                    .find(&text[start..end])
                    .map(|found| start + found.start()..start + found.end())
            };
            if let Some(found) = found {
                let line = Line {
                    number: lines.number(start),
                    start,
                    end,
                    found,
                };
                if each(line).is_break() {
                    return Scan::Stopped;
                }
            }
            match next {
                Some(next) => at = next,
                None => return Scan::Done,
            }
        }
        from = stop + 1;
    }
    Scan::Done
}

/// Finds the lines around positions in a text, in increasing order, and
/// counts line numbers as it goes.
struct Lines<'t> {
    text: &'t str,
    /// The line number at `counted`.
    number: usize,
    counted: usize,
}

impl<'t> Lines<'t> {
    fn new(text: &'t str) -> Lines<'t> {
        Lines {
            text,
            number: 1,
            counted: 0,
        }
    }

    /// The start and end of the line holding `at`, without its ending,
    /// and where the next line starts, if one does.
    fn around(&self, at: usize) -> (usize, usize, Option<usize>) {
        let bytes = self.text.as_bytes();
        let start = bytes[..at]
            .iter()
            .rposition(|&byte| byte == b'\n')
            .map_or(0, |newline| newline + 1);
        let (end, next) = match bytes[at..].iter().position(|&byte| byte == b'\n') {
            Some(offset) => (at + offset, Some(at + offset + 1)),
            None => (bytes.len(), None),
        };
        let end = if end > start && bytes[end - 1] == b'\r' {
            end - 1
        } else {
            end
        };
        (start, end, next.filter(|&next| next < bytes.len()))
    }

    /// The number of the line that starts at `start`, which is not before
    /// the last line numbered.
    fn number(&mut self, start: usize) -> usize {
        self.number += newlines(&self.text.as_bytes()[self.counted..start]);
        self.counted = start;
        self.number
    }
}

pub(super) fn newlines(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&byte| byte == b'\n').count()
}

/// Text that every match of a regular expression contains.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Required {
    pub(super) text: String,
    /// Whether the pattern is this text and nothing else, so finding the
    /// text is finding a match.
    pub(super) whole: bool,
}

/// The longest run of literal characters that every match of `pattern`
/// contains, read conservatively: only characters outside groups and
/// classes count, a quantifier that allows zero drops the character before
/// it, and a pattern with alternation or inline flags has none, since
/// either can make any character optional or change what it matches.
pub(super) fn required(pattern: &str) -> Option<Required> {
    if pattern.contains('|') || pattern.contains("(?") {
        return None;
    }
    let chars: Vec<char> = pattern.chars().collect();
    let mut best = String::new();
    let mut run = String::new();
    let mut runs = 0;
    let mut syntax = false;
    let mut depth = 0usize;
    let mut end = |run: &mut String, runs: &mut usize| {
        if !run.is_empty() {
            *runs += 1;
            if run.len() > best.len() {
                best = std::mem::take(run);
            }
            run.clear();
        }
    };
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        at += 1;
        match c {
            '\\' => {
                let &next = chars.get(at)?;
                at += 1;
                if next.is_ascii_punctuation() && !matches!(next, '<' | '>') {
                    if depth == 0 {
                        run.push(next);
                    }
                    continue;
                }
                syntax = true;
                end(&mut run, &mut runs);
                // Skip what belongs to the escape: `\x41`, `\u{263A}`,
                // `\pL`, `\b{start}` and the like.
                let width = match next {
                    'x' => 2,
                    'u' => 4,
                    'U' => 8,
                    'p' | 'P' => 1,
                    _ => 0,
                };
                if chars.get(at) == Some(&'{') {
                    at += chars[at..].iter().position(|&c| c == '}')? + 1;
                } else {
                    at += width;
                }
            }
            '[' => {
                syntax = true;
                end(&mut run, &mut runs);
                at = class_end(&chars, at)?;
            }
            '(' => {
                syntax = true;
                end(&mut run, &mut runs);
                depth += 1;
            }
            ')' => {
                syntax = true;
                end(&mut run, &mut runs);
                depth = depth.checked_sub(1)?;
            }
            // A line break never matches within a line.
            '.' | '^' | '$' | '\n' | '\r' => {
                syntax = true;
                end(&mut run, &mut runs);
            }
            '?' | '*' => {
                syntax = true;
                run.pop();
                end(&mut run, &mut runs);
            }
            '+' => {
                syntax = true;
                end(&mut run, &mut runs);
            }
            '{' => {
                syntax = true;
                let close = chars[at..].iter().position(|&c| c == '}')?;
                let least: String = chars[at..at + close]
                    .iter()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if least.parse::<u32>().is_ok_and(|least| least > 0) {
                    end(&mut run, &mut runs);
                } else {
                    run.pop();
                    end(&mut run, &mut runs);
                }
                at += close + 1;
            }
            c => {
                if depth == 0 {
                    run.push(c);
                }
            }
        }
    }
    end(&mut run, &mut runs);
    if best.is_empty() {
        return None;
    }
    Some(Required {
        whole: !syntax && runs == 1,
        text: best,
    })
}

/// Where a bracketed class that opened just before `at` ends, after its
/// closing `]`. Classes nest, and a `]` first in a class is literal.
fn class_end(chars: &[char], mut at: usize) -> Option<usize> {
    let mut depth = 1;
    if chars.get(at) == Some(&'^') {
        at += 1;
    }
    if chars.get(at) == Some(&']') {
        at += 1;
    }
    while at < chars.len() {
        match chars[at] {
            '\\' => at += 2,
            '[' => {
                depth += 1;
                at += 1;
                if chars.get(at) == Some(&'^') {
                    at += 1;
                }
                if chars.get(at) == Some(&']') {
                    at += 1;
                }
            }
            ']' => {
                depth -= 1;
                at += 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => at += 1,
        }
    }
    None
}
