//! The chosen source and the last few builds, in `state.json`.
//!
//! The file is replaced by renaming a finished temporary file, under a lock,
//! so a reader sees the previous state or the next one. A build id that is
//! not a single safe path component makes the whole file count as empty.

use crate::paths;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// One pull request pinned to the commit a build used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub number: u64,
    pub sha: String,
    /// The head repository's full name as GitHub gave it when this pin was
    /// made. `None` when GitHub gave none (a deleted fork) or on state
    /// written before it was recorded; both count as a fork.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_repo: Option<String>,
}

impl Pin {
    pub fn is_fork(&self) -> bool {
        crate::github::is_fork(self.head_repo.as_deref())
    }
}

/// What the user asked to run. `label` is `main`, `#173`, `#173+#175` or `release`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub label: String,
    pub sha: String,
    #[serde(default)]
    pub pulls: Vec<Pin>,
    /// Set when this main build is a downloaded `-dev` prerelease, such as
    /// `0.13.2-dev.4`. Empty for a local build.
    #[serde(default)]
    pub dev_version: Option<String>,
}

/// A binary already built. At most three of these are kept; the trees of
/// the first two are kept too (`compile::sweep_trees`), since a tree is a
/// whole cargo target folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Build {
    pub id: String,
    pub sha: String,
    pub label: String,
    pub built: String,
    #[serde(default)]
    pub pulls: Vec<Pin>,
    #[serde(default)]
    pub dev_version: Option<String>,
    /// Actions run a pull-request artifact was downloaded from, with the commit.
    #[serde(default)]
    pub run_id: Option<u64>,
    #[serde(default)]
    pub commit: Option<String>,
    /// SHA-256 of the installed binary. Absent on state written before
    /// checksums were stored; that build must be fetched again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub source: Option<Source>,
    #[serde(default)]
    pub current: Option<String>,
    #[serde(default)]
    pub builds: Vec<Build>,
    #[serde(default)]
    pub pending: Option<Build>,
    /// Unix seconds of the last update check, so a launch checks at most hourly.
    #[serde(default)]
    pub checked: Option<u64>,
    #[serde(default)]
    pub keys_offered: bool,
    /// Bumped when the user picks or updates. A background worker publishes
    /// only when this is still the value it started with.
    #[serde(default)]
    pub generation: u64,
    /// A merged or closed pull whose main replacement is not installed yet.
    /// The running build stays on `source` and `current` until it is.
    #[serde(default)]
    pub fallback: Option<Fallback>,
}

/// Main is wanted, but the pull-request build is still what runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fallback {
    pub number: u64,
    pub merged: bool,
    #[serde(default)]
    pub sha: String,
}

pub fn load(cache: &Path) -> State {
    let Ok(text) = std::fs::read_to_string(cache.join("state.json")) else {
        return State::default();
    };
    let Ok(state) = serde_json::from_str::<State>(&text) else {
        return State::default();
    };
    if !ids_ok(&state) {
        return State::default();
    }
    state
}

fn ids_ok(state: &State) -> bool {
    if state
        .current
        .as_ref()
        .is_some_and(|id| !paths::valid_id(id))
    {
        return false;
    }
    if state
        .pending
        .as_ref()
        .is_some_and(|build| !paths::valid_id(&build.id))
    {
        return false;
    }
    state.builds.iter().all(|build| paths::valid_id(&build.id))
}

pub fn save(cache: &Path, state: &State) -> Result<(), String> {
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let path = cache.join("state.json");
    let text = serde_json::to_string_pretty(state).map_err(|e| e.to_string())? + "\n";
    static WRITES: AtomicU64 = AtomicU64::new(0);
    let n = WRITES.fetch_add(1, Ordering::Relaxed);
    let temp = cache.join(format!(".state.{}.{n}.tmp", std::process::id()));
    let written = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| format!("{}: {e}", temp.display()))?;
        file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&temp, &path).map_err(|e| format!("{}: {e}", path.display()))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// Reads, changes and writes state while holding `state.lock`.
pub fn edit<T>(cache: &Path, change: impl FnOnce(&mut State) -> T) -> Result<T, String> {
    let _held = hold(cache)?;
    let mut state = load(cache);
    let out = change(&mut state);
    save(cache, &state)?;
    Ok(out)
}

fn hold(cache: &Path) -> Result<std::fs::File, String> {
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(cache.join("state.lock"))
        .map_err(|e| format!("could not lock dev state: {e}"))?;
    lock.lock()
        .map_err(|e| format!("could not lock dev state: {e}"))?;
    Ok(lock)
}

