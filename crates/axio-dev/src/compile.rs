//! Get a dev binary: a checked download when one exists, otherwise
//! `cargo build --release --locked -p axio` in this cache's clone.
//! The binary is always named `axio`, so axio does not read it as an
//! `axio-<profile>` command.

use crate::check::{self, short_sha};
use crate::download::{self, Kind, Method};
use crate::git;
use crate::github;
use crate::merge::{self, MergeError};
use crate::paths;
use crate::picker;
use crate::state::{self, Build, Pin};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const ORIGIN: &str = "https://github.com/axio-sh/axio";

#[derive(Debug, Serialize, Deserialize)]
pub struct Job {
    pub pulls: Vec<Pin>,
}

pub fn provide(cache: &Path, pulls: &[Pin]) -> Result<Build, String> {
    match obtain(cache, pulls)? {
        Some(built) => Ok(built),
        None => build_local(cache, pulls),
    }
}

/// A downloaded build, or `None` when this source has to be compiled.
/// A quarantined file is an error: ax-dev does not run it and does not strip it.
fn obtain(cache: &Path, pulls: &[Pin]) -> Result<Option<Build>, String> {
    let kind = if pulls.is_empty() {
        Kind::Main
    } else if pulls.len() == 1 {
        Kind::Pull
    } else {
        Kind::Combine
    };
    let gh = download::gh_auth();
    let asset = download::platform_asset();
    let timeout = Duration::from_secs(30);
    let listed = match (kind, asset) {
        (Kind::Main, Some(name)) => github_release(&github::api_base(), name, timeout),
        _ => None,
    };
    match download::method(kind, gh, listed.is_some()) {
        Method::Build => Ok(None),
        Method::DownloadRelease => {
            let release = listed.ok_or("no dev release")?;
            let name = asset.unwrap_or("");
            let id = release.version.replace('/', "-");
            let dest = paths::binary(cache, &id);
            match download::install_release(&release, name, &dest, timeout) {
                Ok(()) => Ok(Some(Build {
                    id,
                    sha: release.version.clone(),
                    label: "main".into(),
                    built: check::format_utc(check::now()),
                    pulls: vec![],
                    dev_version: Some(release.version),
                    run_id: None,
                    commit: None,
                })),
                Err(e) if download::stops(&e) => Err(e),
                Err(e) => {
                    let _ = std::fs::remove_file(&dest);
                    eprintln!("ax-dev: {e}; building locally");
                    Ok(None)
                }
            }
        }
        Method::DownloadArtifact => {
            let Some(name) = asset else {
                return Ok(None);
            };
            let pin = &pulls[0];
            if pin.sha.is_empty() {
                return Ok(None);
            }
            let dir = cache.join("artifact");
            match download::download_pr_artifact(&dir, &pin.sha, name) {
                Ok(artifact) => {
                    let bytes = std::fs::read(&artifact.path)
                        .map_err(|e| format!("{}: {e}", artifact.path.display()))?;
                    let id = short_sha(&artifact.commit).to_string();
                    let dest = paths::binary(cache, &id);
                    download::place_binary(&bytes, &dest)?;
                    let number = pin.number;
                    Ok(Some(Build {
                        id,
                        sha: artifact.commit.clone(),
                        label: picker::label(&[number]),
                        built: check::format_utc(check::now()),
                        pulls: vec![Pin {
                            number,
                            sha: artifact.commit.clone(),
                        }],
                        dev_version: None,
                        run_id: Some(artifact.run_id),
                        commit: Some(artifact.commit),
                    }))
                }
                Err(e) if download::stops(&e) => Err(e),
                Err(_) => Ok(None),
            }
        }
    }
}

fn github_release(base: &str, asset: &str, timeout: Duration) -> Option<download::DevRelease> {
    let list = crate::github::releases(base, timeout).ok()?;
    download::select_dev_release(&list, asset)
}

