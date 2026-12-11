//! Line diff, hunk decisions and the rows a view paints.
//!
//! No GPUI types: `cargo test` of this module does not need a display, and
//! a keep or discard is a pure function of the two texts. The view in the
//! parent module only paints what [`layout`] returns.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// How much unchanged text a hunk keeps, and how many file lines a layout
/// spells out before a "more lines" row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffOptions {
    /// Unchanged lines kept on each side of a change. `3` matches a
    /// unified diff.
    pub context: usize,
    /// File lines [`layout`] will emit before the rest collapse into
    /// "Show N more lines".
    pub max_lines: usize,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            context: 3,
            max_lines: 4_000,
        }
    }
}

/// Stable id of one hunk. The same before/after text and context yield the
/// same id; a different change does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HunkId(pub u64);

impl std::fmt::Display for HunkId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

/// Why [`apply`] refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyError {
    /// `current` is not the proposed text this decision was computed from.
    /// The file moved since the edit; applying would drop that newer text.
    FileChanged,
    /// `keep` names a hunk this diff does not have.
    UnknownHunk(HunkId),
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApplyError::FileChanged => write!(f, "the file changed since this diff"),
            ApplyError::UnknownHunk(id) => write!(f, "unknown hunk {id}"),
        }
    }
}

impl std::error::Error for ApplyError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

/// One display line. `highlight` is byte ranges that differ from the paired
/// line; a pure insert or delete has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    /// 1-based, when this line exists on that side.
    pub old_no: Option<usize>,
    pub new_no: Option<usize>,
    pub text: String,
    pub highlight: Vec<Range<usize>>,
    /// The line had no `\n` after it. Only the last line of a file can.
    pub no_newline: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub id: HunkId,
    /// 0-based index into the old file. Covers context as well as changes.
    pub old_start: usize,
    pub old_count: usize,
    pub new_start: usize,
    pub new_count: usize,
    pub lines: Vec<DiffLine>,
}

/// Unchanged lines omitted between hunks. `gaps.len() == hunks.len() + 1`
/// when the file is text: before the first hunk, between hunks, and after
/// the last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gap {
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDiff {
    pub path: String,
    pub binary: bool,
    pub added: usize,
    pub removed: usize,
    pub hunks: Vec<Hunk>,
    pub gaps: Vec<Gap>,
}

impl FileDiff {
    pub fn hunk(&self, id: HunkId) -> Option<&Hunk> {
        self.hunks.iter().find(|hunk| hunk.id == id)
    }

    /// Digits needed so old and new line numbers share a column width.
    pub fn line_number_width(&self) -> usize {
        let mut max_no = 1usize;
        let mut see = |no: Option<usize>| {
            if let Some(no) = no {
                max_no = max_no.max(no);
            }
        };
        for hunk in &self.hunks {
            for line in &hunk.lines {
                see(line.old_no);
                see(line.new_no);
            }
        }
        for gap in &self.gaps {
            for line in &gap.lines {
                see(line.old_no);
                see(line.new_no);
            }
        }
        digits(max_no)
    }
}

/// A row the view can paint at one uniform height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffRow {
    /// "Show N unchanged lines".
    Collapse {
        gap: usize,
        lines: usize,
    },
    /// One line of an expanded gap.
    GapLine {
        gap: usize,
        line: usize,
    },
    /// One line of a hunk. `hunk` and `line` index [`FileDiff`].
    Line {
        hunk: usize,
        line: usize,
    },
    /// The layout stopped; `lines` file lines are not spelled out.
    More {
        lines: usize,
    },
    Binary,
    Unchanged,
}

/// Diff `before` against `after` for `path`.
pub fn compute(path: &str, before: &str, after: &str, options: DiffOptions) -> FileDiff {
    if is_binary(before) || is_binary(after) {
        return binary_diff(path, before, after);
    }
    let old = split_lines(before);
    let new = split_lines(after);
    let old_hash: Vec<u64> = old
        .iter()
        .map(|line| hash_line(&line.text, line.ending))
        .collect();
    let new_hash: Vec<u64> = new
        .iter()
        .map(|line| hash_line(&line.text, line.ending))
        .collect();
    let mut edits = diff_hashes(&old_hash, &new_hash);
    if !edits_cover(&old_hash, &new_hash, &edits) {
        // A broken alignment must not drop a line. One replacement still
        // round-trips; the small tests reject it when a real hunk was expected.
        edits = Vec::new();
        if !old_hash.is_empty() {
            edits.push(Edit::Delete {
                old: 0,
                len: old_hash.len(),
            });
        }
        if !new_hash.is_empty() {
            edits.push(Edit::Insert {
                new: 0,
                len: new_hash.len(),
            });
        }
    }
    build_hunks(path, &old, &new, &edits, options.context)
}

