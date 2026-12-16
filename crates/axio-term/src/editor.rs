//! The prompt editor.
//!
//! The draft is multi-line text edited by grapheme cluster, word and
//! line, with a kill ring and undo. A paste over 1,000 characters or 20
//! lines becomes a placeholder such as `[Pasted text 1 · 312 lines]`,
//! which moves and deletes as one unit and expands when the draft is
//! taken. [`Editor::view`] lays the draft out as rows for the inline
//! renderer's footer, wrapped at the window width, with the cursor at the
//! edit point. The editor handles editing keys only: sending, new lines
//! and interrupts are [`Control`](crate::Control)'s.

use std::ops::Range;
use std::sync::Arc;

use unicode_segmentation::UnicodeSegmentation;

use crate::inline::Cursor;
use crate::input::{Key, KeyCode, Modifiers, clean_paste};
use crate::sanitize::sanitize;
use crate::style::{Style, theme};
use crate::text::{Span, cell_width, push_grouped, width};

#[cfg(test)]
mod tests;

/// A paste longer than either of these becomes a placeholder.
const PASTE_CHARS: usize = 1_000;
const PASTE_LINES: usize = 20;
/// Entries the kill ring keeps.
const KILL_RING: usize = 16;
/// Sent drafts with placeholders kept, so one that comes back keeps them.
const SENT: usize = 16;
/// Bytes of drafts the undo history keeps. The oldest steps go first.
const UNDO_BYTES: usize = 1 << 20;
/// Cells a tab takes in the editor.
const TAB_WIDTH: usize = 4;
/// What the empty editor shows.
const HINT: &str = "Ask Axio · @ files · / commands";
const MARK: &str = "› ";
const INDENT: &str = "  ";
/// Cells before the text on every row.
const PREFIX: usize = 2;

const NONE: Modifiers = Modifiers::NONE;
const SHIFT: Modifiers = Modifiers::SHIFT;
const CTRL: Modifiers = Modifiers::CTRL;
const ALT: Modifiers = Modifiers::ALT;
const CTRL_SHIFT: Modifiers = Modifiers::CTRL.union(Modifiers::SHIFT);

/// A large paste shown as its label.
#[derive(Clone, Debug)]
struct Placeholder {
    /// The label's bytes in the draft.
    range: Range<usize>,
    content: Arc<str>,
}

impl Placeholder {
    fn shifted(&self, by: isize) -> Placeholder {
        Placeholder {
            range: self.range.start.wrapping_add_signed(by)..self.range.end.wrapping_add_signed(by),
            content: Arc::clone(&self.content),
        }
    }
}

/// Text with its placeholders, at offsets from its start.
#[derive(Clone, Debug, Default)]
struct Fragment {
    text: String,
    placeholders: Vec<Placeholder>,
}

