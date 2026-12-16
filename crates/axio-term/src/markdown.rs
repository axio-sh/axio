//! Markdown in assistant text, rendered a line at a time as it streams.
//!
//! [`Markdown`] reads finished source lines and turns them into
//! [`Item`]s that no later line can change: paragraphs, headings, list
//! items, quotes, code lines, rules and tables. It holds back only what
//! the next line decides: a line that may head a table, and a table's
//! rows until it ends, so its columns can be measured. A table longer
//! than [`TABLE_ROWS`] keeps the widths of its first rows and lets the
//! rest through one at a time, so memory stays bounded.
//!
//! [`lay_out`] then fits an item to the window. Prose wraps between
//! words, at no more than [`MEASURE`] columns, and list items and quotes keep their marks to the left of every
//! row. Tables shrink their widest columns and wrap cells within them.
//! In scrollback a code line stays one logical line, so copying it keeps
//! it whole. The text has already been made terminal-safe, and a link
//! always shows its target, never only its label.

mod highlight;
use crate::style::{Style, theme};
use crate::text::{Pool, Row, Span, width, wrap};

#[cfg(test)]
mod tests;

/// Rows a table holds back before its widths are fixed.
pub(crate) const TABLE_ROWS: usize = 64;

/// Lines longer than this are shown without inline styles.
const INLINE_LIMIT: usize = 16 * 1024;

/// How deeply emphasis and links may nest.
const DEPTH: usize = 8;

/// The widest row of prose, marks included, so a wide window keeps lines
/// short enough to read. Code, rules and tables still use the window.
pub(crate) const MEASURE: usize = 100;

/// Columns between two table cells: ` │ `.
const GAP: usize = 3;
/// Keep short columns whole and give longer ones enough room for a short word.
const MIN_COLUMN: usize = 5;
const LABEL_BYTES: usize = 64;

/// Text and the style it is shown in.
pub(crate) type Piece = (String, Style);

/// How rendered Markdown is fitted to the window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Fit {
    /// The live region: every row fits the width.
    Live(usize),
    /// Scrollback: prose wraps at words and tables fit the width, while
    /// code lines stay whole for the terminal to wrap.
    Scrollback(usize),
    /// Plain mode: nothing wraps and tables take their natural widths.
    Plain,
}

/// One rendered piece of the answer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Item {
    /// Text wrapped between words. `lead` starts the first row and `hang`
    /// every later one; both are as wide.
    Prose {
        lead: Vec<Piece>,
        hang: Vec<Piece>,
        text: Vec<Piece>,
    },
    /// A line of a code block, or one of its fences.
    Code(Vec<Piece>),
    Rule,
    Table(Table),
}

/// Rows of a table with the widths they are laid out by.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Table {
    aligns: Vec<Align>,
    columns: Vec<Column>,
    header: Option<Vec<Vec<Piece>>>,
    labels: std::sync::Arc<[String]>,
    rows: Vec<Vec<Vec<Piece>>>,
}

/// What a column's cells need, in cells.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Column {
    /// The widest cell on one row.
    natural: usize,
    /// The widest word, below which a cell would break inside a word.
    word: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Align {
    Left,
    Centre,
    Right,
}

/// What the lines read so far leave open.
#[derive(Clone, Debug, Default)]
pub(crate) struct Markdown {
    fence: Option<Fence>,
    /// A line that heads a table if the next line is a delimiter row.
    held: Option<String>,
    table: Option<Building>,
}

#[derive(Clone, Copy, Debug)]
struct Fence {
    language: highlight::Language,
    marker: u8,
    len: usize,
    indent: usize,
}

#[derive(Clone, Debug)]
struct Building {
    table: Table,
    /// Whether the first rows went out and the widths are fixed.
    fixed: bool,
}

impl Markdown {
    pub(crate) fn new() -> Markdown {
        Markdown::default()
    }

