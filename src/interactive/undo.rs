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

use super::{BOLD, CHOSEN, DIM, REMOVED};
use crate::session::{display_path, join_paths};

const LIST_LIMIT: usize = 10;

pub(super) enum Request {
    Latest,
    List,
    Review(usize),
}

/// The list holds only labels. The worker checks the chosen set on Enter.
#[derive(Default)]
pub(super) struct List {
    labels: Vec<String>,
    picked: usize,
    page: usize,
}

impl List {
    pub(super) fn new(changes: &[axio_runtime::session::TurnChanges], root: &Path) -> Self {
        let labels = changes
            .iter()
            .rev()
            .map(|set| {
                let mut label = if let Some(edit) = set.files.first() {
                    let mut text = display_path(root, &edit.path);
                    if set.files.len() > 1 {
                        text.push_str(&format!(" +{}", set.files.len() - 1));
                    }
                    text
                } else {
                    String::new()
                };
                if !set.command_paths.is_empty() || set.command_incomplete {
                    if label.is_empty() {
                        label.push_str("Command only");
                        if let Some(path) = set.command_paths.first() {
                            label.push_str(&format!(" · {}", display_path(root, path)));
                        }
                    } else {
                        label.push_str(" · command changes");
                    }
                }
                label
            })
            .collect();
        Self {
            labels,
            ..Self::default()
        }
    }

    pub(super) fn key(&mut self, key: Key) -> Option<usize> {
        if !key.mods.is_empty() || self.page == 0 {
            return None;
        }
        let last = self.labels.len().saturating_sub(1);
        self.picked = match key.code {
            KeyCode::Up => self.picked.saturating_sub(1),
            KeyCode::Down => self.picked + 1,
            KeyCode::PageUp => self.picked.saturating_sub(self.page),
            KeyCode::PageDown => self.picked + self.page,
            KeyCode::Home => 0,
            KeyCode::End => last,
            KeyCode::Enter => return Some(self.picked + 1),
            _ => self.picked,
        }
        .min(last);
        None
    }

    pub(super) fn rows(&mut self, space: usize, cols: usize) -> Vec<Vec<(String, Style)>> {
        self.page = space.saturating_sub(2);
        if space == 0 {
            return Vec::new();
        }
        if self.page == 0 || cols < 24 {
            self.page = 0;
            return vec![vec![("Esc · enlarge to browse".into(), DIM)]];
        }
        let mut rows = vec![vec![("Change sets · newest first".into(), BOLD)]];
        let start = self.picked.saturating_sub(self.page - 1);
        for (i, label) in self.labels.iter().enumerate().skip(start).take(self.page) {
            let (mark, style) = if self.picked == i {
                ("›", CHOSEN)
            } else {
                (" ", Style::PLAIN)
            };
            let mut text = format!("{mark} {}  ", i + 1);
            if axio_term::width(&text) + axio_term::width(label) > cols {
                text.push('…');
                text.push_str(&super::query_tail(&text, label, cols + 1).0);
            } else {
                text.push_str(label);
            }
            rows.push(vec![(text, style)]);
        }
        let hint = if cols < 40 {
            "↑↓ · Enter review · Esc"
        } else {
            "↑↓ choose · Enter review · Esc cancel"
        };
        rows.push(vec![(hint.into(), DIM)]);
        rows
    }
}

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
    review: Option<Box<Review>>,
}

impl Conflict {
    pub(super) fn new(plan: UndoPlan, root: PathBuf, number: Option<usize>) -> Conflict {
        Conflict {
            plan,
            root,
            review: number.map(|number| {
                Box::new(Review {
                    number,
                    ..Review::default()
                })
            }),
        }
    }

    pub(super) fn plan(&self) -> &UndoPlan {
        &self.plan
    }

    // A confirm key can arrive in the same batch as the resize.
    pub(super) fn resized(&mut self) {
        if let Some(review) = &mut self.review {
            review.page = 0;
        }
    }

