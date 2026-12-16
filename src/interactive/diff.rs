//! Read only the rows already prepared for the pending approval.
use super::{Session, wording};
use axio_term::{Event, Key, KeyCode, Size, sanitize, split_at_width};
use std::collections::VecDeque;
use std::io;
use std::time::Instant;

#[derive(Default)]
pub(super) struct View {
    top: usize,
    painted: Option<(Size, usize)>,
}

impl View {
    fn page(&mut self, title: &str, source: &str, size: Size) -> Vec<String> {
        let width = usize::from(size.cols).max(1);
        let room = usize::from(size.rows).saturating_sub(2);
        // Keep only a screenful, including when End requests the last page.
        let mut lines = VecDeque::new();
        let mut total = 0usize;
        let end = self.top.saturating_add(room);
        let mut push = |line: &str| {
            if lines.len() == room && total.saturating_sub(room) < self.top {
                lines.pop_front();
            }
            if lines.len() < room {
                lines.push_back(line.to_owned());
            }
            total += 1;
            total > end
        };
        'rows: for (row, _) in wording::numbered_diff(source) {
            let clean = sanitize(&row).replace('\t', "    ");
            let mut rest = clean.as_str();
            loop {
                let (part, tail) = split_at_width(rest, width);
                if part.is_empty() {
                    if push("…") {
                        break 'rows;
                    }
                    if tail.is_empty() {
                        break;
                    }
                    rest = &tail[tail.chars().next().unwrap().len_utf8()..];
                } else {
                    if push(part) {
                        break 'rows;
                    }
                    rest = tail;
                }
                if rest.is_empty() {
                    break;
                }
            }
        }
        self.top = self.top.min(total.saturating_sub(room.max(1)));
        let mut rows = vec![format!("Proposed diff · {title}")];
        rows.extend(lines);
        let more = if total > end { "↓" } else { "end" };
        rows.push(format!(
            "Esc back · row {} · {more} · ↑ ↓ scroll · PgUp PgDn · Home End",
            self.top + 1
        ));
        rows
    }
}

impl Session {
    pub(super) fn diff_event(&mut self, event: &Event) -> bool {
        let Some(pending) = self.approval.as_mut() else {
            return false;
        };
        let Some(view) = pending.diff.as_mut() else {
            return false;
        };
        let Event::Key(key) = event else {
            return matches!(event, Event::Paste(_));
        };
        if *key == Key::ctrl('c') || *key == Key::ctrl('z') {
            return false;
        }
        if !key.mods.is_empty() {
            return true;
        }
        let page = usize::from(self.inline.size().rows)
            .saturating_sub(3)
            .max(1);
        match key.code {
            KeyCode::Escape | KeyCode::Char('q' | 'd') => {
                pending.diff = None;
                // Trailing input from the viewer must not approve the edit.
                self.control.open_prompt(Instant::now());
            }
            KeyCode::Up => view.top = view.top.saturating_sub(1),
            KeyCode::Down => view.top = view.top.saturating_add(1),
            KeyCode::PageUp => view.top = view.top.saturating_sub(page),
            KeyCode::PageDown => view.top = view.top.saturating_add(page),
            KeyCode::Home => view.top = 0,
            KeyCode::End => view.top = usize::MAX,
            _ => {}
        }
        true
    }

    pub(super) fn show_diff(&mut self) -> io::Result<()> {
        self.prepare_view()?;
        let pending = self.approval.as_mut().unwrap();
        let view = pending.diff.as_mut().unwrap();
        let size = self.inline.size();
        if self.terminal.in_view() && view.painted == Some((size, view.top)) {
            return Ok(());
        }
        let rows = view.page(&pending.title, pending.full_diff.as_deref().unwrap(), size);
        self.terminal.show_view(&rows, size)?;
        view.painted = Some((size, view.top));
        Ok(())
    }
}
