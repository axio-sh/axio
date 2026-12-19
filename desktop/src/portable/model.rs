// Text and selections use UTF-8 byte offsets internally. Only platform text
// services and the saved cursor interface use UTF-16.
use icu_normalizer::ComposingNormalizer;
use std::collections::VecDeque;
use std::ops::Range;
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;

pub fn utf8(text: &str, units: usize) -> usize {
    let mut n = 0;
    for (i, c) in text.char_indices() {
        n += c.len_utf16();
        if n > units {
            return i;
        }
    }
    text.len()
}

pub fn newline(c: char) -> bool {
    matches!(c, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

pub fn lines(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut start = 0;
    let mut iter = text.char_indices().peekable();
    std::iter::from_fn(move || {
        if start > text.len() {
            return None;
        }
        let from = start;
        for (i, c) in iter.by_ref() {
            if newline(c) {
                start = i + c.len_utf8();
                if c == '\r' && text[start..].starts_with('\n') {
                    iter.next();
                    start += 1;
                }
                return Some(from..i);
            }
        }
        start = text.len() + 1;
        Some(from..text.len())
    })
}

// Keep a mapping back to whole graphemes so neither normalization nor a
// case change can split an emoji or a decomposed character during replacement.
pub fn matches(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return vec![];
    }
    if text.is_ascii() && query.is_ascii() {
        return text
            .to_ascii_lowercase()
            .match_indices(&query.to_ascii_lowercase())
            .map(|(i, s)| i..i + s.len())
            .collect();
    }
    let nfc = ComposingNormalizer::new_nfc();
    let fold = |s: &str| nfc.normalize(&s.to_lowercase()).into_owned();
    let needle = fold(query);
    let mut source = String::with_capacity(text.len());
    let mut map = Vec::new();
    for (i, g) in text.grapheme_indices(true) {
        map.push((source.len(), i));
        if g.is_ascii() {
            source.extend(g.chars().map(|c| c.to_ascii_lowercase()));
        } else {
            source.push_str(&fold(g));
        }
    }
    map.push((source.len(), text.len()));
    let original = |i| map.binary_search_by_key(&i, |p| p.0).ok().map(|p| map[p].1);
    source
        .match_indices(&needle)
        .filter_map(|(i, s)| Some(original(i)?..original(i + s.len())?))
        .collect()
}

#[derive(Default)]
struct History {
    undo: VecDeque<Change>,
    redo: Vec<Change>,
    bytes: usize,
}
#[derive(Clone, Copy, PartialEq)]
enum Run {
    Type,
    Backspace,
    Delete,
}
struct Change {
    selection: (usize, usize),
    at: usize,
    before: String,
    after: String,
}
impl Change {
    fn size(&self) -> usize {
        self.before.len() + self.after.len()
    }
}
struct Saved {
    key: String,
    stamp: String,
    history: History,
    scroll: usize,
}

#[derive(Default)]
pub struct Document {
    pub review_marks: Vec<u8>,
    pub text: String,
    pub mode: i32,
    pub key: String,
    pub anchor: usize,
    pub caret: usize,
    pub stamp: u64,
    pub revision: u64,
    pub marked: Option<Range<usize>>,
    pub prompts: Vec<String>,
    distance: usize,
    history: History,
    run: Option<(Run, Instant)>,
    recorded: bool,
    saved: VecDeque<Saved>,
    pub scroll: usize,
    pub reveal: bool,
}

impl Document {
    pub fn editable(&self) -> bool {
        !matches!(self.mode, 2 | 9 | 13)
    }
    pub fn field(&self) -> bool {
        matches!(self.mode,4..=8|10..=12|14..=16)
    }
    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }
    pub fn cursor(&self) -> usize {
        self.text[..self.caret].encode_utf16().count()
    }
    pub fn end_run(&mut self) {
        self.run = None;
    }
    pub fn select(&mut self, a: usize, b: usize) {
        self.end_run();
        self.anchor = a;
        self.caret = b;
        self.stamp += 1;
        self.reveal = true;
        self.distance = 0;
    }
    pub fn forget(&mut self, key: &str) {
        if key == self.key {
            self.end_run();
            self.history = History::default();
        }
        self.saved.retain(|s| s.key != key);
    }
    pub fn load(&mut self, key: &str, mode: i32, text: &str, units: usize) {
        if !self.key.is_empty() {
            self.saved.push_back(Saved {
                key: std::mem::take(&mut self.key),
                stamp: crate::drafts::fingerprint(self.text.as_bytes()),
                history: std::mem::take(&mut self.history),
                scroll: self.scroll,
            });
        }
        self.key = key.into();
        self.review_marks.clear();
        self.mode = mode;
        self.text = text.into();
        self.history = History::default();
        self.recorded = false;
        self.marked = None;
        self.prompts.clear();
        self.scroll = 0;
        self.revision += 1;
        let cursor = utf8(text, units);
        self.select(cursor, cursor);
        if let Some(idx) = self.saved.iter().position(|entry| entry.key == key) {
            let entry = self.saved.remove(idx).unwrap();
            if entry.stamp == crate::drafts::fingerprint(text.as_bytes()) {
                self.history = entry.history;
                self.scroll = entry.scroll;
                self.reveal = false;
            }
        }
        while self.saved.len() > 64
            || self.saved.iter().map(|s| s.history.bytes).sum::<usize>() > 32 * 1024 * 1024
        {
            self.saved.pop_front();
        }
    }
    pub fn insert(&mut self, s: &str) {
        self.edit(self.range(), s, None);
    }
    pub fn type_text(&mut self, s: &str, now: Instant) {
        let single = !s.contains(newline) && s != "\t" && s.graphemes(true).count() == 1;
        self.edit(self.range(), s, single.then_some((Run::Type, now)));
    }
    fn edit(&mut self, range: Range<usize>, s: &str, run: Option<(Run, Instant)>) {
        if !self.editable() || s.contains('\0') || self.field() && s.contains(newline) {
            return;
        }
        let mut change = Change {
            selection: (self.anchor, self.caret),
            at: range.start,
            before: self.text[range.clone()].to_owned(),
            after: s.into(),
        };
        // IMEs replace the same provisional span until they commit. Keep
        // the pre-composition text so Undo never restores preedit syllables.
        let h = &mut self.history;
        // An unchanged first preedit has no history entry of its own.
        if self.recorded
            && self.marked.as_ref() == Some(&range)
            && h.undo
                .back()
                .is_some_and(|last| last.at == range.start && last.after == change.before)
        {
            let last = h.undo.pop_back().unwrap();
            h.bytes -= last.size();
            change.before = last.before;
            change.selection = last.selection;
        }
        let join = self
            .run
            .zip(run)
            .is_some_and(|((kind, prev), (next, now))| {
                kind == next && now.duration_since(prev) < Duration::from_secs(1)
            });
        let end = range.start + s.len();
        self.text.replace_range(range, s);
        self.marked = None;
        self.revision += 1;
        self.select(end, end);
        self.recorded = change.before != change.after;
        if !self.recorded {
            return;
        }
        self.run = run;
        let h = &mut self.history;
        h.bytes -= h.redo.drain(..).map(|c| c.size()).sum::<usize>();
        h.bytes += change.size();
        match (join, run, h.undo.back_mut()) {
            (true, Some((Run::Type, _)), Some(last))
                if change.before.is_empty() && last.at + last.after.len() == change.at =>
            {
                last.after.push_str(s);
            }
            (true, Some((Run::Delete, _)), Some(last)) if last.at == change.at => {
                last.before.push_str(&change.before);
            }
            (true, Some((Run::Backspace, _)), Some(last))
                if change.at + change.before.len() == last.at =>
            {
                last.at = change.at;
                last.before.insert_str(0, &change.before);
            }
            _ => h.undo.push_back(change),
        }
        while h.undo.len() > 512 || h.bytes > 8 * 1024 * 1024 {
            h.bytes -= h.undo.pop_front().unwrap().size();
        }
    }
    pub fn history(&mut self, redo: bool) {
        if !self.editable() || self.marked.is_some() {
            return;
        }
        self.end_run();
        let item = if redo {
            self.history.redo.pop()
        } else {
            self.history.undo.pop_back()
        };
        let Some(change) = item else { return };
        let (from, to) = if redo {
            (&change.before, &change.after)
        } else {
            (&change.after, &change.before)
        };
        let end = change.at + to.len();
        self.text
            .replace_range(change.at..change.at + from.len(), to);
        self.revision += 1;
        if redo {
            self.select(end, end);
            self.history.undo.push_back(change);
        } else {
            self.select(change.selection.0, change.selection.1);
            self.history.redo.push(change);
        }
    }
    pub fn step(&self, back: bool, word: bool) -> usize {
        if word {
            return if back {
                self.text[..self.caret]
                    .unicode_word_indices()
                    .next_back()
                    .map_or(0, |(a, _)| a)
            } else {
                self.text[self.caret..]
                    .unicode_word_indices()
                    .next()
                    .map_or(self.text.len(), |(a, s)| self.caret + a + s.len())
            };
        }
        if back {
            self.text[..self.caret]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i)
        } else {
            self.caret
                + self.text[self.caret..]
                    .graphemes(true)
                    .next()
                    .map_or(0, str::len)
        }
    }
    pub fn delete(&mut self, back: bool, word: bool) {
        if !self.range().is_empty() {
            self.insert("");
            return;
        }
        let at = self.step(back, word);
        if at == self.caret {
            return;
        }
        let range = at.min(self.caret)..at.max(self.caret);
        let single = !word && !self.text[range.clone()].contains(newline);
        let kind = if back { Run::Backspace } else { Run::Delete };
        self.edit(range, "", single.then(|| (kind, Instant::now())));
    }
    pub fn position(&self) -> (usize, usize) {
        let (index, line) = lines(&self.text)
            .enumerate()
            .take_while(|(_, r)| r.start <= self.caret)
            .last()
            .unwrap();
        (
            index + 1,
            1 + self.text[line.start..self.caret].graphemes(true).count(),
        )
    }
    pub fn jump(&mut self, line: usize) -> bool {
        self.jump_to(line, 1)
    }
    pub fn jump_to(&mut self, line: usize, column: usize) -> bool {
        if line == 0 || column == 0 {
            return false;
        }
        let Some(r) = lines(&self.text).nth(line - 1) else {
            return false;
        };
        let Some(offset) = self.text[r.clone()]
            .grapheme_indices(true)
            .map(|(at, _)| at)
            .chain([r.len()])
            .nth(column - 1)
        else {
            return false;
        };
        let target = r.start + offset;
        self.select(target, target);
        true
    }
    pub fn find(&mut self, q: &str, step: i32) -> (usize, usize) {
        let hits = matches(&self.text, q);
        if hits.is_empty() {
            return (0, 0);
        }
        let r = self.range();
        let i = match step {
            2 => {
                return (
                    hits.len(),
                    hits.iter().position(|h| *h == r).map_or(0, |i| i + 1),
                );
            }
            1 => hits.iter().position(|h| h.start >= r.end).unwrap_or(0),
            -1 => hits
                .iter()
                .rposition(|h| h.end <= r.start)
                .unwrap_or(hits.len() - 1),
            _ => 0,
        };
        self.select(hits[i].start, hits[i].end);
        (hits.len(), i + 1)
    }
    pub fn replace(&mut self, q: &str, value: &str, all: bool) -> isize {
        if self.mode != 1 || self.marked.is_some() {
            return -1;
        }
        let mut hits = matches(&self.text, q);
        if hits.is_empty() {
            return 0;
        }
        if !all {
            let r = self.range();
            let i = hits
                .iter()
                .position(|h| *h == r || h.start >= r.end)
                .unwrap_or(0);
            hits = vec![hits[i].clone()];
        }
        if self.text.len() - hits.iter().map(|r| r.len()).sum::<usize>()
            + value.len().saturating_mul(hits.len())
            > 1024 * 1024
        {
            return -2;
        }
        let first = hits[0].start;
        let mut at = first;
        let mut result = String::new();
        for hit in &hits {
            result.push_str(&self.text[at..hit.start]);
            result.push_str(value);
            at = hit.end;
        }
        self.edit(first..at, &result, None);
        hits.len() as isize
    }
    pub fn recall(&mut self, older: bool) -> bool {
        if self.mode != 3
            || self.marked.is_some()
            || self.distance == 0 && (!older || !self.text.is_empty())
        {
            return false;
        }
        let d = if older {
            self.distance + 1
        } else {
            self.distance - 1
        };
        if d > self.prompts.len() {
            return false;
        }
        let text = if d == 0 {
            String::new()
        } else {
            self.prompts[self.prompts.len() - d].clone()
        };
        self.edit(0..self.text.len(), &text, None);
        self.distance = d;
        true
    }
    pub fn newline(&mut self) {
        if self.field() {
            return;
        }
        let eol = if self.mode == 1 && self.text.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let before = &self.text[..self.range().start];
        let indent = if self.mode == 1 {
            before
                .rsplit(newline)
                .next()
                .unwrap()
                .chars()
                .take_while(|c| matches!(c, ' ' | '\t'))
                .collect::<String>()
        } else {
            String::new()
        };
        self.insert(&format!("{eol}{indent}"));
    }
    pub fn indent(&mut self, out: bool) {
        if self.mode != 1 {
            return;
        }
        let r = self.range();
        let start = self.text[..r.start]
            .rfind(['\n', '\r'])
            .map_or(0, |i| i + 1);
        let mut unit = "    ";
        for line in self.text.lines().take(200) {
            if line.starts_with('\t') {
                unit = "\t";
                break;
            }
            if line.starts_with("  ") && !line.starts_with("    ") {
                unit = "  ";
            }
        }
        if !out && r.is_empty() {
            let col = self.text[start..r.start].graphemes(true).count();
            self.insert(&unit[col % unit.len()..]);
            return;
        }
        let end = if !r.is_empty() && self.text[..r.end].ends_with('\n') {
            r.end
        } else {
            self.text[r.end..]
                .find('\n')
                .map_or(self.text.len(), |i| r.end + i + 1)
        };
        let mut value = String::new();
        for line in self.text[start..end].split_inclusive('\n') {
            if out {
                let n = if line.starts_with('\t') {
                    1
                } else {
                    line.bytes()
                        .take(unit.len())
                        .take_while(|c| *c == b' ')
                        .count()
                };
                value.push_str(&line[n..]);
            } else {
                value.push_str(unit);
                value.push_str(line);
            }
        }
        let pos = r
            .start
            .saturating_sub((end - start).saturating_sub(value.len()))
            .max(start);
        if self.text[start..end] == value {
            return;
        }
        self.edit(start..end, &value, None);
        if r.is_empty() {
            self.select(pos, pos);
        } else {
            self.select(start, start + value.len());
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typing_stops_at_pauses_selection_changes_and_atomic_edits() {
        let mut d = Document::default();
        d.load("draft", 3, "first", 0);
        d.select(5, 0);
        let t = std::time::Instant::now();
        let later = t + std::time::Duration::from_secs(2);
        for c in ["é", "🌊", "!"] {
            d.type_text(c, t);
        }
        d.type_text("b", later);
        d.select(d.caret, d.caret);
        d.type_text("c", later);
        d.insert("d");
        d.type_text("e", later);
        for expected in ["é🌊!bcd", "é🌊!bc", "é🌊!b", "é🌊!", "first"] {
            d.history(false);
            assert_eq!(d.text, expected);
        }
        assert_eq!((d.anchor, d.caret), (5, 0));
        d.history(true);
        d.type_text("v", later);
        d.history(false);
        assert_eq!(d.text, "é🌊!");
        d.history(true);
        d.history(true);
        assert_eq!(d.text, "é🌊!v");
    }

    #[test]
    fn switching_buffers_and_composing_cannot_merge_unrelated_edits() {
        let mut d = Document::default();
        d.load("a", 3, "", 0);
        let t = std::time::Instant::now();
        d.type_text("a", t);
        d.load("b", 1, "", 0);
        d.type_text("b", t);
        d.load("a", 3, "a", 1);
        d.type_text("s", t);
        d.insert("k");
        d.marked = Some(2..3);
        d.select(2, 3);
        d.insert("木");
        d.type_text("!", t);
        for expected in ["as木", "as", "a", ""] {
            d.history(false);
            assert_eq!(d.text, expected);
        }
        assert_eq!(d.history.bytes, "as木!".len());
        d.type_text("v", t);
        assert_eq!(d.history.bytes, 1);
    }

    #[test]
    fn repeated_deletion_restores_the_whole_run_and_original_caret() {
        let mut d = Document::default();
        let text = "a🌊e\u{301}c";
        d.load("draft", 3, text, 5);
        let cursor = d.caret;
        d.delete(true, false);
        d.delete(true, false);
        assert_eq!(d.text, "ac");
        d.history(false);
        assert_eq!(d.text, text);
        assert_eq!(d.range(), cursor..cursor);
        d.history(true);
        assert_eq!(d.text, "ac");
        d.history(false);
        d.select(1, 1);
        d.delete(false, false);
        d.delete(false, false);
        d.delete(true, false);
        assert_eq!(d.text, "c");
        d.history(false);
        assert_eq!(d.text, "ac");
        d.history(false);
        assert_eq!(d.text, text);
        assert_eq!(d.range(), 1..1);
    }

    #[test]
    fn undo_preserves_the_direction_of_a_replaced_selection_and_redo_survives_noop() {
        let mut d = Document::default();
        d.load("draft", 3, "a line", 0);
        d.select(6, 2);
        d.insert("word");
        d.history(false);
        assert_eq!(d.text, "a line");
        assert_eq!((d.anchor, d.caret), (6, 2));
        d.insert("line");
        d.history(true);
        assert_eq!(d.text, "a word");
    }

    #[test]
    fn read_only_delete_cannot_change_the_selection() {
        let mut d = Document::default();
        d.load("review", 2, "read", 2);
        d.delete(true, false);
        assert_eq!(d.range(), 2..2);
    }

    #[test]
    fn column_jumps_count_graphemes_and_keep_the_caret_on_bad_input() {
        let mut d = Document::default();
        d.load("file", 1, "🐚e\u{301}雪\r\n\r\nx\n", 0);
        assert!(d.jump_to(1, 3));
        assert_eq!(d.cursor(), 4);
        for (line, column) in [(1, 5), (1, 0), (0, 1), (2, 2), (5, 1), (1, usize::MAX)] {
            assert!(!d.jump_to(line, column));
            assert_eq!(d.cursor(), 4);
        }
        assert!(d.jump_to(1, 4));
        assert_eq!(d.cursor(), 5);
        assert!(d.jump_to(4, 1));
        assert_eq!(d.caret, d.text.len());
    }

    #[test]
    fn grapheme_edits_and_native_utf16_offsets_agree() {
        let mut d = Document::default();
        d.load("file", 1, "a🌊e\u{301}\r\nλ", 3);
        assert_eq!(d.range(), 1 + "🌊".len()..5);
        assert_eq!(d.position(), (1, 3));
        d.delete(true, false);
        assert_eq!(d.text, "ae\u{301}\r\nλ");
        d.history(false);
        assert_eq!(d.text, "a🌊e\u{301}\r\nλ");
        assert!(d.jump(2));
        assert_eq!(d.position(), (2, 1));
        assert!(!d.jump(3));
        d.delete(true, false);
        assert_eq!(d.text, "a🌊e\u{301}λ");
    }
    #[test]
    fn unchanged_first_preedit_cannot_absorb_the_previous_undo_step() {
        let mut d = Document::default();
        d.load("draft", 3, "", 0);
        d.insert("k");
        d.select(0, 1);
        d.insert("k");
        d.marked = Some(0..1);
        d.select(0, 1);
        d.insert("木");
        d.history(false);
        assert_eq!(d.text, "k");
        d.history(false);
        assert_eq!(d.text, "");
    }

    #[test]
    fn an_ime_commit_replaces_selected_text_in_one_undo_step() {
        let mut d = Document::default();
        d.load("a", 1, "a tree", 0);
        d.select(2, 6);
        d.insert("k");
        for text in ["ki", "木"] {
            d.marked = Some(2..d.caret);
            d.select(2, d.caret);
            d.insert(text);
        }
        assert_eq!(d.text, "a 木");
        d.history(false);
        assert_eq!(d.text, "a tree");
        d.history(true);
        assert_eq!(d.text, "a 木");
    }

    #[test]
    fn word_delete_respects_unicode_and_a_selection_wins() {
        let mut d = Document::default();
        d.load("a", 1, "first café last", 10);
        d.delete(true, true);
        assert_eq!(d.text, "first  last");
        d.history(false);
        d.select(0, 0);
        d.delete(false, true);
        assert_eq!(d.text, " café last");
        d.select(1, 3);
        d.delete(true, true);
        assert_eq!(d.text, " fé last");
    }

    #[test]
    fn read_only_and_per_buffer_history() {
        let mut d = Document::default();
        d.load("a", 3, "", 0);
        d.insert("first");
        d.load("b", 1, "one\n  two\nthree", 0);
        d.select(0, 10);
        d.indent(false);
        assert_eq!(d.text, "  one\n    two\nthree");
        d.indent(true);
        assert_eq!(d.text, "one\n  two\nthree");
        d.history(false);
        assert_eq!(d.text, "  one\n    two\nthree");
        for mode in [2, 9, 13] {
            d.load("", mode, "read", 0);
            d.select(0, 4);
            d.insert("bad");
            d.history(false);
            assert_eq!(d.text, "read");
        }
        d.load("a", 3, "first", 5);
        d.history(false);
        assert_eq!(d.text, "");
        d.history(true);
        assert_eq!(d.text, "first");
        d.load("a", 3, "outside", 0);
        d.history(false);
        assert_eq!(d.text, "outside");
    }
    #[test]
    fn canonical_search_replace_navigation_and_recall() {
        let mut d = Document::default();
        d.load("a", 1, "Café 🍃 CAFE\u{301} café", 0);
        assert_eq!(d.find("café", 0), (3, 1));
        assert_eq!(d.find("café", -1), (3, 3));
        assert_eq!(d.find("café", 1), (3, 1));
        assert_eq!(d.replace("café", "🌊", true), 3);
        assert_eq!(d.text, "🌊 🍃 🌊 🌊");
        d.history(false);
        assert_eq!(d.text, "Café 🍃 CAFE\u{301} café");
        d.load("draft", 3, "", 0);
        d.prompts = vec!["a".into(), "b".into()];
        assert!(d.recall(true));
        assert_eq!(d.text, "b");
        assert!(d.recall(false));
        assert_eq!(d.text, "");
        d.insert("mine");
        assert!(!d.recall(true));
    }
}
