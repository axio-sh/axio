//! Hash-checked atomic undo of a turn's file-tool changes, conflict diffs
//! and resume file summaries.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::ledger::{self, Temp, sync_folder};
use super::{Class, Digest, FILE_LIMIT, diff, text};
use crate::session::{Store, TurnChanges};

/// Whether one file in a turn's change set is safe to restore.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UndoStatus {
    /// On-disk content matches Axio's recorded `after` hash and prior data is verified.
    Ready,
    /// On-disk content differs from Axio's recorded `after` hash.
    Changed,
    /// File was removed on disk since Axio wrote it.
    Removed,
    /// File cannot be safely restored (symlink, hardlink, protected, too large, missing/corrupt prior bytes, or I/O error).
    Blocked(String),
}

/// One file in a turn's change set, inspected against the workspace and blob store.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UndoItem {
    pub path: PathBuf,
    /// `None` when Axio created the file (restoring removes it).
    pub before: Option<Digest>,
    pub after: Digest,
    pub status: UndoStatus,
}

impl UndoItem {
    /// Short human-readable explanation of why this file was kept.
    pub fn reason(&self) -> String {
        let verb = if self.before.is_none() {
            "created"
        } else {
            "edited"
        };
        match &self.status {
            UndoStatus::Ready => String::new(),
            UndoStatus::Changed => format!("changed since Axio {verb} it"),
            UndoStatus::Removed => format!("removed since Axio {verb} it"),
            UndoStatus::Blocked(why) => why.clone(),
        }
    }
}

/// An inspected undo plan for the latest change set.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UndoPlan {
    pub turn: u64,
    pub items: Vec<UndoItem>,
    pub command_paths: Vec<PathBuf>,
    pub command_incomplete: bool,
}

impl UndoPlan {
    pub fn has_conflicts(&self) -> bool {
        self.items
            .iter()
            .any(|item| item.status != UndoStatus::Ready)
    }

    pub fn clean(&self) -> impl Iterator<Item = &UndoItem> {
        self.items
            .iter()
            .filter(|item| item.status == UndoStatus::Ready)
    }

    pub fn conflicts(&self) -> impl Iterator<Item = &UndoItem> {
        self.items
            .iter()
            .filter(|item| item.status != UndoStatus::Ready)
    }
}

/// Which files of an [`UndoPlan`] to restore.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UndoChoice {
    /// Restore all files, refusing to write anything if any file has a conflict.
    All,
    /// Restore only the files whose status is [`UndoStatus::Ready`], leaving conflicts untouched.
    RestoreClean,
}

/// Result of applying an undo plan.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct UndoOutcome {
    /// All paths reverted (both restored to prior bytes and removed created files).
    pub restored: Vec<PathBuf>,
    /// Subset of `restored` that were newly created files and were removed.
    pub removed: Vec<PathBuf>,
    /// Paths left untouched because they conflicted (or changed before commit).
    pub kept: Vec<PathBuf>,
    /// Any I/O or integrity errors encountered while restoring individual files.
    pub errors: Vec<(PathBuf, String)>,
}

/// Summary of files changed during a session, checked against disk on resume.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ResumeSummary {
    /// Active file-tool changes whose on-disk content still matches Axio's write.
    pub intact: Vec<PathBuf>,
    /// Active file-tool changes modified outside Axio since Axio wrote them.
    pub changed_outside: Vec<PathBuf>,
    /// Active file-tool changes removed on disk since Axio wrote them.
    pub removed_outside: Vec<PathBuf>,
    /// Untracked paths changed by shell commands on active turns.
    pub command_paths: Vec<PathBuf>,
    /// Whether command change detection hit its walk bound on any active turn.
    pub command_incomplete: bool,
}

impl ResumeSummary {
    pub fn is_empty(&self) -> bool {
        self.intact.is_empty()
            && self.changed_outside.is_empty()
            && self.removed_outside.is_empty()
            && self.command_paths.is_empty()
            && !self.command_incomplete
    }
}

/// Inspects `turn` against the workspace and `store`'s prior blobs without
/// modifying any file.
pub fn inspect_undo(store: &Store, turn: &TurnChanges) -> UndoPlan {
    let items = turn
        .files
        .iter()
        .map(|edit| {
            let status = inspect_one(store, &edit.path, edit.before, edit.after);
            UndoItem {
                path: edit.path.clone(),
                before: edit.before,
                after: edit.after,
                status,
            }
        })
        .collect();
    UndoPlan {
        turn: turn.turn,
        items,
        command_paths: turn.command_paths.clone(),
        command_incomplete: turn.command_incomplete,
    }
}