/// `keep` is the hunks that stay as in `after`. Any other hunk is replaced
/// by the old lines. `current` must still be `after`; if the file moved,
/// this refuses rather than overwrite it.
pub fn apply(
    before: &str,
    after: &str,
    current: &str,
    keep: &[HunkId],
    options: DiffOptions,
) -> Result<String, ApplyError> {
    if current != after {
        return Err(ApplyError::FileChanged);
    }
    let file = compute("", before, after, options);
    let known: HashSet<HunkId> = file.hunks.iter().map(|hunk| hunk.id).collect();
    let keep: HashSet<HunkId> = keep.iter().copied().collect();
    for id in &keep {
        if !known.contains(id) {
            return Err(ApplyError::UnknownHunk(*id));
        }
    }
    if file.binary {
        return if keep.len() == file.hunks.len() {
            Ok(after.to_string())
        } else {
            Ok(before.to_string())
        };
    }
    if keep.len() == file.hunks.len() {
        return Ok(after.to_string());
    }
    if keep.is_empty() {
        return Ok(before.to_string());
    }
    reconstruct(before, after, &file, &keep).ok_or(ApplyError::FileChanged)
}

/// Rows for one file. `expanded[gap]` shows that gap's lines instead of
/// "Show N unchanged lines". Past `max_lines` file lines, one [`DiffRow::More`].
pub fn layout(diff: &FileDiff, expanded: &[bool], max_lines: usize) -> Vec<DiffRow> {
    if diff.binary {
        return vec![DiffRow::Binary];
    }
    if diff.hunks.is_empty() {
        return vec![DiffRow::Unchanged];
    }
    let mut rows = Vec::new();
    let mut shown = 0usize;
    let mut extra = 0usize;
    let gaps = diff.gaps.len();
    for gi in 0..gaps.max(diff.hunks.len()) {
        if gi < diff.gaps.len() {
            let gap = &diff.gaps[gi];
            if !gap.lines.is_empty() {
                let open = expanded.get(gi).copied().unwrap_or(false);
                if open {
                    for li in 0..gap.lines.len() {
                        if shown < max_lines {
                            rows.push(DiffRow::GapLine { gap: gi, line: li });
                            shown += 1;
                        } else {
                            extra += 1;
                        }
                    }
                } else if shown < max_lines && extra == 0 {
                    rows.push(DiffRow::Collapse {
                        gap: gi,
                        lines: gap.lines.len(),
                    });
                } else {
                    extra += gap.lines.len();
                }
            }
        }
        if gi < diff.hunks.len() {
            for li in 0..diff.hunks[gi].lines.len() {
                if shown < max_lines {
                    rows.push(DiffRow::Line { hunk: gi, line: li });
                    shown += 1;
                } else {
                    extra += 1;
                }
            }
        }
    }
    if extra > 0 {
        rows.push(DiffRow::More { lines: extra });
    }
    rows
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    Lf = 1,
    Crlf = 2,
    None = 3,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RawLine {
    text: String,
    ending: Ending,
}

fn is_binary(text: &str) -> bool {
    text.as_bytes().contains(&0)
}

fn binary_diff(path: &str, before: &str, after: &str) -> FileDiff {
    let changed = before != after;
    FileDiff {
        path: path.to_string(),
        binary: true,
        added: 0,
        removed: 0,
        hunks: if changed {
            vec![Hunk {
                id: binary_id(before, after),
                old_start: 0,
                old_count: 0,
                new_start: 0,
                new_count: 0,
                lines: Vec::new(),
            }]
        } else {
            Vec::new()
        },
        gaps: Vec::new(),
    }
}

fn binary_id(before: &str, after: &str) -> HunkId {
    let mut hash = Fnv::new();
    hash.bytes(b"binary");
    hash.u64(before.len() as u64);
    hash.u64(after.len() as u64);
    hash.bytes(&before.as_bytes()[..before.len().min(64)]);
    hash.bytes(&after.as_bytes()[..after.len().min(64)]);
    HunkId(hash.finish())
}

fn split_lines(text: &str) -> Vec<RawLine> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        if let Some(nl) = rest.find('\n') {
            let crlf = rest[..nl].ends_with('\r');
            let end = if crlf { nl - 1 } else { nl };
            out.push(RawLine {
                text: rest[..end].to_string(),
                ending: if crlf { Ending::Crlf } else { Ending::Lf },
            });
            rest = &rest[nl + 1..];
            if rest.is_empty() {
                break;
            }
        } else {
            out.push(RawLine {
                text: rest.to_string(),
                ending: Ending::None,
            });
            break;
        }
    }
    out
}

fn join_lines(lines: &[RawLine]) -> String {
    let mut out = String::new();
    for line in lines {
        out.push_str(&line.text);
        match line.ending {
            Ending::Lf => out.push('\n'),
            Ending::Crlf => out.push_str("\r\n"),
            Ending::None => {}
        }
    }
    out
}

