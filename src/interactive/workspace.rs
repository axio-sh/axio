//! Read-only views. Only an explicit inspector search reads recorded history.
use super::session_search::{Request, Results};
use super::{Picker, Session};
use axio_term::{KeyCode, Size, sanitize, split_at_width, width};
use std::io::{self, Write};
use std::sync::{Arc, Weak};

const MODES: [&str; 4] = ["workspace", "inspector", "review", "command-centre"];

const TURNS: usize = 100;

#[derive(Default)]
pub(super) struct Replies(std::collections::BTreeMap<usize, String>);

impl Replies {
    pub fn record(&mut self, index: usize, answer: &str) {
        self.0.insert(index, answer.to_owned());
        if self.0.len() > TURNS {
            self.0.pop_first();
        }
    }

    pub fn truncate(&mut self, index: usize) {
        self.0.retain(|i, _| *i < index);
    }

    pub fn restore(&mut self, branch: &super::Branch) {
        self.0.clear();
        let mut index = branch.prompts.len();
        let mut last = None;
        for entry in branch.history.entries().iter().rev() {
            match entry {
                super::Entry::Item(super::Item::Message { text }) if last.is_none() => {
                    last = Some(text)
                }
                super::Entry::Prompt(_) => {
                    index -= 1;
                    let mut answer = super::copy::Answer::default();
                    if let Some(text) = last.take() {
                        answer.append(text);
                    }
                    self.record(index, answer.preview());
                    if self.0.len() == TURNS {
                        break;
                    }
                }
                _ => {}
            }
        }
    }
}

type Position = (Size, usize, usize, usize, usize);

#[derive(Default)]
pub(super) struct Workspace {
    painted: Option<Position>,
    mode: usize,
    selected: usize,
    hunk: usize,
    hunks: usize,
    scroll: usize,
    follow: bool,
    expanded: bool,
    elapsed: Option<u64>,
    filter: Option<String>,
    token: Option<Arc<()>>,
    results: Option<Box<Results>>,
    occurrence: usize,
    editing: bool,
    reveal: bool,
    highlights: Vec<Vec<std::ops::Range<usize>>>,
    split: usize,
    count: usize,
}

impl Workspace {
    pub(super) fn search_event(&mut self, event: &axio_term::Event) -> bool {
        use axio_term::{Event, Key, Modifiers};
        if self.mode > 1 {
            return false;
        }
        let Event::Key(key) = event else {
            return self.editing && matches!(event, Event::Paste(_));
        };
        if *key == Key::plain(KeyCode::Escape) && self.filter.is_some() {
            self.filter = None;
            self.editing = false;
        } else if !self.editing {
            if *key != Key::char('/') {
                return false;
            }
            self.filter = Some(String::new());
            self.editing = true;
        } else {
            let query = self.filter.as_mut().unwrap();
            match key.code {
                KeyCode::Backspace => {
                    query.pop();
                }
                KeyCode::Char(c)
                    if key.mods.without(Modifiers::SHIFT).is_empty() && !c.is_control() =>
                {
                    if query.len() < 128 {
                        query.push(c);
                    }
                }
                KeyCode::Enter => {
                    self.editing = false;
                    self.invalidate();
                    return true;
                }
                _ => return false,
            }
        }
        self.token = None;
        self.results = None;
        self.selected = 0;
        self.reveal = true;
        self.scroll = 0;
        self.follow = false;
        self.invalidate();
        true
    }

    pub(super) fn request(&mut self) -> Option<Request> {
        if self.mode != 1 || self.editing || self.token.is_some() {
            return None;
        }
        let query = self.filter.clone()?;
        if query.is_empty() {
            self.filter = None;
            return None;
        }
        let token = self.token.insert(Arc::new(()));
        Some(Request {
            token: Arc::downgrade(token),
            query,
        })
    }