    pub(super) fn key(&mut self, key: Key) -> Action {
        if !key.mods.without(Modifiers::SHIFT).is_empty() {
            return Action::Stay;
        }
        if let Some(review) = &mut self.review {
            review.scroll(key.code);
            if review.page == 0 {
                return Action::Stay;
            }
        }
        match key.code {
            KeyCode::Char('r' | 'R') if self.plan.clean().next().is_some() => Action::RestoreClean,
            KeyCode::Char('d' | 'D') if self.plan.has_conflicts() => Action::ShowDiff,
            _ => Action::Stay,
        }
    }

    /// Rows drawn in the live region while waiting for `r`, `d` or `Esc`.
    pub(super) fn rows(&mut self, space: usize, cols: usize) -> Vec<Vec<(String, Style)>> {
        if let Some(review) = &mut self.review {
            return review.rows(&self.plan, &self.root, space, cols);
        }
        let mut out: Vec<Vec<(String, Style)>> = Vec::new();
        let conflicts: Vec<_> = self.plan.conflicts().collect();
        let clean_count = self.plan.clean().count();

        let room = space.saturating_sub(3).max(1);
        if conflicts.len() == 1 {
            let item = conflicts[0];
            let shown = display_path(&self.root, &item.path);
            out.push(vec![(
                format!("Kept {shown}: {}. Nothing was restored.", item.reason()),
                BOLD,
            )]);
        } else if !conflicts.is_empty() {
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
            let clean: Vec<_> = self.plan.clean().map(|item| item.path.clone()).collect();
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

/// The plan stays fixed until confirmation. Only a width change needs a new layout.
#[derive(Default)]
struct Review {
    number: usize,
    lines: Vec<(String, Style)>,
    cols: usize,
    top: usize,
    page: usize,
    clean: usize,
    removals: usize,
    conflicts: bool,
}

impl Review {
    fn scroll(&mut self, key: KeyCode) {
        let last = self.lines.len().saturating_sub(self.page);
        self.top = match key {
            KeyCode::Up => self.top.saturating_sub(1),
            KeyCode::Down => self.top.saturating_add(1),
            KeyCode::PageUp => self.top.saturating_sub(self.page),
            KeyCode::PageDown => self.top.saturating_add(self.page),
            KeyCode::Home => 0,
            KeyCode::End => last,
            _ => self.top,
        }
        .min(last);
    }

    fn wrap(&mut self, text: String, style: Style) {
        let text = axio_term::sanitize(&text).replace(['\n', '\t'], " ");
        let mut rest = text.as_str();
        while !rest.is_empty() {
            let (line, tail) = axio_term::split_at_width(rest, self.cols);
            self.lines.push((line.to_owned(), style));
            rest = tail;
        }
    }

    fn layout(&mut self, plan: &UndoPlan, root: &Path, cols: usize) {
        self.cols = cols;
        self.lines.clear();
        self.clean = plan.clean().count();
        self.removals = plan.clean().filter(|item| item.before.is_none()).count();
        self.conflicts = plan.has_conflicts();
        for item in &plan.items {
            let path = display_path(root, &item.path);
            if item.status != UndoStatus::Ready {
                self.wrap(format!("Kept {path}: {}.", item.reason()), REMOVED);
            } else if item.before.is_none() {
                self.wrap(format!("Remove created files: {path}"), REMOVED);
            } else {
                self.wrap(format!("Restore previous contents: {path}"), Style::PLAIN);
            }
        }
        if plan.items.is_empty() {
            self.wrap(
                "Nothing to restore. Command changes stay in place.".into(),
                BOLD,
            );
        }
        for path in &plan.command_paths {
            self.wrap(
                format!("Untracked command change: {}", display_path(root, path)),
                DIM,
            );
        }
        if plan.command_incomplete {
            self.wrap("Command changes may be incomplete.".into(), DIM);
        }
    }

    fn rows(
        &mut self,
        plan: &UndoPlan,
        root: &Path,
        space: usize,
        cols: usize,
    ) -> Vec<Vec<(String, Style)>> {
        self.page = 0;
        if space == 0 {
            return Vec::new();
        }
        if space < 3 || cols < 24 {
            return vec![vec![("Esc · enlarge to review".into(), DIM)]];
        }
        if self.cols != cols {
            self.layout(plan, root, cols);
        }
        let total = self.lines.len();
        self.page = space - 2;
        self.top = self.top.min(total.saturating_sub(self.page));
        let end = (self.top + self.page).min(total);
        // The first page can contain only conflicts while confirmation
        // removes files farther down the list.
        let mut summary = String::new();
        if self.removals > 0 {
            summary.push_str(&format!(" · remove {}", self.removals));
        }
        if total > self.page {
            summary.push_str(&format!(" · {}–{end}/{total}", self.top + 1));
        }
        let mut title = format!("Review change set {}{summary}", self.number);
        if axio_term::width(&title) > cols {
            title = format!("Set {}{summary}", self.number);
        }
        let mut out = vec![vec![(title, BOLD)]];
        out.extend(
            self.lines[self.top..end]
                .iter()
                .cloned()
                .map(|line| vec![line]),
        );
        let mut hint = String::from("Esc");
        if self.clean > 0 {
            hint.push_str(&format!(" · r confirms {}", self.clean));
        }
        if self.conflicts {
            hint.push_str(" · d diff");
        }
        if total > self.page {
            hint.push_str(" · ↑↓ scroll");
        }
        if axio_term::width(&hint) > cols {
            hint = hint
                .replace(" confirms", "")
                .replace(" scroll", "")
                .replace(" diff", "");
        }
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
        lines.push(format!(
            "Kept {kept}. Repeat the same undo command to retry."
        ));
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
        Some(line) => {
            format!("{line} Nothing was restored.")
        }
        None => "Nothing to undo.".into(),
    }
}

/// Returns whether `item` is conflicted and needs a diff for `d`.
pub(super) fn is_conflict(status: &UndoStatus) -> bool {
    *status != UndoStatus::Ready
}

#[cfg(test)]
mod tests {
    use super::*;
    use axio_runtime::files::{UndoItem, digest};

    #[test]
    fn narrow_list_keeps_the_filename_and_number() {
        let mut list = List {
            labels: vec!["long/folder name/inside/notes.txt +2".into()],
            ..List::default()
        };
        let rows = list.rows(3, 24);
        let selected = &rows[1][0].0;
        assert!(selected.starts_with("› 1  …"));
        assert!(selected.ends_with("notes.txt +2"));
        assert!(axio_term::width(selected) <= 24);
    }

    #[test]
    fn only_command_set_does_not_suggest_an_earlier_set() {
        let text = untracked_only(Path::new("work"), &["work/a".into()], false);
        assert!(!text.contains("/undo 2"));
    }

    #[test]
    fn review_requires_space_and_wraps_the_entire_path() {
        let path = "project/👩‍💻 notes with spaces/長い名前.txt";
        let plan = UndoPlan {
            turn: 1,
            items: vec![UndoItem {
                path: path.into(),
                before: None,
                after: digest(b"text"),
                status: UndoStatus::Ready,
            }],
            command_paths: Vec::new(),
            command_incomplete: false,
        };
        let mut review = Conflict::new(plan, "project".into(), Some(1));
        let key = |code| Key {
            code,
            mods: Modifiers::NONE,
        };
        let confirm = key(KeyCode::Char('r'));
        assert_eq!(review.key(confirm), Action::Stay);
        let rows = review.rows(3, 24);
        assert_eq!(rows.len(), 3);
        let mut line = rows[1][0].0.clone();
        review.key(key(KeyCode::Down));
        line.push_str(&review.rows(3, 24)[1][0].0);
        review.key(key(KeyCode::End));
        line.push_str(&review.rows(3, 24)[1][0].0);
        assert_eq!(
            line,
            "Remove created files: 👩‍💻 notes with spaces/長い名前.txt"
        );
        review.resized();
        assert_eq!(review.key(confirm), Action::Stay);
        for (space, cols) in [(0, 0), (1, 1), (3, 20), (2, 80)] {
            assert!(review.rows(space, cols).len() <= space);
            assert_eq!(review.key(confirm), Action::Stay);
        }
        assert!(review.rows(4, 80)[1][0].0.ends_with("長い名前.txt"));
        assert_eq!(review.key(confirm), Action::RestoreClean);
    }
}