fn reconstruct(
    before: &str,
    after: &str,
    file: &FileDiff,
    keep: &HashSet<HunkId>,
) -> Option<String> {
    let old = split_lines(before);
    let new = split_lines(after);
    let mut out = Vec::new();
    let mut o = 0usize;
    let mut n = 0usize;
    for hunk in &file.hunks {
        if hunk.old_start < o || hunk.new_start < n {
            return None;
        }
        if hunk.old_start - o != hunk.new_start - n {
            return None;
        }
        if hunk.old_start + hunk.old_count > old.len()
            || hunk.new_start + hunk.new_count > new.len()
        {
            return None;
        }
        while o < hunk.old_start {
            out.push(new[n].clone());
            o += 1;
            n += 1;
        }
        if keep.contains(&hunk.id) {
            out.extend_from_slice(&new[hunk.new_start..hunk.new_start + hunk.new_count]);
        } else {
            out.extend_from_slice(&old[hunk.old_start..hunk.old_start + hunk.old_count]);
        }
        o += hunk.old_count;
        n += hunk.new_count;
    }
    if o > old.len() || n > new.len() {
        return None;
    }
    out.extend_from_slice(&new[n..]);
    Some(join_lines(&out))
}

struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf29ce484222325)
    }

    fn byte(&mut self, byte: u8) {
        self.0 ^= u64::from(byte);
        self.0 = self.0.wrapping_mul(0x100000001b3);
    }

    fn bytes(&mut self, data: &[u8]) {
        for byte in data {
            self.byte(*byte);
        }
        self.byte(0xff);
    }

    fn u64(&mut self, value: u64) {
        self.bytes(&value.to_le_bytes());
    }

    fn finish(self) -> u64 {
        self.0
    }
}

fn hash_line(text: &str, ending: Ending) -> u64 {
    let mut hash = Fnv::new();
    hash.bytes(text.as_bytes());
    hash.byte(ending as u8);
    hash.finish()
}

fn digits(mut n: usize) -> usize {
    let mut width = 1;
    while n >= 10 {
        n /= 10;
        width += 1;
    }
    width
}

#[derive(Clone, Copy, Debug)]
enum Edit {
    Equal { old: usize, new: usize, len: usize },
    Delete { old: usize, len: usize },
    Insert { new: usize, len: usize },
}

fn diff_hashes(a: &[u64], b: &[u64]) -> Vec<Edit> {
    let mut out = Vec::new();
    diff_region(a, b, 0, 0, 0, &mut out);
    coalesce(out)
}