/// Stores a finished background build only when the user has not picked
/// something else since the worker started.
pub fn publish_pending(state: &mut State, started: u64, built: Build, fallback_job: bool) -> bool {
    if state.generation != started || !paths::valid_id(&built.id) {
        return false;
    }
    if fallback_job {
        if state.fallback.is_none() || built.label != "main" {
            return false;
        }
    } else if !state
        .source
        .as_ref()
        .is_some_and(|source| source.label == built.label)
    {
        return false;
    }
    state.pending = Some(built);
    true
}

/// Puts `build` first and keeps three. Returns the ones that fell off.
pub fn remember(builds: &mut Vec<Build>, build: Build) -> Vec<Build> {
    builds.retain(|b| b.id != build.id);
    builds.insert(0, build);
    if builds.len() > 3 {
        builds.split_off(3)
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(id: &str) -> Build {
        Build {
            id: id.into(),
            sha: id.into(),
            label: "main".into(),
            built: "2026-12-11 00:00:00Z".into(),
            pulls: vec![],
            dev_version: None,
            run_id: None,
            commit: None,
            digest: None,
        }
    }

    #[test]
    fn keeps_the_last_three_builds() {
        let mut builds = Vec::new();
        assert!(remember(&mut builds, build("a")).is_empty());
        assert!(remember(&mut builds, build("b")).is_empty());
        assert!(remember(&mut builds, build("c")).is_empty());
        let dropped = remember(&mut builds, build("d"));
        assert_eq!(dropped.len(), 1);
        assert_eq!(dropped[0].id, "a");
        assert_eq!(
            builds.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
            ["d", "c", "b"]
        );
        // Rebuilding one already kept replaces it instead of growing the list.
        assert!(remember(&mut builds, build("c")).is_empty());
        assert_eq!(
            builds.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
            ["c", "d", "b"]
        );
    }

    #[test]
    fn a_malicious_state_file_is_treated_as_empty() {
        let root = std::env::temp_dir().join(format!("axd-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cache = root.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        let evil = r#"{"current":"../../outside","builds":[{"id":"../../outside","sha":"abc","label":"main","built":"t"}],"pending":{"id":"..\\bin","sha":"abc","label":"main","built":"t"}}"#;
        std::fs::write(cache.join("state.json"), evil).unwrap();
        let state = load(&cache);
        assert!(state.current.is_none());
        assert!(state.builds.is_empty());
        assert!(state.pending.is_none());
        assert!(state.source.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_valid_state_file_loads_and_is_replaced_atomically() {
        let root = std::env::temp_dir().join(format!("axd-state-ok-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cache = root.join("cache");
        let id = "0123456789abcdef0123456789abcdef01234567";
        let mut state = State {
            current: Some(id.into()),
            ..State::default()
        };
        state.builds.push(build(id));
        save(&cache, &state).unwrap();
        assert_eq!(load(&cache).current.as_deref(), Some(id));
        let names: Vec<_> = std::fs::read_dir(&cache)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(names.is_empty(), "{names:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_worker_publishes_only_for_the_generation_it_started_with() {
        let mut state = State {
            generation: 2,
            source: Some(Source {
                label: "main".into(),
                sha: "old".into(),
                pulls: vec![],
                dev_version: None,
            }),
            ..State::default()
        };
        let built = build("0123456789abcdef0123456789abcdef01234567");
        assert!(!publish_pending(&mut state, 1, built.clone(), false));
        assert!(state.pending.is_none());
        assert!(publish_pending(&mut state, 2, built, false));
        assert!(state.pending.is_some());

        let mut waiting = State {
            generation: 1,
            source: Some(Source {
                label: "#173".into(),
                sha: "pr".into(),
                pulls: vec![],
                dev_version: None,
            }),
            fallback: Some(Fallback {
                number: 173,
                merged: true,
                sha: "main".into(),
            }),
            ..State::default()
        };
        let main = Build {
            label: "main".into(),
            ..build("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        };
        assert!(publish_pending(&mut waiting, 1, main.clone(), true));
        waiting.generation = 2;
        waiting.pending = None;
        assert!(!publish_pending(&mut waiting, 1, main, true));
        assert_eq!(waiting.source.as_ref().unwrap().label, "#173");
    }

    #[test]
    fn a_build_saved_before_checksums_has_no_digest() {
        let id = "0123456789abcdef0123456789abcdef01234567";
        let text = format!(
            r#"{{"current":"{id}","builds":[{{"id":"{id}","sha":"{id}","label":"main","built":"t"}}]}}"#
        );
        let state: State = serde_json::from_str(&text).unwrap();
        assert_eq!(state.current.as_deref(), Some(id));
        assert!(state.builds[0].digest.is_none());
    }
}
