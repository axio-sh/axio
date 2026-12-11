//! Get a dev binary: a checked download when the dev prerelease is still
//! main's head, otherwise `cargo build --release --locked -p axio` in this
//! cache's clone.
//! The binary is always named `axio`, so axio does not read it as an
//! `axio-<profile>` command.
//!
//! A pull request is built at the commit in its pin, never at whatever the
//! branch points at when the build happens. The cache key is that full SHA.

use crate::check::{self, short_sha};
use crate::download::{self, Kind, Method};
use crate::git;
use crate::github;
use crate::hash;
use crate::merge::{self, MergeError};
use crate::paths;
use crate::picker;
use crate::state::{self, Build, Pin, State};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const TRUSTED_URL: &str = "https://github.com/axio-sh/axio.git";
const TRUSTED_URL_ALT: &str = "https://github.com/axio-sh/axio";
const STALE_AFTER: Duration = Duration::from_secs(2 * 3600);

#[derive(Debug, Serialize, Deserialize)]
pub struct Job {
    pub pulls: Vec<Pin>,
    #[serde(default)]
    pub generation: u64,
    #[serde(default)]
    pub fallback: bool,
}

/// Waits for the build lock, then builds or downloads `pulls`. A pull
/// request whose artifact fails a check is handled like a fork: refused
/// unless `allow_fork`, and with it compiled here.
pub fn provide(cache: &Path, pulls: &[Pin], allow_fork: bool) -> Result<Build, String> {
    let _ = paths::prepare_cache(cache)?;
    let lock = lock_builds(cache)?;
    provide_locked(cache, pulls, allow_fork, &lock)
}

/// [`provide`] for a caller that already holds the build lock.
pub fn provide_locked(
    cache: &Path,
    pulls: &[Pin],
    allow_fork: bool,
    lock: &BuildLock,
) -> Result<Build, String> {
    let _ = paths::prepare_cache(cache)?;
    match obtain(cache, pulls, allow_fork, lock)? {
        Some(built) => Ok(built),
        None => build_local(cache, pulls, lock),
    }
}

/// A downloaded build, or `None` when this source has to be compiled.
/// A quarantined file is an error: axd does not run it and does not strip it.
fn obtain(
    cache: &Path,
    pulls: &[Pin],
    allow_fork: bool,
    lock: &BuildLock,
) -> Result<Option<Build>, String> {
    let kind = download::kind(pulls);
    // Only a single pull request from axio-sh/axio can come from gh; the
    // others never ask it.
    let gh = if matches!(kind, Kind::Pull) {
        download::gh_auth()
    } else {
        download::Gh::Absent
    };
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
            let choice = check::main_choice(
                &github::api_base(),
                &release.version,
                release.commit.as_deref(),
                timeout,
            );
            if let Some((sha, line)) = local_main(&choice) {
                eprintln!("{line}");
                return build_pinned_main(cache, &sha, lock).map(Some);
            }
            let name = asset.unwrap_or("");
            let id = release_id(&release.version)?;
            paths::managed(cache, "bin", &id)?;
            let dest = paths::binary(cache, &id);
            match download::install_release(&release, name, &dest, timeout) {
                Ok(digest) => Ok(Some(Build {
                    id,
                    sha: release.version.clone(),
                    label: "main".into(),
                    built: check::format_utc(check::now()),
                    pulls: vec![],
                    dev_version: Some(release.version),
                    run_id: None,
                    commit: release.commit.clone(),
                    digest: Some(digest),
                })),
                Err(e) if download::stops(&e) => Err(e),
                Err(e) => {
                    let _ = std::fs::remove_file(&dest);
                    eprintln!("axd: {e}; building locally");
                    Ok(None)
                }
            }
        }
        Method::DownloadArtifact => {
            let Some(name) = asset else {
                return Ok(None);
            };
            let pin = &pulls[0];
            let Some(commit) = download::same_repo_commit(pin) else {
                return Ok(None);
            };
            let parent = cache.join("downloads");
            match download::download_pr_artifact(&parent, &commit, name) {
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
                        Ok(digest) => {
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
                                    head_repo: pin.head_repo.clone(),
                                }],
                                dev_version: None,
                                run_id: Some(artifact.run_id),
                                commit: Some(artifact.commit),
                                digest: Some(digest),
                            }))
                        }
                        Err(e) if download::stops(&e) => Err(e),
                        Err(e) => {
                            if let Some(dir) = artifact.path.parent() {
                                let _ = std::fs::remove_dir_all(dir);
                            }
                            let _ = std::fs::remove_file(&dest);
                            eprintln!("axd: {e}; building locally");
                            Ok(None)
                        }
                    }
                }
                Err(download::NoArtifact::Refused(why)) => {
                    eprintln!("axd: {}", picker::unverified(pin.number, &why, allow_fork)?);
                    Ok(None)
                }
                Err(download::NoArtifact::Missing(e)) if download::stops(&e) => Err(e),
                Err(download::NoArtifact::Missing(_)) => Ok(None),
            }
        }
    }
}