fn build_local(cache: &Path, pulls: &[Pin]) -> Result<Build, String> {
    ensure_tool("git")?;
    ensure_tool("cargo")?;
    let repo = ensure_repo(cache)?;
    let numbers: Vec<u64> = pulls.iter().map(|p| p.number).collect();
    let label = picker::label(&numbers);
    let (sha, pins, tree) = if pulls.is_empty() {
        let sha = git::ok(&repo, &["rev-parse", "origin/main"])?;
        let tree = stage(cache, &repo, &sha)?;
        (sha, vec![], tree)
    } else if pulls.len() == 1 {
        let sha = fetch_pr(&repo, pulls[0].number)?;
        let tree = stage(cache, &repo, &sha)?;
        (
            sha.clone(),
            vec![Pin {
                number: pulls[0].number,
                sha,
            }],
            tree,
        )
    } else {
        let base = git::ok(&repo, &["rev-parse", "origin/main"])?;
        let tree = stage(cache, &repo, &base)?;
        let mut pins = Vec::new();
        let mut specs: Vec<(u64, String)> = Vec::new();
        for pin in pulls {
            let sha = fetch_pr(&repo, pin.number)?;
            pins.push(Pin {
                number: pin.number,
                sha: sha.clone(),
            });
            specs.push((pin.number, sha));
        }
        let refs: Vec<(u64, &str)> = specs.iter().map(|(n, s)| (*n, s.as_str())).collect();
        if let Err(err) = merge::merge_each(&tree, &refs) {
            let _ = std::fs::remove_dir_all(&tree);
            return Err(match err {
                MergeError::Conflict(_) | MergeError::Other(_) => err.message(),
            });
        }
        let sha = git::ok(&tree, &["rev-parse", "HEAD"])?;
        (sha, pins, tree)
    };
    let id = short_sha(&sha).to_string();
    let dest = paths::binary(cache, &id);
    if !dest.is_file() {
        cargo(&tree, &sha, &label)?;
        let from = tree
            .join("target")
            .join("release")
            .join(paths::axio_bin_name());
        copy_binary(&from, &dest)?;
    }
    Ok(Build {
        id,
        sha,
        label,
        built: check::format_utc(check::now()),
        pulls: pins,
        dev_version: None,
        run_id: None,
        commit: None,
    })
}

fn ensure_tool(name: &str) -> Result<(), String> {
    Command::new(name)
        .arg("--version")
        .output()
        .map_err(|_| format!("{name} is not on PATH"))?;
    Ok(())
}

fn ensure_repo(cache: &Path) -> Result<PathBuf, String> {
    let repo = paths::repo_dir(cache);
    if repo.join(".git").is_dir() {
        git::ok(&repo, &["fetch", "-q", "origin"])?;
        return Ok(repo);
    }
    if repo.exists() {
        std::fs::remove_dir_all(&repo).map_err(|e| e.to_string())?;
    }
    if let Some(parent) = repo.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let out = Command::new("git")
        .args(["clone", "-q", "--origin", "origin", ORIGIN])
        .arg(&repo)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git clone: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(repo)
}

fn fetch_pr(repo: &Path, number: u64) -> Result<String, String> {
    let spec = format!("pull/{number}/head");
    git::ok(repo, &["fetch", "-q", "origin", &spec])?;
    git::ok(repo, &["rev-parse", "FETCH_HEAD"])
}

fn stage(cache: &Path, repo: &Path, sha: &str) -> Result<PathBuf, String> {
    let tree = paths::tree_dir(cache, short_sha(sha));
    if tree.join(".git").exists() || tree.exists() {
        let shown = tree.display().to_string();
        let _ = git::run(repo, &["worktree", "remove", "--force", &shown]);
        let _ = std::fs::remove_dir_all(&tree);
    }
    if let Some(parent) = tree.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let shown = tree.display().to_string();
    git::ok(repo, &["worktree", "add", "--detach", &shown, sha])?;
    Ok(tree)
}

fn cargo(tree: &Path, sha: &str, label: &str) -> Result<(), String> {
    let built = check::format_utc(check::now());
    eprintln!("ax-dev: building {label} at {}", short_sha(sha));
    let status = Command::new("cargo")
        .current_dir(tree)
        .args(["build", "--release", "--locked", "-p", "axio"])
        .env("CARGO_TARGET_DIR", tree.join("target"))
        .env("AXIO_DEV", short_sha(sha))
        .env("AXIO_DEV_FROM", label)
        .env("AXIO_DEV_BUILT", &built)
        .status()
        .map_err(|e| format!("cargo: {e}"))?;
    if !status.success() {
        return Err("the build failed".into());
    }
    Ok(())
}