impl Fragment {
    fn text(text: &str) -> Fragment {
        Fragment {
            text: text.to_owned(),
            placeholders: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Snapshot {
    text: String,
    cursor: usize,
    placeholders: Vec<Placeholder>,
}

/// A draft kept aside with its placeholders, as while browsing history.
#[derive(Clone, Debug)]
pub struct Draft(Snapshot);

/// The previous command, which decides whether this one joins it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Last {
    #[default]
    Other,
    /// Typing joins one undo step until a word starts.
    Insert,
    /// Deleting joins one undo step.
    Delete,
    /// Kills join one kill ring entry.
    Kill,
    /// A yank, which Alt+y can replace with an older kill.
    Yank {
        start: usize,
        end: usize,
        index: usize,
    },
}

/// The prompt editor. See the [module](self) documentation.
#[derive(Debug)]
pub struct Editor {
    text: String,
    /// A byte offset on a cluster boundary, never inside a placeholder.
    cursor: usize,
    /// In order, never overlapping.
    placeholders: Vec<Placeholder>,
    /// Placeholders made for this draft, for their numbers.
    pastes: usize,
    /// The newest last.
    kills: Vec<Fragment>,
    last: Last,
    undo: Vec<Snapshot>,
    undo_bytes: usize,
    /// The column Up and Down aim for.
    goal: Option<usize>,
    /// Cells for text on a row, from the last view.
    width: usize,
    /// The draft Ctrl+C cleared, which Up restores.
    stash: Option<Snapshot>,
    /// Recently taken drafts that had placeholders, the newest last.
    sent: Vec<Snapshot>,
}

impl Default for Editor {
    fn default() -> Self {
        Editor {
            text: String::new(),
            cursor: 0,
            placeholders: Vec::new(),
            pastes: 0,
            kills: Vec::new(),
            last: Last::Other,
            undo: Vec::new(),
            undo_bytes: 0,
            goal: None,
            width: 78,
            stash: None,
            sent: Vec::new(),
        }
    }
}

impl Editor {
    pub fn new() -> Editor {
        Editor::default()
    }

    /// The draft as shown, with placeholder labels.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The cursor's byte offset in [`text`](Self::text).
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Applies an editing key. Returns false for a key the editor does not
    /// bind, and for Up and Down when there is no row to move to.
    ///
    /// | Keys | Action |
    /// | --- | --- |
    /// | Left, Right, Ctrl+b, Ctrl+f | Move by grapheme cluster |
    /// | Alt+b, Alt+f, Ctrl or Alt with Left or Right | Move by word |
    /// | Home, End, Ctrl+a, Ctrl+e | Move to the start or end of the line |
    /// | Up, Down, Ctrl+p, Ctrl+n | Move between rows |
    /// | Backspace, Delete, Ctrl+h, Ctrl+d | Delete a cluster |
    /// | Ctrl+k, Ctrl+u | Kill to the end or start of the line |
    /// | Ctrl+w | Kill back to whitespace |
    /// | Alt+Backspace, Alt+d | Kill a word back or forward |
    /// | Ctrl+y, then Alt+y | Yank, then replace it with an older kill |
    /// | Ctrl+_ (also Ctrl+/ and Ctrl+-) | Undo |
    pub fn key(&mut self, key: Key) -> bool {
        let last = std::mem::take(&mut self.last);
        let vertical = matches!(
            (key.code, key.mods),
            (KeyCode::Up | KeyCode::Down, NONE) | (KeyCode::Char('p' | 'n'), CTRL)
        );
        if !vertical {
            self.goal = None;
        }
        match (key.code, key.mods) {
            (KeyCode::Char(c), NONE | SHIFT) => self.type_char(c, last),
            (KeyCode::Backspace, NONE | SHIFT) | (KeyCode::Char('h'), CTRL) => {
                self.delete(self.prev(self.cursor)..self.cursor, last)
            }
            (KeyCode::Delete, NONE) | (KeyCode::Char('d'), CTRL) => {
                self.delete(self.cursor..self.next(self.cursor), last)
            }
            (KeyCode::Left, NONE | SHIFT) | (KeyCode::Char('b'), CTRL) => {
                self.cursor = self.prev(self.cursor)
            }
            (KeyCode::Right, NONE | SHIFT) | (KeyCode::Char('f'), CTRL) => {
                self.cursor = self.next(self.cursor)
            }
            (KeyCode::Left, CTRL | ALT) | (KeyCode::Char('b'), ALT) => {
                self.cursor = self.word_start(self.cursor)
            }
            (KeyCode::Right, CTRL | ALT) | (KeyCode::Char('f'), ALT) => {
                self.cursor = self.word_end(self.cursor)
            }
            (KeyCode::Home, CTRL) => self.cursor = 0,
            (KeyCode::End, CTRL) => self.cursor = self.text.len(),
            (KeyCode::F(6), NONE) => {
                let Some(block) = self
                    .ending_at(self.cursor)
                    .or_else(|| self.starting_at(self.cursor))
                    .cloned()
                else {
                    return false;
                };
                self.checkpoint(false);
                self.cursor = block.range.start + block.content.len();
                self.replace(block.range, &Fragment::text(&block.content));
            }
            (KeyCode::Home, NONE) | (KeyCode::Char('a'), CTRL) => {
                self.cursor = self.line_start(self.cursor)
            }
            (KeyCode::End, NONE) | (KeyCode::Char('e'), CTRL) => {
                self.cursor = self.line_end(self.cursor)
            }
            (KeyCode::Up, NONE) | (KeyCode::Char('p'), CTRL) => return self.vertical(false),
            (KeyCode::Down, NONE) | (KeyCode::Char('n'), CTRL) => return self.vertical(true),
            (KeyCode::Char('k'), CTRL) => {
                let mut end = self.line_end(self.cursor);
                if end == self.cursor && end < self.text.len() {
                    end += 1;
                }
                self.kill(self.cursor..end, true, last);
            }
            (KeyCode::Char('u'), CTRL) => {
                let mut start = self.line_start(self.cursor);
                if start == self.cursor && start > 0 {
                    start -= 1;
                }
                self.kill(start..self.cursor, false, last);
            }
            (KeyCode::Char('w'), CTRL) => {
                let mut start = self.cursor;
                while start > 0 && self.is_space(self.prev(start)) {
                    start = self.prev(start);
                }
                while start > 0 && !self.is_space(self.prev(start)) {
                    start = self.prev(start);
                }
                self.kill(start..self.cursor, false, last);
            }
            (KeyCode::Backspace, CTRL | ALT) => {
                self.kill(self.word_start(self.cursor)..self.cursor, false, last)
            }
            (KeyCode::Char('d'), ALT) | (KeyCode::Delete, CTRL | ALT) => {
                self.kill(self.cursor..self.word_end(self.cursor), true, last)
            }
            (KeyCode::Char('y'), CTRL) => self.yank(),
            (KeyCode::Char('y'), ALT) => self.yank_pop(last),
            (KeyCode::Char('_' | '/' | '-'), CTRL) | (KeyCode::Char('-'), CTRL_SHIFT) => {
                self.undo()
            }
            _ => {
                self.last = last;
                return false;
            }
        }
        true
    }

    /// Inserts a line break.
    pub fn newline(&mut self) {
        self.checkpoint(false);
        self.insert(&Fragment::text("\n"));
    }

    /// Turns a `\` before the cursor into a line break, so `\` then Enter
    /// starts a new line in any terminal. Returns whether there was one.
    pub fn backslash_newline(&mut self) -> bool {
        let start = self.cursor.wrapping_sub(1);
        if !self.text[..self.cursor].ends_with('\\') || self.ending_at(self.cursor).is_some() {
            return false;
        }
        self.checkpoint(false);
        self.replace(start..self.cursor, &Fragment::text("\n"));
        self.cursor = start + 1;
        true
    }

    /// Inserts pasted text literally: line endings become line feeds and
    /// controls are removed. A large paste becomes a placeholder.
    pub fn paste(&mut self, text: &str) {
        let text = clean_paste(text);
        if text.is_empty() {
            return;
        }
        let lines = text.lines().count();
        let chars = text.chars().count();
        self.checkpoint(false);
        if chars <= PASTE_CHARS && lines <= PASTE_LINES {
            self.insert(&Fragment::text(&text));
            return;
        }
        self.pastes += 1;
        let mut label = format!("[Pasted text {} · ", self.pastes);
        if lines > 1 {
            push_grouped(&mut label, lines);
            label.push_str(" lines]");
        } else {
            push_grouped(&mut label, chars);
            label.push_str(" characters]");
        }
        let placeholder = Placeholder {
            range: 0..label.len(),
            content: text.into(),
        };
        self.insert(&Fragment {
            text: label,
            placeholders: vec![placeholder],
        });
    }

    /// Copy the draft with folded pastes expanded, without changing the editor.
    pub fn expanded(&self) -> String {
        let mut out = String::with_capacity(self.text.len());
        let mut at = 0;
        for placeholder in &self.placeholders {
            out.push_str(&self.text[at..placeholder.range.start]);
            out.push_str(&placeholder.content);
            at = placeholder.range.end;
        }
        out.push_str(&self.text[at..]);
        out
    }

    /// Returns the draft with every placeholder expanded and starts a new,
    /// empty one. The kill ring is kept.
    pub fn take(&mut self) -> String {
        let out = self.expanded();
        let kills = std::mem::take(&mut self.kills);
        let mut sent = std::mem::take(&mut self.sent);
        if !self.placeholders.is_empty() {
            if sent.len() == SENT {
                sent.remove(0);
            }
            sent.push(self.snapshot());
        }
        let width = self.width;
        *self = Editor {
            kills,
            sent,
            width,
            ..Editor::default()
        };
        out
    }

    /// Replaces the draft, as when a queued message returns to the editor.
    /// The cursor goes to the end. A draft this editor sent recently comes
    /// back with its large pastes as placeholders again.
    pub fn set_text(&mut self, text: &str) {
        self.set_text_at(text, usize::MAX);
    }

    /// Replaces the draft and leaves the cursor at `cursor`, a byte offset.
    /// A cursor past the end, or not on a character boundary, goes to the end.
    pub fn set_text_at(&mut self, text: &str, cursor: usize) {
        self.checkpoint(false);
        let fragment = self.recalled(text);
        self.pastes = self.pastes.max(fragment.placeholders.len());
        self.replace(0..self.text.len(), &fragment);
        if cursor <= self.text.len() && self.text.is_char_boundary(cursor) && self.unit_edge(cursor)
        {
            self.cursor = cursor;
        } else {
            self.cursor = self.text.len();
        }
    }

    /// Puts sent `drafts` back, one per line, ahead of the draft being
    /// typed, which keeps its own placeholders. Each recently sent draft
    /// gets its placeholders back. The cursor goes to the end.
    pub fn put_back(&mut self, drafts: &[&str]) {
        let mut joined = Fragment::default();
        let current = self.fragment(0..self.text.len());
        let parts = drafts
            .iter()
            .map(|draft| self.recalled(draft))
            .chain((!current.text.is_empty()).then_some(current));
        for (at, part) in parts.enumerate() {
            if at > 0 {
                joined.text.push('\n');
            }
            let by = joined.text.len() as isize;
            joined
                .placeholders
                .extend(part.placeholders.iter().map(|p| p.shifted(by)));
            joined.text.push_str(&part.text);
        }
        self.checkpoint(false);
        self.pastes = self.pastes.max(joined.placeholders.len());
        self.replace(0..self.text.len(), &joined);
        self.cursor = self.text.len();
    }

    /// Replaces the bytes in `range` with `text` and puts the cursor after
    /// it, keeping every placeholder outside the range. Returns false, and
    /// changes nothing, when the range is not in the draft or touches a
    /// placeholder.
    pub fn replace_range(&mut self, range: Range<usize>, text: &str) -> bool {
        if range.start > range.end
            || range.end > self.text.len()
            || !self.text.is_char_boundary(range.start)
            || !self.text.is_char_boundary(range.end)
            || self
                .placeholders
                .iter()
                .any(|p| p.range.start < range.end && range.start < p.range.end)
        {
            return false;
        }
        self.checkpoint(false);
        let text = sanitize(text);
        self.replace(range.clone(), &Fragment::text(&text));
        self.cursor = range.start + text.len();
        true
    }

    /// `text` as a fragment: a recently sent draft whose expansion is
    /// exactly `text` keeps its placeholders, and other text is plain.
    fn recalled(&self, text: &str) -> Fragment {
        let found = self.sent.iter().rev().find(|sent| expands_to(sent, text));
        match found {
            Some(sent) => Fragment {
                text: sent.text.clone(),
                placeholders: sent.placeholders.clone(),
            },
            None => Fragment::text(&sanitize(text)),
        }
    }

    /// Whether `at` is not inside a placeholder.
    fn unit_edge(&self, at: usize) -> bool {
        !self
            .placeholders
            .iter()
            .any(|p| p.range.start < at && at < p.range.end)
    }

    /// The draft, cursor and placeholders, for [`set_draft`](Self::set_draft).
    pub fn draft(&self) -> Draft {
        Draft(self.snapshot())
    }

    /// Replaces the draft with one [`draft`](Self::draft) kept.
    pub fn set_draft(&mut self, draft: Draft) {
        self.checkpoint(false);
        self.pastes = self.pastes.max(draft.0.placeholders.len());
        self.set_snapshot(draft.0);
    }

    /// Clears the draft and keeps it for [`restore`](Self::restore).
    pub fn clear(&mut self) {
        if self.text.is_empty() {
            return;
        }
        self.stash = Some(self.snapshot());
        self.checkpoint(false);
        self.replace(0..self.text.len(), &Fragment::default());
        self.cursor = 0;
    }

    /// Brings back the draft [`clear`](Self::clear) removed, if the
    /// draft is empty. Returns whether it did.
    pub fn restore(&mut self) -> bool {
        if !self.text.is_empty() {
            return false;
        }
        let Some(stash) = self.stash.take() else {
            return false;
        };
        self.checkpoint(false);
        self.set_snapshot(stash);
        true
    }

    /// Lays out the draft for a window `cols` wide in at most `max_rows`
    /// rows, scrolled to keep the cursor's row in view. Up and Down move
    /// between the rows of the latest view.
    pub fn view(&mut self, cols: usize, max_rows: usize) -> View {
        let avail = cols.saturating_sub(PREFIX).max(1);
        self.width = avail;
        if self.text.is_empty() {
            return View {
                rows: vec![vec![
                    (MARK.to_owned(), theme::PROMPT_MARK),
                    (HINT.to_owned(), theme::HINT),
                ]],
                cursor: Cursor {
                    row: 0,
                    column: PREFIX,
                },
            };
        }
        let rows = self.layout(avail);
        let (mut row, mut column) = locate(&rows, self.cursor);
        let mut shown: Vec<Vec<(String, Style)>> = rows
            .iter()
            .enumerate()
            .map(|(index, row)| self.display(index, row))
            .collect();
        if column >= avail {
            // The cursor after a full row starts the next one.
            row += 1;
            column = 0;
            shown.insert(row, vec![(INDENT.to_owned(), theme::TEXT)]);
        }
        let max = max_rows.max(1);
        let start = (row + 1).saturating_sub(max);
        let end = (start + max).min(shown.len());
        shown.truncate(end);
        shown.drain(..start);
        View {
            rows: shown,
            cursor: Cursor {
                row: row - start,
                column: column + PREFIX,
            },
        }
    }

    // ---- Editing --------------------------------------------------------

    fn type_char(&mut self, c: char, last: Last) {
        let text = sanitize(c.encode_utf8(&mut [0; 4]));
        if text.is_empty() {
            return;
        }
        // A word typed after a space starts a new undo step.
        let before = self.text[..self.cursor].chars().next_back();
        let starts_word = c.is_whitespace() && before.is_some_and(|before| !before.is_whitespace());
        self.checkpoint(last == Last::Insert && !starts_word);
        self.insert(&Fragment::text(&text));
        self.last = Last::Insert;
    }

    fn delete(&mut self, range: Range<usize>, last: Last) {
        if range.is_empty() {
            return;
        }
        self.checkpoint(last == Last::Delete);
        self.replace(range.clone(), &Fragment::default());
        self.cursor = range.start;
        self.last = Last::Delete;
    }

    fn kill(&mut self, range: Range<usize>, forward: bool, last: Last) {
        self.last = Last::Kill;
        if range.is_empty() {
            return;
        }
        self.checkpoint(false);
        let killed = self.fragment(range.clone());
        match self.kills.last_mut() {
            Some(entry) if last == Last::Kill => {
                if forward {
                    let by = entry.text.len() as isize;
                    entry.text.push_str(&killed.text);
                    entry
                        .placeholders
                        .extend(killed.placeholders.iter().map(|p| p.shifted(by)));
                } else {
                    let by = killed.text.len() as isize;
                    entry.text.insert_str(0, &killed.text);
                    let rest = entry.placeholders.iter().map(|p| p.shifted(by));
                    entry.placeholders = killed.placeholders.iter().cloned().chain(rest).collect();
                }
            }
            _ => {
                if self.kills.len() == KILL_RING {
                    self.kills.remove(0);
                }
                self.kills.push(killed);
            }
        }
        self.replace(range.clone(), &Fragment::default());
        self.cursor = range.start;
    }

    fn yank(&mut self) {
        let Some(index) = self.kills.len().checked_sub(1) else {
            return;
        };
        self.checkpoint(false);
        let start = self.cursor;
        let killed = self.kills[index].clone();
        self.insert(&killed);
        self.last = Last::Yank {
            start,
            end: self.cursor,
            index,
        };
    }

    fn yank_pop(&mut self, last: Last) {
        let Last::Yank { start, end, index } = last else {
            return;
        };
        let index = (index + self.kills.len() - 1) % self.kills.len();
        let killed = self.kills[index].clone();
        self.checkpoint(false);
        self.replace(start..end, &killed);
        self.cursor = start + killed.text.len();
        self.last = Last::Yank {
            start,
            end: self.cursor,
            index,
        };
    }

    fn undo(&mut self) {
        if let Some(snapshot) = self.undo.pop() {
            self.undo_bytes -= snapshot.text.len();
            self.set_snapshot(snapshot);
        }
    }

    fn vertical(&mut self, down: bool) -> bool {
        let rows = self.layout(self.width);
        let (row, column) = locate(&rows, self.cursor);
        let target = if down {
            row + 1
        } else {
            match row.checked_sub(1) {
                Some(target) => target,
                None => return false,
            }
        };
        let Some(target) = rows.get(target) else {
            return false;
        };
        let goal = *self.goal.get_or_insert(column);
        let stops = if target.wrapped {
            &target.stops[..target.stops.len() - 1]
        } else {
            &target.stops[..]
        };
        self.cursor = stops
            .iter()
            .take_while(|&&(_, column)| column <= goal)
            .last()
            .unwrap_or(&stops[0])
            .0;
        true
    }

    /// Records the draft before an edit, unless the edit joins the last
    /// step.
    fn checkpoint(&mut self, joins: bool) {
        if joins && !self.undo.is_empty() {
            return;
        }
        let snapshot = self.snapshot();
        self.undo_bytes += snapshot.text.len();
        self.undo.push(snapshot);
        while self.undo_bytes > UNDO_BYTES && self.undo.len() > 1 {
            let oldest = self.undo.remove(0);
            self.undo_bytes -= oldest.text.len();
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            cursor: self.cursor,
            placeholders: self.placeholders.clone(),
        }
    }

    fn set_snapshot(&mut self, snapshot: Snapshot) {
        self.text = snapshot.text;
        self.cursor = snapshot.cursor;
        self.placeholders = snapshot.placeholders;
        self.goal = None;
    }

    fn insert(&mut self, fragment: &Fragment) {
        self.replace(self.cursor..self.cursor, fragment);
        self.cursor += fragment.text.len();
    }

    /// Replaces `range`, which must not cut a placeholder, and keeps the
    /// placeholders in step.
    fn replace(&mut self, range: Range<usize>, fragment: &Fragment) {
        let by = fragment.text.len() as isize - range.len() as isize;
        self.placeholders
            .retain(|p| p.range.end <= range.start || p.range.start >= range.end);
        for placeholder in &mut self.placeholders {
            if placeholder.range.start >= range.end {
                *placeholder = placeholder.shifted(by);
            }
        }
        let at = self
            .placeholders
            .partition_point(|p| p.range.start < range.start);
        let inserted = fragment
            .placeholders
            .iter()
            .map(|p| p.shifted(range.start as isize));
        self.placeholders.splice(at..at, inserted);
        self.text.replace_range(range, &fragment.text);
    }

    fn fragment(&self, range: Range<usize>) -> Fragment {
        Fragment {
            text: self.text[range.clone()].to_owned(),
            placeholders: self
                .placeholders
                .iter()
                .filter(|p| p.range.start >= range.start && p.range.end <= range.end)
                .map(|p| p.shifted(-(range.start as isize)))
                .collect(),
        }
    }

    // ---- Units ----------------------------------------------------------

    fn starting_at(&self, at: usize) -> Option<&Placeholder> {
        self.placeholders.iter().find(|p| p.range.start == at)
    }

    fn ending_at(&self, at: usize) -> Option<&Placeholder> {
        self.placeholders.iter().find(|p| p.range.end == at)
    }

    /// The end of the unit, a cluster or placeholder, that starts at `at`.
    fn next(&self, at: usize) -> usize {
        if let Some(placeholder) = self.starting_at(at) {
            return placeholder.range.end;
        }
        let limit = self
            .placeholders
            .iter()
            .map(|p| p.range.start)
            .find(|&start| start > at)
            .unwrap_or(self.text.len());
        let cluster = self.text[at..limit].graphemes(true).next().unwrap_or("");
        at + cluster.len()
    }

    /// The start of the unit that ends at `at`.
    fn prev(&self, at: usize) -> usize {
        if let Some(placeholder) = self.ending_at(at) {
            return placeholder.range.start;
        }
        let limit = self
            .placeholders
            .iter()
            .rev()
            .map(|p| p.range.end)
            .find(|&end| end < at)
            .unwrap_or(0);
        let cluster = self.text[limit..at]
            .graphemes(true)
            .next_back()
            .unwrap_or("");
        at - cluster.len()
    }

    /// Whether the unit at `at` is part of a word: letters, digits, `_`
    /// and placeholders.
    fn is_word(&self, at: usize) -> bool {
        self.starting_at(at).is_some()
            || self.text[at..]
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
    }

    fn is_space(&self, at: usize) -> bool {
        self.starting_at(at).is_none()
            && self.text[at..]
                .chars()
                .next()
                .is_some_and(char::is_whitespace)
    }

    fn word_end(&self, mut at: usize) -> usize {
        while at < self.text.len() && !self.is_word(at) {
            at = self.next(at);
        }
        while at < self.text.len() && self.is_word(at) {
            at = self.next(at);
        }
        at
    }

    fn word_start(&self, mut at: usize) -> usize {
        while at > 0 && !self.is_word(self.prev(at)) {
            at = self.prev(at);
        }
        while at > 0 && self.is_word(self.prev(at)) {
            at = self.prev(at);
        }
        at
    }

    fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(0, |found| found + 1)
    }

    fn line_end(&self, at: usize) -> usize {
        self.text[at..]
            .find('\n')
            .map_or(self.text.len(), |found| at + found)
    }

    // ---- Layout ---------------------------------------------------------

    /// The draft's rows at `avail` cells for text. Lines wrap after spaces
    /// where they can and between units where they must.
    fn layout(&self, avail: usize) -> Vec<Layout> {
        let mut rows = Vec::new();
        let mut units = Vec::new();
        let mut start = 0;
        for line in self.text.split('\n') {
            let end = start + line.len();
            units.clear();
            let mut at = start;
            while at < end {
                let next = self.next(at);
                let text = &self.text[at..next];
                let (width, space) = match self.starting_at(at) {
                    Some(_) => (width(text), false),
                    None if text == "\t" => (TAB_WIDTH, true),
                    None => (cell_width(text), text == " "),
                };
                units.push(Unit {
                    end: next,
                    width: width.min(avail),
                    space,
                });
                at = next;
            }
            wrap(&units, start, avail, &mut rows);
            start = end + 1;
        }
        rows
    }

    /// The spans of one row: the prompt mark or indent, then text and
    /// placeholders.
    fn display(&self, index: usize, row: &Layout) -> Vec<(String, Style)> {
        let prefix = if index == 0 { MARK } else { INDENT };
        let style = if index == 0 {
            theme::PROMPT_MARK
        } else {
            theme::TEXT
        };
        let mut spans = vec![(prefix.to_owned(), style)];
        let mut at = row.range.start;
        while at < row.range.end {
            if let Some(placeholder) = self.starting_at(at) {
                spans.push((
                    self.text[placeholder.range.clone()].to_owned(),
                    theme::PLACEHOLDER,
                ));
                at = placeholder.range.end;
                continue;
            }
            let end = self
                .placeholders
                .iter()
                .map(|p| p.range.start)
                .find(|&start| start > at)
                .unwrap_or(row.range.end)
                .min(row.range.end);
            let text = self.text[at..end].replace('\t', &" ".repeat(TAB_WIDTH));
            spans.push((text, theme::TEXT));
            at = end;
        }
        spans
    }
}

/// One cluster, tab or placeholder of a line, as laid out.
struct Unit {
    end: usize,
    width: usize,
    space: bool,
}

/// One row of the draft.
struct Layout {
    range: Range<usize>,
    /// Each place the cursor can stop on the row, as a byte offset and a
    /// column: the row's start, then the end of each unit.
    stops: Vec<(usize, usize)>,
    /// Whether the next row continues the same line, so the row's end is
    /// the next row's start.
    wrapped: bool,
}

/// Wraps one line, starting at byte `start`, into rows.
fn wrap(units: &[Unit], start: usize, avail: usize, rows: &mut Vec<Layout>) {
    let mut first = 0;
    let mut column = 0;
    // The unit after the last space on this row, where it can break.
    let mut after_space = None;
    for (index, unit) in units.iter().enumerate() {
        if column + unit.width > avail && index > first {
            let at = match after_space {
                Some(at) if at > first && !unit.space => at,
                _ => index,
            };
            push_row(units, start, first..at, true, rows);
            column = units[at..index].iter().map(|unit| unit.width).sum();
            first = at;
            after_space = None;
        }
        column += unit.width;
        if unit.space {
            after_space = Some(index + 1);
        }
    }
    push_row(units, start, first..units.len(), false, rows);
}

fn push_row(
    units: &[Unit],
    line_start: usize,
    range: Range<usize>,
    wrapped: bool,
    rows: &mut Vec<Layout>,
) {
    let from = match range.start {
        0 => line_start,
        index => units[index - 1].end,
    };
    let mut stops = vec![(from, 0)];
    let mut column = 0;
    for unit in &units[range] {
        column += unit.width;
        stops.push((unit.end, column));
    }
    let to = stops.last().map_or(from, |&(end, _)| end);
    rows.push(Layout {
        range: from..to,
        stops,
        wrapped,
    });
}

/// The row and column of a byte offset. Where a row wraps, its end is the
/// next row's start.
fn locate(rows: &[Layout], at: usize) -> (usize, usize) {
    for (index, row) in rows.iter().enumerate() {
        if row.wrapped && at == row.range.end {
            continue;
        }
        if let Some(&(_, column)) = row.stops.iter().find(|&&(stop, _)| stop == at) {
            return (index, column);
        }
    }
    (0, 0)
}

/// The editor laid out for the renderer's footer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct View {
    rows: Vec<Vec<(String, Style)>>,
    cursor: Cursor,
}

