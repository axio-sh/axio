//! An explicit, read-only view of the current session. No disk or provider reads.
use super::{Picker, Session};
use axio_term::{KeyCode, Size, sanitize, split_at_width, width};
use std::io::{self, Write};

const MODES: [&str; 4] = ["workspace", "inspector", "review", "command-centre"];

type Position = (Size, usize, usize, usize, usize);

#[derive(Default)]
pub(super) struct Workspace {
    painted: Option<Position>,
    mode: usize,
    selected: usize,
    scroll: usize,
    follow: bool,
    split: usize,
    count: usize,
}

impl Workspace {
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
            KeyCode::End | KeyCode::Tab | KeyCode::Left | KeyCode::Right => self.follow = true,
            _ => {}
        }
        match code {
            KeyCode::Tab => {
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
                self.selected = if code == KeyCode::Left {
                    self.selected.saturating_sub(1)
                } else {
                    (self.selected + 1).min(self.count.saturating_sub(1))
                };
                self.scroll = 0;
            }
            _ => {}
        }
    }

    fn rows(&mut self, size: Size, body: &str, side: &[String]) -> Vec<String> {
        let cols = usize::from(size.cols).min(512);
        let height = usize::from(size.rows).min(256);
        let wide = cols >= 72;
        let left = if wide {
            cols - cols * self.split / 100 - 3
        } else {
            cols
        };
        let room = height.saturating_sub(2);
        let mut lines = Vec::new();
        for line in body.lines() {
            let mut rest = line;
            loop {
                let (prefix, tail) = split_at_width(rest, left);
                if prefix.is_empty() || tail.is_empty() {
                    break;
                }
                lines.push(prefix);
                rest = tail;
            }
            lines.push(rest);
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
        for i in 0..room {
            let line = lines.get(self.scroll + i).copied().unwrap_or("");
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

    pub(super) fn workspace_rows(&mut self) -> io::Result<()> {
        if !self.terminal.in_view() {
            self.inline.leave();
            let mut out = io::stdout().lock();
            while !self.inline.flush(&mut out)? {}
            out.flush()?;
        }
        let Some(Picker::Workspace(view)) = &mut self.picker else {
            return Ok(());
        };
        // A resumed terminal always needs a frame, even at the same size.
        let size = self.inline.size();
        if self.terminal.in_view() && !view.needs_frame(size) {
            return Ok(());
        }
        let live = self.turn.is_some();
        let mut side = Vec::new();
        let mut body = String::new();
        match view.mode {
            0 => {
                let mut prompts = self
                    .pending_prompt
                    .iter()
                    .chain(self.prompts.iter().rev())
                    .take(100);
                side.extend(
                    prompts
                        .clone()
                        .map(|p| p.lines().next().unwrap_or("").to_owned()),
                );
                if let Some(prompt) = prompts.nth(view.selected) {
                    body.push_str("› ");
                    body.push_str(prompt);
                    body.push_str("\n\n");
                }
                if view.selected == 0 {
                    body.push_str(self.answer.preview());
                } else {
                    body.push_str("Only the latest reply is held in this view. Earlier answers remain in scrollback.");
                }
            }
            1 | 2 => {
                let review = view.mode == 2;
                for (title, details) in self.details.iter().rev() {
                    if review
                        && !matches!(
                            details.split_whitespace().next(),
                            Some(axio_runtime::files::EDIT | axio_runtime::files::WRITE)
                        )
                    {
                        continue;
                    }
                    if side.len() == view.selected {
                        body = format!("{title}\n\n{details}");
                    }
                    side.push(title.clone());
                }
                if body.is_empty() {
                    body.push_str(if review {
                        "No recorded patches."
                    } else {
                        "No completed activity."
                    });
                }
            }
            _ => {
                side.push("Current session".into());
                side.extend(self.details.iter().rev().map(|(title, _)| title.clone()));
                body = format!(
                    "{} prompts · {} queued · {} recent calls\n\n",
                    self.prompts.len() + usize::from(self.pending_prompt.is_some()),
                    self.queued.len(),
                    self.details.len()
                );
                for (title, _) in self.details.iter().rev() {
                    body.push_str(title);
                    body.push('\n');
                }
                if view.selected > 0
                    && let Some((_, text)) = self.details.iter().rev().nth(view.selected - 1)
                {
                    body = text.clone();
                }
            }
        }
        view.count = side.len();
        view.selected = view.selected.min(side.len().saturating_sub(1));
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
            *rows.last_mut().unwrap() = format!("{stage} · Esc close · Ctrl+C stop · Tab view");
        }
        self.terminal.show_view(&rows, size)?;
        view.painted = Some(view.position(size));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