    /// Reads one finished line, without its line feed, and adds what it
    /// completes to `out`.
    pub(crate) fn line(&mut self, line: &str, out: &mut Vec<Item>) {
        if let Some(fence) = self.fence {
            if closes(fence, line) {
                out.push(Item::Code(vec![(line.trim().to_owned(), theme::MARK)]));
                self.fence = None;
            } else {
                let spaces = line.len() - line.trim_start_matches(' ').len();
                let code = &line[spaces.min(fence.indent)..];
                out.push(Item::Code(fence.language.line(code)));
            }
            return;
        }
        if let Some(building) = &mut self.table {
            if line.contains('|') && !line.trim().is_empty() {
                building.add(line, out);
                return;
            }
            self.end_table(out);
        }
        if let Some(held) = self.held.take() {
            let header = cells(&held);
            if let Some(aligns) = delimiter(line).filter(|aligns| aligns.len() == header.len()) {
                let header = row(&header, aligns.len(), theme::TABLE_HEADER);
                let mut columns = vec![
                    Column {
                        natural: 1,
                        word: 1
                    };
                    aligns.len()
                ];
                widen(&mut columns, &header);
                // Later streamed rows share bounded labels for narrow layouts.
                let labels = header
                    .iter()
                    .enumerate()
                    .map(|(i, cell)| {
                        let name: String = cell.iter().map(|(s, _)| s.as_str()).collect();
                        if name.is_empty() || name.len() > LABEL_BYTES {
                            format!("#{}", i + 1)
                        } else {
                            name
                        }
                    })
                    .collect();
                let table = Table {
                    labels,
                    aligns,
                    columns,
                    header: Some(header),
                    rows: Vec::new(),
                };
                self.table = Some(Building {
                    table,
                    fixed: false,
                });
                return;
            }
            block(&held, out);
        }
        if let Some(fence) = opens(line) {
            out.push(Item::Code(vec![(line.trim().to_owned(), theme::MARK)]));
            self.fence = Some(fence);
        } else if line.contains('|') && !line.trim().is_empty() {
            self.held = Some(line.to_owned());
        } else {
            block(line, out);
        }
    }

    /// Ends the text: adds whatever was held back.
    pub(crate) fn finish(&mut self, out: &mut Vec<Item>) {
        if let Some(held) = self.held.take() {
            block(&held, out);
        }
        self.end_table(out);
        self.fence = None;
    }

    /// What the text would show if `rest`, the lines not yet read with
    /// the last perhaps unfinished, ended it now.
    pub(crate) fn preview(&self, rest: &str, out: &mut Vec<Item>) {
        let mut copy = self.clone();
        if !rest.is_empty() {
            let lines = rest.strip_suffix('\n').unwrap_or(rest);
            for line in lines.split('\n') {
                copy.line(line, out);
            }
        }
        copy.finish(out);
    }

    fn end_table(&mut self, out: &mut Vec<Item>) {
        if let Some(building) = self.table.take()
            && !building.fixed
        {
            out.push(Item::Table(building.table));
        }
    }
}

impl Building {
    fn add(&mut self, line: &str, out: &mut Vec<Item>) {
        let row = row(&cells(line), self.table.aligns.len(), theme::TEXT);
        if self.fixed {
            out.push(Item::Table(Table {
                aligns: self.table.aligns.clone(),
                columns: self.table.columns.clone(),
                labels: self.table.labels.clone(),
                header: None,
                rows: vec![row],
            }));
            return;
        }
        widen(&mut self.table.columns, &row);
        self.table.rows.push(row);
        if self.table.rows.len() == TABLE_ROWS {
            // A later row may need two cells for a single grapheme.
            for column in &mut self.table.columns {
                column.natural = column.natural.max(2);
                column.word = column.word.max(2);
            }
            let table = Table {
                aligns: self.table.aligns.clone(),
                columns: self.table.columns.clone(),
                header: self.table.header.take(),
                labels: self.table.labels.clone(),
                rows: std::mem::take(&mut self.table.rows),
            };
            out.push(Item::Table(table));
            self.fixed = true;
        }
    }
}

