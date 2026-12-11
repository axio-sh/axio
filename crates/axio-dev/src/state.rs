//! The chosen source and the last few builds, in `state.json`.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// One pull request pinned to the commit a build used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub number: u64,
    pub sha: String,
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

/// A binary already built. At most three of these are kept.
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
}

pub fn load(cache: &Path) -> State {
    std::fs::read_to_string(cache.join("state.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save(cache: &Path, state: &State) -> Result<(), String> {
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let path = cache.join("state.json");
    let text = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
    std::fs::write(&path, text + "\n").map_err(|e| format!("{}: {e}", path.display()))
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
}
