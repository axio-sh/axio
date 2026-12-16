//! Display width and layout by grapheme cluster.
//!
//! Widths come from the Unicode East Asian width and emoji presentation
//! tables, measured per extended grapheme cluster, so combining marks,
//! variation selectors and ZWJ sequences take the width of the cluster
//! they belong to. Layout never splits a cluster.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::style::Style;

/// Tab stops are every eight columns from the start of a line.
const TAB_STOP: usize = 8;

/// A cluster longer than this many bytes is shown as U+FFFD. The longest
/// emoji sequences are about 35 bytes; longer clusters are stacks of
/// combining marks that would draw outside their cell.
const MAX_CLUSTER: usize = 64;

/// The cells a grapheme cluster takes up: 0, 1 or 2.
pub fn cluster_width(cluster: &str) -> usize {
    cluster.width().min(2)
}

/// The cells a cluster takes up as the renderer draws it: an overlong
/// cluster shows as one U+FFFD.
pub(crate) fn cell_width(cluster: &str) -> usize {
    if cluster.len() > MAX_CLUSTER {
        1
    } else {
        cluster_width(cluster)
    }
}

/// The cells a line of text takes up, without tabs or controls.
pub fn width(text: &str) -> usize {
    text.graphemes(true).map(cluster_width).sum()
}

/// Split a line without tabs or controls at the last whole cluster that fits.
pub fn split_at_width(text: &str, width: usize) -> (&str, &str) {
    let mut cells = 0;
    for (index, cluster) in text.grapheme_indices(true) {
        cells += cell_width(cluster);
        if cells > width {
            return text.split_at(index);
        }
    }
    (text, "")
}

/// Byte ranges in the original text for case-insensitive search. A hit
/// inside a grapheme highlights the whole cluster, even if folding grew it.
pub fn match_ranges(text: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let folded = text.to_lowercase();
    let query = query.to_lowercase();
    let mut hits = folded.match_indices(&query).peekable();
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    let mut offset = 0;
    for (at, cluster) in text.grapheme_indices(true) {
        let end = offset
            + cluster
                .chars()
                .flat_map(char::to_lowercase)
                .map(char::len_utf8)
                .sum::<usize>();
        while hits
            .peek()
            .is_some_and(|(start, _)| start + query.len() <= offset)
        {
            hits.next();
        }
        let Some(&(start, _)) = hits.peek() else {
            break;
        };
        if start < end {
            if let Some(previous) = ranges.last_mut().filter(|r| start < offset && r.end == at) {
                previous.end += cluster.len();
            } else {
                ranges.push(at..at + cluster.len());
            }
        }
        offset = end;
    }
    ranges
}

/// Unmatched word and punctuation spans on one side of a replacement.
/// Break ties consistently when the other side is rendered.
/// Limit the longest-common-subsequence table even on generated files.
pub fn changed_words(text: &str, other: &str) -> Vec<std::ops::Range<usize>> {
    const MAX: usize = 128;
    if text.len() > 4096 || other.len() > 4096 || text == other {
        return Vec::new();
    }
    let a: Vec<_> = text.split_word_bound_indices().take(MAX + 1).collect();
    let b: Vec<_> = other.split_word_bounds().take(MAX + 1).collect();
    if a.len() > MAX || b.len() > MAX {
        return Vec::new();
    }
    let stride = b.len() + 1;
    let mut lengths = vec![0u8; (a.len() + 1) * stride];
    for (i, (_, word)) in a.iter().enumerate().rev() {
        for (j, other) in b.iter().enumerate().rev() {
            let at = i * stride + j;
            lengths[at] = if word == other {
                1 + lengths[at + stride + 1]
            } else {
                lengths[at + stride].max(lengths[at + 1])
            };
        }
    }
    let prefer_other = text < other;
    let (mut i, mut j) = (0, 0);
    let mut changed = Vec::new();
    while let Some(&(start, word)) = a.get(i) {
        let at = i * stride + j;
        if b.get(j) == Some(&word) {
            j += 1;
        } else if j < b.len()
            && (lengths[at + 1] > lengths[at + stride]
                || (lengths[at + 1] == lengths[at + stride] && prefer_other))
        {
            j += 1;
            continue;
        } else {
            changed.push(start..start + word.len());
        }
        i += 1;
    }
    changed
}

