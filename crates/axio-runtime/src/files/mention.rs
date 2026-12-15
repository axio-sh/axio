//! File mentions: an ignore-aware index of the workspace and the `@path`
//! tokens a prompt attaches when it is sent.
//!
//! [`Index::build`] lists files with [`walk`] in this process. It starts
//! no child process. A `read_file` deny rule withholds a path from the
//! index, so a mention cannot name it. The query ranks an index of
//! 100,000 paths without allocating for each path. Changed and recent
//! files, by modification time, come first when the query is empty and
//! break ties otherwise.
//!
//! On send, only a token that is an exact indexed path, or that path
//! plus a `:start-end` line range, is attached. A prefix or a highlighted
//! row that was not inserted into the draft is not read.
//!
//! A path with whitespace, a leading quote, or an ending that reads as a
//! line range is written quoted, as `@"my notes/a.txt"` or
//! `@"a.txt:3":1-2`. Inside the quotes `\"` is a quote and `\\` a
//! backslash. A quoted path is only ever that exact path, while an
//! unquoted `@a.txt:3` keeps its earlier meaning: the file `a.txt:3` when
//! it exists, otherwise line 3 of `a.txt`.

use std::borrow::Cow;
use std::ops::Range;
use std::path::Path;
use std::time::SystemTime;

use axio_core::permission::Rules;

use super::walk::{Limits, Stopped, Walk};
use super::{Class, Failure, Files, READ, Seen, fail};
use crate::Cancel;
use crate::files::Withheld;

#[cfg(test)]
mod tests;

/// How many paths a picker asks for. The query keeps only this many.
pub const HITS: usize = 32;

/// One workspace file index.
#[derive(Clone, Debug)]
pub struct Index {
    paths: Vec<String>,
    /// Byte index of the file name in each path.
    names: Vec<u32>,
    /// Recency rank of each path. Zero is the most recently modified.
    ranks: Vec<u32>,
    /// Path indices, most recently modified first.
    recent: Vec<u32>,
    /// Path indices sorted by path, for an exact lookup.
    by_path: Vec<u32>,
    /// Why the walk stopped early, if it did.
    stopped: Option<Stopped>,
}

/// `@path` or `@path:start-end` whose path is an exact index entry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Spec {
    pub path: String,
    /// First line to read, counting from 1, when the mention names a range.
    pub start: Option<u32>,
    /// Last line, inclusive. Equal to `start` for a single line.
    pub end: Option<u32>,
}

/// What reading one mention found. The ledger holds `seen`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Read {
    pub output: String,
    pub seen: Seen,
}

/// The `@` token the cursor is in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Token<'a> {
    /// The token's bytes in the draft, including `@`.
    pub span: Range<usize>,
    /// The path being typed, without `@`, quotes or a line-range suffix.
    pub query: Cow<'a, str>,
    /// A `:10-40` suffix including the colon, while one is being typed.
    pub suffix: &'a str,
    /// Whether the path is in quotes, so the suffix is always a range.
    pub quoted: bool,
}

impl Index {
    /// Lists the files under `root` that a read may name. `cancel` stops
    /// the walk between entries. A path a `read_file` deny rule covers is
    /// left out, and so is a name that is not valid UTF-8.
    pub fn build(root: &Path, rules: &Rules, cancel: &Cancel) -> Result<Index, Failure> {
        let walk = Walk::new(root, "", Limits::SEARCH)?;
        let withheld = Withheld::new(rules, walk.root(), READ);
        let mut listed = Vec::new();
        let ended = walk.run(
            cancel,
            |folder| !withheld.folder(folder.path()),
            |file| {
                if file.is_exact() && !withheld.file(file) {
                    let modified = std::fs::metadata(file.full())
                        .and_then(|metadata| metadata.modified())
                        .unwrap_or(SystemTime::UNIX_EPOCH);
                    listed.push((file.path().to_owned(), modified));
                }
                std::ops::ControlFlow::Continue(())
            },
        );
        Ok(Index::from_listed(listed, ended.stopped))
    }

