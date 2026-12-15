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
                Some(at) => {
                    self.draft = Some(editor.draft());
                    at
                }
                None => return false,
            },
        };
        self.at = Some(at);
        editor.set_text(&prompts[at]);
        true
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
#[derive(Default)]
pub(super) struct Search {
    pub(super) query: String,
    /// The picked match, 0 for the newest.
    pub(super) picked: usize,
}

impl Search {
    /// Indexes of the prompts containing the query, ignoring case,
    /// newest first.
    pub(super) fn matches(&self, prompts: &[String]) -> Vec<usize> {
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
    }
}
