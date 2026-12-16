//! The `@` file picker. It lists indexed workspace paths beside the draft
//! while the cursor is in an `@` token. Up and down move, Tab inserts the
//! highlighted path and Enter inserts it too, unless the draft already
//! names that path, in which case Enter sends. Esc hides the list. Nothing
//! here reads a file: a path is attached only once the draft that is sent
//! names it exactly.

use axio_runtime::files::mention::{self, Token};
use axio_term::{KeyCode, Style};

use super::{CHOSEN, DIM};

#[cfg(test)]
mod tests;

/// Shown while the highlighted path is not yet the one typed.
pub(super) const INSERT_HINT: &str = "↑ ↓ choose · Tab completes · Enter inserts · Esc hides";
/// Shown when the typed path is the highlighted file, so Enter sends it.
pub(super) const SEND_HINT: &str = "↑ ↓ choose · Enter sends this file · Esc hides";

/// What a key does to the draft.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum Action {
    Stay,
    /// Replace the active token's bytes, `span`, with `text` and put the
    /// cursor after it. Text outside the token, pastes included, stays.
    Insert {
        span: std::ops::Range<usize>,
        text: String,
    },
    /// The typed path is the highlighted file. Send the draft as it is.
    Send,
    Hide,
}

/// The highlight and whether Esc has hidden the list.
#[derive(Debug, Default)]
pub(super) struct List {
    pub(super) picked: usize,
    query: Option<String>,
    pub(super) hidden: bool,
    /// Enter just inserted a path. The next refresh must not show the list
    /// again only because the token changed to that path.
    inserted: bool,
}

impl List {
    /// Follows the path being typed. A new query starts the highlight over
    /// and shows the list, except just after Enter inserted a path.
    /// Returns true when the list opens, including on a bare `@`.
    pub(super) fn sync(&mut self, query: Option<&str>) -> bool {
        if query == self.query.as_deref() {
            return false;
        }
        let was_open = self.query.is_some() && !self.hidden;
        let inserted = self.inserted;
        self.inserted = false;
        self.query = query.map(str::to_owned);
        self.picked = 0;
        if !inserted || query.is_none() {
            self.hidden = false;
        }
        !was_open && query.is_some() && !self.hidden
    }

    /// `hits` are the index's matches for `token`, best first.
    pub(super) fn key(
        &mut self,
        code: KeyCode,
        token: &Token<'_>,
        hits: &[&str],
        draft: &str,
    ) -> Action {
        let picked = self.picked.min(hits.len().saturating_sub(1));
        match code {
            KeyCode::Up => {
                self.picked = picked.saturating_sub(1);
                Action::Stay
            }
            KeyCode::Down => {
                if !hits.is_empty() {
                    self.picked = (picked + 1).min(hits.len() - 1);
                }
                Action::Stay
            }
            KeyCode::Escape => {
                self.hidden = true;
                Action::Hide
            }
            KeyCode::Tab => match hits.get(picked) {
                Some(path) => place(token, path),
                None => Action::Stay,
            },
            KeyCode::Enter => {
                let Some(path) = hits.get(picked) else {
                    return Action::Stay;
                };
                if sends(token, path) {
                    Action::Send
                } else if *path == token.query
                    && draft.get(token.span.clone()) == Some(place_text(token, path).as_str())
                {
                    // A half-typed line range stays in the draft to finish.
                    Action::Stay
                } else {
                    self.inserted = true;
                    self.hidden = true;
                    place(token, path)
                }
            }
            _ => Action::Stay,
        }
    }
}

/// The rows above the editor: the matches that fit in `space`, then the hint.
pub(super) fn rows(
    picked: usize,
    hits: &[&str],
    space: usize,
    cols: usize,
    indexing: bool,
    exact: bool,
    partial: bool,
) -> Vec<Vec<(String, Style)>> {
    let mut lines = Vec::new();
    if hits.is_empty() {
        let note = if indexing {
            "Indexing files…"
        } else {
            "No matching files"
        };
        lines.push(vec![(note.to_owned(), DIM)]);
    } else {
        let room = space.saturating_sub(1).max(1);
        let picked = picked.min(hits.len() - 1);
        let first = picked.saturating_sub(room - 1);
        for (place, path) in hits.iter().enumerate().skip(first).take(room) {
            let style = if place == picked {
                CHOSEN
            } else {
                Style::PLAIN
            };
            lines.push(vec![(format!("  {path}"), style)]);
        }
    }
    if space < 2 {
        return lines;
    }
    let mut hint = match (exact, cols < 54) {
        (true, true) => "Enter sends · Esc hides",
        (false, true) => "Enter inserts · Esc hides",
        (true, false) => SEND_HINT,
        (false, false) => INSERT_HINT,
    }
    .to_owned();
    if partial {
        hint.push_str(" · index stopped early");
    }
    lines.push(vec![(hint, DIM)]);
    lines
}

/// The draft with the active token replaced by `@path` and any line range
/// the user had already typed, and the cursor just after it.
/// Enter sends when the highlighted path is the one typed, and a line
/// range, if one was started, is complete.
pub(super) fn sends(token: &Token<'_>, path: &str) -> bool {
    if names_whole(token, path) {
        return true;
    }
    path == token.query && (token.suffix.is_empty() || complete_range(token.suffix))
}

/// Whether an unquoted token such as `@a.txt:3` is exactly `path`, a file
/// whose name ends in what reads as a range. The exact file wins on send.
fn names_whole(token: &Token<'_>, path: &str) -> bool {
    !token.quoted
        && !token.suffix.is_empty()
        && path.strip_suffix(token.suffix) == Some(&*token.query)
}

fn complete_range(suffix: &str) -> bool {
    let Some(rest) = suffix.strip_prefix(':') else {
        return false;
    };
    let (start, end) = match rest.split_once('-') {
        Some((start, end)) if !end.is_empty() => (start, end),
        Some(_) => return false,
        None => (rest, rest),
    };
    let (Ok(start), Ok(end)) = (start.parse::<u32>(), end.parse::<u32>()) else {
        return false;
    };
    start >= 1 && end >= start
}

fn place(token: &Token<'_>, path: &str) -> Action {
    Action::Insert {
        span: token.span.clone(),
        text: place_text(token, path),
    }
}

/// `@path`, quoted when the path needs it, then any range already typed.
fn place_text(token: &Token<'_>, path: &str) -> String {
    let mut replacement = format!("@{}", mention::written(path));
    if !names_whole(token, path) {
        replacement.push_str(token.suffix);
    }
    replacement
}