    /// An index of `listed` paths and the time each was last modified,
    /// without reading the file system. `stopped` is how a walk ended
    /// early, if it did.
    pub fn from_listed(listed: Vec<(String, SystemTime)>, stopped: Option<Stopped>) -> Index {
        let mut order: Vec<u32> = (0..listed.len() as u32).collect();
        order.sort_by(|&left, &right| {
            let (left_path, left_time) = &listed[left as usize];
            let (right_path, right_time) = &listed[right as usize];
            right_time.cmp(left_time).then(left_path.cmp(right_path))
        });
        let mut ranks = vec![0; listed.len()];
        for (rank, index) in order.iter().enumerate() {
            ranks[*index as usize] = u32::try_from(rank).unwrap_or(u32::MAX);
        }
        let mut by_path: Vec<u32> = (0..listed.len() as u32).collect();
        by_path.sort_by(|&left, &right| listed[left as usize].0.cmp(&listed[right as usize].0));
        let mut paths = Vec::with_capacity(listed.len());
        let mut names = Vec::with_capacity(listed.len());
        for (path, _) in listed {
            let name = path.rfind('/').map_or(0, |slash| slash + 1);
            names.push(u32::try_from(name).unwrap_or(0));
            paths.push(path);
        }
        Index {
            paths,
            names,
            ranks,
            recent: order,
            by_path,
            stopped,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    /// Why the walk stopped before it covered the workspace, if it did.
    pub fn stopped(&self) -> Option<Stopped> {
        self.stopped
    }

    /// Whether `path` is an indexed path, exactly, with `/` between names.
    pub fn contains(&self, path: &str) -> bool {
        self.by_path
            .binary_search_by(|&index| self.paths[index as usize].as_str().cmp(path))
            .is_ok()
    }

    /// The first `limit` paths matching `query`, best first. An empty
    /// query is the most recently modified files. Matching is
    /// ASCII-case-insensitive and allows the query's characters to skip
    /// ahead through a path, preferring a match at a boundary and in the
    /// file name.
    pub fn query(&self, query: &str, limit: usize) -> Vec<&str> {
        if self.paths.is_empty() || limit == 0 {
            return Vec::new();
        }
        let limit = limit.min(HITS);
        if query.is_empty() {
            return self
                .recent
                .iter()
                .take(limit)
                .map(|&index| self.paths[index as usize].as_str())
                .collect();
        }
        let folded = fold(query);
        let needle = folded.as_bytes();
        let mut best = Vec::with_capacity(limit);
        for (index, path) in self.paths.iter().enumerate() {
            let Some(score) = score(path.as_bytes(), self.names[index] as usize, needle) else {
                continue;
            };
            consider(
                &mut best,
                limit,
                Hit {
                    score,
                    rank: self.ranks[index],
                    index: index as u32,
                },
            );
        }
        best.iter()
            .map(|hit| self.paths[hit.index as usize].as_str())
            .collect()
    }
}

impl Default for Index {
    fn default() -> Self {
        Index::from_listed(Vec::new(), None)
    }
}

impl Spec {
    /// `@path` or `@path:start-end`, as the draft shows a selected file,
    /// with the path quoted when it needs to be.
    pub fn label(&self) -> String {
        let path = written(&self.path);
        match (self.start, self.end) {
            (Some(start), Some(end)) if end != start => format!("@{path}:{start}-{end}"),
            (Some(start), _) => format!("@{path}:{start}"),
            _ => format!("@{path}"),
        }
    }

    /// The `read_file` arguments that read this mention.
    pub fn arguments(&self) -> String {
        let mut body = serde_json::json!({ "path": self.path });
        if let Some(start) = self.start {
            let end = self.end.unwrap_or(start).max(start);
            body["offset"] = serde_json::json!(start);
            body["limit"] = serde_json::json!(u64::from(end - start + 1));
        }
        body.to_string()
    }
}

/// Whether `text` has an `@` token, which is a mention being typed even
/// when it does not yet name an indexed path.
pub fn has_token(text: &str) -> bool {
    tokens(text).any(|token| token.starts_with('@'))
}

/// `path` as a mention writes it: quoted when it has whitespace, starts
/// with a quote or ends in what reads as a line range.
pub fn written(path: &str) -> Cow<'_, str> {
    let quoted = path.is_empty()
        || path.starts_with('"')
        || path.chars().any(char::is_whitespace)
        || !split_query(path).1.is_empty();
    if !quoted {
        return Cow::Borrowed(path);
    }
    let mut out = String::with_capacity(path.len() + 2);
    out.push('"');
    for character in path.chars() {
        if matches!(character, '"' | '\\') {
            out.push('\\');
        }
        out.push(character);
    }
    out.push('"');
    Cow::Owned(out)
}

/// The `@` token that contains `cursor`, a byte offset in `text`. The
/// cursor may sit at the end of the token. An `@` after another character
/// of the same word, as in an address, is not a mention.
pub fn token_at(text: &str, cursor: usize) -> Option<Token<'_>> {
    let cursor = cursor.min(text.len());
    if !text.is_char_boundary(cursor) {
        return None;
    }
    // A cursor on whitespace between tokens leaves the picker closed.
    let span = words(text).find(|word| {
        word.start <= cursor && (cursor < word.end || cursor == text.len() && word.end == cursor)
    })?;
    let body = text[span.clone()].strip_prefix('@')?;
    let quoted = body.starts_with('"');
    let (query, suffix) = match body.strip_prefix('"') {
        Some(quoted) => {
            let (path, rest) = unquote(quoted);
            (path, rest.unwrap_or(""))
        }
        None => {
            let (query, suffix) = split_query(body);
            (Cow::Borrowed(query), suffix)
        }
    };
    Some(Token {
        span,
        query,
        suffix,
        quoted,
    })
}

