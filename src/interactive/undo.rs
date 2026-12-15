//! The `/undo` conflict prompt and outcome formatting.
//!
//! When every file in the latest change set still matches the hash Axio
//! recorded after its write, `/undo` lists and restores them atomically.
//! If any file changed since, nothing is restored until the user chooses:
//! `r` restores the other unchanged files, `d` shows the difference for
//! the conflicted files and `Esc` cancels. Files changed by shell commands
//! are listed separately as untracked and never restored automatically.

use std::path::{Path, PathBuf};

use axio_runtime::files::{UndoOutcome, UndoPlan, UndoStatus};
use axio_term::{Key, KeyCode, Modifiers, Style};

use super::{BOLD, DIM, REMOVED};
use crate::session::{display_path, join_paths};

const LIST_LIMIT: usize = 10;

/// What a key pressed in the `/undo` conflict prompt asks the session to do.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Action {
    Stay,
    RestoreClean,
    ShowDiff,
}

/// State of an open `/undo` conflict prompt.
pub(super) struct Conflict {
    plan: UndoPlan,
    root: PathBuf,
}

impl Conflict {
    pub(super) fn new(plan: UndoPlan, root: PathBuf) -> Conflict {
        Conflict { plan, root }
    }

    pub(super) fn plan(&self) -> &UndoPlan {
        &self.plan
    }

    pub(super) fn key(&self, key: Key) -> Action {
        if !key.mods.without(Modifiers::SHIFT).is_empty() {
            return Action::Stay;
        }
        match key.code {
            KeyCode::Char('r' | 'R') if self.plan.clean().next().is_some() => Action::RestoreClean,
            KeyCode::Char('d' | 'D') => Action::ShowDiff,
            _ => Action::Stay,
        }
    }

    /// Rows drawn in the live region while waiting for `r`, `d` or `Esc`.
    pub(super) fn rows(&self, space: usize) -> Vec<Vec<(String, Style)>> {
        let mut out: Vec<Vec<(String, Style)>> = Vec::new();
        let conflicts: Vec<_> = self.plan.conflicts().collect();
        let clean: Vec<PathBuf> = self.plan.clean().map(|item| item.path.clone()).collect();
        let clean_count = clean.len();

        let room = space.saturating_sub(3).max(1);
        if conflicts.len() == 1 {
            let item = conflicts[0];
            let shown = display_path(&self.root, &item.path);
            out.push(vec![(
                format!("Kept {shown}: {}. Nothing was restored.", item.reason()),
                BOLD,
            )]);
        } else {
            out.push(vec![("Nothing was restored.".to_owned(), BOLD)]);
            for item in conflicts.iter().take(room) {
                let shown = display_path(&self.root, &item.path);
                out.push(vec![(format!("Kept {shown}: {}.", item.reason()), REMOVED)]);
            }
            if conflicts.len() > room {
                out.push(vec![(
                    format!("… {} more kept files", conflicts.len() - room),
                    DIM,
                )]);
            }
        }

        if clean_count > 0 {
            let label = if clean_count == 1 {
                "Other file in the latest turn"
            } else {
                "Other files in the latest turn"
            };
            out.push(vec![(
                format!("{label}: {}", join_paths(&self.root, &clean, LIST_LIMIT)),
                Style::PLAIN,
            )]);
        }

        if let Some(untracked) = untracked_line(
            &self.root,
            &self.plan.command_paths,
            self.plan.command_incomplete,
        ) {
            out.push(vec![(untracked, DIM)]);
        }

        let hint = if clean_count > 0 {
            let noun = if clean_count == 1 { "file" } else { "files" };
            format!(
                "r restores the other {clean_count} {noun} · d shows the difference · Esc cancels"
            )
        } else {
            "d shows the difference · Esc cancels".to_owned()
        };
        out.push(vec![(hint, DIM)]);
        out
    }
}

/// Formats the untracked command-changes notice, if any.
pub(super) fn untracked_line(
    root: &Path,
    command_paths: &[PathBuf],
    incomplete: bool,
) -> Option<String> {
    if !command_paths.is_empty() {
        let mut line = format!(
            "Untracked (changed by commands, not restored automatically): {}",
            join_paths(root, command_paths, LIST_LIMIT)
        );
        if incomplete {
            line.push_str(" (workspace scan hit its limit)");
        }
        line.push('.');
        Some(line)
    } else if incomplete {
        Some(
            "Commands ran while the workspace scan hit its limit; files changed by commands are \
             untracked and not restored automatically."
                .into(),
        )
    } else {
        None
    }
}

/// Formats the transcript summary after an `/undo` completes.
pub(super) fn summary(
    root: &Path,
    outcome: &UndoOutcome,
    command_paths: &[PathBuf],
    command_incomplete: bool,
) -> (String, String, bool) {
    let restored_count = outcome.restored.len();
    let title = if restored_count > 0 {
        let noun = if restored_count == 1 { "file" } else { "files" };
        format!("Restored {restored_count} {noun}")
    } else {
        "Nothing was restored".to_owned()
    };

    let mut lines = Vec::new();
    for path in &outcome.restored {
        let shown = display_path(root, path);
        if outcome.removed.contains(path) {
            lines.push(format!("  {shown} (removed created file)"));
        } else {
            lines.push(format!("  {shown}"));
        }
    }
    if !outcome.kept.is_empty() {
        let kept = join_paths(root, &outcome.kept, LIST_LIMIT);
        lines.push(format!("Kept {kept}: changed since Axio edited them."));
    }
    for (path, error) in &outcome.errors {
        let shown = display_path(root, path);
        lines.push(format!("Could not restore {shown}: {error}"));
    }
    if let Some(untracked) = untracked_line(root, command_paths, command_incomplete) {
        lines.push(untracked);
    }
    let failed = !outcome.errors.is_empty();
    (title, lines.join("\n"), failed)
}

/// Formats the transcript body when the latest turn had only untracked
/// command changes and no file-tool changes.
pub(super) fn untracked_only(root: &Path, paths: &[PathBuf], incomplete: bool) -> String {
    match untracked_line(root, paths, incomplete) {
        Some(line) => format!("{line} Nothing was restored."),
        None => "Nothing to undo.".into(),
    }
}

/// Returns whether `item` is conflicted and needs a diff for `d`.
pub(super) fn is_conflict(status: &UndoStatus) -> bool {
    *status != UndoStatus::Ready
}