/// Appends a count with thousands separated by commas, such as `1,240`.
pub(crate) fn push_grouped(text: &mut String, count: usize) {
    let digits = count.to_string();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
}

/// Styled text: one piece of a line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Span<'a> {
    pub text: &'a str,
    pub style: Style,
}

impl<'a> Span<'a> {
    pub fn new(text: &'a str, style: Style) -> Self {
        Span { text, style }
    }
}

/// Calls `visit` with each cluster of a line that takes up space, its
/// width and its style, until it returns false. Tabs become spaces to the
/// next stop and zero-width clusters are skipped.
pub(crate) fn clusters<'a>(
    spans: &[Span<'a>],
    mut visit: impl FnMut(&'a str, usize, Style) -> bool,
) {
    let mut column = 0;
    for span in spans {
        for cluster in span.text.graphemes(true) {
            if cluster == "\t" {
                let spaces = TAB_STOP - column % TAB_STOP;
                for _ in 0..spaces {
                    if !visit(" ", 1, span.style) {
                        return;
                    }
                }
                column += spaces;
                continue;
            }
            let (cluster, width) = if cluster.len() > MAX_CLUSTER {
                ("\u{fffd}", 1)
            } else {
                (cluster, cluster_width(cluster))
            };
            if width == 0 {
                continue;
            }
            if !visit(cluster, width, span.style) {
                return;
            }
            column += width;
        }
    }
}

/// One row of cells. A wide cluster takes two cells: the cluster, then a
/// continuation cell with no text.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Row {
    text: String,
    cells: Vec<Cell>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Cell {
    start: u32,
    len: u32,
    /// 1 or 2 for a cluster, 0 for the continuation of a wide one.
    width: u8,
    style: Style,
}

/// Rows laid out earlier, kept for their buffers so later layouts reuse
/// them instead of allocating.
#[derive(Debug, Default)]
pub(crate) struct Pool(Vec<Row>);

impl Pool {
    /// Rows kept at most.
    const KEEP: usize = 64;

    /// A pool with room for every row it keeps, so it never grows.
    pub(crate) fn new() -> Pool {
        Pool(Vec::with_capacity(Self::KEEP))
    }

    /// An empty row with room for about `bytes` of text in `cells` cells.
    fn take(&mut self, bytes: usize, cells: usize) -> Row {
        match self.0.pop() {
            Some(mut row) => {
                row.text.clear();
                row.cells.clear();
                row
            }
            None => Row {
                text: String::with_capacity(bytes),
                cells: Vec::with_capacity(cells),
            },
        }
    }

    /// Returns a row just taken and not used, so the next take gets it
    /// back.
    pub(crate) fn put(&mut self, row: Row) {
        if self.0.len() < Self::KEEP {
            self.0.push(row);
        }
    }

    /// Keeps rows that are no longer shown, leaving `rows` empty. They
    /// come back in the same order, so a layout like the last one gets
    /// each row back with the room it needed before.
    pub(crate) fn give(&mut self, rows: &mut Vec<Row>) {
        rows.truncate(Self::KEEP.saturating_sub(self.0.len()));
        self.0.extend(rows.drain(..).rev());
    }
}

impl Row {
    /// The cells the row takes up.
    pub fn width(&self) -> usize {
        self.cells.len()
    }

    /// The row's text.
    #[cfg(test)]
    pub fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn push(&mut self, cluster: &str, width: usize, style: Style) {
        let start = self.text.len() as u32;
        self.text.push_str(cluster);
        let len = cluster.len() as u32;
        self.cells.push(Cell {
            start,
            len,
            width: width as u8,
            style,
        });
        if width == 2 {
            self.cells.push(Cell {
                start: start + len,
                len: 0,
                width: 0,
                style,
            });
        }
    }

    /// Adds the clusters of `spans`, laid out as [`clusters`] does.
    pub(crate) fn push_spans(&mut self, spans: &[Span]) {
        clusters(spans, |cluster, width, style| {
            self.push(cluster, width, style);
            true
        });
    }

    /// Adds the cells of another row.
    pub(crate) fn append(&mut self, other: &Row) {
        for column in 0..other.width() {
            let (text, width, style) = other.cell(column);
            if width > 0 {
                self.push(text, width, style);
            }
        }
    }

    /// Removes the cells from `column` on, which must start a cluster.
    fn truncate(&mut self, column: usize) {
        if let Some(cell) = self.cells.get(column) {
            self.text.truncate(cell.start as usize);
            self.cells.truncate(column);
        }
    }

    /// Removes trailing spaces.
    fn trim_end(&mut self) {
        while self.cells.last().is_some_and(|cell| cell.width == 1) && self.text.ends_with(' ') {
            self.truncate(self.cells.len() - 1);
        }
    }

    pub(crate) fn push_spaces(&mut self, count: usize) {
        for _ in 0..count {
            self.push(" ", 1, Style::PLAIN);
        }
    }

    /// The cluster at a cell, its width (0 for a continuation) and style.
    pub(crate) fn cell(&self, column: usize) -> (&str, usize, Style) {
        let cell = self.cells[column];
        let text = &self.text[cell.start as usize..(cell.start + cell.len) as usize];
        (text, usize::from(cell.width), cell.style)
    }

    /// Whether a cell shows the same thing in both rows.
    pub(crate) fn same_cell(&self, other: &Row, column: usize) -> bool {
        column < self.cells.len()
            && column < other.cells.len()
            && self.cell(column) == other.cell(column)
    }
}

/// Lays out a line as rows at most `width` cells wide. It breaks after
/// spaces where it can and between clusters where it must, and drops the
/// spaces at a break. Rows after the first start with `indent` spaces.
/// New rows come from `pool` where it has any.
pub(crate) fn wrap(
    spans: &[Span],
    width: usize,
    indent: usize,
    rows: &mut Vec<Row>,
    pool: &mut Pool,
) {
    let width = width.max(1);
    let indent = if indent < width { indent } else { 0 };
    // Each row is sized for what is left of the text, up to a row of
    // two-byte clusters, so most rows never grow.
    let mut left: usize = spans.iter().map(|span| span.text.len()).sum();
    let mut fresh = |left: usize| pool.take(left.min(width.saturating_mul(2)), left.min(width));
    let mut row = fresh(left);
    // The cell where the current word starts, if a space precedes it on
    // this row, so the row can break there.
    let mut word: Option<usize> = None;
    // Spaces at the start of a row after a break are dropped.
    let mut skip_spaces = false;
    let mut first = true;
    clusters(spans, |cluster, cells, style| {
        let space = cluster == " ";
        if space && skip_spaces {
            return true;
        }
        skip_spaces = false;
        if row.width() + cells > width {
            // The word that moves down is already counted out of `left`.
            let moved = match word {
                Some(start) if !space => row.text.len() - row.cells[start].start as usize,
                _ => 0,
            };
            let mut next = fresh(left + indent + moved);
            next.push_spaces(indent);
            if space {
                skip_spaces = true;
            } else if let Some(start) = word.take() {
                for column in start..row.width() {
                    let (text, cells, style) = row.cell(column);
                    if cells > 0 {
                        next.push(text, cells, style);
                    }
                }
                row.truncate(start);
            }
            row.trim_end();
            rows.push(std::mem::replace(&mut row, next));
            first = false;
            if space {
                return true;
            }
            if row.width() + cells > width {
                // Only a wide cluster with no room beside the indent gets here.
                row.push("\u{fffd}", 1, style);
                return true;
            }
        }
        if space {
            word = None;
        } else if word.is_none() && row.width() > if first { 0 } else { indent } {
            let before = row.width() - 1;
            if row.cell(before).0 == " " {
                word = Some(row.width());
            }
        }
        row.push(cluster, cells, style);
        left = left.saturating_sub(cluster.len());
        true
    });
    rows.push(row);
}

/// Lays out a line as one row at most `width` cells wide, ending in `…`
/// when it does not fit.
pub(crate) fn truncate(spans: &[Span], width: usize, pool: &mut Pool) -> Row {
    let bytes: usize = spans.iter().map(|span| span.text.len()).sum();
    let mut row = pool.take(bytes.min(width.saturating_mul(2)), bytes.min(width));
    let mut over = false;
    clusters(spans, |cluster, cells, style| {
        if row.width() + cells > width {
            over = true;
            return false;
        }
        row.push(cluster, cells, style);
        true
    });
    if over && width > 0 {
        let mut style = Style::PLAIN;
        while row.width() > width - 1 {
            let mut last = row.width() - 1;
            if row.cell(last).1 == 0 {
                last -= 1;
            }
            style = row.cell(last).2;
            row.truncate(last);
        }
        if let Some(last) = row.width().checked_sub(1) {
            style = row.cell(last).2;
        }
        row.push("…", 1, style);
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> [Span<'_>; 1] {
        [Span::new(text, Style::PLAIN)]
    }

    fn wrapped(text: &str, width: usize, indent: usize) -> Vec<String> {
        let mut rows = Vec::new();
        wrap(&plain(text), width, indent, &mut rows, &mut Pool::default());
        for row in &rows {
            assert!(row.width() <= width, "{row:?} is wider than {width}");
        }
        rows.iter().map(|row| row.text().to_owned()).collect()
    }

    #[test]
    fn splitting_to_fit_keeps_clusters_and_path_spaces() {
        let text = "a  👩‍💻 café";
        assert_eq!(split_at_width(text, 4), ("a  ", "👩‍💻 café"));
        assert_eq!(split_at_width(text, 5), ("a  👩‍💻", " café"));
        assert_eq!(split_at_width("e\u{301}b", 1), ("e\u{301}", "b"));
        assert_eq!(split_at_width(text, 0), ("", text));
        assert_eq!(split_at_width(text, 50), (text, ""));
    }

    #[test]
    fn clusters_take_their_unicode_width() {
        assert_eq!(width("abc"), 3);
        assert_eq!(width("漢字"), 4);
        assert_eq!(width("e\u{301}"), 1, "combining acute accent");
        assert_eq!(width("\u{1f600}"), 2, "emoji");
        assert_eq!(
            width("\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}"),
            2,
            "ZWJ family"
        );
        assert_eq!(width("\u{1f1ef}\u{1f1f5}"), 2, "regional indicator flag");
        assert_eq!(cluster_width("\u{200b}"), 0, "zero-width space");
    }

    #[test]
    fn rows_record_wide_clusters_as_two_cells() {
        let mut row = Row::default();
        row.push("漢", 2, Style::PLAIN);
        row.push("a", 1, Style::PLAIN.bold());
        assert_eq!(row.width(), 3);
        assert_eq!(row.cell(0), ("漢", 2, Style::PLAIN));
        assert_eq!(row.cell(1), ("", 0, Style::PLAIN));
        assert_eq!(row.cell(2), ("a", 1, Style::PLAIN.bold()));
        assert_eq!(row.text(), "漢a");
    }

    #[test]
    fn tabs_expand_to_stops_and_zero_width_clusters_are_skipped() {
        let mut seen = String::new();
        clusters(&plain("a\tb\u{200b}c\t"), |cluster, _, _| {
            seen.push_str(cluster);
            true
        });
        assert_eq!(seen, "a       bc      ");
    }

    #[test]
    fn overlong_clusters_become_a_replacement_character() {
        let zalgo = format!("a{}", "\u{301}".repeat(40));
        let mut seen = Vec::new();
        clusters(&plain(&zalgo), |cluster, width, _| {
            seen.push((cluster.to_owned(), width));
            true
        });
        assert_eq!(seen, [("\u{fffd}".to_owned(), 1)]);
    }

    #[test]
    fn wrapping_breaks_after_spaces_and_drops_them() {
        assert_eq!(
            wrapped("the quick brown fox jumps", 10, 0),
            ["the quick", "brown fox", "jumps"]
        );
        assert_eq!(wrapped("", 10, 0), [""]);
        assert_eq!(wrapped("  indented", 20, 0), ["  indented"]);
    }

    #[test]
    fn long_words_break_between_clusters() {
        assert_eq!(
            wrapped("src/a/very/long/path/name.rs", 10, 0),
            ["src/a/very", "/long/path", "/name.rs"]
        );
        // A word too long for any row starts on its own row, then breaks.
        assert_eq!(
            wrapped("ab 漢字漢字漢字", 5, 0),
            ["ab", "漢字", "漢字", "漢字"]
        );
    }

    #[test]
    fn wide_clusters_never_split_at_the_edge() {
        // Five columns hold two wide clusters; the third moves down.
        assert_eq!(wrapped("漢字漢字", 5, 0), ["漢字", "漢字"]);
        assert_eq!(
            wrapped("e\u{301}e\u{301}e\u{301}", 2, 0),
            ["e\u{301}e\u{301}", "e\u{301}"]
        );
    }

    #[test]
    fn continuation_rows_are_indented() {
        assert_eq!(
            wrapped("one two three four", 9, 2),
            ["one two", "  three", "  four"]
        );
    }

    #[test]
    fn truncation_ends_in_an_ellipsis_on_a_cluster_boundary() {
        let row = truncate(&plain("Reading 6 files"), 40, &mut Pool::default());
        assert_eq!(row.text(), "Reading 6 files");
        let row = truncate(&plain("Reading 6 files"), 10, &mut Pool::default());
        assert_eq!(row.text(), "Reading 6…");
        assert_eq!(row.width(), 10);
        // A wide cluster that would cross the limit is dropped whole.
        let row = truncate(&plain("ab漢字"), 4, &mut Pool::default());
        assert_eq!(row.text(), "ab…");
        assert_eq!(row.width(), 3);
        assert_eq!(truncate(&plain("abc"), 0, &mut Pool::default()).width(), 0);
    }

    #[test]
    fn adjacent_search_results_are_individually_navigable() {
        assert_eq!(match_ranges("aAa", "a"), [0..1, 1..2, 2..3]);
    }

    #[test]
    fn changed_words_keep_shared_tokens_and_unicode_clusters_whole() {
        let old = "let old = café + 42;";
        let new = "let fresh = café + 52;";
        let spans: Vec<_> = changed_words(old, new)
            .into_iter()
            .map(|r| &old[r])
            .collect();
        assert_eq!(spans, ["old", "42"]);
        let emoji = "a 👩‍💻 e\u{301}";
        let spans: Vec<_> = changed_words(emoji, "a 🙂 e")
            .into_iter()
            .map(|r| &emoji[r])
            .collect();
        assert_eq!(spans, ["👩‍💻", "e\u{301}"]);
        assert!(changed_words("same", "same").is_empty());
        assert!(changed_words(&"x ".repeat(400), "y").is_empty());
    }

    #[test]
    fn search_highlights_whole_graphemes_after_expanding_lowercase() {
        let text = "İ a\u{301} 👩‍💻 a";
        let hits: Vec<_> = match_ranges(text, "A")
            .into_iter()
            .map(|r| &text[r])
            .collect();
        assert_eq!(hits, ["a\u{301}", "a"]);
        let emoji = match_ranges(text, "💻");
        assert_eq!(&text[emoji[0].clone()], "👩‍💻");
        assert!(match_ranges(text, "").is_empty());
    }

    #[test]
    fn the_ellipsis_keeps_the_style_it_cuts() {
        let spans = [
            Span::new("ok ", Style::PLAIN),
            Span::new("failure", Style::PLAIN.bold()),
        ];
        let row = truncate(&spans, 6, &mut Pool::default());
        assert_eq!(row.text(), "ok fa…");
        assert_eq!(row.cell(5), ("…", 1, Style::PLAIN.bold()));
    }
}