/// The mentions in `text` that name an indexed path exactly. A token that
/// only shares a prefix with a path, or that is only highlighted, is left
/// out and is not read.
pub fn specs(text: &str, index: &Index) -> Vec<Spec> {
    let mut found = Vec::new();
    for token in tokens(text) {
        let Some(body) = token.strip_prefix('@') else {
            continue;
        };
        let spec = match body.strip_prefix('"') {
            Some(quoted) => quoted_spec(quoted, index),
            None => plain_spec(body, index),
        };
        if let Some(spec) = spec
            && !found.contains(&spec)
        {
            found.push(spec);
        }
    }
    found
}

fn plain_spec(body: &str, index: &Index) -> Option<Spec> {
    if body.is_empty() {
        return None;
    }
    if index.contains(body) {
        return Some(Spec {
            path: body.to_owned(),
            start: None,
            end: None,
        });
    }
    let (path, start, end) = split_range(body)?;
    index.contains(path).then(|| Spec {
        path: path.to_owned(),
        start: Some(start),
        end: Some(end),
    })
}

/// A quoted name is only that exact path, with an optional line range
/// after the closing quote.
fn quoted_spec(quoted: &str, index: &Index) -> Option<Spec> {
    let (path, rest) = unquote(quoted);
    let rest = rest?;
    if path.is_empty() || !index.contains(&path) {
        return None;
    }
    let (start, end) = if rest.is_empty() {
        (None, None)
    } else {
        let (start, end) = line_range(rest.strip_prefix(':')?)?;
        (Some(start), Some(end))
    };
    Some(Spec {
        path: path.into_owned(),
        start,
        end,
    })
}

/// The path inside quotes that `quoted` starts after, and what follows the
/// closing quote, or `None` there while the quote is still open.
fn unquote(quoted: &str) -> (Cow<'_, str>, Option<&str>) {
    let mut owned: Option<String> = None;
    let mut characters = quoted.char_indices();
    while let Some((at, character)) = characters.next() {
        match character {
            '"' => {
                let path = owned.map_or(Cow::Borrowed(&quoted[..at]), Cow::Owned);
                return (path, Some(&quoted[at + 1..]));
            }
            '\\' => {
                let next = characters.clone().next();
                let out = owned.get_or_insert_with(|| quoted[..at].to_owned());
                match next {
                    Some((_, escaped @ ('"' | '\\'))) => {
                        characters.next();
                        out.push(escaped);
                    }
                    _ => out.push('\\'),
                }
            }
            other => {
                if let Some(out) = &mut owned {
                    out.push(other);
                }
            }
        }
    }
    (owned.map_or(Cow::Borrowed(quoted), Cow::Owned), None)
}

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    words(text).map(move |word| &text[word])
}

/// The byte ranges of the words in `text`, split at ASCII whitespace. A
/// word that starts `@"` runs to its closing quote and then to the next
/// whitespace, or to the end of the line while the quote is open.
fn words(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let bytes = text.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if at == bytes.len() {
            return None;
        }
        let start = at;
        if bytes[at..].starts_with(b"@\"") {
            at += 2;
            let mut closed = false;
            while at < bytes.len() {
                match bytes[at] {
                    b'\\' if at + 1 < bytes.len() && matches!(bytes[at + 1], b'"' | b'\\') => {
                        at += 2
                    }
                    b'"' => {
                        at += 1;
                        closed = true;
                        break;
                    }
                    b'\n' => break,
                    _ => at += 1,
                }
            }
            if !closed {
                return Some(start..at);
            }
        }
        while at < bytes.len() && !bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        Some(start..at)
    })
}

