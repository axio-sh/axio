//! Read only the rows already prepared for the pending approval.
use super::{Session, wording};
use axio_runtime::files::{LineEnding, ReviewDiff};
use axio_term::{Event, Key, KeyCode, Size, sanitize, split_at_width};
use std::collections::VecDeque;
use std::io;
use std::time::Instant;

struct Piece {
    index: usize,
    prefix: usize,
    offset: usize,
    text: String,
}

#[derive(Default)]
pub(super) struct View {
    top: usize,
    whitespace: bool,
    highlights: Vec<Vec<std::ops::Range<usize>>>,
    painted: Option<(Size, usize)>,
}

fn display(text: &str, ending: Option<&LineEnding>) -> String {
    let clean = sanitize(text);
    let Some(ending) = ending else {
        return clean.replace('\t', "    ");
    };
    let mut shown = clean.replace(' ', "·").replace('\t', "→···");
    shown.push_str(match ending {
        LineEnding::Lf => "␊",
        LineEnding::Crlf => "␍␊",
        LineEnding::Cr => "␍",
        LineEnding::Missing => "∅",
    });
    shown
}

impl View {
    fn page(&mut self, title: &str, source: &ReviewDiff, size: Size) -> Vec<String> {
        let endings = if self.whitespace {
            source.endings.as_slice()
        } else {
            &[]
        };
        let width = usize::from(size.cols).max(1);
        let room = usize::from(size.rows).saturating_sub(2);
        // Keep only a screenful, including when End requests the last page.
        let mut lines = VecDeque::new();
        let mut total = 0usize;
        let end = self.top.saturating_add(room);
        let mut push = |line: &str, index: usize, prefix: usize, offset: usize| {
            if lines.len() == room && total.saturating_sub(room) < self.top {
                lines.pop_front();
            }
            if lines.len() < room {
                lines.push_back(Piece {
                    index,
                    prefix,
                    offset,
                    text: line.to_owned(),
                });
            }
            total += 1;
            total > end
        };
        'rows: for (index, (mut clean, body, _)) in wording::numbered_diff(&source.text).enumerate()
        {
            let prefix = clean.len();
            clean.push_str(&display(body, endings.get(index)));
            let mut rest = clean.as_str();
            loop {
                let (part, tail) = split_at_width(rest, width);
                if part.is_empty() {
                    if push("…", index, prefix, clean.len() - rest.len()) {
                        break 'rows;
                    }
                    if tail.is_empty() {
                        break;
                    }
                    rest = &tail[tail.chars().next().unwrap().len_utf8()..];
                } else {
                    if push(part, index, prefix, clean.len() - rest.len()) {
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
        self.highlights = highlights(&source.text, endings, &lines);
        rows.extend(lines.into_iter().map(|piece| piece.text));
        let more = if total > end { "↓" } else { "end" };
        rows.push(format!(
            "Esc back · row {} · {more} · w whitespace · ↑ ↓ scroll · PgUp PgDn · Home End",
            self.top + 1
        ));
        rows
    }
}

// The file planner emits one hunk, with removed lines before added
// lines. Pair by ordinal and compare only the rows on this page.
fn highlights(
    source: &str,
    endings: &[LineEnding],
    lines: &VecDeque<Piece>,
) -> Vec<Vec<std::ops::Range<usize>>> {
    let mut marks = vec![Vec::new(); lines.len() + 1];
    let Some(last) = lines.back() else {
        return marks;
    };
    let body = source.lines().skip(3).enumerate();
    let removed = body.clone().filter(|(_, s)| s.starts_with('-'));
    let added = body.filter(|(_, s)| s.starts_with('+'));
    for (old, new) in removed.zip(added) {
        if old.0 > last.index {
            break;
        }
        for ((index, text), (other_index, other)) in [(old, new), (new, old)] {
            let first = lines.partition_point(|piece| piece.index < index);
            if lines.get(first).is_none_or(|line| line.index != index)
                || text.len() > 4097
                || other.len() > 4097
            {
                continue;
            }
            let text = display(&text[1..], endings.get(index));
            let other = display(&other[1..], endings.get(other_index));
            let ranges = axio_term::changed_words(&text, &other);
            for (i, piece) in lines.iter().enumerate().skip(first) {
                if piece.index != index {
                    break;
                }
                let start = piece.offset;
                let end = start + piece.text.len();
                for range in &ranges {
                    let lo = (range.start + piece.prefix).max(start);
                    let hi = (range.end + piece.prefix).min(end);
                    if lo < hi {
                        marks[i + 1].push(lo - start..hi - start);
                    }
                }
            }
        }
    }
    marks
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
            KeyCode::Char('w') => {
                view.whitespace = !view.whitespace;
                view.painted = None;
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
        let rows = view.page(&pending.title, pending.full_diff.as_ref().unwrap(), size);
        self.terminal
            .show_highlighted(&rows, size, &view.highlights)?;
        view.painted = Some((size, view.top));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_words_follow_wide_line_numbers() {
        let mut view = View::default();
        let rows = view.page(
            "file",
            &ReviewDiff {
                text: "--- a/file\n+++ b/file\n@@ -10000 +10000 @@\n-same before\n+same after\n"
                    .into(),
                endings: vec![LineEnding::Lf; 2],
            },
            Size { cols: 16, rows: 8 },
        );
        let marked: Vec<_> = rows
            .iter()
            .zip(&view.highlights)
            .flat_map(|(line, hits)| hits.iter().map(move |r| &line[r.clone()]))
            .collect();
        assert_eq!(marked, ["bef", "ore", "aft", "er"]);
    }
}