/// Renders a table row's cells: `count` of them, empty where missing.
fn row(cells: &[&str], count: usize, style: Style) -> Vec<Vec<Piece>> {
    (0..count)
        .map(|index| {
            let mut pieces = Vec::new();
            inline(cells.get(index).copied().unwrap_or(""), style, &mut pieces);
            pieces
        })
        .collect()
}

/// Widens columns to fit a row.
fn widen(columns: &mut [Column], row: &[Vec<Piece>]) {
    for (column, cell) in columns.iter_mut().zip(row) {
        column.natural = column.natural.max(pieces_width(cell));
        let text: String = cell.iter().map(|(text, _)| text.as_str()).collect();
        let word = text.split_whitespace().map(width).max().unwrap_or(0);
        column.word = column.word.max(word);
    }
}

/// Renders a line outside code and tables.
fn block(line: &str, out: &mut Vec<Item>) {
    let mut rest = line;
    let mut depth = 0;
    while let Some(after) = within_three(rest).strip_prefix('>') {
        rest = after.strip_prefix(' ').unwrap_or(after);
        depth += 1;
    }
    let quote: Vec<Piece> = match depth {
        0 => Vec::new(),
        _ => vec![("│ ".repeat(depth), theme::MARK)],
    };
    if is_rule(rest) {
        out.push(match depth {
            0 => Item::Rule,
            _ => prose(quote.clone(), quote, piece("───", theme::MARK)),
        });
        return;
    }
    if let Some((level, title)) = heading(rest) {
        let style = if level == 1 {
            theme::TITLE
        } else {
            theme::HEADING
        };
        let mut text = Vec::new();
        inline(title, style, &mut text);
        out.push(prose(quote.clone(), quote, text));
        return;
    }
    if let Some((indent, marker, body)) = list_item(rest) {
        let mark = format!("{}{marker} ", " ".repeat(indent));
        let mut lead = quote.clone();
        let mut hang = quote;
        hang.push((" ".repeat(width(&mark)), theme::TEXT));
        lead.push((mark, theme::MARK));
        let mut text = Vec::new();
        let body = match task(body) {
            Some((done, body)) => {
                let check = if done { "[✓] " } else { "[ ] " };
                text.push((check.to_owned(), theme::MARK));
                body
            }
            None => body,
        };
        inline(body, theme::TEXT, &mut text);
        out.push(prose(lead, hang, text));
        return;
    }
    let body = rest.trim_start_matches(' ');
    let mut lead = quote;
    let indent = rest.len() - body.len();
    if indent > 0 {
        lead.push((" ".repeat(indent), theme::TEXT));
    }
    let mut text = Vec::new();
    inline(body, theme::TEXT, &mut text);
    out.push(prose(lead.clone(), lead, text));
}

fn prose(lead: Vec<Piece>, hang: Vec<Piece>, text: Vec<Piece>) -> Item {
    Item::Prose { lead, hang, text }
}

fn piece(text: &str, style: Style) -> Vec<Piece> {
    if text.is_empty() {
        Vec::new()
    } else {
        vec![(text.to_owned(), style)]
    }
}

/// The line without up to three leading spaces, or the whole line when
/// more are there.
fn within_three(line: &str) -> &str {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() <= 3 {
        trimmed
    } else {
        line
    }
}

fn is_rule(line: &str) -> bool {
    let line = within_three(line);
    let Some(mark) = line.chars().next().filter(|c| matches!(c, '-' | '*' | '_')) else {
        return false;
    };
    line.chars().all(|c| c == mark || c == ' ' || c == '\t')
        && line.chars().filter(|&c| c == mark).count() >= 3
}

/// A heading's level and text, without its closing marks.
fn heading(line: &str) -> Option<(usize, &str)> {
    let line = within_three(line);
    let level = line.bytes().take_while(|&b| b == b'#').count();
    let rest = &line[level..];
    if !(1..=6).contains(&level) || !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
        return None;
    }
    let title = rest.trim();
    let open = title.trim_end_matches('#');
    let title = if open.is_empty() || open.ends_with([' ', '\t']) {
        open.trim_end()
    } else {
        title
    };
    Some((level, title))
}

