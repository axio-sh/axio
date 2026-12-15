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
    /// The path being typed, without `@` and without a line-range suffix.
    pub query: &'a str,
    /// A `:10-40` suffix including the colon, while one is being typed.
    pub suffix: &'a str,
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
    /// `@path` or `@path:start-end`, as the draft shows a selected file.
    pub fn label(&self) -> String {
        match (self.start, self.end) {
            (Some(start), Some(end)) if end != start => format!("@{}:{start}-{end}", self.path),
            (Some(start), _) => format!("@{}:{start}", self.path),
            _ => format!("@{}", self.path),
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

/// The `@` token that contains `cursor`, a byte offset in `text`. The
/// cursor may sit at the end of the token. An `@` after another character
/// of the same word, as in an address, is not a mention.
pub fn token_at(text: &str, cursor: usize) -> Option<Token<'_>> {
    let cursor = cursor.min(text.len());
    if !text.is_char_boundary(cursor) {
        return None;
    }
    let bytes = text.as_bytes();
    // A cursor on whitespace is between tokens, so the picker stays closed.
    if cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
        return None;
    }
    let mut start = cursor;
    while start > 0 && !bytes[start - 1].is_ascii_whitespace() {
        start -= 1;
    }
    if start == cursor && (cursor == bytes.len() || bytes[cursor].is_ascii_whitespace()) {
        return None;
    }
    let mut end = cursor;
    while end < bytes.len() && !bytes[end].is_ascii_whitespace() {
        end += 1;
    }
    let token = text.get(start..end)?;
    let body = token.strip_prefix('@')?;
    let (query, suffix) = split_query(body);
    Some(Token {
        span: start..end,
        query,
        suffix,
    })
}

/// The mentions in `text` that name an indexed path exactly. A token that
/// only shares a prefix with a path, or that is only highlighted, is left
/// out and is not read.
pub fn specs(text: &str, index: &Index) -> Vec<Spec> {
    let mut found = Vec::new();
    let mut unique = std::collections::HashSet::new();
    for token in tokens(text) {
        let Some(body) = token.strip_prefix('@') else {
            continue;
        };
        if body.is_empty() || !unique.insert(body) {
            continue;
        }
        if index.contains(body) {
            found.push(Spec {
                path: body.to_owned(),
                start: None,
                end: None,
            });
            continue;
        }
        if let Some((path, start, end)) = split_range(body)
            && index.contains(path)
        {
            found.push(Spec {
                path: path.to_owned(),
                start: Some(start),
                end: Some(end),
            });
        }
    }
    found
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

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| character.is_ascii_whitespace())
        .filter(|token| !token.is_empty())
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
    let rest = &suffix[1..];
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
    Some((path, start, end))
}

fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        out.push(char::from(byte.to_ascii_lowercase()));
    }
    out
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
