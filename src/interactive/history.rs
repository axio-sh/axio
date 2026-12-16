//! Recalling and searching the prompts of the active session's branch
//! (TUI-020). Nothing is stored here: the session's prompts are the
//! history, and a recalled prompt only fills the draft, never sends.

use axio_term::{Draft, Editor};

#[cfg(test)]
mod tests;

/// The most prompts a search looks at, newest first.
const SCAN: usize = 10_000;
/// The most matches a search keeps.
const MATCHES: usize = 200;

/// Up and Down through earlier prompts, keeping the draft aside.
#[derive(Default)]
pub(super) struct History {
    /// The prompt shown, an index into the prompts.
    at: Option<usize>,
    /// The draft from before browsing, shown again past the newest prompt.
    draft: Option<Draft>,
}

impl History {
    /// Shows the prompt before the one shown, or the newest. Returns
    /// whether the draft changed.
    pub(super) fn older(&mut self, prompts: &[String], editor: &mut Editor) -> bool {
        let at = match self.at {
            Some(at) if at >= prompts.len() => {
                self.at = None;
                if let Some(draft) = self.draft.take() {
                    editor.set_draft(draft);
                }
                return false;
            }
            Some(0) => return false,
            Some(at) => at - 1,
            None => match prompts.len().checked_sub(1) {
                Some(at) => at,
                None => return false,
            },
        };
        self.select(prompts, at, editor);
        true
    }

    /// Searches and arrow navigation share the draft from before the first recall.
    pub(super) fn select(&mut self, prompts: &[String], at: usize, editor: &mut Editor) {
        self.draft.get_or_insert_with(|| editor.draft());
        self.at = Some(at);
        editor.set_text(&prompts[at]);
    }

    /// Shows the prompt after the one shown, or the kept draft after the
    /// newest. Returns whether the draft changed.
    pub(super) fn newer(&mut self, prompts: &[String], editor: &mut Editor) -> bool {
        let Some(at) = self.at else {
            return false;
        };
        if at + 1 < prompts.len() {
            self.at = Some(at + 1);
            editor.set_text(&prompts[at + 1]);
        } else {
            self.at = None;
            match self.draft.take() {
                Some(draft) => editor.set_draft(draft),
                None => editor.set_text(""),
            }
        }
        true
    }

    /// Whether a prompt is shown in place of the draft.
    pub(super) fn browsing(&self) -> bool {
        self.at.is_some()
    }

    /// Forgets the place and the kept draft, as after a send.
    pub(super) fn reset(&mut self) {
        *self = History::default();
    }
}

/// Ctrl+R: a substring search of earlier prompts, newest first.
pub(super) struct Search {
    query: String,
    // A turn can finish while the picker is open. Its prompt belongs
    // in the next search, even if the current query changes.
    end: usize,
    matches: std::cell::OnceCell<Vec<usize>>,
    pub(super) picked: usize,
}

impl Search {
    pub(super) fn new(end: usize) -> Self {
        Self {
            query: String::new(),
            end,
            matches: Default::default(),
            picked: 0,
        }
    }

    pub(super) fn query(&self) -> &str {
        &self.query
    }

    pub(super) fn edit(&mut self, input: Option<char>) {
        match input {
            Some(c) if self.query.len() + c.len_utf8() <= 512 => self.query.push(c),
            None if !self.query.is_empty() => {
                self.query.pop();
            }
            _ => return,
        }
        self.matches.take();
        self.picked = 0;
    }

    pub(super) fn preview<'a>(&self, prompt: &'a str) -> &'a str {
        let query = self.query.to_lowercase();
        prompt
            .lines()
            .find(|line| query.is_empty() || line.to_lowercase().contains(&query))
            .unwrap_or("")
    }

    pub(super) fn matches(&self, prompts: &[String]) -> &[usize] {
        let Some(prompts) = prompts.get(..self.end) else {
            return &[];
        };
        self.matches.get_or_init(|| {
            let query = self.query.to_lowercase();
            prompts
                .iter()
                .enumerate()
                .rev()
                .take(SCAN)
                .filter(|(_, prompt)| query.is_empty() || prompt.to_lowercase().contains(&query))
                .map(|(at, _)| at)
                .take(MATCHES)
                .collect()
        })
    }
}