/// A list item's indent, the mark it shows and its text.
fn list_item(line: &str) -> Option<(usize, String, &str)> {
    let body = line.trim_start_matches(' ');
    let indent = line.len() - body.len();
    let marker = if body.starts_with(['-', '*', '+']) {
        1
    } else {
        let digits = body.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=9).contains(&digits) || !body[digits..].starts_with(['.', ')']) {
            return None;
        }
        digits + 1
    };
    let text = body[marker..].strip_prefix(' ')?;
    let mark = match marker {
        1 => "•".to_owned(),
        _ => body[..marker].to_owned(),
    };
    Some((indent, mark, text.trim_start_matches(' ')))
}

fn task(text: &str) -> Option<(bool, &str)> {
    let rest = text.strip_prefix('[')?;
    let done = match rest.as_bytes().first()? {
        b' ' => false,
        b'x' | b'X' => true,
        _ => return None,
    };
    let after = rest[1..].strip_prefix("] ")?;
    Some((done, after))
}

/// A fence that opens a code block. Any indent is allowed, since replies
/// often indent code under a list item, and the block's lines lose as
/// much of theirs.
fn opens(line: &str) -> Option<Fence> {
    let body = line.trim_start_matches(' ');
    let indent = line.len() - body.len();
    let marker = *body
        .as_bytes()
        .first()
        .filter(|b| matches!(b, b'`' | b'~'))?;
    let len = body.bytes().take_while(|&b| b == marker).count();
    if len < 3 || (marker == b'`' && body[len..].contains('`')) {
        return None;
    }
    Some(Fence {
        language: highlight::Language::parse(&body[len..]),
        marker,
        len,
        indent,
    })
}

fn closes(fence: Fence, line: &str) -> bool {
    let body = line.trim_start_matches(' ');
    let len = body.bytes().take_while(|&b| b == fence.marker).count();
    len >= fence.len && body[len..].trim().is_empty()
}