/// The full SHA to compile, and the sentence that says why, when main has
/// moved past the dev prerelease. A matching release, or a check that could
/// not reach main, still downloads.
fn local_main(choice: &check::MainChoice) -> Option<(String, String)> {
    match choice {
        check::MainChoice::Local { sha, line } => Some((sha.clone(), line.clone())),
        check::MainChoice::Release | check::MainChoice::Unchecked { .. } => None,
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

fn build_local(cache: &Path, pulls: &[Pin], lock: &BuildLock) -> Result<Build, String> {
    ensure_tool("git")?;
    ensure_tool("cargo")?;
    let repo = ensure_repo(cache)?;
    let numbers: Vec<u64> = pulls.iter().map(|p| p.number).collect();
    let label = picker::label(&numbers);
    let (sha, pins, tree) = if pulls.is_empty() {
        let sha = commit_id(&git::ok(&repo, &["rev-parse", "origin/main"])?)?;
        let tree = stage(cache, &repo, &sha, lock)?;
        (sha, vec![], tree)
    } else if pulls.len() == 1 {
        let sha = fetch_exact(&repo, pulls[0].number, &pulls[0].sha)?;
        let tree = stage(cache, &repo, &sha, lock)?;
        (
            sha.clone(),
            vec![Pin {
                number: pulls[0].number,
                sha,
                head_repo: pulls[0].head_repo.clone(),
            }],
            tree,
        )
    } else {
        let base = commit_id(&git::ok(&repo, &["rev-parse", "origin/main"])?)?;
        let tree = stage(cache, &repo, &base, lock)?;
        let mut pins = Vec::new();
        let mut specs: Vec<(u64, String)> = Vec::new();
        for pin in pulls {
            let sha = fetch_exact(&repo, pin.number, &pin.sha)?;
            pins.push(Pin {
                number: pin.number,
                sha: sha.clone(),
                head_repo: pin.head_repo.clone(),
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
    finish_build(cache, &repo, &sha, &label, pins, tree, lock)
}

fn finish_build(
    cache: &Path,
    repo: &Path,
    sha: &str,
    label: &str,
    pins: Vec<Pin>,
    tree: PathBuf,
    _lock: &BuildLock,
) -> Result<Build, String> {
    let id = commit_id(sha)?;
    paths::managed(cache, "bin", &id)?;
    let dest = paths::binary(cache, &id);
    let digest = match reusable_digest(cache, &dest, &id)? {
        Some(digest) => digest,
        None => {
            remove_installed(&dest)?;
            cargo(repo, &tree, sha, label)?;
            let from = tree
                .join("target")
                .join("release")
                .join(paths::axio_bin_name());
            copy_binary(&from, &dest)?
        }
    };
    Ok(Build {
        id,
        sha: sha.to_string(),
        label: label.to_string(),
        built: check::format_utc(check::now()),
        pulls: pins,
        dev_version: None,
        run_id: None,
        commit: None,
        digest: Some(digest),
    })
}

/// Compile one already-chosen commit of main. The cache key is that full SHA.
fn build_pinned_main(cache: &Path, sha: &str, lock: &BuildLock) -> Result<Build, String> {
    ensure_tool("git")?;
    ensure_tool("cargo")?;
    let repo = ensure_repo(cache)?;
    let sha = fetch_pinned(&repo, sha)?;
    let tree = stage(cache, &repo, &sha, lock)?;
    finish_build(cache, &repo, &sha, "main", Vec::new(), tree, lock)
}

/// Fetches main from the trusted URL into the cache's clone. Returns the
/// clone and the commit its `refs/remotes/origin/main` now names.
pub fn fetch_main(cache: &Path, _lock: &BuildLock) -> Result<(PathBuf, String), String> {
    ensure_tool("git")?;
    let repo = ensure_repo(cache)?;
    let sha = main_ref(&repo)?;
    Ok((repo, sha))
}

fn main_ref(repo: &Path) -> Result<String, String> {
    commit_id(&git::ok(
        repo,
        &["rev-parse", "--verify", "refs/remotes/origin/main^{commit}"],
    )?)
}

/// Compiles axd itself at the commit the clone's `origin/main` names,
/// the way axio is compiled. It takes no commit from its caller, so nothing
/// an API says can choose what is built. Returns that commit and the binary
/// inside its tree.
pub fn build_axd(cache: &Path, repo: &Path, lock: &BuildLock) -> Result<(String, PathBuf), String> {
    ensure_tool("cargo")?;
    let sha = main_ref(repo)?;
    let tree = stage(cache, repo, &sha, lock)?;
    eprintln!("axd: building axd at {}", short_sha(&sha));
    let status = Command::new("cargo")
        .current_dir(&tree)
        .args(["build", "--release", "--locked", "-p", "axio-dev"])
        .env("CARGO_TARGET_DIR", tree.join("target"))
        .env("AX_DEV_COMMIT", &sha)
        .status()
        .map_err(|e| format!("cargo: {e}"))?;
    if !status.success() {
        return Err("the axd build failed".into());
    }
    let bin = tree
        .join("target")
        .join("release")
        .join(format!("axd{}", std::env::consts::EXE_SUFFIX));
    Ok((sha, bin))
}

/// A file already on disk is reused only when state recorded its digest and
/// the bytes still match. A build from before checksums were stored, or a
/// file that no longer matches, is rebuilt from the compiler output.
fn reusable_digest(cache: &Path, dest: &Path, id: &str) -> Result<Option<String>, String> {
    let meta = match std::fs::symlink_metadata(dest) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", dest.display())),
    };
    if paths::metadata_is_link(&meta) || !meta.is_file() {
        return Ok(None);
    }
    let Some(digest) = recorded_digest(cache, id) else {
        return Ok(None);
    };
    let bytes = std::fs::read(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    if hash::hex(&bytes).eq_ignore_ascii_case(&digest) {
        Ok(Some(digest))
    } else {
        Ok(None)
    }
}

fn recorded_digest(cache: &Path, id: &str) -> Option<String> {
    let state = state::load(cache);
    state
        .builds
        .iter()
        .chain(state.pending.iter())
        .find(|build| build.id == id)
        .and_then(|build| build.digest.clone())
        .filter(|digest| !digest.is_empty())
}

fn remove_installed(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", path.display())),
        Ok(meta) if paths::metadata_is_link(&meta) || meta.is_file() => {
            std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))
        }
        Ok(_) => Err(format!(
            "refusing to replace {}: it is not a file",
            path.display()
        )),
    }
}

fn ensure_tool(name: &str) -> Result<(), String> {
    Command::new(name)
        .arg("--version")
        .output()
        .map_err(|_| format!("{name} is not on PATH"))?;
    Ok(())
}

fn origin_is_trusted(url: &str) -> bool {
    let url = url.trim();
    url == TRUSTED_URL || url == TRUSTED_URL_ALT
}

#[derive(Debug)]
enum SrcPlan {
    Fetch,
    Clone,
    Replace,
}

/// Decides what to do with `cache/src` before any fetch. A symlink is refused
/// and left in place. A repository whose `remote.origin.url` is not the
/// trusted axio URL is replaced.
fn plan_src(repo: &Path) -> Result<SrcPlan, String> {
    match std::fs::symlink_metadata(repo) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(SrcPlan::Clone),
        Err(e) => return Err(format!("{}: {e}", repo.display())),
        Ok(meta) if paths::metadata_is_link(&meta) => {
            return Err(format!(
                "refusing to use {}: it is a symlink",
                repo.display()
            ));
        }
        Ok(meta) if !meta.is_dir() => {
            return Err(format!(
                "refusing to use {}: it is not a directory",
                repo.display()
            ));
        }
        Ok(_) => {}
    }
    let git_dir = repo.join(".git");
    match std::fs::symlink_metadata(&git_dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(SrcPlan::Replace),
        Err(e) => return Err(format!("{}: {e}", git_dir.display())),
        Ok(meta) if paths::metadata_is_link(&meta) || !meta.is_dir() => {
            // A `.git` file or symlink would make git use another directory.
            return Ok(SrcPlan::Replace);
        }
        Ok(_) => {}
    }
    let url = match git::ok(repo, &["config", "--get", "remote.origin.url"]) {
        Ok(url) => url,
        Err(_) => return Ok(SrcPlan::Replace),
    };
    if origin_is_trusted(&url) {
        Ok(SrcPlan::Fetch)
    } else {
        Ok(SrcPlan::Replace)
    }
}

fn delete_src(repo: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(repo) {
        Ok(meta) if paths::metadata_is_link(&meta) => Err(format!(
            "refusing to use {}: it is a symlink",
            repo.display()
        )),
        Ok(meta) if !meta.is_dir() => Err(format!(
            "refusing to remove {}: it is not a directory",
            repo.display()
        )),
        Ok(_) => std::fs::remove_dir_all(repo).map_err(|e| format!("{}: {e}", repo.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", repo.display())),
    }
}

fn clone_trusted(repo: &Path) -> Result<(), String> {
    let parent = repo.parent().ok_or("the cache has no parent directory")?;
    if std::fs::symlink_metadata(parent).is_ok_and(|meta| paths::metadata_is_link(&meta)) {
        return Err(format!(
            "refusing to use {}: it is a symlink",
            parent.display()
        ));
    }
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let dest = repo.display().to_string();
    git::ok(
        parent,
        &["clone", "-q", "--origin", "origin", TRUSTED_URL, &dest],
    )?;
    Ok(())
}

fn prepare_for_fetch(repo: &Path) -> Result<(), String> {
    match plan_src(repo)? {
        SrcPlan::Fetch => Ok(()),
        SrcPlan::Clone => Err(format!(
            "refusing to fetch {}: the dev source is missing",
            repo.display()
        )),
        SrcPlan::Replace => {
            delete_src(repo)?;
            clone_trusted(repo)?;
            Ok(())
        }
    }
}

fn fetch_args(spec: &str) -> Vec<String> {
    vec!["fetch".into(), "-q".into(), TRUSTED_URL.into(), spec.into()]
}

fn run_fetch(repo: &Path, spec: &str) -> Result<std::process::Output, String> {
    let args = fetch_args(spec);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    git::run(repo, &refs)
}

/// Checks the clone, then fetches `spec` from the constant trusted URL.
/// A failed fetch is returned; the caller decides whether it is fatal.
fn fetch_from_trusted(repo: &Path, spec: &str) -> Result<std::process::Output, String> {
    prepare_for_fetch(repo)?;
    run_fetch(repo, spec)
}

fn ensure_repo(cache: &Path) -> Result<PathBuf, String> {
    let repo = paths::repo_dir(cache);
    match plan_src(&repo)? {
        SrcPlan::Fetch => {
            let out = fetch_from_trusted(&repo, "+refs/heads/main:refs/remotes/origin/main")?;
            if !out.status.success() {
                return Err(format!(
                    "git fetch: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
            Ok(repo)
        }
        SrcPlan::Clone => {
            clone_trusted(&repo)?;
            Ok(repo)
        }
        SrcPlan::Replace => {
            delete_src(&repo)?;
            clone_trusted(&repo)?;
            Ok(repo)
        }
    }
}

/// The approved commit, not the branch's current head. A short id is refused
/// so a later push cannot become the build.
pub fn fetch_exact(repo: &Path, number: u64, sha: &str) -> Result<String, String> {
    let want = github::full_sha(sha).ok_or_else(|| {
        format!("pull request #{number} is not pinned to a full commit; run axd --update")
    })?;
    // The fetch itself may fail offline. A wrong origin or a symlinked
    // source is an error either way, and is not ignored.
    prepare_for_fetch(repo)?;
    let _ = run_fetch(repo, &want);
    let spec = format!("pull/{number}/head");
    prepare_for_fetch(repo)?;
    let _ = run_fetch(repo, &spec);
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

/// The commit `sha` from the trusted axio URL, not whatever main points at
/// after the fetch. A short id is refused.
fn fetch_pinned(repo: &Path, sha: &str) -> Result<String, String> {
    let want =
        github::full_sha(sha).ok_or_else(|| "refusing to cache a short commit id".to_string())?;
    prepare_for_fetch(repo)?;
    let _ = run_fetch(repo, &want);
    let got = match git::ok(
        repo,
        &["rev-parse", "--verify", &format!("{want}^{{commit}}")],
    ) {
        Ok(got) => got,
        Err(err) => {
            return Err(format!(
                "refusing to build {want}; that commit is not available ({err})"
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

/// Checks `sha` out in its own tree. The lock is what keeps
/// [`sweep_trees`] from removing that tree while it is being built.
fn stage(cache: &Path, repo: &Path, sha: &str, _lock: &BuildLock) -> Result<PathBuf, String> {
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

/// The `AXIO_DEV` stamp for a local build: the string
/// `scripts/dev-version.sh` prints for the same commit, so `axio --version`
/// reads the same whichever way the build was made. One pull request takes
/// the script's `--pr` form with the tree's own version. Any other build,
/// including several pull requests combined, takes the main form for its
/// commit: the next patch version after the last release tag, `-dev` and
/// the commits since that tag, then the short sha. When that cannot be
/// computed, one line says why and the stamp is the tree's version with
/// `-dev+<sha>`, as before.
fn dev_stamp(repo: &Path, cargo_toml: &str, sha: &str, label: &str) -> String {
    let version = tree_version(cargo_toml);
    match dev_version(repo, &version, sha, label) {
        Ok(stamp) => stamp,
        Err(why) => {
            let stamp = format!("{version}-dev+{}", short_sha(sha));
            eprintln!("axd: {why}; stamping it {stamp}");
            stamp
        }
    }
}

/// The workspace version of the tree's `Cargo.toml`, or `0.0.0` without one.
fn tree_version(cargo_toml: &str) -> String {
    cargo_toml
        .split("[workspace.package]")
        .nth(1)
        .and_then(|section| {
            section.lines().find_map(|line| {
                let value = line.trim().strip_prefix("version")?.trim_start();
                let value = value.strip_prefix('=')?.trim();
                Some(value.trim_matches('"').to_string())
            })
        })
        .unwrap_or_else(|| "0.0.0".into())
}

fn pr_number(label: &str) -> Option<u64> {
    label
        .strip_prefix('#')
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .and_then(|n| n.parse().ok())
}

/// The stamp, or why it cannot follow the script: no release tag is in the
/// clone, or the clone is shallow and so lacks the history the count needs.
fn dev_version(repo: &Path, version: &str, sha: &str, label: &str) -> Result<String, String> {
    let short = short_sha(sha);
    if let Some(number) = pr_number(label) {
        let base = version.split('+').next().unwrap_or(version);
        return Ok(format!("{base}-pr.{number}+{short}"));
    }
    if git::ok(repo, &["rev-parse", "--is-shallow-repository"]).is_ok_and(|answer| answer == "true")
    {
        return Err("the cached clone is shallow and has no release history".into());
    }
    let last = git::ok(
        repo,
        &[
            "describe",
            "--first-parent",
            "--tags",
            "--abbrev=0",
            "--match",
            "v[0-9]*.[0-9]*.[0-9]*",
            "--exclude",
            "v*[!0-9.]*",
            sha,
        ],
    )
    .map_err(|_| "no release tag v<major>.<minor>.<patch> is in the cached clone".to_string())?;
    // At a release, Cargo.toml still has the released version; the
    // development version is the next patch.
    let mut base = version.to_string();
    if git::ok(
        repo,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/tags/v{version}"),
        ],
    )
    .is_ok()
    {
        base = next_patch(version)?;
    }
    let count = git::ok(repo, &["rev-list", "--count", &format!("{last}..{sha}")])?;
    Ok(format!("{base}-dev.{count}+{short}"))
}

fn next_patch(version: &str) -> Result<String, String> {
    let base = version.split(['-', '+']).next().unwrap_or(version);
    let (minor, patch) = base
        .rsplit_once('.')
        .ok_or_else(|| format!("Cargo.toml version {version} is not semantic"))?;
    let patch: u64 = patch
        .parse()
        .map_err(|_| format!("Cargo.toml version {version} is not semantic"))?;
    Ok(format!("{minor}.{}", patch + 1))
}

fn cargo(repo: &Path, tree: &Path, sha: &str, label: &str) -> Result<(), String> {
    let built = check::format_utc(check::now());
    eprintln!("axd: building {label} at {}", short_sha(sha));
    let manifest = std::fs::read_to_string(tree.join("Cargo.toml")).unwrap_or_default();
    let status = Command::new("cargo")
        .current_dir(tree)
        .args(["build", "--release", "--locked", "-p", "axio"])
        .env("CARGO_TARGET_DIR", tree.join("target"))
        .env("AXIO_DEV", dev_stamp(repo, &manifest, sha, label))
        .env("AXIO_DEV_FROM", label)
        .env("AXIO_DEV_BUILT", &built)
        .status()
        .map_err(|e| format!("cargo: {e}"))?;
    if !status.success() {
        return Err("the build failed".into());
    }
    Ok(())
}

fn copy_binary(from: &Path, to: &Path) -> Result<String, String> {
    download::copy_artifact(from, to)
}

/// Deletes a build's tree and binary. A bad id or a symlink anywhere inside
/// the cache is an error, and nothing outside the cache is removed.
/// The link check runs again immediately before each delete. The lock keeps
/// a build of the same commit from staging that tree meanwhile.
pub fn discard(cache: &Path, id: &str, lock: &BuildLock) -> Result<(), String> {
    remove_tree(cache, id, lock)?;
    let bin = paths::managed(cache, "bin", id)?;
    if std::fs::symlink_metadata(&bin).is_ok() {
        paths::recheck(cache, &bin)?;
        remove_dir(&bin)?;
    }
    Ok(())
}

/// Removes one build's tree: `git worktree remove --force`, then whatever
/// is left, each step behind the link checks of `paths`.
fn remove_tree(cache: &Path, id: &str, _lock: &BuildLock) -> Result<(), String> {
    let tree = paths::managed(cache, "trees", id)?;
    if std::fs::symlink_metadata(&tree).is_ok() {
        paths::recheck(cache, &tree)?;
        let shown = tree.display().to_string();
        let _ = git::run(
            &paths::repo_dir(cache),
            &["worktree", "remove", "--force", &shown],
        );
        paths::recheck(cache, &tree)?;
        remove_dir(&tree)?;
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

/// The builds whose trees are kept: the one that runs, the two newest in
/// state (normally the running one and the one before it, the rollback),
/// and a pending build's.
fn kept_trees(state: &State) -> Vec<String> {
    state
        .current
        .iter()
        .chain(state.builds.iter().take(2).map(|b| &b.id))
        .chain(state.pending.iter().map(|b| &b.id))
        .cloned()
        .collect()
}

/// After a build is installed, removes every tree in the cache but those of
/// [`kept_trees`]. A tree holds a full cargo target folder and a binary does
/// not, so `state::remember` keeps three binaries and only two trees stay.
/// A tree no build in state owns, such as one left by a build that failed,
/// is removed too. Every build, in the foreground or the background, holds
/// the build lock and may be staging a tree that is not in state yet, so
/// nothing is removed then; the sweep takes that lock itself so no build
/// starts inside it. Returns the ids removed.
pub fn sweep_trees(cache: &Path) -> Result<Vec<String>, String> {
    let Some(lock) = try_lock(cache)? else {
        return Ok(Vec::new());
    };
    sweep_trees_locked(cache, &lock)
}

/// [`sweep_trees`] for a caller that already holds the build lock.
pub fn sweep_trees_locked(cache: &Path, lock: &BuildLock) -> Result<Vec<String>, String> {
    let keep = kept_trees(&state::load(cache));
    let trees = paths::absolute_dir(cache.to_path_buf()).join("trees");
    let entries = match std::fs::read_dir(&trees) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", trees.display())),
    };
    let mut removed = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", trees.display()))?;
        let id = entry.file_name().to_string_lossy().into_owned();
        // Something that is not a build id is not a build tree; it stays.
        if !paths::valid_id(&id) || keep.contains(&id) {
            continue;
        }
        remove_tree(cache, &id, lock)?;
        removed.push(id);
    }
    Ok(removed)
}

/// Takes the build lock, gets a build from `get`, records it as the
/// running build, deletes the builds that pushed out and sweeps old trees,
/// all under that one lock: no other build can stage a tree between the
/// build and the deletes. A tree that cannot be swept is reported, not
/// fatal: the build itself is ready.
pub fn build_and_install(
    cache: &Path,
    get: impl FnOnce(&BuildLock) -> Result<Build, String>,
) -> Result<Build, String> {
    let lock = lock_builds(cache)?;
    let built = get(&lock)?;
    let dropped = state::edit(cache, |state| {
        state.generation = state.generation.saturating_add(1);
        let dropped = install(state, built.clone());
        state.fallback = None;
        dropped
    })?;
    for old in dropped {
        discard(cache, &old.id, &lock)?;
    }
    if let Err(err) = sweep_trees_locked(cache, &lock) {
        eprintln!("axd: {err}");
    }
    Ok(built)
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
    let tmp = paths::unique_temp(cache, "job");
    let written = (|| -> Result<(), String> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
        file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        paths::replace_file(&tmp, &cache.join("job.json"))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

fn read_job(cache: &Path) -> Result<Job, String> {
    let text = std::fs::read_to_string(cache.join("job.json")).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn lock_path(cache: &Path) -> PathBuf {
    cache.join("rebuilding")
}

/// `true` when this process created the lock. A live process, recorded by
/// pid, keeps it however long its build takes; a dead pid, or a lock older
/// than two hours that names no pid, can be taken over.
///
/// Reclaim renames the stale lock to a unique name and then `create_new`s
/// the lock path. Only the rename that succeeds may go on to create it.
pub fn claim_worker(cache: &Path) -> Result<bool, String> {
    std::fs::create_dir_all(cache).map_err(|e| e.to_string())?;
    let path = lock_path(cache);
    if try_create(&path).is_ok() {
        return Ok(true);
    }
    if !stale_lock(&path) {
        return Ok(false);
    }
    reclaim_stale(&path)
}

fn reclaim_stale(path: &Path) -> Result<bool, String> {
    let Some(dir) = path.parent() else {
        return Err("the worker lock has no directory".into());
    };
    let junk = paths::unique_temp(dir, "stale");
    if std::fs::rename(path, &junk).is_err() {
        return Ok(try_create(path).is_ok());
    }
    if !stale_lock(&junk) {
        if std::fs::rename(&junk, path).is_err() {
            let _ = std::fs::remove_file(&junk);
        }
        return Ok(false);
    }
    let _ = std::fs::remove_file(&junk);
    Ok(try_create(path).is_ok())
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
    // Age alone never frees a lock a live process holds: a cold build of a
    // pull request with a slow machine can take hours, and its tree would
    // be swept from under it. A reused pid keeps the lock until that
    // process exits; the waiting message names the file to delete.
    match pid {
        Some(pid) => liveness(pid) == Liveness::Dead,
        None => old,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Liveness {
    Alive,
    Dead,
    Unknown,
}

/// Whether the process that wrote a lock still runs. Only `Dead` frees it.
fn liveness(pid: u32) -> Liveness {
    if pid == 0 {
        return Liveness::Dead;
    }
    #[cfg(unix)]
    {
        match Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
        {
            Ok(status) if status.success() => Liveness::Alive,
            Ok(_) => Liveness::Dead,
            Err(_) => Liveness::Unknown,
        }
    }
    #[cfg(not(unix))]
    {
        // The whole list, not a filtered one: an empty filtered answer is a
        // localized sentence, not proof that the process is gone.
        match Command::new("tasklist")
            .args(["/FO", "CSV", "/NH"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .output()
        {
            Ok(out) => tasklist_liveness(
                out.status.success(),
                &String::from_utf8_lossy(&out.stdout),
                pid,
                std::process::id(),
            ),
            Err(_) => Liveness::Unknown,
        }
    }
}

/// Reads `tasklist /FO CSV /NH`. `Dead` needs a successful run whose every
/// line parses as a quoted CSV row with a numeric pid, whose rows include
/// this process (`me`), and none of which is `pid`. Anything less is
/// `Unknown`, so a lock is never taken from a process that may be running.
#[cfg_attr(unix, allow(dead_code))]
fn tasklist_liveness(ok: bool, out: &str, pid: u32, me: u32) -> Liveness {
    if !ok {
        return Liveness::Unknown;
    }
    let mut pids = Vec::new();
    for line in out.lines().filter(|line| !line.trim().is_empty()) {
        let Some(fields) = csv_fields(line.trim_end()) else {
            return Liveness::Unknown;
        };
        let Some(found) = fields.get(1).and_then(|field| field.parse::<u32>().ok()) else {
            return Liveness::Unknown;
        };
        pids.push(found);
    }
    if !pids.contains(&me) {
        Liveness::Unknown
    } else if pids.contains(&pid) {
        Liveness::Alive
    } else {
        Liveness::Dead
    }
}

/// The fields of one CSV line, quotes removed and `""` read as `"`; `None`
/// for a line that is not quoted CSV.
#[cfg_attr(unix, allow(dead_code))]
fn csv_fields(line: &str) -> Option<Vec<String>> {
    let mut fields = Vec::new();
    let mut chars = line.chars().peekable();
    loop {
        if chars.next()? != '"' {
            return None;
        }
        let mut field = String::new();
        loop {
            match chars.next()? {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => break,
                c => field.push(c),
            }
        }
        fields.push(field);
        match chars.next() {
            None => return Some(fields),
            Some(',') => {}
            Some(_) => return None,
        }
    }
}

pub fn note_worker(cache: &Path, pid: u32) -> Result<(), String> {
    let path = lock_path(cache);
    if std::fs::symlink_metadata(&path).is_ok_and(|meta| paths::metadata_is_link(&meta)) {
        return Err(format!(
            "refusing to update {}: it is a symlink",
            path.display()
        ));
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    writeln!(file, "{pid}").map_err(|e| format!("{}: {e}", path.display()))
}

pub fn release_worker(cache: &Path) {
    let _ = std::fs::remove_file(lock_path(cache));
}

/// The build lock, held while a tree is staged, built or swept. Only this
/// module makes one, so a function that takes `&BuildLock` cannot be called
/// without it. Dropping it removes the lock file when it still names this
/// process.
pub struct BuildLock {
    cache: PathBuf,
    release: bool,
}

/// The lock, or `None` when another live process holds it.
pub fn try_lock(cache: &Path) -> Result<Option<BuildLock>, String> {
    if !claim_worker(cache)? {
        return Ok(None);
    }
    Ok(Some(BuildLock {
        cache: cache.to_path_buf(),
        release: true,
    }))
}

/// Waits until no other build holds the lock, then takes it. A build in the
/// background finishes first; Ctrl-C stops waiting.
pub fn lock_builds(cache: &Path) -> Result<BuildLock, String> {
    let mut said = false;
    loop {
        if let Some(lock) = try_lock(cache)? {
            return Ok(lock);
        }
        if !said {
            let path = lock_path(cache);
            let holder = std::fs::read_to_string(&path).unwrap_or_default();
            eprintln!(
                "axd: waiting for another build (process {}) to finish; if none is running, delete {}",
                holder.trim(),
                path.display()
            );
            said = true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

impl Drop for BuildLock {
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

fn open_log(path: &Path) -> Result<std::fs::File, String> {
    if std::fs::symlink_metadata(path).is_ok_and(|meta| paths::metadata_is_link(&meta)) {
        return Err(format!(
            "refusing to write {}: it is a symlink",
            path.display()
        ));
    }
    match std::fs::OpenOptions::new()
        .create_new(true)
        .append(true)
        .open(path)
    {
        Ok(file) => Ok(file),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .map_err(|err| format!("{}: {err}", path.display())),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

pub fn spawn_rebuild(
    cache: &Path,
    pulls: &[Pin],
    generation: u64,
    fallback: bool,
) -> Result<(), String> {
    let Some(mut claimed) = try_lock(cache)? else {
        return Ok(());
    };
    write_job(cache, pulls, generation, fallback)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let log = open_log(&cache.join("rebuild.log"))?;
    let err = log.try_clone().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(exe);
    cmd.arg("--axd-rebuild")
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
    if let Some(warning) = paths::prepare_cache(&cache)? {
        eprintln!("axd: {warning}");
    }
    // The process that started this one took the lock and wrote this pid.
    let lock = BuildLock {
        cache: cache.clone(),
        release: true,
    };
    let job = read_job(&cache)?;
    note_worker(&cache, std::process::id())?;
    // Background jobs never carry --allow-fork.
    let built = provide_locked(&cache, &job.pulls, false, &lock)?;
    let published = state::edit(&cache, |state| {
        state::publish_pending(state, job.generation, built.clone(), job.fallback)
    })?;
    if !published {
        let _ = discard(&cache, &built.id, &lock);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOML: &str = "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"0.13.1\"\nedition = \"2024\"\n";

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp(name: &str) -> Temp {
        let root = std::env::temp_dir().join(format!(
            "axd-{name}-{}-{}",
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
        let lock = try_lock(&cache).unwrap().unwrap();
        let err = discard(&cache, "../../victim", &lock).unwrap_err();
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
        let lock = try_lock(&cache).unwrap().unwrap();
        let err = discard(&cache, "abcd", &lock).unwrap_err();
        assert!(err.contains("symlink"), "{err}");
        assert!(
            outside.join("abcd").join("secret").is_file(),
            "pruning followed a symlink out of the cache"
        );
    }

    #[cfg(unix)]
    #[test]
    fn pruning_refuses_a_symlinked_cache_root() {
        let root = temp("root-link");
        let real = root.0.join("real");
        std::fs::create_dir_all(real.join("bin").join("abcd")).unwrap();
        std::fs::write(real.join("bin").join("abcd").join("secret"), b"keep").unwrap();
        let cache = root.0.join("cache");
        std::os::unix::fs::symlink(&real, &cache).unwrap();
        // The lock lives elsewhere so taking it writes nothing through the link.
        let lock = try_lock(&root.0.join("lock")).unwrap().unwrap();
        let err = discard(&cache, "abcd", &lock).unwrap_err();
        assert!(err.contains("symlink"), "{err}");
        assert!(
            real.join("bin").join("abcd").join("secret").is_file(),
            "pruning followed a symlinked cache root"
        );
    }

    /// A cache with a clone and one tree per commit, as `stage` leaves them.
    fn planted(name: &str, commits: usize) -> (Temp, PathBuf, PathBuf, Vec<String>) {
        let root = temp(name);
        let cache = root.0.join("cache");
        let repo = cache.join("src");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "core.autocrlf", "false"]);
        let mut shas = Vec::new();
        for i in 0..commits {
            std::fs::write(repo.join(format!("f{i}")), b"x").unwrap();
            git(&repo, &["add", "-A"]);
            git(&repo, &["commit", "-q", "-m", "c"]);
            shas.push(rev(&repo));
        }
        let lock = try_lock(&cache).unwrap().unwrap();
        for sha in &shas {
            stage(&cache, &repo, sha, &lock).unwrap();
            let bin = paths::binary(&cache, sha);
            std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
            std::fs::write(&bin, b"axio").unwrap();
        }
        (root, cache, repo, shas)
    }

    fn saved(cache: &Path, current: Option<&str>, builds: &[&str], pending: Option<&str>) {
        state::edit(cache, |state| {
            let build = |id: &str| state::Build {
                id: id.into(),
                sha: id.into(),
                label: "main".into(),
                built: "t".into(),
                pulls: vec![],
                dev_version: None,
                run_id: None,
                commit: None,
                digest: None,
            };
            state.current = current.map(build).map(|b| b.id);
            state.builds = builds.iter().map(|id| build(id)).collect();
            state.pending = pending.map(build);
        })
        .unwrap();
    }

    fn worktrees(repo: &Path) -> String {
        git::ok(repo, &["worktree", "list", "--porcelain"]).unwrap()
    }

    #[test]
    fn only_the_running_previous_and_pending_trees_are_kept() {
        let (_root, cache, repo, s) = planted("sweep", 4);
        // Three binaries are kept, as `state::remember` does; the current
        // build is the newest, and a fourth build is pending.
        saved(&cache, Some(&s[0]), &[&s[0], &s[1], &s[2]], Some(&s[3]));
        std::fs::write(cache.join("trees").join(".DS_Store"), b"").unwrap();
        let removed = sweep_trees(&cache).unwrap();
        assert_eq!(removed, [s[2].clone()]);
        for kept in [&s[0], &s[1], &s[3]] {
            assert!(
                cache.join("trees").join(kept).is_dir(),
                "{kept} was removed"
            );
        }
        assert!(!cache.join("trees").join(&s[2]).exists());
        assert!(
            !worktrees(&repo).contains(&s[2]),
            "the removed tree is still a registered worktree"
        );
        for id in &s {
            assert!(
                paths::binary(&cache, id).is_file(),
                "bin {} was removed",
                id
            );
        }
        assert!(
            cache.join("trees").join(".DS_Store").is_file(),
            "a file that is not a build tree was touched"
        );

        // A tree no build in state owns, left by a build that failed,
        // goes as well.
        std::fs::write(repo.join("f9"), b"x").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "c"]);
        let orphan = rev(&repo);
        {
            let lock = try_lock(&cache).unwrap().unwrap();
            stage(&cache, &repo, &orphan, &lock).unwrap();
        }
        let removed = sweep_trees(&cache).unwrap();
        assert_eq!(removed, [orphan.as_str()]);
        assert!(!cache.join("trees").join(&orphan).exists());
        assert!(sweep_trees(&cache).unwrap().is_empty());
    }

    #[test]
    fn a_tree_another_build_stages_after_provide_returns_survives_the_install() {
        let (_root, cache, repo, s) = planted("install-race", 3);
        saved(&cache, Some(&s[0]), &[&s[0], &s[1], &s[2]], None);
        std::fs::write(repo.join("b"), b"b").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "b"]);
        let b = rev(&repo);
        let bin = paths::binary(&cache, &b);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, b"axio").unwrap();
        let built = Build {
            id: b.clone(),
            sha: b.clone(),
            label: "main".into(),
            built: "t".into(),
            pulls: vec![],
            dev_version: None,
            run_id: None,
            commit: None,
            digest: None,
        };
        // Installing B pushes s[2] out. Another build of s[2] starts the
        // moment this build stops providing, and stages its tree as soon as
        // it holds the lock.
        let mut other = None;
        build_and_install(&cache, |_lock| {
            let (cache, repo, evicted) = (cache.clone(), repo.clone(), s[2].clone());
            other = Some(std::thread::spawn(move || {
                loop {
                    // Claim the moment the lock file is gone.
                    if !lock_path(&cache).exists()
                        && let Some(lock) = try_lock(&cache).unwrap()
                    {
                        let seen = state::load(&cache).current;
                        stage(&cache, &repo, &evicted, &lock).unwrap();
                        return seen;
                    }
                    std::hint::spin_loop();
                }
            }));
            Ok(built)
        })
        .unwrap();
        let seen = other.unwrap().join().unwrap();
        assert_eq!(
            seen.as_deref(),
            Some(b.as_str()),
            "another build took the lock before the install finished"
        );
        let tree = cache.join("trees").join(&s[2]);
        assert!(
            tree.join("f2").is_file(),
            "the tree another build staged was deleted"
        );
    }

    #[test]
    fn a_rebuild_in_progress_keeps_every_tree() {
        let (_root, cache, _repo, s) = planted("sweep-running", 3);
        saved(&cache, Some(&s[0]), &[&s[0], &s[1], &s[2]], None);
        assert!(claim_worker(&cache).unwrap());
        assert!(sweep_trees(&cache).unwrap().is_empty());
        assert!(cache.join("trees").join(&s[2]).is_dir());
        assert!(
            claim_worker(&cache).is_ok_and(|claimed| !claimed),
            "a rebuild could start during the sweep's check"
        );
        release_worker(&cache);
        assert_eq!(sweep_trees(&cache).unwrap(), [s[2].clone()]);
        assert!(!cache.join("trees").join(&s[2]).exists());
    }

    #[cfg(unix)]
    #[test]
    fn sweeping_refuses_a_symlinked_tree_and_keeps_its_target() {
        let (root, cache, _repo, s) = planted("sweep-link", 3);
        saved(&cache, Some(&s[0]), &[&s[0], &s[1]], None);
        let outside = root.0.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret"), b"keep").unwrap();
        let tree = cache.join("trees").join(&s[2]);
        git::ok(
            _repo.as_path(),
            &["worktree", "remove", "--force", &tree.display().to_string()],
        )
        .unwrap();
        std::os::unix::fs::symlink(&outside, &tree).unwrap();
        let err = sweep_trees(&cache).unwrap_err();
        assert!(err.contains("symlink"), "{err}");
        assert!(outside.join("secret").is_file());
    }

    /// A workspace whose `axio-dev` package builds an `axd` that prints
    /// `marker`.
    fn tiny_axd(repo: &Path, marker: &str) {
        std::fs::write(
            repo.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/axio-dev\"]\nresolver = \"3\"\n",
        )
        .unwrap();
        let krate = repo.join("crates").join("axio-dev");
        std::fs::create_dir_all(krate.join("src")).unwrap();
        std::fs::write(
            krate.join("Cargo.toml"),
            "[package]\nname = \"axio-dev\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[[bin]]\nname = \"axd\"\npath = \"src/main.rs\"\n",
        )
        .unwrap();
        std::fs::write(
            krate.join("src").join("main.rs"),
            format!("fn main() {{ print!(\"{marker}\"); }}\n"),
        )
        .unwrap();
        let status = Command::new("cargo")
            .args(["generate-lockfile", "--offline"])
            .current_dir(repo)
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn self_update_builds_the_clones_main_and_nothing_else() {
        let root = temp("self-build");
        let cache = root.0.join("cache");
        let repo = cache.join("src");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "core.autocrlf", "false"]);
        tiny_axd(&repo, "main");
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "main"]);
        let main = rev(&repo);
        git(&repo, &["update-ref", "refs/remotes/origin/main", &main]);
        // A fork's commit is in the clone and checked out; it must not build.
        git(&repo, &["checkout", "-q", "-b", "fork"]);
        tiny_axd(&repo, "fork");
        git(&repo, &["commit", "-q", "-am", "fork"]);
        let lock = try_lock(&cache).unwrap().unwrap();
        let (sha, bin) = build_axd(&cache, &repo, &lock).unwrap();
        assert_eq!(sha, main);
        let out = Command::new(&bin).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "main");
        drop(lock);
        let _ = git::run(
            &repo,
            &["worktree", "remove", "--force", &tree_dir_of(&cache, &main)],
        );
    }

    fn tree_dir_of(cache: &Path, sha: &str) -> String {
        paths::tree_dir(cache, sha).display().to_string()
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
        // The approved commit is already in this clone. Point origin at the
        // trusted URL and fail the network fetch locally, so the pin is
        // checked without contacting GitHub.
        git(&repo, &["remote", "set-url", "origin", TRUSTED_URL]);
        git(&repo, &["config", "http.proxy", "http://127.0.0.1:9"]);
        assert_eq!(fetch_exact(&repo, 173, &first).unwrap(), first);
        assert_ne!(fetch_exact(&repo, 173, &first).unwrap(), second);
        assert!(fetch_exact(&repo, 173, "abc1234").is_err());
        assert!(fetch_exact(&repo, 173, &"b".repeat(40)).is_err());
        assert_eq!(fetch_pinned(&repo, &first).unwrap(), first);
        assert_ne!(fetch_pinned(&repo, &first).unwrap(), second);
        assert!(fetch_pinned(&repo, "abc1234").is_err());
        assert!(fetch_pinned(&repo, &"c".repeat(40)).is_err());
    }

    #[test]
    fn a_main_that_moved_is_compiled_instead_of_downloaded() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(
            local_main(&check::MainChoice::Local {
                sha: sha.into(),
                line: "axd: main is 5 commits ahead".into(),
            })
            .as_ref()
            .map(|(sha, _)| sha.as_str()),
            Some(sha)
        );
        assert!(local_main(&check::MainChoice::Release).is_none());
        assert!(
            local_main(&check::MainChoice::Unchecked {
                line: "axd: could not check".into(),
            })
            .is_none()
        );
    }

    /// A repository shaped like axio's: release tags, commits after them,
    /// a dev prerelease tag that is not a release, and a pull request branch.
    /// Every commit carries `TOML` as `Cargo.toml`.
    ///
    /// ```text
    /// A──B──C──D──E (main)
    ///    ^v0.13.0  ^v0.13.1, v0.13.1-dev.9    \--F (pr)
    /// ```
    fn released(name: &str) -> (Temp, PathBuf, PathBuf, [String; 6]) {
        let root = temp(name);
        let repo = root.0.join("cache").join("src");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "core.autocrlf", "false"]);
        std::fs::write(repo.join("Cargo.toml"), TOML).unwrap();
        let mut shas = Vec::new();
        for name in ["A", "B", "C", "D", "E"] {
            std::fs::write(repo.join(name), name.as_bytes()).unwrap();
            git(&repo, &["add", "-A"]);
            git(&repo, &["commit", "-q", "-m", name]);
            match name {
                "B" => git(&repo, &["tag", "-a", "-m", "v0.13.0", "v0.13.0"]),
                "C" => {
                    git(&repo, &["tag", "-a", "-m", "v0.13.1", "v0.13.1"]);
                    git(&repo, &["tag", "-a", "-m", "x", "v0.13.1-dev.9"]);
                }
                _ => {}
            }
            shas.push(rev(&repo));
        }
        git(&repo, &["checkout", "-q", "-b", "pr"]);
        std::fs::write(repo.join("F"), b"F").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "F"]);
        shas.push(rev(&repo));
        git(&repo, &["checkout", "-q", "main"]);
        let s: [String; 6] = std::array::from_fn(|i| shas[i].clone());
        let cache = root.0.join("cache");
        (root, repo, cache, s)
    }

    fn sha7(sha: &str) -> String {
        sha[..7].to_string()
    }

    #[test]
    fn a_local_main_build_is_stamped_like_the_dev_release_script() {
        let (_root, repo, _cache, s) = released("stamp");
        // v0.13.1 is the last release; D and E follow it, and the version
        // that was 0.13.1 at the release is the next patch.
        assert_eq!(
            dev_stamp(&repo, TOML, &s[4], "main"),
            format!("0.13.2-dev.2+{}", sha7(&s[4]))
        );
        assert_eq!(
            dev_stamp(&repo, TOML, &s[3], "main"),
            format!("0.13.2-dev.1+{}", sha7(&s[3]))
        );
        // A version already bumped on main is not bumped again.
        assert_eq!(
            dev_stamp(&repo, &TOML.replace("0.13.1", "0.13.2"), &s[4], "main"),
            format!("0.13.2-dev.2+{}", sha7(&s[4]))
        );
        // Without the release tag, v0.13.0 is the last release and the
        // dev prerelease tag does not count as one: three commits follow it.
        git(&repo, &["tag", "-d", "v0.13.1"]);
        assert_eq!(
            dev_stamp(&repo, TOML, &s[4], "main"),
            format!("0.13.1-dev.3+{}", sha7(&s[4]))
        );
    }

    #[test]
    fn a_single_pull_request_is_stamped_in_the_scripts_pr_form() {
        let (_root, repo, _cache, s) = released("stamp-pr");
        assert_eq!(
            dev_stamp(&repo, TOML, &s[5], "#173"),
            format!("0.13.1-pr.173+{}", sha7(&s[5]))
        );
        // Only build metadata is dropped from the version, as in the script.
        let build = TOML.replace("0.13.1", "0.14.0-beta+2");
        assert_eq!(
            dev_stamp(&repo, &build, &s[5], "#173"),
            format!("0.14.0-beta-pr.173+{}", sha7(&s[5]))
        );
        assert_eq!(
            dev_stamp(
                &repo,
                "",
                "abc1234def5678abc1234def5678abc1234def56",
                "#173"
            ),
            "0.0.0-pr.173+abc1234"
        );
    }

    #[test]
    fn a_combined_build_is_stamped_with_the_main_form_of_its_merge_commit() {
        let (root, repo, cache, s) = released("stamp-combine");
        let lock = try_lock(&cache).unwrap().unwrap();
        let tree = stage(&cache, &repo, &s[4], &lock).unwrap();
        merge::merge_each(&tree, &[(173, s[5].as_str())]).unwrap();
        let merged = commit_id(&git::ok(&tree, &["rev-parse", "HEAD"]).unwrap()).unwrap();
        // First-parent from the merge commit follows main to v0.13.1; the
        // count adds the pull request's commit and the merge itself.
        assert_eq!(
            dev_stamp(&repo, TOML, &merged, "#173+#175"),
            format!("0.13.2-dev.4+{}", sha7(&merged))
        );
        let _ = git::run(
            &repo,
            &["worktree", "remove", "--force", &tree.display().to_string()],
        );
        drop(root);
    }

    #[cfg(unix)]
    #[test]
    fn the_stamp_is_the_string_the_script_prints_for_the_same_commit() {
        let (_root, repo, cache, s) = released("stamp-script");
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/dev-version.sh");
        let script = script.canonicalize().unwrap();
        let run = |args: &[&str], dir: &Path| {
            let out = Command::new("sh")
                .arg(&script)
                .args(args)
                .current_dir(dir)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        assert_eq!(
            dev_stamp(&repo, TOML, &s[4], "main"),
            run(&[], &repo),
            "main"
        );
        let lock = try_lock(&cache).unwrap().unwrap();
        let pr_tree = stage(&cache, &repo, &s[5], &lock).unwrap();
        assert_eq!(
            dev_stamp(&repo, TOML, &s[5], "#173"),
            run(&["--pr", "173"], &pr_tree),
            "a pull request"
        );
        let main_tree = stage(&cache, &repo, &s[4], &lock).unwrap();
        merge::merge_each(&main_tree, &[(173, s[5].as_str())]).unwrap();
        let merged = commit_id(&git::ok(&main_tree, &["rev-parse", "HEAD"]).unwrap()).unwrap();
        assert_eq!(
            dev_stamp(&repo, TOML, &merged, "#173+#175"),
            run(&[], &main_tree),
            "a combined build"
        );
    }

    #[test]
    fn a_shallow_or_untagged_clone_falls_back_to_the_tree_version() {
        let (root, repo, _cache, _s) = released("stamp-fallback");
        let shallow = root.0.join("shallow");
        let url = repo.display().to_string();
        git(
            &root.0,
            &["clone", "-q", "--depth", "1", "--no-local", &url, "shallow"],
        );
        let head = rev(&shallow);
        let err = dev_version(&shallow, TOML, &head, "main").unwrap_err();
        assert!(err.contains("shallow"), "{err}");
        assert_eq!(
            dev_stamp(&shallow, TOML, &head, "main"),
            format!("0.13.1-dev+{}", sha7(&head))
        );

        let untagged = root.0.join("untagged");
        std::fs::create_dir_all(&untagged).unwrap();
        git(&untagged, &["init", "-q", "-b", "main"]);
        std::fs::write(untagged.join("A"), b"A").unwrap();
        git(&untagged, &["add", "-A"]);
        git(&untagged, &["commit", "-q", "-m", "A"]);
        // Two version components, or a prerelease, are not a release tag.
        git(&untagged, &["tag", "-a", "-m", "x", "v0.13"]);
        git(&untagged, &["tag", "-a", "-m", "x", "v0.13.1-dev.3"]);
        let head = rev(&untagged);
        let err = dev_version(&untagged, TOML, &head, "main").unwrap_err();
        assert!(err.contains("release tag"), "{err}");
        assert_eq!(
            dev_stamp(&untagged, TOML, &head, "main"),
            format!("0.13.1-dev+{}", sha7(&head))
        );
    }

    fn git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-c")
            .arg("tag.gpgsign=false")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "axd")
            .env("GIT_AUTHOR_EMAIL", "axd@localhost")
            .env("GIT_COMMITTER_NAME", "axd")
            .env("GIT_COMMITTER_EMAIL", "axd@localhost")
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
            !claim_worker(cache).unwrap(),
            "a lock held by a live process was taken because it is old"
        );
        std::fs::write(cache.join("rebuilding"), "").unwrap();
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
            "an old lock that names no process is stale"
        );
    }

    #[test]
    fn only_a_complete_windows_process_list_can_call_a_pid_dead() {
        let me = 4000;
        let list = "\"System Idle Process\",\"0\",\"Services\",\"0\",\"8 K\"\r\n\
                    \"foo,bar.exe\",\"1234\",\"Console\",\"1\",\"9,000 K\"\r\n\
                    \"say \"\"hi\"\".exe\",\"77\",\"Console\",\"1\",\"1,024 K\"\r\n\
                    \"axd.exe\",\"4000\",\"Console\",\"1\",\"2,048 K\"\r\n";
        // A comma inside a quoted name does not shift the pid column.
        assert_eq!(tasklist_liveness(true, list, 1234, me), Liveness::Alive);
        assert_eq!(tasklist_liveness(true, list, 77, me), Liveness::Alive);
        assert_eq!(tasklist_liveness(true, list, 12, me), Liveness::Dead);
        assert_eq!(tasklist_liveness(true, list, 123, me), Liveness::Dead);
        // Anything short of a list that includes this process is unknown.
        assert_eq!(tasklist_liveness(false, list, 12, me), Liveness::Unknown);
        assert_eq!(tasklist_liveness(true, "", 12, me), Liveness::Unknown);
        assert_eq!(
            tasklist_liveness(
                true,
                "INFO: No tasks are running which match the specified criteria.\r\n",
                12,
                me
            ),
            Liveness::Unknown
        );
        assert_eq!(tasklist_liveness(true, list, 12, 5555), Liveness::Unknown);
        assert_eq!(
            tasklist_liveness(true, "\"axd.exe\",\"4000\r\n", 12, me),
            Liveness::Unknown,
            "an unterminated quote"
        );
        assert_eq!(
            tasklist_liveness(true, "\"axd.exe\",\"4000\"\r\n\"x\",\"n/a\"\r\n", 12, me),
            Liveness::Unknown,
            "a pid that is not a number"
        );
    }

    #[test]
    fn a_foreground_build_waits_for_the_build_lock() {
        let root = temp("foreground");
        let cache = root.0.join("cache");
        paths::prepare_cache(&cache).unwrap();
        // A file where the clone belongs stops the build at its first step,
        // before any network.
        std::fs::write(cache.join("src"), b"not a clone").unwrap();
        assert!(claim_worker(&cache).unwrap());
        let pins = vec![
            Pin {
                number: 1,
                sha: "a".repeat(40),
                head_repo: None,
            },
            Pin {
                number: 2,
                sha: "b".repeat(40),
                head_repo: None,
            },
        ];
        let building = {
            let cache = cache.clone();
            std::thread::spawn(move || provide(&cache, &pins, false))
        };
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_millis(1500) {
            assert!(
                !building.is_finished(),
                "a foreground build ran while another build held the lock"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        release_worker(&cache);
        let err = building.join().unwrap().unwrap_err();
        assert!(err.contains("not a directory"), "{err}");
        assert!(
            claim_worker(&cache).unwrap(),
            "the foreground build kept the lock after it stopped"
        );
    }

    #[test]
    fn only_one_reclaimer_takes_a_stale_worker_lock() {
        let root = temp("lock-race");
        let cache = root.0.clone();
        std::fs::create_dir_all(&cache).unwrap();
        for _ in 0..24 {
            std::fs::write(cache.join("rebuilding"), "4294967294\n").unwrap();
            let left = cache.clone();
            let right = cache.clone();
            let a = std::thread::spawn(move || claim_worker(&left).unwrap());
            let b = std::thread::spawn(move || claim_worker(&right).unwrap());
            let got = u8::from(a.join().unwrap()) + u8::from(b.join().unwrap());
            assert_eq!(got, 1, "both reclaimers took the stale lock");
            release_worker(&cache);
        }
    }

    #[test]
    fn a_cached_clone_must_point_at_the_axio_repository() {
        assert!(origin_is_trusted("https://github.com/axio-sh/axio.git"));
        assert!(origin_is_trusted("https://github.com/axio-sh/axio"));
        assert!(origin_is_trusted("  https://github.com/axio-sh/axio.git\n"));
        assert!(!origin_is_trusted(
            "https://github.com/axio-sh/axio.git.attacker"
        ));
        assert!(!origin_is_trusted("https://example.com/axio.git"));
        assert!(!origin_is_trusted("git@github.com:axio-sh/axio.git"));
        assert!(!origin_is_trusted("file:///tmp/axio.git"));
        assert_eq!(
            fetch_args("pull/173/head"),
            [
                "fetch",
                "-q",
                "https://github.com/axio-sh/axio.git",
                "pull/173/head"
            ]
        );

        let root = temp("origin");
        let repo = root.0.join("src");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        git(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                "https://example.com/not-axio.git",
            ],
        );
        assert!(matches!(plan_src(&repo).unwrap(), SrcPlan::Replace));
        assert!(
            repo.join(".git").is_dir(),
            "planning a replace deleted the clone"
        );
        git(
            &repo,
            &[
                "remote",
                "set-url",
                "origin",
                "https://github.com/axio-sh/axio",
            ],
        );
        assert!(matches!(plan_src(&repo).unwrap(), SrcPlan::Fetch));
        git(&repo, &["remote", "set-url", "origin", TRUSTED_URL]);
        assert!(matches!(plan_src(&repo).unwrap(), SrcPlan::Fetch));

        let scratch = root.0.join("scratch");
        std::fs::create_dir(&scratch).unwrap();
        std::fs::write(scratch.join("f"), b"x").unwrap();
        delete_src(&scratch).unwrap();
        assert!(!scratch.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_src_is_refused_without_deleting_the_target() {
        let root = temp("src-link");
        let real = root.0.join("real");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("keep"), b"keep").unwrap();
        let link = root.0.join("src");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let err = plan_src(&link).unwrap_err();
        assert!(err.contains("symlink"), "{err}");
        let err = delete_src(&link).unwrap_err();
        assert!(err.contains("symlink"), "{err}");
        assert_eq!(std::fs::read(real.join("keep")).unwrap(), b"keep");
    }
}
