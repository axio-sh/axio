//! Search visible command names and descriptions without executing a match.
use super::{
    BOLD, CHOSEN, DIM,
    commands::{COMMANDS, Spec},
    query_tail,
};
use axio_term::{Key, KeyCode, Modifiers, Style};

#[derive(Default)]
pub(super) struct Palette {
    query: String,
    picked: usize,
}

impl Palette {
    fn matches(&self) -> Vec<&'static Spec> {
        let query = self.query.to_ascii_lowercase();
        COMMANDS
            .iter()
            .filter(|spec| {
                let summary = spec.summary.to_ascii_lowercase();
                query
                    .split_whitespace()
                    .all(|word| spec.word.contains(word) || summary.contains(word))
            })
            .collect()
    }

    pub(super) fn key(&mut self, key: Key) -> Option<String> {
        if let Some(index) = navigate(self.picked, self.matches().len(), key.code) {
            self.picked = index;
            return None;
        }
        match key.code {
            KeyCode::Backspace => {
                self.query.pop();
                self.picked = 0;
            }
            KeyCode::Char(c)
                if key.mods.without(Modifiers::SHIFT).is_empty()
                    && !c.is_control()
                    && self.query.len() < 128 =>
            {
                self.query.push(c);
                self.picked = 0;
            }
            KeyCode::Enter | KeyCode::Tab if key.mods.is_empty() => {
                let spec = *self.matches().get(self.picked)?;
                return Some(if spec.args.is_empty() {
                    spec.word.to_owned()
                } else {
                    format!("{} ", spec.word)
                });
            }
            _ => {}
        }
        None
    }

    pub(super) fn render(
        &self,
        rows: &mut Vec<Vec<(String, Style)>>,
        space: usize,
        cols: usize,
    ) -> usize {
        let prefix = if cols >= 28 {
            "Find command · "
        } else {
            "Find "
        };
        let (tail, cursor) = query_tail(prefix, &self.query, cols);
        let matches = self.matches();
        rows.push(vec![(prefix.into(), BOLD), (tail, Style::PLAIN)]);
        if space < 2 {
            return cursor;
        }
        let room = space.saturating_sub(2).max(1);
        if matches.is_empty() {
            rows.push(vec![("No matching commands".into(), DIM)]);
        }
        let start = self.picked.saturating_sub(room - 1);
        for (i, spec) in matches.iter().enumerate().skip(start).take(room) {
            let (mark, style) = if self.picked == i {
                ("▸", CHOSEN)
            } else {
                (" ", Style::PLAIN)
            };
            rows.push(vec![
                (format!("{mark} {:<13}", spec.word), style),
                (spec.summary.into(), DIM),
            ]);
        }
        if space >= 3 {
            let text = if cols >= 55 {
                format!(
                    "{} matches · ↑ ↓ choose · Enter inserts · Esc closes",
                    matches.len()
                )
            } else {
                "Enter inserts · Esc closes".into()
            };
            rows.push(vec![(text, DIM)]);
        }
        cursor
    }
}

/// Every picker uses the same five-row step and stops at the ends.
pub(super) fn navigate(index: usize, len: usize, key: KeyCode) -> Option<usize> {
    let last = len.saturating_sub(1);
    Some(
        match key {
            KeyCode::Up => index.saturating_sub(1),
            KeyCode::Down => index.saturating_add(1),
            KeyCode::Home => 0,
            KeyCode::End => last,
            KeyCode::PageUp => index.saturating_sub(5),
            KeyCode::PageDown => index.saturating_add(5),
            _ => return None,
        }
        .min(last),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_navigation_is_bounded_even_for_an_empty_list() {
        for len in 0usize..=100 {
            let last = len.saturating_sub(1);
            assert_eq!(navigate(0, len, KeyCode::End), Some(last));
            assert_eq!(navigate(last, len, KeyCode::Home), Some(0));
            assert_eq!(navigate(0, len, KeyCode::PageUp), Some(0));
            assert_eq!(navigate(last, len, KeyCode::PageDown), Some(last));
            assert_eq!(navigate(0, len, KeyCode::Enter), None);
        }
    }
}