fn diff_region(a: &[u64], b: &[u64], a0: usize, b0: usize, depth: u32, out: &mut Vec<Edit>) {
    if a.is_empty() && b.is_empty() {
        return;
    }
    let prefix = a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count();
    if prefix > 0 {
        out.push(Edit::Equal {
            old: a0,
            new: b0,
            len: prefix,
        });
    }
    let a_rest = &a[prefix..];
    let b_rest = &b[prefix..];
    let suffix = a_rest
        .iter()
        .rev()
        .zip(b_rest.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let a_mid = &a_rest[..a_rest.len() - suffix];
    let b_mid = &b_rest[..b_rest.len() - suffix];
    diff_middle(a_mid, b_mid, a0 + prefix, b0 + prefix, depth, out);
    if suffix > 0 {
        out.push(Edit::Equal {
            old: a0 + a.len() - suffix,
            new: b0 + b.len() - suffix,
            len: suffix,
        });
    }
}

fn diff_middle(a: &[u64], b: &[u64], a0: usize, b0: usize, depth: u32, out: &mut Vec<Edit>) {
    if a.is_empty() && b.is_empty() {
        return;
    }
    if a.is_empty() {
        out.push(Edit::Insert {
            new: b0,
            len: b.len(),
        });
        return;
    }
    if b.is_empty() {
        out.push(Edit::Delete {
            old: a0,
            len: a.len(),
        });
        return;
    }
    if !shares_any(a, b) {
        out.push(Edit::Delete {
            old: a0,
            len: a.len(),
        });
        out.push(Edit::Insert {
            new: b0,
            len: b.len(),
        });
        return;
    }
    // Anchors first: a long file with a few edits is a run of unique lines,
    // and Myers on the whole of it is quadratic.
    if depth < 32 {
        let anchors = unique_anchors(a, b);
        if !anchors.is_empty() {
            let mut prev_a = 0;
            let mut prev_b = 0;
            for (ia, ib) in anchors {
                if ia > prev_a || ib > prev_b {
                    diff_region(
                        &a[prev_a..ia],
                        &b[prev_b..ib],
                        a0 + prev_a,
                        b0 + prev_b,
                        depth + 1,
                        out,
                    );
                }
                out.push(Edit::Equal {
                    old: a0 + ia,
                    new: b0 + ib,
                    len: 1,
                });
                prev_a = ia + 1;
                prev_b = ib + 1;
            }
            if prev_a < a.len() || prev_b < b.len() {
                diff_region(
                    &a[prev_a..],
                    &b[prev_b..],
                    a0 + prev_a,
                    b0 + prev_b,
                    depth + 1,
                    out,
                );
            }
            return;
        }
    }
    if a.len() + b.len() <= 800 {
        myers(a, b, a0, b0, out);
    } else {
        greedy(a, b, a0, b0, out);
    }
}

fn shares_any(a: &[u64], b: &[u64]) -> bool {
    let (small, large) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let set: HashSet<u64> = small.iter().copied().collect();
    large.iter().any(|hash| set.contains(hash))
}

/// Lines that occur once on each side, kept in an order that rises on both.
fn unique_anchors(a: &[u64], b: &[u64]) -> Vec<(usize, usize)> {
    let mut count_a: HashMap<u64, u32> = HashMap::new();
    let mut count_b: HashMap<u64, u32> = HashMap::new();
    for hash in a {
        *count_a.entry(*hash).or_insert(0) += 1;
    }
    for hash in b {
        *count_b.entry(*hash).or_insert(0) += 1;
    }
    let mut pos_b: HashMap<u64, usize> = HashMap::new();
    for (index, hash) in b.iter().enumerate() {
        if count_a.get(hash) == Some(&1) && count_b.get(hash) == Some(&1) {
            pos_b.insert(*hash, index);
        }
    }
    let mut pairs = Vec::new();
    for (index, hash) in a.iter().enumerate() {
        if let Some(jb) = pos_b.get(hash) {
            pairs.push((index, *jb));
        }
    }
    longest_increasing_b(pairs)
}

fn longest_increasing_b(pairs: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    let mut tails: Vec<usize> = Vec::new();
    let mut prev: Vec<Option<usize>> = vec![None; pairs.len()];
    for (index, &(_, b_at)) in pairs.iter().enumerate() {
        let place = tails.partition_point(|&tail| pairs[tail].1 < b_at);
        if place > 0 {
            prev[index] = Some(tails[place - 1]);
        }
        if place == tails.len() {
            tails.push(index);
        } else {
            tails[place] = index;
        }
    }
    let mut out = Vec::new();
    let mut cursor = tails.last().copied();
    while let Some(index) = cursor {
        out.push(pairs[index]);
        cursor = prev[index];
    }
    out.reverse();
    out
}

fn myers(a: &[u64], b: &[u64], a0: usize, b0: usize, out: &mut Vec<Edit>) {
    let n = a.len();
    let m = b.len();
    let max = n + m;
    let off = max as isize;
    let mut v = vec![0isize; 2 * max + 3];
    let at = |k: isize| (k + off) as usize;
    v[at(1)] = 0;
    let mut trace: Vec<Vec<isize>> = Vec::with_capacity(max + 1);
    let mut found = None;
    for d in 0..=max {
        trace.push(v.clone());
        let mut done = false;
        let mut k = -(d as isize);
        while k <= d as isize {
            let x = if k == -(d as isize) || (k != d as isize && v[at(k - 1)] < v[at(k + 1)]) {
                v[at(k + 1)]
            } else {
                v[at(k - 1)] + 1
            };
            let mut x = x;
            let mut y = x - k;
            while (x as usize) < n && (y as usize) < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[at(k)] = x;
            if (x as usize) >= n && (y as usize) >= m {
                found = Some(d);
                done = true;
                break;
            }
            k += 2;
        }
        if done {
            break;
        }
    }
    let Some(d_end) = found else {
        out.push(Edit::Delete { old: a0, len: n });
        out.push(Edit::Insert { new: b0, len: m });
        return;
    };
    let mut segs = Vec::new();
    let mut x = n as isize;
    let mut y = m as isize;
    for d in (0..=d_end).rev() {
        let snap = &trace[d];
        let k = x - y;
        let prev_k = if k == -(d as isize) || (k != d as isize && snap[at(k - 1)] < snap[at(k + 1)])
        {
            k + 1
        } else {
            k - 1
        };
        let prev_x = snap[at(prev_k)];
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            segs.push(Edit::Equal {
                old: a0 + (x as usize) - 1,
                new: b0 + (y as usize) - 1,
                len: 1,
            });
            x -= 1;
            y -= 1;
        }
        if d > 0 {
            if x == prev_x {
                segs.push(Edit::Insert {
                    new: b0 + (y as usize) - 1,
                    len: 1,
                });
                y -= 1;
            } else {
                segs.push(Edit::Delete {
                    old: a0 + (x as usize) - 1,
                    len: 1,
                });
                x -= 1;
            }
        }
    }
    segs.reverse();
    out.extend(segs);
}

