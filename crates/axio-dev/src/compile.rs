//! Get a dev binary: a checked download when one exists, otherwise
//! `cargo build --release --locked -p axio` in this cache's clone.
//! The binary is always named `axio`, so axio does not read it as an
//! `axio-<profile>` command.
//!
//! A pull request is built at the commit in its pin, never at whatever the
//! branch points at when the build happens. The cache key is that full SHA.

use crate::check::{self, short_sha};
use crate::download::{self, Kind, Method};
use crate::git;
use crate::github;
use crate::merge::{self, MergeError};
use crate::paths;
use crate::picker;
use crate::state::{self, Build, Pin, State};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const ORIGIN: &str = "https://github.com/axio-sh/axio";
const STALE_AFTER: Duration = Duration::from_secs(2 * 3600);

#[derive(Debug, Serialize, Deserialize)]
pub struct Job {
    pub pulls: Vec<Pin>,
    #[serde(default)]
    pub generation: u64,
    #[serde(default)]
    pub fallback: bool,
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
            let id = release_id(&release.version)?;
            paths::managed(cache, "bin", &id)?;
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
            if github::full_sha(&pin.sha).is_none() {
                return Ok(None);
            }
            let parent = cache.join("downloads");
            match download::download_pr_artifact(&parent, &pin.sha, name) {
                Ok(artifact) => {
                    let approved = github::full_sha(&pin.sha);
                    let got = github::full_sha(&artifact.commit);
                    if approved.is_none() || approved != got {
                        if let Some(dir) = artifact.path.parent() {
                            let _ = std::fs::remove_dir_all(dir);
                        }
                        return Ok(None);
                    }
                    let id = commit_id(&artifact.commit)?;
                    paths::managed(cache, "bin", &id)?;
                    let dest = paths::binary(cache, &id);
                    match download::copy_artifact(&artifact.path, &dest) {
                        Ok(()) => {
                            if let Some(dir) = artifact.path.parent() {
                                let _ = std::fs::remove_dir_all(dir);
                            }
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
                        Err(e) => {
                            if let Some(dir) = artifact.path.parent() {
                                let _ = std::fs::remove_dir_all(dir);
                            }
                            let _ = std::fs::remove_file(&dest);
                            eprintln!("ax-dev: {e}; building locally");
                            Ok(None)
                        }
                    }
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

fn release_id(version: &str) -> Result<String, String> {
    let id = version.replace('/', "-");
    if !paths::valid_id(&id) {
        return Err(format!("refusing release id {id}"));
    }
    Ok(id)
}

/// The cache key for a commit. Seven characters are only for display.
pub fn commit_id(sha: &str) -> Result<String, String> {
    github::full_sha(sha).ok_or_else(|| "refusing to cache a short commit id".into())
}

fn build_local(cache: &Path, pulls: &[Pin]) -> Result<Build, String> {
    ensure_tool("git")?;
    ensure_tool("cargo")?;
    let repo = ensure_repo(cache)?;
    let numbers: Vec<u64> = pulls.iter().map(|p| p.number).collect();
    let label = picker::label(&numbers);
    let (sha, pins, tree) = if pulls.is_empty() {
        let sha = commit_id(&git::ok(&repo, &["rev-parse", "origin/main"])?)?;
        let tree = stage(cache, &repo, &sha)?;
        (sha, vec![], tree)
    } else if pulls.len() == 1 {
        let sha = fetch_exact(&repo, pulls[0].number, &pulls[0].sha)?;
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
        let base = commit_id(&git::ok(&repo, &["rev-parse", "origin/main"])?)?;
        let tree = stage(cache, &repo, &base)?;
        let mut pins = Vec::new();
        let mut specs: Vec<(u64, String)> = Vec::new();
        for pin in pulls {
            let sha = fetch_exact(&repo, pin.number, &pin.sha)?;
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
        let sha = commit_id(&git::ok(&tree, &["rev-parse", "HEAD"])?)?;
        (sha, pins, tree)
    };
    let id = commit_id(&sha)?;
    paths::managed(cache, "bin", &id)?;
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

/// The approved commit, not the branch's current head. A short id is refused
/// so a later push cannot become the build.
pub fn fetch_exact(repo: &Path, number: u64, sha: &str) -> Result<String, String> {
    let want = github::full_sha(sha).ok_or_else(|| {
        format!("pull request #{number} is not pinned to a full commit; run ax-dev --update")
    })?;
    let _ = git::run(repo, &["fetch", "-q", "origin", &want]);
    let spec = format!("pull/{number}/head");
    let _ = git::run(repo, &["fetch", "-q", "origin", &spec]);
    let got = match git::ok(
        repo,
        &["rev-parse", "--verify", &format!("{want}^{{commit}}")],
    ) {
        Ok(got) => got,
        Err(err) => {
            return Err(format!(
                "refusing to build a newer head of #{number}; the approved commit {want} is not available ({err})"
            ));
        }
    };
    let got = github::full_sha(&got).ok_or_else(|| format!("git did not resolve {want}"))?;
    if got != want {
        return Err(format!(
            "refusing to build {got}; the approved commit is {want}"
        ));
    }
    Ok(want)
}

fn stage(cache: &Path, repo: &Path, sha: &str) -> Result<PathBuf, String> {
    let id = commit_id(sha)?;
    let tree = paths::managed(cache, "trees", &id)?;
    if tree.exists() {
        let shown = tree.display().to_string();
        let _ = git::run(repo, &["worktree", "remove", "--force", &shown]);
        let _ = std::fs::remove_dir_all(&tree);
    }
    if let Some(parent) = tree.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    paths::managed(cache, "trees", &id)?;
    let shown = tree.display().to_string();
    git::ok(repo, &["worktree", "add", "--detach", &shown, sha])?;
    Ok(tree)
}

/// The `AXIO_DEV` stamp for a local build, in the same form CI gives dev
/// releases and pull requests, so `axio --version` reads the same whichever
/// way the build was made. The version is the tree's own, not ax-dev's.
fn dev_stamp(cargo_toml: &str, sha: &str, label: &str) -> String {
    let version = cargo_toml
        .split("[workspace.package]")
        .nth(1)
        .and_then(|section| {
            section.lines().find_map(|line| {
                let value = line.trim().strip_prefix("version")?.trim_start();
                let value = value.strip_prefix('=')?.trim();
                Some(value.trim_matches('"').to_string())
            })
        })
        .unwrap_or_else(|| "0.0.0".into());
    let short = short_sha(sha);
    match label
        .strip_prefix('#')
        .filter(|n| n.chars().all(|c| c.is_ascii_digit()))
    {
        Some(number) => format!("{version}-pr.{number}+{short}"),
        None => format!("{version}-dev+{short}"),
    }
}

fn cargo(tree: &Path, sha: &str, label: &str) -> Result<(), String> {
    let built = check::format_utc(check::now());
    eprintln!("ax-dev: building {label} at {}", short_sha(sha));
    let manifest = std::fs::read_to_string(tree.join("Cargo.toml")).unwrap_or_default();
    let status = Command::new("cargo")
        .current_dir(tree)
        .args(["build", "--release", "--locked", "-p", "axio"])
        .env("CARGO_TARGET_DIR", tree.join("target"))
        .env("AXIO_DEV", dev_stamp(&manifest, sha, label))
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
    download::copy_artifact(from, to)
}

/// Deletes a build's tree and binary. A bad id or a symlink anywhere inside
/// the cache is an error, and nothing outside the cache is removed.
pub fn discard(cache: &Path, id: &str) -> Result<(), String> {
    let tree = paths::managed(cache, "trees", id)?;
    let bin = paths::managed(cache, "bin", id)?;
    if std::fs::symlink_metadata(&tree).is_ok() {
        let shown = tree.display().to_string();
        let _ = git::run(
            &paths::repo_dir(cache),
            &["worktree", "remove", "--force", &shown],
        );
        remove_dir(&tree)?;
    }
    if std::fs::symlink_metadata(&bin).is_ok() {
        remove_dir(&bin)?;
    }
    Ok(())
}

fn remove_dir(path: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Records `built` as the running build. The caller clears a fallback and
/// bumps the generation when this is a user selection.
pub fn install(state: &mut State, built: Build) -> Vec<Build> {
    let dropped = state::remember(&mut state.builds, built.clone());
    state.current = Some(built.id.clone());
    state.source = Some(state::Source {
        label: built.label,
        sha: built.sha,
        pulls: built.pulls,
        dev_version: built.dev_version,
    });
    state.pending = None;
    dropped
}

pub fn write_job(
    cache: &Path,
    pulls: &[Pin],
    generation: u64,
    fallback: bool,
) -> Result<(), String> {
    std::fs::create_dir_all(cache).map_err(|e| e.to_string())?;
    let text = serde_json::to_string(&Job {
        pulls: pulls.to_vec(),
        generation,
        fallback,
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(cache.join("job.json"), text).map_err(|e| e.to_string())
}

fn read_job(cache: &Path) -> Result<Job, String> {
    let text = std::fs::read_to_string(cache.join("job.json")).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn lock_path(cache: &Path) -> PathBuf {
    cache.join("rebuilding")
}

/// `true` when this process created the lock. A live worker, recorded by pid,
/// keeps it; a dead pid or a lock older than two hours can be taken over.
pub fn claim_worker(cache: &Path) -> Result<bool, String> {
    std::fs::create_dir_all(cache).map_err(|e| e.to_string())?;
    let path = lock_path(cache);
    if try_create(&path).is_ok() {
        return Ok(true);
    }
    if stale_lock(&path) {
        let _ = std::fs::remove_file(&path);
        return try_create(&path)
            .map(|()| true)
            .map_err(|_| "a rebuild is already running".into());
    }
    Ok(false)
}

fn try_create(path: &Path) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    writeln!(file, "{}", std::process::id())?;
    Ok(())
}

fn stale_lock(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return true;
    };
    let old = meta
        .modified()
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age > STALE_AFTER);
    let pid = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok());
    match pid {
        Some(pid) if pid_alive(pid) => old,
        Some(_) => true,
        None => old,
    }
}

fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
    #[cfg(not(unix))]
    {
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .output()
            .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).contains(&pid.to_string()))
    }
}

pub fn note_worker(cache: &Path, pid: u32) -> Result<(), String> {
    let path = lock_path(cache);
    std::fs::write(&path, format!("{pid}\n")).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn release_worker(cache: &Path) {
    let _ = std::fs::remove_file(lock_path(cache));
}

struct WorkerGuard {
    cache: PathBuf,
    release: bool,
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        if !self.release {
            return;
        }
        let path = lock_path(&self.cache);
        let ours = std::fs::read_to_string(&path)
            .is_ok_and(|text| text.trim() == std::process::id().to_string());
        if ours {
            let _ = std::fs::remove_file(&path);
        }
    }
}

pub fn spawn_rebuild(
    cache: &Path,
    pulls: &[Pin],
    generation: u64,
    fallback: bool,
) -> Result<(), String> {
    if !claim_worker(cache)? {
        return Ok(());
    }
    let mut claimed = WorkerGuard {
        cache: cache.to_path_buf(),
        release: true,
    };
    write_job(cache, pulls, generation, fallback)?;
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
        Ok(mut child) => {
            if let Err(err) = note_worker(cache, child.id()) {
                let _ = child.kill();
                return Err(err);
            }
            claimed.release = false;
            Ok(())
        }
        Err(e) => Err(format!("could not start the rebuild: {e}")),
    }
}

pub fn worker() -> Result<(), String> {
    let cache = paths::cache_dir();
    let _guard = WorkerGuard {
        cache: cache.clone(),
        release: true,
    };
    let job = read_job(&cache)?;
    note_worker(&cache, std::process::id())?;
    let built = provide(&cache, &job.pulls)?;
    let published = state::edit(&cache, |state| {
        state::publish_pending(state, job.generation, built.clone(), job.fallback)
    })?;
    if !published {
        let _ = discard(&cache, &built.id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_local_build_is_stamped_with_the_tree_version_and_its_source() {
        let toml = "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"0.13.1\"\nedition = \"2024\"\n";
        let sha = "abc1234def5678abc1234def5678abc1234def56";
        assert_eq!(super::dev_stamp(toml, sha, "main"), "0.13.1-dev+abc1234");
        assert_eq!(super::dev_stamp(toml, sha, "#173"), "0.13.1-pr.173+abc1234");
        assert_eq!(
            super::dev_stamp(toml, sha, "#173+#175"),
            "0.13.1-dev+abc1234"
        );
        assert_eq!(super::dev_stamp("", sha, "main"), "0.0.0-dev+abc1234");
    }

    use super::*;

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp(name: &str) -> Temp {
        let root = std::env::temp_dir().join(format!(
            "ax-dev-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        Temp(root)
    }

    #[test]
    fn pruning_a_malicious_state_id_does_not_delete_outside_the_cache() {
        let root = temp("prune");
        let cache = root.0.join("cache");
        let victim = root.0.join("victim");
        std::fs::create_dir_all(&victim).unwrap();
        std::fs::write(victim.join("secret"), b"keep").unwrap();
        std::fs::create_dir_all(cache.join("bin")).unwrap();
        std::fs::create_dir_all(cache.join("trees")).unwrap();
        let err = discard(&cache, "../../victim").unwrap_err();
        assert!(err.contains("refusing"), "{err}");
        assert!(
            victim.join("secret").is_file(),
            "pruning deleted a path outside the cache"
        );
    }

    #[cfg(unix)]
    #[test]
    fn pruning_refuses_a_symlinked_managed_directory() {
        let root = temp("link");
        let cache = root.0.join("cache");
        let outside = root.0.join("outside");
        std::fs::create_dir_all(outside.join("abcd")).unwrap();
        std::fs::write(outside.join("abcd").join("secret"), b"keep").unwrap();
        std::fs::create_dir_all(&cache).unwrap();
        std::os::unix::fs::symlink(&outside, cache.join("bin")).unwrap();
        let err = discard(&cache, "abcd").unwrap_err();
        assert!(err.contains("symlink"), "{err}");
        assert!(
            outside.join("abcd").join("secret").is_file(),
            "pruning followed a symlink out of the cache"
        );
    }

    #[test]
    fn a_commit_is_cached_by_its_full_sha() {
        let full = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(commit_id(full).unwrap(), full);
        assert!(commit_id("abc1234").is_err());
        assert!(commit_id(&full[..7]).is_err());
    }

    #[test]
    fn a_pull_request_build_keeps_the_approved_commit() {
        let root = temp("git");
        let origin = root.0.join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "-q"]);
        std::fs::write(origin.join("f"), b"one").unwrap();
        git(&origin, &["add", "f"]);
        git(&origin, &["commit", "-q", "-m", "one"]);
        git(&origin, &["branch", "-M", "main"]);
        let first = rev(&origin);
        std::fs::write(origin.join("f"), b"two").unwrap();
        git(&origin, &["commit", "-q", "-am", "two"]);
        let second = rev(&origin);
        assert_ne!(first, second);
        let repo = root.0.join("clone");
        let origin_arg = origin.display().to_string();
        git(&root.0, &["clone", "-q", &origin_arg, "clone"]);
        assert_eq!(fetch_exact(&repo, 173, &first).unwrap(), first);
        assert_ne!(fetch_exact(&repo, 173, &first).unwrap(), second);
        assert!(fetch_exact(&repo, 173, "abc1234").is_err());
        assert!(fetch_exact(&repo, 173, &"b".repeat(40)).is_err());
    }

    fn git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "ax-dev")
            .env("GIT_AUTHOR_EMAIL", "ax-dev@localhost")
            .env("GIT_COMMITTER_NAME", "ax-dev")
            .env("GIT_COMMITTER_EMAIL", "ax-dev@localhost")
            .status()
            .unwrap();
        assert!(status.success(), "{args:?} in {}", dir.display());
    }

    fn rev(dir: &Path) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    #[test]
    fn the_worker_lock_is_exclusive_and_a_stale_one_is_reclaimed() {
        let root = temp("lock");
        let cache = &root.0;
        assert!(claim_worker(cache).unwrap());
        assert!(!claim_worker(cache).unwrap());
        release_worker(cache);
        std::fs::write(cache.join("rebuilding"), "4294967294\n").unwrap();
        assert!(claim_worker(cache).unwrap(), "a dead pid is stale");
        release_worker(cache);
        std::fs::write(
            cache.join("rebuilding"),
            format!("{}\n", std::process::id()),
        )
        .unwrap();
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(cache.join("rebuilding"))
            .unwrap();
        file.set_modified(
            std::time::SystemTime::now()
                .checked_sub(Duration::from_secs(3 * 3600))
                .unwrap(),
        )
        .unwrap();
        drop(file);
        assert!(
            claim_worker(cache).unwrap(),
            "a lock older than two hours is stale"
        );
    }
}