/// `text` with each read appended, labelled as the mention that selected
/// it. `reads` are the mention and the `read_file` output.
pub fn with_reads(text: &str, reads: &[(&Spec, &str)]) -> String {
    if reads.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len() + 64);
    out.push_str(text);
    for (spec, output) in reads {
        out.push_str("\n\n");
        out.push_str(&spec.label());
        out.push('\n');
        out.push_str(output);
    }
    out
}

/// Reads `spec` through the file tools, so the ledger guards a later edit
/// with this content. The host checks approval rules before it calls this.
pub fn read(files: &mut Files, spec: &Spec) -> Result<Read, Failure> {
    let done = files
        .call(READ, &spec.arguments(), &Cancel::new(), &Rules::default())
        .ok_or_else(|| fail(Class::Invalid, "read_file is not available"))?;
    let done = done?;
    let seen = done.seen.ok_or_else(|| {
        fail(
            Class::Io,
            format!("reading {} recorded no content", spec.path),
        )
    })?;
    Ok(Read {
        output: done.output,
        seen,
    })
}

/// Splits a `:12` or `:10-40` suffix off a path being typed. The suffix
/// includes the colon. A colon that is not a line range stays in the path.
fn split_query(body: &str) -> (&str, &str) {
    let Some(colon) = body.rfind(':') else {
        return (body, "");
    };
    if colon == 0 || !range_suffix(&body[colon + 1..]) {
        return (body, "");
    }
    body.split_at(colon)
}

fn range_suffix(rest: &str) -> bool {
    let mut parts = rest.split('-');
    let Some(start) = parts.next() else {
        return false;
    };
    if start.is_empty() || !start.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    match parts.next() {
        None => true,
        Some(end) => parts.next().is_none() && end.bytes().all(|byte| byte.is_ascii_digit()),
    }
}

/// `:10-40` or `:10` as line numbers, when both ends count from 1 and the
/// last line is not before the first. `None` when the suffix is not a range.
fn split_range(body: &str) -> Option<(&str, u32, u32)> {
    let (path, suffix) = split_query(body);
    if suffix.is_empty() || path.is_empty() {
        return None;
    }
    let (start, end) = line_range(&suffix[1..])?;
    Some((path, start, end))
}

/// `10-40` or `10` as the first and last line.
fn line_range(rest: &str) -> Option<(u32, u32)> {
    let (start, end) = if let Some((start, end)) = rest.split_once('-') {
        if end.is_empty() {
            return None;
        }
        (start.parse().ok()?, end.parse().ok()?)
    } else {
        let line = rest.parse().ok()?;
        (line, line)
    };
    if start == 0 || end < start {
        return None;
    }
    Some((start, end))
}

/// ASCII lowercase. Other characters keep their bytes, so a query with
/// accents or other scripts matches the same bytes in a path.
fn fold(text: &str) -> String {
    text.to_ascii_lowercase()
}

struct Hit {
    score: i32,
    rank: u32,
    index: u32,
}

fn consider(best: &mut Vec<Hit>, limit: usize, hit: Hit) {
    if best.len() == limit {
        let worst = best.last().expect("the list is full");
        if hit.score < worst.score || hit.score == worst.score && hit.rank >= worst.rank {
            return;
        }
    }
    let place = best.partition_point(|old| {
        old.score > hit.score || old.score == hit.score && old.rank <= hit.rank
    });
    best.insert(place, hit);
    best.truncate(limit);
}

/// A fuzzy score for `query`, already lowercased, against `path`. `None`
/// when a query character never appears. A match on a boundary or in the
/// file name, and a run of matches, scores higher.
fn score(path: &[u8], name_at: usize, query: &[u8]) -> Option<i32> {
    if query.is_empty() {
        return None;
    }
    let mut from = 0;
    let mut total = 0i32;
    let mut previous = false;
    for &wanted in query {
        let mut found = None;
        for (offset, byte) in path[from..].iter().enumerate() {
            if byte.to_ascii_lowercase() == wanted {
                found = Some(from + offset);
                break;
            }
        }
        let at = found?;
        let boundary = at == 0 || matches!(path[at - 1], b'/' | b'-' | b'_' | b'.');
        total += if boundary { 8 } else { 1 };
        if previous && at == from {
            total += 6;
        }
        if at >= name_at {
            total += 2;
        }
        previous = true;
        from = at + 1;
    }
    if path.eq_ignore_ascii_case(query) {
        total += 64;
    } else if path.len() > query.len() {
        let name = &path[path.len() - query.len()..];
        let before = path[path.len() - query.len() - 1];
        if before == b'/' && name.eq_ignore_ascii_case(query) {
            total += 32;
        }
    }
    Some(total)
}