impl View {
    /// The rows, for [`Inline::set_footer`](crate::Inline::set_footer).
    pub fn rows(&self) -> Vec<Vec<Span<'_>>> {
        self.rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|(text, style)| Span::new(text, *style))
                    .collect()
            })
            .collect()
    }

    /// The edit point, for [`Inline::set_cursor`](crate::Inline::set_cursor).
    pub fn cursor(&self) -> Cursor {
        self.cursor
    }
}

/// Whether `snapshot` with its placeholders expanded is exactly `text`.
fn expands_to(snapshot: &Snapshot, text: &str) -> bool {
    let mut rest = text;
    let mut at = 0;
    for placeholder in &snapshot.placeholders {
        let Some(after) = rest
            .strip_prefix(&snapshot.text[at..placeholder.range.start])
            .and_then(|rest| rest.strip_prefix(&*placeholder.content))
        else {
            return false;
        };
        rest = after;
        at = placeholder.range.end;
    }
    rest == &snapshot.text[at..]
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Composer {
    #[default]
    Bare,
    Rules,
    Box,
    Band,
}

impl Editor {
    /// Reserve chrome before wrapping so vertical motion uses the same width
    /// as the visible draft. In short windows the draft takes priority.
    pub fn composer(
        &mut self,
        cols: usize,
        rows: usize,
        mode: Composer,
        appearance: crate::Appearance,
    ) -> View {
        if mode == Composer::Bare || cols < 8 || (rows < 3 && mode != Composer::Band) {
            return self.view(cols, rows);
        }
        let boxed = mode == Composer::Box;
        let band = mode == Composer::Band;
        let inner = cols - if boxed { 4 } else { 0 };
        let mut view = self.view(inner, if band { rows } else { rows - 2 });
        let accent = appearance.accent();
        for row in &mut view.rows {
            let mut left = inner;
            for (text, style) in row.iter_mut() {
                let (prefix, _) = crate::split_at_width(text, left);
                left -= width(prefix);
                text.truncate(prefix.len());
                if band {
                    *style = if appearance.theme == crate::Theme::Native {
                        style.reverse()
                    } else {
                        appearance.composer()
                    };
                }
            }
            if boxed {
                row.insert(0, ("│ ".into(), accent));
                row.push((format!("{} │", " ".repeat(left)), accent));
            } else {
                let fill = if band { row[0].1 } else { Style::PLAIN };
                row.push((" ".repeat(left), fill));
            }
        }
        if boxed {
            view.cursor.column += 2;
        }
        if !band {
            let edge = |a: char, b: char| {
                let line = if boxed {
                    format!("{a}{}{b}", "─".repeat(cols - 2))
                } else {
                    "─".repeat(cols)
                };
                vec![(line, accent)]
            };
            view.rows.insert(0, edge('╭', '╮'));
            view.rows.push(edge('╰', '╯'));
            view.cursor.row += 1;
        }
        view
    }
}