fn greedy(a: &[u64], b: &[u64], a0: usize, b0: usize, out: &mut Vec<Edit>) {
    let mut positions: HashMap<u64, Vec<usize>> = HashMap::new();
    for (index, hash) in b.iter().enumerate() {
        positions.entry(*hash).or_default().push(index);
    }
    let mut cursor: HashMap<u64, usize> = HashMap::new();
    let mut matches: Vec<(usize, usize)> = Vec::new();
    let mut next_b = 0usize;
    for (ia, hash) in a.iter().enumerate() {
        let Some(spots) = positions.get(hash) else {
            continue;
        };
        let at = cursor.entry(*hash).or_insert(0);
        while *at < spots.len() && spots[*at] < next_b {
            *at += 1;
        }
        if *at < spots.len() {
            let ib = spots[*at];
            *at += 1;
            matches.push((ia, ib));
            next_b = ib + 1;
        }
    }
    let mut prev_a = 0usize;
    let mut prev_b = 0usize;
    for (ia, ib) in matches {
        if ia > prev_a {
            out.push(Edit::Delete {
                old: a0 + prev_a,
                len: ia - prev_a,
            });
        }
        if ib > prev_b {
            out.push(Edit::Insert {
                new: b0 + prev_b,
                len: ib - prev_b,
            });
        }
        out.push(Edit::Equal {
            old: a0 + ia,
            new: b0 + ib,
            len: 1,
        });
        prev_a = ia + 1;
        prev_b = ib + 1;
    }
    if prev_a < a.len() {
        out.push(Edit::Delete {
            old: a0 + prev_a,
            len: a.len() - prev_a,
        });
    }
    if prev_b < b.len() {
        out.push(Edit::Insert {
            new: b0 + prev_b,
            len: b.len() - prev_b,
        });
    }
}

fn coalesce(edits: Vec<Edit>) -> Vec<Edit> {
    let mut out: Vec<Edit> = Vec::new();
    for edit in edits {
        let len = match edit {
            Edit::Equal { len, .. } | Edit::Delete { len, .. } | Edit::Insert { len, .. } => len,
        };
        if len == 0 {
            continue;
        }
        match (out.last_mut(), edit) {
            (
                Some(Edit::Equal { old, new, len }),
                Edit::Equal {
                    old: o,
                    new: n,
                    len: add,
                },
            ) if *old + *len == o && *new + *len == n => *len += add,
            (Some(Edit::Delete { old, len }), Edit::Delete { old: o, len: add })
                if *old + *len == o =>
            {
                *len += add
            }
            (Some(Edit::Insert { new, len }), Edit::Insert { new: n, len: add })
                if *new + *len == n =>
            {
                *len += add
            }
            (_, edit) => out.push(edit),
        }
    }
    out
}

fn edits_cover(a: &[u64], b: &[u64], edits: &[Edit]) -> bool {
    let mut ai = 0usize;
    let mut built = 0usize;
    for edit in edits {
        match *edit {
            Edit::Equal { old, new, len } => {
                if old != ai || new != built || old + len > a.len() || new + len > b.len() {
                    return false;
                }
                for k in 0..len {
                    if a[old + k] != b[new + k] {
                        return false;
                    }
                }
                ai += len;
                built += len;
            }
            Edit::Delete { old, len } => {
                if old != ai || old + len > a.len() {
                    return false;
                }
                ai += len;
            }
            Edit::Insert { new, len } => {
                if new != built || new + len > b.len() {
                    return false;
                }
                built += len;
            }
        }
    }
    ai == a.len() && built == b.len()
}

#[derive(Clone, Copy)]
enum Kind {
    Equal,
    Delete,
    Insert,
}

struct Op {
    kind: Kind,
    old: usize,
    new: usize,
}

fn expand_edits(edits: &[Edit]) -> Vec<Op> {
    let mut ops = Vec::new();
    let mut o = 0usize;
    let mut n = 0usize;
    for edit in edits {
        match *edit {
            Edit::Equal { old, new, len } => {
                debug_assert_eq!(old, o);
                debug_assert_eq!(new, n);
                for k in 0..len {
                    ops.push(Op {
                        kind: Kind::Equal,
                        old: o + k,
                        new: n + k,
                    });
                }
                o += len;
                n += len;
            }
            Edit::Delete { old, len } => {
                debug_assert_eq!(old, o);
                for k in 0..len {
                    ops.push(Op {
                        kind: Kind::Delete,
                        old: o + k,
                        new: n,
                    });
                }
                o += len;
            }
            Edit::Insert { new, len } => {
                debug_assert_eq!(new, n);
                for k in 0..len {
                    ops.push(Op {
                        kind: Kind::Insert,
                        old: o,
                        new: n + k,
                    });
                }
                n += len;
            }
        }
    }
    ops
}

fn build_hunks(
    path: &str,
    old: &[RawLine],
    new: &[RawLine],
    edits: &[Edit],
    context: usize,
) -> FileDiff {
    let ops = expand_edits(edits);
    let interesting = interesting_ops(&ops, context);
    let mut gaps = vec![Gap { lines: Vec::new() }];
    let mut hunks = Vec::new();
    let mut index = 0;
    while index < ops.len() {
        if !interesting[index] {
            gaps.last_mut()
                .expect("a gap is open")
                .lines
                .push(line_from_op(&ops[index], old, new));
            index += 1;
            continue;
        }
        let start = index;
        while index < ops.len() && interesting[index] {
            index += 1;
        }
        hunks.push(hunk_from_ops(&ops[start..index], old, new));
        gaps.push(Gap { lines: Vec::new() });
    }
    let added = hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.kind == LineKind::Added)
        .count();
    let removed = hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter(|line| line.kind == LineKind::Removed)
        .count();
    FileDiff {
        path: path.to_string(),
        binary: false,
        added,
        removed,
        hunks,
        gaps,
    }
}

