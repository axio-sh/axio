//! Bounded workspace snapshots for detecting files changed by shell
//! commands. Ignored files and version-control internals are skipped via
//! [`Walk`], and files withheld or guarded by `read_file` rules are never
//! opened for content hashing.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use axio_core::permission::Rules;

use super::walk::{Limits, Walk};
use super::{Digest, READ, Withheld, ledger};
use crate::Cancel;

/// Bounds for one command-change snapshot walk.
const SNAPSHOT_LIMITS: Limits = Limits {
    entries: 50_000,
    time: Duration::from_millis(250),
};
/// Largest single file hashed during a snapshot walk.
const HASH_FILE_LIMIT: u64 = 64 * 1024;
/// Baseline byte budget hashed regardless of modification time, so small
/// workspaces and fast tests resist coarse mtime granularity.
const BASE_HASH_BUDGET: u64 = 512 * 1024;
/// Extended byte budget for files modified within [`RECENT_WINDOW`].
const RECENT_HASH_BUDGET: u64 = 2 * 1024 * 1024;
/// Files modified within this window may collide on coarse timestamps.
const RECENT_WINDOW: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
    digest: Option<Digest>,
}

/// Files detected as created, modified or deleted by a shell command.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CommandDiff {
    /// Sorted, deduplicated canonical paths that changed.
    pub paths: Vec<PathBuf>,
    /// `true` if either walk hit its entry or time bound.
    pub incomplete: bool,
}

/// A point-in-time snapshot of regular workspace files plus exact digests
/// of files already known to the change ledger.
#[derive(Clone, Debug)]
pub struct Snapshot {
    entries: HashMap<PathBuf, Stamp>,
    ledger: HashMap<PathBuf, Option<Digest>>,
    complete: bool,
}

impl Snapshot {
    /// Captures a bounded snapshot of `root`, plus exact digests of
    /// `ledger_paths` (files previously read or written by file tools).
    pub fn capture(
        root: &Path,
        rules: &Rules,
        ledger_paths: &[PathBuf],
        cancel: &Cancel,
    ) -> Snapshot {
        let mut entries = HashMap::new();
        let now = SystemTime::now();
        let mut hashed = 0u64;
        let complete = match Walk::new(root, "", SNAPSHOT_LIMITS) {
            Ok(walk) => {
                let withheld = Withheld::new(rules, walk.root(), READ);
                let ended = walk.run(
                    cancel,
                    |_| true,
                    |file| {
                        if file.is_link() {
                            return ControlFlow::Continue(());
                        }
                        let full = file.full();
                        let Ok(metadata) = fs::symlink_metadata(full) else {
                            return ControlFlow::Continue(());
                        };
                        if metadata.is_symlink() || !metadata.is_file() {
                            return ControlFlow::Continue(());
                        }
                        let len = metadata.len();
                        let modified = metadata.modified().ok();
                        let allowed = !withheld.file(file) && !withheld.guarded(file);
                        let recent = modified.is_some_and(|m| {
                            now.duration_since(m)
                                .map_or(true, |age| age <= RECENT_WINDOW)
                        });
                        let want_hash = allowed
                            && len <= HASH_FILE_LIMIT
                            && (hashed.saturating_add(len) <= BASE_HASH_BUDGET
                                || (recent && hashed.saturating_add(len) <= RECENT_HASH_BUDGET));
                        let digest = if want_hash {
                            hashed = hashed.saturating_add(len);
                            hash_small(full, len)
                        } else {
                            None
                        };
                        entries.insert(
                            full.to_path_buf(),
                            Stamp {
                                len,
                                modified,
                                digest,
                            },
                        );
                        ControlFlow::Continue(())
                    },
                );
                ended.stopped.is_none()
            }
            Err(_) => false,
        };
        let ledger = capture_ledger(ledger_paths);
        Snapshot {
            entries,
            ledger,
            complete,
        }
    }

    /// Captures only `ledger_paths`, without walking the workspace. Used
    /// when a turn is already stopping so Ctrl+C stays within its budget.
    pub fn capture_ledger_only(ledger_paths: &[PathBuf]) -> Snapshot {
        Snapshot {
            entries: HashMap::new(),
            ledger: capture_ledger(ledger_paths),
            complete: false,
        }
    }

    /// Compares this snapshot (before a command) with `after` and returns
    /// every path that was created, modified or deleted.
    pub fn diff(&self, after: &Snapshot, root: &Path, rules: &Rules) -> CommandDiff {
        let mut changed = BTreeSet::new();
        let both_complete = self.complete && after.complete;
        let withheld = Withheld::new(rules, root, READ);

        for (path, before_stamp) in &self.entries {
            match after.entries.get(path) {
                None => {
                    if both_complete {
                        changed.insert(path.clone());
                    }
                }
                Some(after_stamp) => {
                    if stamp_changed(path, before_stamp, after_stamp, root, &withheld) {
                        changed.insert(path.clone());
                    }
                }
            }
        }
        if both_complete {
            for path in after.entries.keys() {
                if !self.entries.contains_key(path) {
                    changed.insert(path.clone());
                }
            }
        }
        for (path, before_digest) in &self.ledger {
            if after.ledger.get(path) != Some(before_digest) {
                changed.insert(path.clone());
            }
        }

        CommandDiff {
            paths: changed.into_iter().collect(),
            incomplete: !both_complete,
        }
    }
}

fn capture_ledger(paths: &[PathBuf]) -> HashMap<PathBuf, Option<Digest>> {
    let mut out = HashMap::with_capacity(paths.len());
    for path in paths {
        let digest = ledger::load("", path)
            .ok()
            .and_then(|target| target.current.map(|current| current.digest));
        out.insert(path.clone(), digest);
    }
    out
}

fn stamp_changed(
    path: &Path,
    before: &Stamp,
    after: &Stamp,
    root: &Path,
    withheld: &Withheld<'_>,
) -> bool {
    if before.len != after.len {
        return true;
    }
    match (before.digest, after.digest) {
        (Some(a), Some(b)) => a != b,
        (Some(a), None) => {
            // Re-hash on demand when `before` had a digest and `after` hit the budget.
            if let Ok(rel) = path.strip_prefix(root) {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                let named = super::walk::File::named(&rel_str, path, false, true);
                if !withheld.file(&named)
                    && !withheld.guarded(&named)
                    && after.len <= HASH_FILE_LIMIT
                    && let Some(b) = hash_small(path, after.len)
                {
                    return a != b;
                }
            }
            before.modified != after.modified
        }
        _ => before.modified != after.modified,
    }
}

fn hash_small(path: &Path, expected_max: u64) -> Option<Digest> {
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::with_capacity(expected_max.min(HASH_FILE_LIMIT) as usize);
    std::io::Read::read_to_end(
        &mut std::io::Read::take(file, HASH_FILE_LIMIT + 1),
        &mut bytes,
    )
    .ok()?;
    if bytes.len() as u64 > HASH_FILE_LIMIT {
        return None;
    }
    Some(ledger::digest(&bytes))
}