fn inspect_one(store: &Store, path: &Path, before: Option<Digest>, after: Digest) -> UndoStatus {
    let shown = path.to_string_lossy();
    if let Err(failure) = ledger::check_protected(&shown, path) {
        return UndoStatus::Blocked(failure.message);
    }
    let target = match ledger::load(&shown, path) {
        Ok(target) => target,
        Err(failure) => return blocked_from_failure(failure),
    };
    let Some(current) = target.current else {
        return UndoStatus::Removed;
    };
    if current.digest != after {
        return UndoStatus::Changed;
    }
    if let Some(prior_digest) = before {
        match store.get_blob(prior_digest) {
            Ok(Some(_)) => {}
            Ok(None) => {
                return UndoStatus::Blocked(
                    "prior content is missing from the session store".into(),
                );
            }
            Err(error) => {
                return UndoStatus::Blocked(format!(
                    "prior content could not be verified: {error}"
                ));
            }
        }
    }
    UndoStatus::Ready
}

fn blocked_from_failure(failure: super::Failure) -> UndoStatus {
    match failure.class {
        Class::TooLarge => UndoStatus::Changed,
        _ => UndoStatus::Blocked(failure.message),
    }
}

/// Applies `plan` according to `choice`. Every eligible file is re-checked
/// immediately before its atomic rename or unlink, so a concurrent edit is
/// never overwritten.
///
/// With [`UndoChoice::All`], returns `Err` without modifying any file if any
/// item in `plan` has a conflict (including a file that changed since
/// [`inspect_undo`]).
pub fn apply_undo(
    store: &Store,
    plan: &UndoPlan,
    choice: UndoChoice,
) -> Result<UndoOutcome, UndoPlan> {
    if choice == UndoChoice::All && plan.has_conflicts() {
        return Err(plan.clone());
    }

    // Re-inspect every target before committing anything, so `UndoChoice::All`
    // stays all-or-nothing even if a file changed right after `inspect_undo`.
    let mut refreshed_items = Vec::with_capacity(plan.items.len());
    let mut any_new_conflict = false;
    for item in &plan.items {
        let status = if item.status == UndoStatus::Ready {
            let fresh = inspect_one(store, &item.path, item.before, item.after);
            if fresh != UndoStatus::Ready {
                any_new_conflict = true;
            }
            fresh
        } else {
            item.status.clone()
        };
        refreshed_items.push(UndoItem {
            path: item.path.clone(),
            before: item.before,
            after: item.after,
            status,
        });
    }
    if choice == UndoChoice::All && any_new_conflict {
        return Err(UndoPlan {
            turn: plan.turn,
            items: refreshed_items,
            command_paths: plan.command_paths.clone(),
            command_incomplete: plan.command_incomplete,
        });
    }

    let mut outcome = UndoOutcome::default();
    for item in &refreshed_items {
        if item.status != UndoStatus::Ready {
            outcome.kept.push(item.path.clone());
            continue;
        }
        match restore_one(store, &item.path, item.before, item.after) {
            Ok(created_removed) => {
                outcome.restored.push(item.path.clone());
                if created_removed {
                    outcome.removed.push(item.path.clone());
                }
            }
            Err(RestoreProblem::Changed) => {
                outcome.kept.push(item.path.clone());
            }
            Err(RestoreProblem::Failed(reason)) => {
                outcome.kept.push(item.path.clone());
                outcome.errors.push((item.path.clone(), reason));
            }
        }
    }
    Ok(outcome)
}

enum RestoreProblem {
    Changed,
    Failed(String),
}

/// Restores one file atomically, returning `Ok(true)` if a newly created file
/// was removed and `Ok(false)` if an existing file's prior bytes were written.
fn restore_one(
    store: &Store,
    path: &Path,
    before: Option<Digest>,
    expected_after: Digest,
) -> Result<bool, RestoreProblem> {
    let shown = path.to_string_lossy();
    ledger::check_protected(&shown, path).map_err(|f| RestoreProblem::Failed(f.message))?;
    let target = ledger::load(&shown, path).map_err(|f| RestoreProblem::Failed(f.message))?;
    let Some(current) = target.current else {
        return Err(RestoreProblem::Changed);
    };
    if current.digest != expected_after {
        return Err(RestoreProblem::Changed);
    }
    let parent = path
        .parent()
        .ok_or_else(|| RestoreProblem::Failed("no parent folder".into()))?;

    let Some(prior_digest) = before else {
        // Re-check immediately before unlinking a created file.
        let now = ledger::load(&shown, path).map_err(|f| RestoreProblem::Failed(f.message))?;
        if now.current.map(|c| c.digest) != Some(expected_after) {
            return Err(RestoreProblem::Changed);
        }
        fs::remove_file(path).map_err(|error| {
            RestoreProblem::Failed(format!("could not remove {shown}: {error}"))
        })?;
        sync_folder(parent);
        return Ok(true);
    };

    let prior_bytes = match store.get_blob(prior_digest) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return Err(RestoreProblem::Failed(
                "prior content is missing from the session store".into(),
            ));
        }
        Err(error) => {
            return Err(RestoreProblem::Failed(format!(
                "prior content could not be verified: {error}"
            )));
        }
    };
    if ledger::digest(&prior_bytes) != prior_digest {
        return Err(RestoreProblem::Failed(
            "prior content checksum mismatch".into(),
        ));
    }

    let temp = Temp::create(parent, true).map_err(|error| {
        RestoreProblem::Failed(format!(
            "could not create a temporary file beside {shown}: {error}"
        ))
    })?;
    temp.fill(&prior_bytes, Some(&current.permissions))
        .map_err(|error| {
            RestoreProblem::Failed(format!(
                "could not write temporary file for {shown}: {error}"
            ))
        })?;

    // Narrow the TOCTOU window: verify the on-disk file still matches Axio's write.
    let now = ledger::load(&shown, path).map_err(|f| RestoreProblem::Failed(f.message))?;
    if now.current.map(|c| c.digest) != Some(expected_after) {
        return Err(RestoreProblem::Changed);
    }
    temp.commit(path)
        .map_err(|error| RestoreProblem::Failed(format!("could not replace {shown}: {error}")))?;
    sync_folder(parent);
    Ok(false)
}