fn interesting_ops(ops: &[Op], context: usize) -> Vec<bool> {
    let mut mark = vec![0i32; ops.len() + 1];
    for (index, op) in ops.iter().enumerate() {
        if matches!(op.kind, Kind::Equal) {
            continue;
        }
        let from = index.saturating_sub(context);
        let to = (index + context + 1).min(ops.len());
        mark[from] += 1;
        mark[to] -= 1;
    }
    let mut out = vec![false; ops.len()];
    let mut open = 0i32;
    for index in 0..ops.len() {
        open += mark[index];
        out[index] = open > 0;
    }
    out
}

fn line_from_op(op: &Op, old: &[RawLine], new: &[RawLine]) -> DiffLine {
    match op.kind {
        Kind::Equal => {
            let raw = &new[op.new];
            DiffLine {
                kind: LineKind::Context,
                old_no: Some(op.old + 1),
                new_no: Some(op.new + 1),
                text: raw.text.clone(),
                highlight: Vec::new(),
                no_newline: raw.ending == Ending::None,
            }
        }
        Kind::Delete => {
            let raw = &old[op.old];
            DiffLine {
                kind: LineKind::Removed,
                old_no: Some(op.old + 1),
                new_no: None,
                text: raw.text.clone(),
                highlight: Vec::new(),
                no_newline: raw.ending == Ending::None,
            }
        }
        Kind::Insert => {
            let raw = &new[op.new];
            DiffLine {
                kind: LineKind::Added,
                old_no: None,
                new_no: Some(op.new + 1),
                text: raw.text.clone(),
                highlight: Vec::new(),
                no_newline: raw.ending == Ending::None,
            }
        }
    }
}

fn hunk_from_ops(ops: &[Op], old: &[RawLine], new: &[RawLine]) -> Hunk {
    let old_start = ops[0].old;
    let new_start = ops[0].new;
    let old_count = ops
        .iter()
        .filter(|op| !matches!(op.kind, Kind::Insert))
        .count();
    let new_count = ops
        .iter()
        .filter(|op| !matches!(op.kind, Kind::Delete))
        .count();
    let mut lines: Vec<DiffLine> = ops.iter().map(|op| line_from_op(op, old, new)).collect();
    highlight_pairs(&mut lines);
    let id = hunk_id(old_start, new_start, &lines);
    Hunk {
        id,
        old_start,
        old_count,
        new_start,
        new_count,
        lines,
    }
}

fn hunk_id(old_start: usize, new_start: usize, lines: &[DiffLine]) -> HunkId {
    let mut hash = Fnv::new();
    hash.u64(old_start as u64);
    hash.u64(new_start as u64);
    for line in lines {
        let tag = match line.kind {
            LineKind::Context => continue,
            LineKind::Added => 1,
            LineKind::Removed => 2,
        };
        hash.byte(tag);
        hash.bytes(line.text.as_bytes());
        hash.byte(u8::from(line.no_newline));
    }
    HunkId(hash.finish())
}

fn highlight_pairs(lines: &mut [DiffLine]) {
    let mut index = 0;
    while index < lines.len() {
        if lines[index].kind == LineKind::Context {
            index += 1;
            continue;
        }
        let start = index;
        while index < lines.len() && lines[index].kind != LineKind::Context {
            index += 1;
        }
        paint_block(&mut lines[start..index]);
    }
}

fn paint_block(block: &mut [DiffLine]) {
    let removed: Vec<usize> = block
        .iter()
        .enumerate()
        .filter(|(_, line)| line.kind == LineKind::Removed)
        .map(|(index, _)| index)
        .collect();
    let added: Vec<usize> = block
        .iter()
        .enumerate()
        .filter(|(_, line)| line.kind == LineKind::Added)
        .map(|(index, _)| index)
        .collect();
    if removed.len() > 2_000 || added.len() > 2_000 {
        for index in removed.into_iter().chain(added) {
            let len = block[index].text.len();
            if len > 0 {
                block[index].highlight = span_covering(len);
            }
        }
        return;
    }
    for (ri, ai) in removed.iter().zip(&added) {
        let (left, right) = word_diff(&block[*ri].text, &block[*ai].text);
        block[*ri].highlight = left;
        block[*ai].highlight = right;
    }
}