/// A table row's cells, split at pipes that are not escaped.
fn cells(line: &str) -> Vec<&str> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let mut cells = Vec::new();
    let mut start = 0;
    let mut escaped = false;
    for (index, byte) in line.bytes().enumerate() {
        match byte {
            b'\\' if !escaped => {
                escaped = true;
                continue;
            }
            b'|' if !escaped => {
                cells.push(line[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
        escaped = false;
    }
    let last = line[start..].trim();
    if !last.is_empty() || start == 0 {
        cells.push(last);
    }
    cells
}

/// The alignments of a table's delimiter row, such as `| --- | :-: |`.
fn delimiter(line: &str) -> Option<Vec<Align>> {
    if !line.contains('|') {
        return None;
    }
    cells(line)
        .into_iter()
        .map(|cell| {
            let left = cell.starts_with(':');
            let right = cell.ends_with(':') && cell.len() > 1;
            let dashes = cell.trim_start_matches(':').trim_end_matches(':');
            if dashes.is_empty() || !dashes.bytes().all(|b| b == b'-') {
                return None;
            }
            Some(match (left, right) {
                (true, true) => Align::Centre,
                (false, true) => Align::Right,
                _ => Align::Left,
            })
        })
        .collect()
}

// ---- Inline styles ----------------------------------------------------------

/// Renders emphasis, code spans, links and escapes in one line of text.
pub(crate) fn inline(text: &str, style: Style, out: &mut Vec<Piece>) {
    let marked = text
        .bytes()
        .any(|b| matches!(b, b'\\' | b'`' | b'[' | b'<' | b'*' | b'_' | b'~'));
    if !marked || text.len() > INLINE_LIMIT {
        push(out, text, style);
    } else {
        spans(text, style, 0, out);
    }
}

fn push(out: &mut Vec<Piece>, text: &str, style: Style) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some((last, last_style)) if *last_style == style => last.push_str(text),
        _ => out.push((text.to_owned(), style)),
    }
}

/// The kinds of emphasis run: `*`, `**`, `***`, `_`, `__`, `___`, `~~`.
const KINDS: usize = 7;

fn kind(marker: u8, run: usize) -> Option<usize> {
    match (marker, run) {
        (b'*', 1..=3) => Some(run - 1),
        (b'_', 1..=3) => Some(run + 2),
        (b'~', 2) => Some(6),
        _ => None,
    }
}

fn emphasis(marker: u8, run: usize, style: Style) -> Style {
    match (marker, run) {
        (b'~', _) => style.strike(),
        (_, 1) => style.italic(),
        (_, 2) => style.bold(),
        _ => style.bold().italic(),
    }
}

fn spans(text: &str, style: Style, depth: usize, out: &mut Vec<Piece>) {
    let bytes = text.as_bytes();
    if depth >= DEPTH {
        push(out, text, style);
        return;
    }
    // Which bracket closes which, found on the first possible link.
    let mut pairs: Option<(Vec<usize>, Vec<usize>)> = None;
    // A delimiter that found no closer: none after it will either, so each
    // kind is searched for to the end at most once.
    let mut failed = [false; KINDS];
    let mut ticks_failed: Vec<usize> = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' if bytes.get(at + 1).is_some_and(u8::is_ascii_punctuation) => {
                push(out, &text[start..at], style);
                start = at + 1;
                at += 2;
            }
            b'`' => {
                let run = run(bytes, at, b'`');
                if !ticks_failed.contains(&run) {
                    match closing_ticks(bytes, at + run, run) {
                        Some(close) => {
                            push(out, &text[start..at], style);
                            code_span(&text[at + run..close], &text[at..at + run], out);
                            at = close + run;
                            start = at;
                            continue;
                        }
                        None => ticks_failed.push(run),
                    }
                }
                at += run;
            }
            b'[' | b'!' => {
                let open = if bytes[at] == b'!' { at + 1 } else { at };
                let (brackets, parens) = pairs.get_or_insert_with(|| {
                    (matching(bytes, b'[', b']'), matching(bytes, b'(', b')'))
                });
                match link(text, open, brackets, parens) {
                    Some((label, url, end)) if bytes.get(open) == Some(&b'[') => {
                        push(out, &text[start..at], style);
                        if label.is_empty() || label == url {
                            push(out, url, theme::LINK);
                        } else {
                            spans(label, style, depth + 1, out);
                            if !url.is_empty() {
                                push(out, " (", style);
                                push(out, url, theme::LINK);
                                push(out, ")", style);
                            }
                        }
                        at = end;
                        start = at;
                    }
                    _ => at += 1,
                }
            }
            b'<' => match autolink(text, at) {
                Some(end) => {
                    push(out, &text[start..at], style);
                    push(out, &text[at + 1..end], theme::LINK);
                    at = end + 1;
                    start = at;
                }
                None => at += 1,
            },
            marker @ (b'*' | b'_' | b'~') => {
                let run = run(bytes, at, marker);
                let Some(kind) = kind(marker, run).filter(|&kind| !failed[kind]) else {
                    at += run;
                    continue;
                };
                if !can_open(text, at, run, marker) {
                    at += run;
                    continue;
                }
                match closer(text, at + run, run, marker) {
                    Some(close) => {
                        push(out, &text[start..at], style);
                        let inner = emphasis(marker, run, style);
                        spans(&text[at + run..close], inner, depth + 1, out);
                        at = close + run;
                        start = at;
                    }
                    None => {
                        failed[kind] = true;
                        at += run;
                    }
                }
            }
            _ => at += 1,
        }
    }
    push(out, &text[start..], style);
}

fn code_span(code: &str, ticks: &str, out: &mut Vec<Piece>) {
    let code = match code
        .strip_prefix(' ')
        .and_then(|code| code.strip_suffix(' '))
    {
        Some(inner) if !inner.trim().is_empty() => inner,
        _ => code,
    };
    push(out, ticks, theme::MARK);
    push(out, code, theme::CODE);
    push(out, ticks, theme::MARK);
}

