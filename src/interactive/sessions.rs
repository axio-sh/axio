//! The `/resume` picker: this folder's other sessions, newest first, each
//! on one row with when it was last active, its size in turns and its
//! first prompt. The list is read on its own thread, from a bounded start
//! of each log, so the editor never waits for storage.

use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime};

use axio_runtime::session::{FORMAT, Store, Summary};
use axio_term::{Key, KeyCode, Modifiers, Style};

use super::{BOLD, CHOSEN, DIM};

#[cfg(test)]
mod tests;

/// The most sessions the picker lists.
const LIMIT: usize = 100;
/// The most characters of a first prompt a row keeps before the window
/// cuts it.
const FIRST_CHARS: usize = 200;
const HINT: &str = "↑ ↓ choose · Enter continues it · Esc closes";

pub(super) struct Catalog {
    rows: Vec<Summary>,
    search: Vec<String>,
    more: usize,
}

#[derive(Default)]
pub(super) struct Sessions {
    token: Arc<()>,
    catalog: Option<Result<Catalog, String>>,
    query: String,
    matches: Vec<usize>,
    picked: usize,
    note: Option<&'static str>,
}

/// Lists the sessions of `workspace` other than `current`. An error is
/// one line.
pub(super) fn list(
    store: &Store,
    workspace: &str,
    current: Option<&str>,
) -> Result<Catalog, String> {
    // One more than the limit, in case the current session is among them.
    let mut listing = store
        .sessions(workspace, LIMIT + 1)
        .map_err(|error| format!("Could not list the sessions: {error}."))?;
    let before = listing.sessions.len();
    listing
        .sessions
        .retain(|summary| Some(summary.id.as_str()) != current);
    if listing.sessions.len() == before && before > LIMIT {
        listing.sessions.truncate(LIMIT);
        listing.more += 1;
    }
    // Fold the original prompt on the listing thread. The displayed row
    // keeps only the escaped first line, even for a match on a later line.
    let mut rows = listing.sessions;
    let search = rows
        .iter_mut()
        .map(|row| {
            let mut text = row.id.to_lowercase();
            if let Some(first) = &mut row.first {
                text.push(' ');
                text.push_str(&first.to_lowercase());
                *first = one_line(first);
            }
            text
        })
        .collect();
    Ok(Catalog {
        rows,
        search,
        more: listing.more,
    })
}

impl Sessions {
    pub(super) fn loading(query: &str) -> (Self, Weak<()>) {
        let mut picker = Self::default();
        picker.paste(query);
        let token = Arc::downgrade(&picker.token);
        (picker, token)
    }

    pub(super) fn listed(&mut self, token: Weak<()>, result: Result<Catalog, String>) {
        if token.ptr_eq(&Arc::downgrade(&self.token)) {
            self.catalog = Some(result);
            self.filter();
        }
    }

    fn filter(&mut self) {
        self.picked = 0;
        self.note = None;
        self.matches.clear();
        if let Some(Ok(catalog)) = &self.catalog {
            let lower = self.query.to_lowercase();
            let words: Vec<_> = lower.split_whitespace().collect();
            self.matches.extend(
                catalog.search.iter().enumerate().filter_map(|(i, text)| {
                    words.iter().all(|word| text.contains(word)).then_some(i)
                }),
            );
        }
    }

    pub(super) fn paste(&mut self, text: &str) {
        let room = 128usize.saturating_sub(self.query.chars().count());
        self.query.extend(
            text.chars()
                .take(room)
                .map(|ch| if ch.is_control() { ' ' } else { ch }),
        );
        self.filter();
    }

    pub(super) fn key(&mut self, key: Key) -> Option<String> {
        if let Some(next) = super::palette::navigate(self.picked, self.matches.len(), key.code) {
            self.picked = next;
            self.note = None;
        } else if key == Key::ctrl('u') {
            self.query.clear();
            self.filter();
        } else if key == Key::plain(KeyCode::Backspace) {
            self.query.pop();
            self.filter();
        } else if let KeyCode::Char(ch) = key.code
            && key.mods.without(Modifiers::SHIFT).is_empty()
            && !ch.is_control()
            && self.query.chars().count() < 128
        {
            self.query.push(ch);
            self.filter();
        } else if key == Key::plain(KeyCode::Enter) {
            let catalog = self.catalog.as_ref()?.as_ref().ok()?;
            let summary = catalog.rows.get(*self.matches.get(self.picked)?)?;
            self.note = refusal(summary);
            if self.note.is_none() {
                return Some(summary.id.clone());
            }
        }
        None
    }

