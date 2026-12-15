//! The `/resume` picker: this folder's other sessions, newest first, each
//! on one row with when it was last active, its size in turns and its
//! first prompt. The list is read on its own thread, from a bounded start
//! of each log, so the editor never waits for storage.

use std::time::{Duration, SystemTime};

use axio_runtime::session::{FORMAT, Listing, Store, Summary};
use axio_term::{KeyCode, Style};

use super::{BOLD, CHOSEN, DIM};

#[cfg(test)]
mod tests;

/// The most sessions the picker lists.
const LIMIT: usize = 100;
/// The most characters of a first prompt a row keeps before the window
/// cuts it.
const FIRST_CHARS: usize = 200;
const HINT: &str = "↑ ↓ choose · Enter continues it · Esc closes";

/// The picker's state.
pub(super) enum Sessions {
    Loading,
    Failed(String),
    Listed {
        rows: Vec<Summary>,
        /// How many older sessions the limit left out.
        more: usize,
        picked: usize,
        /// Why the picked session cannot be continued, after Enter.
        note: Option<&'static str>,
    },
}

/// Lists the sessions of `workspace` other than `current`. An error is
/// one line.
pub(super) fn list(
    store: &Store,
    workspace: &str,
    current: Option<&str>,
) -> Result<Listing, String> {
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
    Ok(listing)
}

impl Sessions {
    pub(super) fn listed(result: Result<Listing, String>) -> Sessions {
        match result {
            Ok(listing) => Sessions::Listed {
                rows: listing.sessions,
                more: listing.more,
                picked: 0,
                note: None,
            },
            Err(problem) => Sessions::Failed(problem),
        }
    }

    /// Moves with the arrows. Enter returns the picked session's id when
    /// it can be continued, and otherwise notes why not.
    pub(super) fn key(&mut self, key: KeyCode) -> Option<String> {
        let Sessions::Listed {
            rows, picked, note, ..
        } = self
        else {
            return None;
        };
        match key {
            KeyCode::Up => {
                *picked = picked.saturating_sub(1);
                *note = None;
            }
            KeyCode::Down => {
                *picked = (*picked + 1).min(rows.len().saturating_sub(1));
                *note = None;
            }
            KeyCode::Enter => {
                let summary = rows.get(*picked)?;
                *note = refusal(summary);
                if note.is_none() {
                    return Some(summary.id.clone());
                }
            }
            _ => {}
        }
        None
    }

    /// The picker's rows, keeping to `space` rows with its heading, hint
    /// and count of older sessions.
    pub(super) fn rows(&self, space: usize, now: SystemTime) -> Vec<Vec<(String, Style)>> {
        let mut out = vec![vec![("Resume which session?".to_owned(), BOLD)]];
        let line = |text: &str, style| vec![(text.to_owned(), style)];
        match self {
            Sessions::Loading => {
                out.push(line("Looking for sessions…", DIM));
                out.push(line("Esc closes", DIM));
            }
            Sessions::Failed(problem) => {
                out.push(line(problem, Style::PLAIN));
                out.push(line("Esc closes", DIM));
            }
            Sessions::Listed { rows, .. } if rows.is_empty() => {
                out.push(line(
                    "No other session in this folder to resume.",
                    Style::PLAIN,
                ));
                out.push(line("Esc closes", DIM));
            }
            Sessions::Listed {
                rows,
                more,
                picked,
                note,
            } => {
                let room = space.saturating_sub(2 + usize::from(*more > 0)).max(1);
                let start = picked.saturating_sub(room - 1);
                let whens: Vec<String> = rows.iter().map(|row| ago(now, row.modified)).collect();
                let sizes: Vec<String> = rows.iter().map(|row| turns(row.turns, row.cut)).collect();
                let when_width = whens.iter().map(|when| when.chars().count()).max();
                let size_width = sizes.iter().map(|size| size.chars().count()).max();
                let (when_width, size_width) = (when_width.unwrap_or(0), size_width.unwrap_or(0));
                for index in start..rows.len().min(start + room) {
                    let row = &rows[index];
                    let mut text = format!(
                        "  {:>when_width$} · {:<size_width$} · ",
                        whens[index], sizes[index]
                    );
                    if let Some(tag) = tag(row) {
                        text.push_str(tag);
                        text.push_str(" · ");
                    }
                    match &row.first {
                        Some(first) => text.push_str(&one_line(first)),
                        None if row.cut => text.push_str("(first prompt not read)"),
                        None => text.push_str("(no prompt yet)"),
                    }
                    let style = if index == *picked {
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
                out.push(line(note.unwrap_or(HINT), DIM));
            }
        }
        out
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