/// The length of the run of `byte` starting at `at`.
fn run(bytes: &[u8], at: usize, byte: u8) -> usize {
    bytes[at..].iter().take_while(|&&b| b == byte).count()
}

fn closing_ticks(bytes: &[u8], mut at: usize, len: usize) -> Option<usize> {
    while at < bytes.len() {
        if bytes[at] == b'`' {
            let run = run(bytes, at, b'`');
            if run == len {
                return Some(at);
            }
            at += run;
        } else {
            at += 1;
        }
    }
    None
}

/// For each opening byte, the index of the byte that closes it, found in
/// one pass; `usize::MAX` where none does.
fn matching(bytes: &[u8], open: u8, close: u8) -> Vec<usize> {
    let mut matched = vec![usize::MAX; bytes.len()];
    let mut stack = Vec::new();
    let mut escaped = false;
    for (index, &byte) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
        } else if byte == open {
            stack.push(index);
        } else if byte == close
            && let Some(start) = stack.pop()
        {
            matched[start] = index;
        }
    }
    matched
}

/// A link or image at `open`: its label, its target and where it ends.
fn link<'a>(
    text: &'a str,
    open: usize,
    brackets: &[usize],
    parens: &[usize],
) -> Option<(&'a str, &'a str, usize)> {
    let close = *brackets.get(open)?;
    if close == usize::MAX || text.as_bytes().get(close + 1) != Some(&b'(') {
        return None;
    }
    let end = parens[close + 1];
    if end == usize::MAX {
        return None;
    }
    let inside = text[close + 2..end].trim();
    let url = match inside.strip_prefix('<') {
        Some(rest) => rest.split_once('>')?.0,
        None => inside.split_whitespace().next().unwrap_or(""),
    };
    Some((&text[open + 1..close], url, end + 1))
}

/// The end of an autolink such as `<https://example.org>` at `at`.
fn autolink(text: &str, at: usize) -> Option<usize> {
    let rest = &text[at + 1..];
    let end = rest.find(['>', '<', ' ', '\t'])?;
    if rest.as_bytes()[end] != b'>' {
        return None;
    }
    let inner = &rest[..end];
    let uri = inner.split_once(':').is_some_and(|(scheme, after)| {
        (2..=32).contains(&scheme.len())
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-'))
            && !after.is_empty()
    });
    let email = !inner.contains(':')
        && inner
            .split_once('@')
            .is_some_and(|(user, host)| !user.is_empty() && host.contains('.'));
    (uri || email).then_some(at + 1 + end)
}

fn can_open(text: &str, at: usize, run: usize, marker: u8) -> bool {
    let next = text[at + run..].chars().next();
    let before = text[..at].chars().next_back();
    next.is_some_and(|c| !c.is_whitespace())
        && (marker != b'_' || !before.is_some_and(char::is_alphanumeric))
}

/// The start of the run that closes emphasis opened before `from`.
fn closer(text: &str, from: usize, len: usize, marker: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut at = from;
    while at < bytes.len() {
        if bytes[at] != marker {
            at += 1;
            continue;
        }
        let run = run(bytes, at, marker);
        let before = text[..at].chars().next_back();
        let after = text[at + run..].chars().next();
        if run == len
            && at > from
            && before.is_some_and(|c| !c.is_whitespace())
            && (marker != b'_' || !after.is_some_and(char::is_alphanumeric))
        {
            return Some(at);
        }
        at += run;
    }
    None
}

// ---- Layout -----------------------------------------------------------------

fn pieces_width(pieces: &[Piece]) -> usize {
    pieces.iter().map(|(text, _)| width(text)).sum()
}

fn spans_of(pieces: &[Piece]) -> Vec<Span<'_>> {
    pieces
        .iter()
        .map(|(text, style)| Span::new(text, *style))
        .collect()
}