fn word_diff(left: &str, right: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let a = word_spans(left);
    let b = word_spans(right);
    if a.len() > 64 || b.len() > 64 {
        return (whole(left), whole(right));
    }
    let ah: Vec<u64> = a.iter().map(|(hash, _, _)| *hash).collect();
    let bh: Vec<u64> = b.iter().map(|(hash, _, _)| *hash).collect();
    let edits = diff_hashes(&ah, &bh);
    if !edits_cover(&ah, &bh, &edits) {
        return (whole(left), whole(right));
    }
    let mut left_ranges = Vec::new();
    let mut right_ranges = Vec::new();
    for edit in edits {
        match edit {
            Edit::Equal { .. } => {}
            Edit::Delete { old, len } => {
                for span in &a[old..old + len] {
                    left_ranges.push(span.1..span.2);
                }
            }
            Edit::Insert { new, len } => {
                for span in &b[new..new + len] {
                    right_ranges.push(span.1..span.2);
                }
            }
        }
    }
    (merge_ranges(left_ranges), merge_ranges(right_ranges))
}

fn whole(text: &str) -> Vec<Range<usize>> {
    span_covering(text.len())
}

/// One highlight covering `0..len`. Built by push so it is a vec of ranges,
/// not the integers in the range.
fn span_covering(len: usize) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    if len > 0 {
        spans.push(0..len);
    }
    spans
}

fn word_spans(text: &str) -> Vec<(u64, usize, usize)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let start = index;
        let ch = text[index..].chars().next().expect("index is on a char");
        if ch.is_ascii_whitespace() {
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
        } else if ch.is_ascii_alphanumeric() || ch == '_' {
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
        } else {
            index += ch.len_utf8();
        }
        let mut hash = Fnv::new();
        hash.bytes(&text.as_bytes()[start..index]);
        out.push((hash.finish(), start, index));
    }
    out
}