    pub(super) fn found(&mut self, token: Weak<()>, result: Results) {
        if self
            .token
            .as_ref()
            .is_some_and(|t| token.ptr_eq(&Arc::downgrade(t)))
        {
            self.results = Some(Box::new(result));
            self.reveal = true;
            self.invalidate();
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.painted = None;
    }

    fn position(&self, size: Size) -> Position {
        (size, self.mode, self.selected, self.scroll, self.split)
    }

    fn needs_frame(&self, size: Size) -> bool {
        self.painted != Some(self.position(size))
    }

    pub fn key(&mut self, code: KeyCode, height: usize) {
        let page = height.saturating_sub(4).max(1);
        match code {
            KeyCode::Up | KeyCode::PageUp | KeyCode::Home => self.follow = false,
            KeyCode::End | KeyCode::Tab => self.follow = true,
            _ => {}
        }
        match code {
            KeyCode::Char('n' | 'p') | KeyCode::Left | KeyCode::Right
                if self.mode == 1 && self.filter.is_some() =>
            {
                let count = self.results.as_ref().map_or(0, |r| r.count);
                if count > 0 {
                    let back = matches!(code, KeyCode::Left | KeyCode::Char('p'));
                    self.selected = (self.selected + if back { count - 1 } else { 1 }) % count;
                    self.reveal = true;
                    self.invalidate();
                }
            }
            KeyCode::Enter if self.mode == 1 && self.filter.is_none() => {
                self.expanded = !self.expanded;
                self.scroll = 0;
                self.invalidate();
            }
            KeyCode::Char(c @ ('n' | 'p')) if self.mode == 2 => {
                let next = if c == 'p' {
                    self.hunk.saturating_sub(1)
                } else {
                    (self.hunk + 1).min(self.hunks.saturating_sub(1))
                };
                if next != self.hunk {
                    self.hunk = next;
                    self.scroll = 0;
                    self.invalidate();
                }
            }
            KeyCode::Tab => {
                self.hunk = 0;
                self.expanded = false;
                self.filter = None;
                self.results = None;
                self.token = None;
                self.editing = false;
                self.mode = (self.mode + 1) % MODES.len();
                self.selected = 0;
                self.scroll = 0;
            }
            KeyCode::Up => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Down => self.scroll = self.scroll.saturating_add(1),
            KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(page),
            KeyCode::PageDown => self.scroll = self.scroll.saturating_add(page),
            KeyCode::Home => self.scroll = 0,
            KeyCode::End => self.scroll = usize::MAX,
            KeyCode::Char('[') => self.split = self.split.saturating_sub(5).max(25),
            KeyCode::Char(']') => self.split = (self.split + 5).min(55),
            KeyCode::Left | KeyCode::Right => {
                let next = if code == KeyCode::Left {
                    self.selected.saturating_sub(1)
                } else {
                    (self.selected + 1).min(self.count.saturating_sub(1))
                };
                if self.mode == 2 && next == self.selected {
                    return;
                }
                self.selected = next;
                self.reveal = self.filter.is_some();
                self.follow = self.filter.is_none();
                self.expanded = false;
                self.invalidate();
                self.hunk = 0;
                self.scroll = 0;
            }
            _ => {}
        }
    }

    fn rows(&mut self, size: Size, body: &str, side: &[String]) -> Vec<String> {
        let cols = usize::from(size.cols).min(512);
        let height = usize::from(size.rows).min(256);
        let searching = self.mode == 1 && self.filter.is_some();
        let wide = cols >= 72 && !searching;
        let left = if wide {
            cols - cols * self.split / 100 - 3
        } else {
            cols
        };
        let room = height.saturating_sub(2);
        let mut lines = Vec::new();
        let mut offset = 0;
        let hits = if searching {
            if self.count == 0 {
                Vec::new()
            } else {
                axio_term::match_ranges(body, self.filter.as_deref().unwrap_or(""))
                    .into_iter()
                    .nth(self.occurrence)
                    .into_iter()
                    .collect()
            }
        } else if side.is_empty() {
            Vec::new()
        } else {
            axio_term::match_ranges(body, self.filter.as_deref().unwrap_or(""))
        };
        for raw in body.split_inclusive('\n') {
            let mut rest = raw.trim_end_matches('\n');
            let mut start = offset;
            offset += raw.len();
            loop {
                let (prefix, tail) = split_at_width(rest, left);
                if prefix.is_empty() || tail.is_empty() {
                    break;
                }
                lines.push((start, prefix));
                start += prefix.len();
                rest = tail;
            }
            lines.push((start, rest));
        }
        if std::mem::take(&mut self.reveal)
            && let Some(first) = hits.first()
        {
            let row = lines
                .partition_point(|(start, _)| *start <= first.start)
                .saturating_sub(1);
            self.scroll = row.saturating_sub(room / 3);
        }
        let bottom = lines.len().saturating_sub(room.max(1));
        self.scroll = if self.follow && self.mode == 0 && self.selected == 0 {
            bottom
        } else {
            self.scroll.min(bottom)
        };
        let mut rows = vec![format!(
            "AXIO / {}   ·   {} of {}   ·   Tab view",
            MODES[self.mode],
            self.scroll + 1,
            lines.len().max(1)
        )];
        if !wide {
            rows[0] = format!(
                "{} · Tab view · {}/{}",
                MODES[self.mode],
                self.selected + 1,
                side.len().max(1)
            );
        }
        let start = self.selected.saturating_sub(room.saturating_sub(1));
        self.highlights.clear();
        self.highlights.resize_with(room + 1, Vec::new);
        for i in 0..room {
            let (offset, line) = lines
                .get(self.scroll + i)
                .copied()
                .unwrap_or((body.len(), ""));
            let end = offset + line.len();
            let first = hits.partition_point(|hit| hit.end <= offset);
            for hit in hits[first..].iter().take_while(|hit| hit.start < end) {
                self.highlights[i + 1]
                    .push(hit.start.saturating_sub(offset)..hit.end.min(end) - offset);
            }
            if wide {
                let entry = side.get(start + i).map(String::as_str).unwrap_or("");
                let mark = if start + i == self.selected && !entry.is_empty() {
                    "› "
                } else {
                    "  "
                };
                rows.push(format!(
                    "{line}{} │ {mark}{entry}",
                    " ".repeat(left.saturating_sub(width(line)))
                ));
            } else {
                rows.push(line.into());
            }
        }
        rows.push("F3 or Esc close · ↑ ↓ scroll · ← → item · [ ] split · Tab view".into());
        rows.truncate(height);
        rows
    }
}

impl Session {
    pub(super) fn close_workspace(&mut self) {
        if matches!(self.picker, Some(Picker::Workspace(_))) {
            self.picker = None;
            self.control.close();
        }
    }