fn copy_binary(from: &Path, to: &Path) -> Result<(), String> {
    let bytes = std::fs::read(from).map_err(|e| format!("{}: {e}", from.display()))?;
    download::place_binary(&bytes, to)
}

pub fn discard(cache: &Path, id: &str) {
    let tree = paths::tree_dir(cache, id);
    if tree.exists() {
        let shown = tree.display().to_string();
        let _ = git::run(
            &paths::repo_dir(cache),
            &["worktree", "remove", "--force", &shown],
        );
        let _ = std::fs::remove_dir_all(&tree);
    }
    let _ = std::fs::remove_dir_all(paths::bin_dir(cache, id));
}

pub fn remember(cache: &Path, state: &mut state::State, built: Build) -> Result<(), String> {
    let dropped = state::remember(&mut state.builds, built.clone());
    for old in dropped {
        discard(cache, &old.id);
    }
    state.current = Some(built.id.clone());
    state.source = Some(state::Source {
        label: built.label.clone(),
        sha: built.sha.clone(),
        pulls: built.pulls.clone(),
        dev_version: built.dev_version.clone(),
    });
    state.pending = None;
    state::save(cache, state)
}

pub fn write_job(cache: &Path, pulls: &[Pin]) -> Result<(), String> {
    std::fs::create_dir_all(cache).map_err(|e| e.to_string())?;
    let text = serde_json::to_string(&Job {
        pulls: pulls.to_vec(),
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(cache.join("job.json"), text).map_err(|e| e.to_string())
}

fn read_job(cache: &Path) -> Result<Job, String> {
    let text = std::fs::read_to_string(cache.join("job.json")).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

pub fn rebuild_running(cache: &Path) -> bool {
    let path = cache.join("rebuilding");
    let Ok(modified) = std::fs::metadata(&path).and_then(|m| m.modified()) else {
        return false;
    };
    match modified.elapsed() {
        Ok(age) if age > Duration::from_secs(2 * HOUR_SECS) => {
            let _ = std::fs::remove_file(&path);
            false
        }
        Ok(_) => true,
        Err(_) => true,
    }
}

const HOUR_SECS: u64 = 3600;

pub fn mark_running(cache: &Path) -> Result<(), String> {
    std::fs::create_dir_all(cache).map_err(|e| e.to_string())?;
    std::fs::write(cache.join("rebuilding"), b"1").map_err(|e| e.to_string())
}

pub fn clear_running(cache: &Path) {
    let _ = std::fs::remove_file(cache.join("rebuilding"));
}

pub fn spawn_rebuild(cache: &Path, pulls: &[Pin]) -> Result<(), String> {
    if rebuild_running(cache) {
        return Ok(());
    }
    write_job(cache, pulls)?;
    mark_running(cache)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(cache.join("rebuild.log"))
        .map_err(|e| e.to_string())?;
    let err = log.try_clone().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(exe);
    cmd.arg("--ax-dev-rebuild")
        .env("AXIO_DEV_CACHE", cache)
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log))
        .stderr(std::process::Stdio::from(err));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0000_0008 | 0x0800_0000);
    }
    match cmd.spawn() {
        Ok(_) => Ok(()),
        Err(e) => {
            clear_running(cache);
            Err(format!("could not start the rebuild: {e}"))
        }
    }
}

pub fn worker() -> Result<(), String> {
    let cache = paths::cache_dir();
    let job = read_job(&cache)?;
    let result = provide(&cache, &job.pulls);
    clear_running(&cache);
    let built = result?;
    let mut state = state::load(&cache);
    let same = state
        .source
        .as_ref()
        .is_some_and(|s| s.label == built.label);
    if !same {
        discard(&cache, &built.id);
        return Ok(());
    }
    state.pending = Some(built);
    state::save(&cache, &state)
}