fn merge_ranges(ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        if let Some(prev) = out.last_mut()
            && range.start <= prev.end
        {
            prev.end = prev.end.max(range.end);
            continue;
        }
        out.push(range);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(context: usize) -> DiffOptions {
        DiffOptions {
            context,
            max_lines: 4_000,
        }
    }

    fn ids(file: &FileDiff) -> Vec<HunkId> {
        file.hunks.iter().map(|hunk| hunk.id).collect()
    }

    #[test]
    fn empty_files_have_no_hunks() {
        let file = compute("a.txt", "", "", opts(3));
        assert!(file.hunks.is_empty());
        assert!(!file.binary);
        assert_eq!(apply("", "", "", &[], opts(3)).unwrap(), "");
        assert_eq!(layout(&file, &[], 10), vec![DiffRow::Unchanged]);
    }

    #[test]
    fn a_middle_line_changes_and_round_trips() {
        let before = "a\nb\nc\n";
        let after = "a\nx\nc\n";
        let file = compute("a.txt", before, after, opts(3));
        assert_eq!((file.added, file.removed), (1, 1));
        assert_eq!(file.hunks.len(), 1);
        let changed: Vec<_> = file.hunks[0]
            .lines
            .iter()
            .filter(|line| line.kind != LineKind::Context)
            .map(|line| (line.kind, line.text.as_str(), line.old_no, line.new_no))
            .collect();
        assert_eq!(
            changed,
            vec![
                (LineKind::Removed, "b", Some(2), None),
                (LineKind::Added, "x", None, Some(2)),
            ]
        );
        let keep = ids(&file);
        assert_eq!(apply(before, after, after, &keep, opts(3)).unwrap(), after);
        assert_eq!(apply(before, after, after, &[], opts(3)).unwrap(), before);
        assert_eq!(
            compute("a.txt", before, after, opts(3)).hunks[0].id,
            keep[0]
        );
    }

    #[test]
    fn keep_one_hunk_of_two_and_crlf_endings_survive() {
        let before = "a\r\nb\r\nc\r\nd\r\ne\r\n";
        let after = "a\r\nB\r\nc\r\nd\r\nE\r\n";
        let options = opts(0);
        let file = compute("a.txt", before, after, options);
        assert_eq!(file.hunks.len(), 2, "{file:?}");
        let keep = [file.hunks[0].id];
        assert_eq!(
            apply(before, after, after, &keep, options).unwrap(),
            "a\r\nB\r\nc\r\nd\r\ne\r\n"
        );
        assert!(matches!(
            apply(before, after, "tampered", &keep, options),
            Err(ApplyError::FileChanged)
        ));
        assert!(matches!(
            apply(before, after, after, &[HunkId(0)], options),
            Err(ApplyError::UnknownHunk(_))
        ));
    }

    #[test]
    fn no_trailing_newline_is_a_change_and_round_trips() {
        let before = "a\nb";
        let after = "a\nb\n";
        let file = compute("a.txt", before, after, opts(3));
        assert_eq!(file.removed, 1);
        assert_eq!(file.added, 1);
        assert!(file.hunks[0].lines.iter().any(|line| line.no_newline));
        let keep = ids(&file);
        assert_eq!(apply(before, after, after, &keep, opts(3)).unwrap(), after);
        assert_eq!(apply(before, after, after, &[], opts(3)).unwrap(), before);
    }

    #[test]
    fn creating_and_deleting_a_file() {
        let options = opts(3);
        let created = compute("a.txt", "", "hi\n", options);
        assert_eq!(created.added, 1);
        assert_eq!(
            apply("", "hi\n", "hi\n", &ids(&created), options).unwrap(),
            "hi\n"
        );
        assert_eq!(apply("", "hi\n", "hi\n", &[], options).unwrap(), "");
        let removed = compute("a.txt", "hi\n", "", options);
        assert_eq!(removed.removed, 1);
        assert_eq!(apply("hi\n", "", "", &[], options).unwrap(), "hi\n");
        assert_eq!(apply("hi\n", "", "", &ids(&removed), options).unwrap(), "");
    }

    #[test]
    fn word_highlights_mark_the_changed_word_only() {
        let file = compute("a.txt", "alpha beta gamma\n", "alpha BETA gamma\n", opts(3));
        let removed = file.hunks[0]
            .lines
            .iter()
            .find(|line| line.kind == LineKind::Removed)
            .unwrap();
        let added = file.hunks[0]
            .lines
            .iter()
            .find(|line| line.kind == LineKind::Added)
            .unwrap();
        assert_eq!(removed.highlight, vec![6..10]);
        assert_eq!(added.highlight, vec![6..10]);
        assert_eq!(&removed.text[6..10], "beta");
        assert_eq!(&added.text[6..10], "BETA");
    }

    #[test]
    fn context_collapses_the_unchanged_middle() {
        let before = "a\nb\nc\nd\ne\nf\ng\nh\ni\n";
        let after = "a\nb\nC\nd\ne\nf\ng\nH\ni\n";
        let file = compute("src/auth.rs", before, after, opts(1));
        assert_eq!(file.hunks.len(), 2);
        let rows = layout(&file, &[], 100);
        let collapses: Vec<_> = rows
            .iter()
            .filter_map(|row| match row {
                DiffRow::Collapse { lines, .. } => Some(*lines),
                _ => None,
            })
            .collect();
        assert_eq!(collapses, vec![1, 2]);
        let open = layout(&file, &[false, true, false], 100);
        assert!(
            open.iter()
                .any(|row| matches!(row, DiffRow::GapLine { .. }))
        );
        let capped = layout(&file, &[], 2);
        assert!(matches!(capped.last(), Some(DiffRow::More { lines }) if *lines > 0));
    }

    #[test]
    fn binary_files_are_one_decision() {
        let options = opts(3);
        let file = compute("a.bin", "a\0b", "a\0c", options);
        assert!(file.binary);
        assert_eq!(file.hunks.len(), 1);
        assert_eq!(layout(&file, &[], 10), vec![DiffRow::Binary]);
        let id = file.hunks[0].id;
        assert_eq!(
            apply("a\0b", "a\0c", "a\0c", &[id], options).unwrap(),
            "a\0c"
        );
        assert_eq!(apply("a\0b", "a\0c", "a\0c", &[], options).unwrap(), "a\0b");
        assert!(matches!(
            apply("a\0b", "a\0c", "a\0cX", &[id], options),
            Err(ApplyError::FileChanged)
        ));
        let same = compute("a.bin", "a\0b", "a\0b", options);
        assert!(same.hunks.is_empty());
        assert_eq!(layout(&same, &[], 10), vec![DiffRow::Binary]);
    }

    #[test]
    fn duplicate_lines_still_round_trip() {
        let before = "s\ns\nx\ns\n";
        let after = "s\ns\nX\ns\n";
        let options = opts(2);
        let file = compute("a.txt", before, after, options);
        assert_eq!((file.added, file.removed), (1, 1));
        assert_eq!(
            apply(before, after, after, &ids(&file), options).unwrap(),
            after
        );
        assert_eq!(apply(before, after, after, &[], options).unwrap(), before);
    }

    #[test]
    fn twenty_thousand_lines_stay_under_the_time_bound() {
        let mut before = String::with_capacity(20_000 * 32);
        let mut after = String::with_capacity(20_000 * 32);
        for i in 0..20_000 {
            let line = format!("line {i} the quick brown fox\n");
            before.push_str(&line);
            if i == 100 || i == 15_000 {
                after.push_str(&format!("line {i} CHANGED fox\n"));
            } else {
                after.push_str(&line);
            }
        }
        let started = std::time::Instant::now();
        let identical = compute("big.txt", &before, &before, DiffOptions::default());
        let changed = compute("big.txt", &before, &after, DiffOptions::default());
        let elapsed = started.elapsed();
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "20k-line diff took {elapsed:?}"
        );
        assert!(identical.hunks.is_empty());
        assert_eq!((changed.added, changed.removed), (2, 2));
        let options = DiffOptions::default();
        assert_eq!(
            apply(&before, &after, &after, &ids(&changed), options).unwrap(),
            after
        );
        assert_eq!(
            apply(&before, &after, &after, &[], options).unwrap(),
            before
        );
        let _ = layout(&changed, &[], 50);
    }
}