    pub(super) fn rows(
        &self,
        space: usize,
        cols: usize,
        now: SystemTime,
    ) -> (Vec<Vec<(String, Style)>>, usize) {
        let mut out = vec![vec![("Resume which session?".to_owned(), BOLD)]];
        let line = |text: &str, style| vec![(text.to_owned(), style)];
        let prefix = if cols >= 52 {
            "Filter by prompt or ID › "
        } else if cols >= 24 {
            "Filter › "
        } else {
            "› "
        };
        let (tail, column) = super::query_tail(prefix, &self.query, cols);
        out.push(line(&format!("{prefix}{tail}"), Style::PLAIN));
        match &self.catalog {
            None => out.push(line("Looking for sessions…", DIM)),
            Some(Err(problem)) => out.push(line(problem, Style::PLAIN)),
            Some(Ok(catalog)) if catalog.rows.is_empty() => {
                out.push(line(
                    "No other session in this folder to resume.",
                    Style::PLAIN,
                ));
            }
            Some(Ok(_)) if self.matches.is_empty() => {
                out.push(line("No matching sessions · Ctrl+U clear · Esc close", DIM));
            }
            Some(Ok(catalog)) => {
                let rows: Vec<_> = self.matches.iter().map(|&at| &catalog.rows[at]).collect();
                let picked = self.picked;
                let more = &catalog.more;
                let room = space.saturating_sub(4 + usize::from(*more > 0)).max(1);
                let start = picked.saturating_sub(room - 1);
                let whens: Vec<String> = rows.iter().map(|row| ago(now, row.modified)).collect();
                let sizes: Vec<String> = rows.iter().map(|row| turns(row.turns, row.cut)).collect();
                let when_width = whens.iter().map(|when| when.chars().count()).max();
                let size_width = sizes.iter().map(|size| size.chars().count()).max();
                let (when_width, size_width) = (when_width.unwrap_or(0), size_width.unwrap_or(0));
                for index in start..rows.len().min(start + room) {
                    let row = rows[index];
                    let mut text = format!(
                        "  {:>when_width$} · {:<size_width$} · ",
                        whens[index], sizes[index]
                    );
                    if let Some(tag) = tag(row) {
                        text.push_str(tag);
                        text.push_str(" · ");
                    }
                    match &row.first {
                        Some(first) => text.push_str(first),
                        None if row.cut => text.push_str("(first prompt not read)"),
                        None => text.push_str("(no prompt yet)"),
                    }
                    let style = if index == picked {
                        text.replace_range(..2, "▸ ");
                        CHOSEN
                    } else {
                        Style::PLAIN
                    };
                    out.push(vec![(text, style)]);
                }
                if *more > 0 {
                    let plural = if *more == 1 { "" } else { "s" };
                    out.push(line(
                        &format!("… {more} older session{plural} not listed"),
                        DIM,
                    ));
                }
                out.push(line(
                    &format!("ID {} · {}/{}", rows[picked].id, picked + 1, rows.len()),
                    DIM,
                ));
                out.push(line(self.note.unwrap_or(HINT), DIM));
            }
        }
        (out, column)
    }
}

/// Why a session cannot be continued here, if it cannot.
fn refusal(summary: &Summary) -> Option<&'static str> {
    if summary.format > FORMAT {
        Some(
            "That session was written by a newer version of Axio, so it cannot be continued \
             here.",
        )
    } else if summary.locked {
        Some("That session is open in another Axio. Close it there, or choose another.")
    } else if summary.damaged {
        Some("That session's log is damaged. Start with --session and its id to open it read-only.")
    } else {
        None
    }
}

/// The short state a row shows before the prompt, if any.
pub(crate) fn tag(summary: &Summary) -> Option<&'static str> {
    if summary.format > FORMAT {
        Some("newer format")
    } else if summary.locked {
        Some("in use")
    } else if summary.damaged {
        Some("damaged")
    } else {
        None
    }
}

/// How long ago `then` was, in the largest whole unit.
fn ago(now: SystemTime, then: SystemTime) -> String {
    let elapsed = now.duration_since(then).unwrap_or(Duration::ZERO).as_secs();
    match elapsed {
        0..60 => "just now".into(),
        60..3_600 => format!("{} min ago", elapsed / 60),
        3_600..86_400 => format!("{} h ago", elapsed / 3_600),
        86_400..172_800 => "1 day ago".into(),
        _ => format!("{} days ago", elapsed / 86_400),
    }
}

/// A session's size: `1 turn`, `4 turns`, or `4+ turns` when the log goes
/// on past the part read.
pub(crate) fn turns(count: usize, cut: bool) -> String {
    let more = if cut { "+" } else { "" };
    let plural = if count == 1 && !cut { "" } else { "s" };
    format!("{count}{more} turn{plural}")
}

/// The first line of a prompt, at most [`FIRST_CHARS`] characters, with
/// `…` when there is more. A tab becomes a space and any other control
/// character a visible escape such as `<U+001B>`, so a row stays one line
/// and shows what was typed.
pub(crate) fn one_line(text: &str) -> String {
    let text = text.trim_start();
    let first = text.lines().next().unwrap_or("");
    let mut out = String::new();
    let mut kept = 0;
    for c in first.chars() {
        if kept == FIRST_CHARS {
            break;
        }
        match c {
            '\t' => out.push(' '),
            c if c.is_control() => out.push_str(&format!("<U+{:04X}>", u32::from(c))),
            c => out.push(c),
        }
        kept += 1;
    }
    if kept < text.trim_end().chars().count() {
        out.push_str(" …");
    }
    out
}

/// Apply a confirmed branch without discarding input typed while it opened.
pub(super) fn restore_branch(
    prompts: &mut Vec<String>,
    index: usize,
    editor: &mut axio_term::Editor,
) -> String {
    let text = prompts.split_off(index).swap_remove(0);
    editor.put_back(&[&text]);
    text
}