    pub(super) fn open_workspace(&mut self) {
        let mode = MODES
            .iter()
            .position(|&s| s == self.design.layout)
            .unwrap_or(0);
        self.picker = Some(Picker::Workspace(Workspace {
            mode,
            follow: self.pending_prompt.is_some(),
            split: 36,
            ..Workspace::default()
        }));
        self.control.open_picker();
    }

    pub(super) fn prepare_view(&mut self) -> io::Result<()> {
        if !self.terminal.in_view() {
            self.inline.leave();
            let mut out = io::stdout().lock();
            while !self.inline.flush(&mut out)? {}
            out.flush()?;
        }
        Ok(())
    }

    pub(super) fn workspace_rows(&mut self) -> io::Result<()> {
        self.prepare_view()?;
        let Some(Picker::Workspace(view)) = &mut self.picker else {
            return Ok(());
        };
        // A resumed terminal always needs a frame, even at the same size.
        let size = self.inline.size();
        let elapsed = self
            .turn
            .as_ref()
            .map(|_| self.turn_started.elapsed().as_secs());
        if self.terminal.in_view() && !view.needs_frame(size) && view.elapsed == elapsed {
            return Ok(());
        }
        view.elapsed = elapsed;
        let live = self.turn.is_some();
        let mut side = Vec::new();
        let mut body = String::new();
        match view.mode {
            0 => {
                let query = view.filter.as_deref().unwrap_or("").to_lowercase();
                let pending = self
                    .pending_prompt
                    .as_deref()
                    .map(|p| (p, self.answer.preview()));
                let past = self.prompts.iter().enumerate().rev().map(|(i, p)| {
                    (
                        p.as_str(),
                        self.replies.0.get(&i).map(String::as_str).unwrap_or(""),
                    )
                });
                for (prompt, answer) in pending.into_iter().chain(past).take(TURNS) {
                    if !query.is_empty()
                        && !prompt.to_lowercase().contains(&query)
                        && !answer.to_lowercase().contains(&query)
                    {
                        continue;
                    }
                    if side.len() == view.selected {
                        body = format!("› {prompt}\n\n{answer}");
                    }
                    side.push(prompt.lines().next().unwrap_or("").to_owned());
                }
                if side.is_empty() {
                    body = if query.is_empty() {
                        "No turns yet."
                    } else {
                        "No matching turns."
                    }
                    .into();
                }
            }
            1 if view.filter.is_some() => {
                view.count = view.results.as_ref().map_or(0, |r| r.count);
                if let Some((_, text, occurrence)) = view
                    .results
                    .as_ref()
                    .and_then(|r| r.selected(view.selected))
                {
                    view.occurrence = occurrence;
                    body.push_str(text);
                } else if view.editing {
                    body.push_str("Find prompts, replies, calls and results · Enter search");
                } else if let Some(result) = &view.results {
                    body.push_str(result.note.unwrap_or("No recorded matches."));
                } else {
                    body.push_str("Searching recorded session…");
                }
            }
            1 => {
                for row in self.rows.values() {
                    let title = super::wording::running_for(&row.title, row.started.elapsed());
                    if side.len() == view.selected {
                        body = format!("{title}\n\n{}", row.preview);
                    }
                    side.push(title);
                }
                if let Some((title, started)) = &self.searching {
                    let text = super::wording::running_for(title, started.elapsed());
                    if side.len() == view.selected {
                        body.clone_from(&text);
                    }
                    side.push(text);
                }
                for row in self.details.iter().rev() {
                    let (title, details) = (&row.title, &row.text);
                    if side.len() == view.selected {
                        if view.expanded {
                            body = format!("{title}\n\n{details}");
                        } else {
                            let preview = details
                                .lines()
                                .filter(|line| !line.trim().is_empty())
                                .take(2)
                                .collect::<Vec<_>>()
                                .join("\n");
                            body = format!(
                                "{title}\n\n{preview}\n\n{} lines · Enter expand",
                                details.lines().count()
                            );
                        }
                    }
                    side.push(title.clone());
                }
                if body.is_empty() {
                    body.push_str("No completed activity.");
                }
            }
            2 => {
                // The planner emits one hunk per applied file call.
                let mut files = Vec::new();
                for row in self.details.iter().rev() {
                    if let Some(path) = row.patch_path.as_deref()
                        && !files.contains(&path)
                    {
                        files.push(path);
                    }
                }
                view.selected = view.selected.min(files.len().saturating_sub(1));
                if let Some(&path) = files.get(view.selected) {
                    let hunks: Vec<_> = self
                        .details
                        .iter()
                        .rev()
                        .filter(|row| row.patch_path.as_deref() == Some(path))
                        .collect();
                    view.hunks = hunks.len();
                    view.hunk = view.hunk.min(view.hunks - 1);
                    let row = hunks[view.hunk];
                    body = format!("{}\n\n{}", row.title, row.text);
                    side.extend(files.into_iter().map(sanitize));
                } else {
                    body.push_str("No recorded patches.");
                }
            }
            _ => {
                side.push("Current session".into());
                side.extend(self.details.iter().rev().map(|row| row.title.clone()));
                body = format!(
                    "{} prompts · {} queued · {} recent calls\n\n",
                    self.prompts.len() + usize::from(self.pending_prompt.is_some()),
                    self.queued.len(),
                    self.details.len()
                );
                for row in self.details.iter().rev() {
                    let title = &row.title;
                    body.push_str(title);
                    body.push('\n');
                }
                if view.selected > 0
                    && let Some(row) = self.details.iter().rev().nth(view.selected - 1)
                {
                    body = row.text.clone();
                }
            }
        }
        if view.mode != 1 || view.filter.is_none() {
            view.count = side.len();
            view.selected = view.selected.min(side.len().saturating_sub(1));
        }
        let body = sanitize(&body).replace('\t', "    ");
        if !live {
            view.follow = false;
        }
        let mut rows = view.rows(size, &body, &side);
        if live && rows.len() > 1 {
            let stage = if self.compacting.is_some() {
                "Compacting"
            } else if self.retrying.is_some() {
                "Retrying"
            } else if let Some((title, _)) = &self.searching {
                title
            } else if let Some(row) = self.rows.values().next() {
                &row.title
            } else if self.text.is_some() {
                "Receiving reply"
            } else {
                "Waiting for reply"
            };
            let stage = super::wording::running_for(stage, self.turn_started.elapsed());
            *rows.last_mut().unwrap() = format!("{stage} · Esc close · Ctrl+C stop · Tab view");
        }
        if view.mode == 2 && view.count > 0 && rows.len() > 1 {
            rows[0] = format!(
                "AXIO / review · file {}/{} · hunk {}/{}",
                view.selected + 1,
                view.count,
                view.hunk + 1,
                view.hunks
            );
            if !live {
                *rows.last_mut().unwrap() =
                    "← → file · p n hunk · ↑ ↓ scroll · F3 or Esc close · Tab view".into();
            }
        }
        if view.mode == 1
            && rows.len() > 1
            && let Some(query) = &view.filter
        {
            rows[0] = if let Some((kind, _, _)) = view
                .results
                .as_ref()
                .and_then(|r| r.selected(view.selected))
            {
                format!(
                    "Session · {}/{} · {kind} · n p match · Esc clear",
                    view.selected + 1,
                    view.count
                )
            } else {
                "Session · Esc clear".into()
            };
            *rows.last_mut().unwrap() = format!("/ {query}");
        } else if view.mode == 1
            && rows.len() > 1
            && view.selected >= self.rows.len() + usize::from(self.searching.is_some())
            && view.count > 0
        {
            let action = if view.expanded { "collapse" } else { "expand" };
            *rows.last_mut().unwrap() =
                format!("Enter {action} · / session search · ← → call · ↑ ↓ scroll · Esc close");
        } else if view.mode == 1 && !live && rows.len() > 1 {
            *rows.last_mut().unwrap() = "/ session search · F3 or Esc close · Tab view".into();
        }
        if view.mode == 0 && rows.len() > 1 {
            if let Some(query) = &view.filter {
                let hint = if view.editing {
                    "Enter accept"
                } else {
                    "← → turn"
                };
                rows[0] = format!("Find · {} matches · {hint} · Esc clear", side.len());
                *rows.last_mut().unwrap() = format!("/ {query}");
            } else if !live {
                *rows.last_mut().unwrap() =
                    "F3 or Esc close · / find · ← → turn · ↑ ↓ scroll · Tab view".into();
            }
        }
        self.terminal
            .show_highlighted(&rows, size, &view.highlights)?;
        view.painted = Some(view.position(size));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_search_ignores_a_late_result() {
        use axio_term::{Event, Key};
        let mut view = Workspace {
            mode: 1,
            ..Workspace::default()
        };
        for c in "/x".chars() {
            assert!(view.search_event(&Event::Key(Key::char(c))));
        }
        assert!(view.search_event(&Event::Key(Key::plain(KeyCode::Enter))));
        let old = view.request().unwrap();
        assert!(view.search_event(&Event::Key(Key::plain(KeyCode::Escape))));
        assert_eq!(old.token.strong_count(), 0);
        view.found(old.token, Results::default());
        assert!(view.results.is_none());
    }

    #[test]
    fn review_stays_on_the_current_hunk_at_file_and_hunk_boundaries() {
        let mut view = Workspace {
            mode: 2,
            count: 1,
            hunk: 1,
            hunks: 2,
            scroll: 4,
            ..Workspace::default()
        };
        for code in [KeyCode::Left, KeyCode::Right, KeyCode::Char('n')] {
            view.key(code, 12);
            assert_eq!((view.hunk, view.scroll), (1, 4));
        }
    }

    #[test]
    fn search_reveals_a_wrapped_match_and_respects_manual_scroll() {
        let mut view = Workspace::default();
        for c in "/quartz".chars() {
            assert!(view.search_event(&axio_term::Event::Key(axio_term::Key::char(c))));
        }
        let size = Size { cols: 8, rows: 5 };
        let body = "first\n2\n3\n4\n5\n6\n123456QuArtz\nend";
        let rows = view.rows(size, body, &["first".into()]);
        assert!(rows.iter().any(|row| row == "123456Qu"), "{rows:?}");
        assert!(rows.iter().any(|row| row == "Artz"));
        assert_eq!(view.highlights[2].first(), Some(&(6..8)));
        assert_eq!(view.highlights[3].first(), Some(&(0..4)));
        view.key(KeyCode::Home, 5);
        assert_eq!(view.rows(size, body, &["first".into()])[1], "first");
    }

    #[test]
    fn replies_drop_old_and_abandoned_turns() {
        let mut replies = Replies::default();
        for index in 0..=TURNS {
            replies.record(index, "old");
        }
        assert_eq!(replies.0.len(), TURNS);
        assert!(!replies.0.contains_key(&0));
        replies.truncate(2);
        replies.record(2, "new");
        assert_eq!(replies.0.len(), 2);
        assert_eq!(replies.0[&2], "new");
    }

    #[test]
    fn live_workspace_tracks_the_tail_until_the_reader_scrolls_back() {
        let mut view = Workspace {
            follow: true,
            ..Workspace::default()
        };
        let size = Size { cols: 40, rows: 4 };
        let rows = view.rows(size, "one\ntwo\nthree", &[]);
        assert_eq!(rows[2], "three");
        view.key(KeyCode::Up, 4);
        let rows = view.rows(size, "one\ntwo\nthree\nfour", &[]);
        assert_eq!(rows[1], "one");
        view.key(KeyCode::End, 4);
        let rows = view.rows(size, "one\ntwo\nthree\nfour\nfive", &[]);
        assert_eq!(rows[2], "five");
    }

    #[test]
    fn a_static_view_redraws_only_for_visible_changes() {
        let mut view = Workspace::default();
        let size = Size {
            cols: 100,
            rows: 30,
        };
        assert!(view.needs_frame(size));
        view.painted = Some(view.position(size));
        view.key(KeyCode::Home, 30);
        assert!(!view.needs_frame(size));
        view.key(KeyCode::Tab, 30);
        assert!(view.needs_frame(size));
        view.painted = Some(view.position(size));
        assert!(view.needs_frame(Size { cols: 30, rows: 18 }));
    }
}