/// Lays out an item as rows. See [`Fit`].
pub(crate) fn lay_out(item: &Item, fit: Fit, rows: &mut Vec<Row>, pool: &mut Pool) {
    match item {
        Item::Prose { lead, hang, text } => match fit {
            Fit::Live(cols) | Fit::Scrollback(cols) => {
                prefixed(lead, hang, text, cols.min(MEASURE), rows, pool);
            }
            Fit::Plain => {
                let mut spans = spans_of(lead);
                spans.extend(spans_of(text));
                wrap(&spans, usize::MAX, 0, rows, pool);
            }
        },
        Item::Code(pieces) => {
            let cols = match fit {
                Fit::Live(cols) => cols,
                Fit::Scrollback(_) | Fit::Plain => usize::MAX,
            };
            wrap(&spans_of(pieces), cols, 0, rows, pool);
        }
        Item::Rule => {
            let cols = match fit {
                Fit::Live(cols) | Fit::Scrollback(cols) => cols,
                Fit::Plain => 3,
            };
            let rule = "─".repeat(cols);
            wrap(&[Span::new(&rule, theme::MARK)], cols, 0, rows, pool);
        }
        Item::Table(table) => match fit {
            Fit::Live(cols) | Fit::Scrollback(cols) => table.lay_out(Some(cols), rows, pool),
            Fit::Plain => table.lay_out(None, rows, pool),
        },
    }
}

/// Wraps `text` between `lead` on the first row and `hang` on the rest.
fn prefixed(
    lead: &[Piece],
    hang: &[Piece],
    text: &[Piece],
    cols: usize,
    rows: &mut Vec<Row>,
    pool: &mut Pool,
) {
    let margin = pieces_width(lead).max(pieces_width(hang));
    if margin == 0 {
        wrap(&spans_of(text), cols, 0, rows, pool);
        return;
    }
    if margin >= cols {
        // No room beside the marks: wrap them with the text.
        let mut spans = spans_of(lead);
        spans.extend(spans_of(text));
        wrap(&spans, cols, 0, rows, pool);
        return;
    }
    let mut body = Vec::new();
    wrap(&spans_of(text), cols - margin, 0, &mut body, pool);
    for (index, part) in body.iter().enumerate() {
        let prefix = if index == 0 { lead } else { hang };
        let mut row = Row::default();
        row.push_spans(&spans_of(prefix));
        row.push_spaces(margin - row.width());
        row.append(part);
        rows.push(row);
    }
    pool.give(&mut body);
}

impl Table {
    fn lay_out(&self, cols: Option<usize>, rows: &mut Vec<Row>, pool: &mut Pool) {
        let count = self.aligns.len();
        let gaps = count.saturating_sub(1);
        let minimum: usize = self.columns.iter().map(|c| c.natural.min(MIN_COLUMN)).sum();
        let compact = cols.is_some_and(|cols| cols < minimum + GAP * gaps);
        let widths = match cols {
            None => self.columns.iter().map(|column| column.natural).collect(),
            Some(cols) if cols < minimum + gaps => {
                self.stacked(cols, rows, pool);
                return;
            }
            Some(cols) => fit(
                &self.columns,
                cols - if compact { gaps } else { GAP * gaps },
            ),
        };
        if let Some(header) = &self.header {
            self.grid_row(header, &widths, compact, rows, pool);
            let mut row = Row::default();
            for (index, &width) in widths.iter().enumerate() {
                if index > 0 {
                    row.push_spans(&[Span::new(if compact { "┼" } else { "─┼─" }, theme::MARK)]);
                }
                row.push_spans(&[Span::new(&"─".repeat(width), theme::MARK)]);
            }
            rows.push(row);
        }
        for cells in &self.rows {
            self.grid_row(cells, &widths, compact, rows, pool);
        }
    }

    fn stacked(&self, cols: usize, rows: &mut Vec<Row>, pool: &mut Pool) {
        if let Some(header) = &self.header {
            for (cell, label) in header.iter().zip(self.labels.iter()) {
                if self.rows.is_empty() {
                    wrap(&spans_of(cell), cols, 0, rows, pool);
                } else if cell.iter().map(|(s, _)| s.len()).sum::<usize>() > LABEL_BYTES {
                    Self::field(label, cell, cols, rows, pool);
                }
            }
        }
        for (index, cells) in self.rows.iter().enumerate() {
            if index > 0 || self.header.is_none() {
                rows.push(Row::default());
            }
            for (label, cell) in self.labels.iter().zip(cells) {
                Self::field(label, cell, cols, rows, pool);
            }
        }
    }