/// Computes a human-readable diff between what Axio wrote (or the prior bytes
/// if unavailable) and what is currently on disk, for the `d` choice in `/undo`.
pub fn conflict_diff(store: &Store, item: &UndoItem, shown: &str) -> String {
    let reference = store
        .get_blob(item.after)
        .ok()
        .flatten()
        .or_else(|| item.before.and_then(|d| store.get_blob(d).ok().flatten()));
    let after_short = short_hex(item.after);

    let disk = match ledger::load(shown, &item.path) {
        Ok(target) => target.current,
        Err(failure) => {
            if failure.class == Class::TooLarge
                && let Ok(meta) = fs::symlink_metadata(&item.path)
            {
                return format!(
                    "{shown}: on disk is {} bytes (over the {FILE_LIMIT}-byte limit); Axio wrote sha256 {after_short}.",
                    meta.len()
                );
            }
            return format!("{shown}: {}.", failure.message);
        }
    };

    let Some(current) = disk else {
        return match reference {
            Some(bytes) => format!(
                "{shown}: removed on disk (Axio wrote {} bytes, sha256 {after_short}).",
                bytes.len()
            ),
            None => format!("{shown}: removed on disk (Axio wrote sha256 {after_short})."),
        };
    };

    let disk_short = short_hex(current.digest);
    let Some(ref_bytes) = reference else {
        return format!(
            "{shown}: on disk is {} bytes (sha256 {disk_short}); Axio wrote sha256 {after_short}.",
            current.bytes.len()
        );
    };

    match (text::decode(&ref_bytes), text::decode(&current.bytes)) {
        (Ok((_, before_body)), Ok((_, after_body))) => {
            let computed = diff::diff(shown, before_body, after_body);
            if computed.text.is_empty() {
                if ref_bytes == current.bytes {
                    format!("{shown}: matches Axio's write (sha256 {disk_short}).")
                } else {
                    format!(
                        "{shown}: byte-order mark or encoding differs ({} bytes, sha256 {disk_short} vs sha256 {after_short}).",
                        current.bytes.len()
                    )
                }
            } else {
                computed.text
            }
        }
        _ => format!(
            "{shown}: binary file (Axio wrote {} bytes, sha256 {after_short}; on disk {} bytes, sha256 {disk_short}).",
            ref_bytes.len(),
            current.bytes.len()
        ),
    }
}

fn short_hex(digest: Digest) -> String {
    digest.to_string()[..12].to_owned()
}

/// Summarises the active branch's file changes against the current disk state
/// when a session resumes.
pub fn summarize_resume(changes: &[TurnChanges]) -> ResumeSummary {
    let mut last_written: BTreeMap<&Path, Digest> = BTreeMap::new();
    let mut command_paths: BTreeSet<PathBuf> = BTreeSet::new();
    let mut command_incomplete = false;

    for turn in changes {
        for edit in &turn.files {
            last_written.insert(&edit.path, edit.after);
        }
        for path in &turn.command_paths {
            command_paths.insert(path.clone());
        }
        command_incomplete |= turn.command_incomplete;
    }

    let mut summary = ResumeSummary {
        command_paths: command_paths.into_iter().collect(),
        command_incomplete,
        ..ResumeSummary::default()
    };

    for (path, expected_after) in last_written {
        let shown = path.to_string_lossy();
        match ledger::load(&shown, path) {
            Ok(target) => match target.current {
                Some(current) if current.digest == expected_after => {
                    summary.intact.push(path.to_path_buf());
                }
                Some(_) => {
                    summary.changed_outside.push(path.to_path_buf());
                }
                None => {
                    summary.removed_outside.push(path.to_path_buf());
                }
            },
            Err(_) => {
                summary.changed_outside.push(path.to_path_buf());
            }
        }
    }

    summary
}