    fn field(label: &str, cell: &[Piece], cols: usize, rows: &mut Vec<Row>, pool: &mut Pool) {
        let mut spans = vec![
            Span::new(label, theme::TABLE_HEADER),
            Span::new(" · ", theme::MARK),
        ];
        spans.extend(spans_of(cell));
        wrap(&spans, cols, 0, rows, pool);
    }

    fn grid_row(
        &self,
        cells: &[Vec<Piece>],
        widths: &[usize],
        compact: bool,
        rows: &mut Vec<Row>,
        pool: &mut Pool,
    ) {
        let wrapped: Vec<Vec<Row>> = cells
            .iter()
            .zip(widths)
            .map(|(cell, &width)| {
                let mut parts = Vec::new();
                wrap(&spans_of(cell), width, 0, &mut parts, pool);
                parts
            })
            .collect();
        let height = wrapped.iter().map(Vec::len).max().unwrap_or(1);
        for line in 0..height {
            let mut row = Row::default();
            for (index, parts) in wrapped.iter().enumerate() {
                if index > 0 {
                    row.push_spans(&[Span::new(if compact { "│" } else { " │ " }, theme::MARK)]);
                }
                let part = parts.get(line);
                let room = widths[index] - part.map_or(0, Row::width);
                let (before, after) = match self.aligns[index] {
                    Align::Left => (0, room),
                    Align::Right => (room, 0),
                    Align::Centre => (room / 2, room - room / 2),
                };
                row.push_spaces(before);
                if let Some(part) = part {
                    row.append(part);
                }
                if index + 1 < wrapped.len() {
                    row.push_spaces(after);
                }
            }
            rows.push(row);
        }
        for mut parts in wrapped {
            pool.give(&mut parts);
        }
    }
}

/// Column widths within `room`, which holds at least one cell per
/// column. When the natural widths do not fit, each column keeps room for
/// its widest word if it can, and narrow columns are filled first.
fn fit(columns: &[Column], room: usize) -> Vec<usize> {
    let natural: Vec<usize> = columns.iter().map(|column| column.natural).collect();
    if natural.iter().sum::<usize>() <= room {
        return natural;
    }
    let words: usize = columns.iter().map(|column| column.word).sum();
    let floor: Vec<usize> = if words <= room {
        columns.iter().map(|column| column.word.max(1)).collect()
    } else {
        columns.iter().map(|c| c.natural.min(MIN_COLUMN)).collect()
    };
    let mut widths = floor.clone();
    let mut left = room - widths.iter().sum::<usize>();
    let mut order: Vec<usize> = (0..columns.len()).collect();
    order.sort_by_key(|&index| natural[index] - floor[index]);
    for (done, &index) in order.iter().enumerate() {
        let share = left / (columns.len() - done);
        let more = (natural[index] - floor[index]).min(share);
        widths[index] += more;
        left -= more;
    }
    widths
}

/// Select the contents of a complete fenced block by its one-based ordinal.
pub fn code_block(source: &str, number: usize) -> Option<&str> {
    code_blocks(source).nth(number.checked_sub(1)?)
}

/// Contents of complete fences, including empty ones so ordinals stay stable.
pub fn code_blocks(source: &str) -> impl Iterator<Item = &str> {
    let mut open = None;
    let mut start = 0;
    let mut offset = 0;
    source.split_inclusive('\n').filter_map(move |line| {
        let at = offset;
        offset += line.len();
        if let Some(fence) = open {
            if closes(fence, line) {
                open = None;
                return Some(&source[start..at]);
            }
        } else if let Some(fence) = opens(line) {
            open = Some(fence);
            start = offset;
        }
        None
    })
}
