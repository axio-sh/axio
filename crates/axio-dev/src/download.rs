//! Prefer a published binary over a local build.
//!
//! Latest main uses the newest `-dev` prerelease when that commit is still
//! main's head (never GitHub's "latest"), checked against that release's
//! SHA256SUMS. One pull request uses its
//! Actions artifact when `gh` is installed and signed in. Combined pull
//! requests, and anything missing, are built from source.
//!
//! A pull request from a fork is never downloaded: its `pr-build.yml` runs
//! the fork's own copy of the workflow, so the fork controls the artifact.
//! [`download_pr_artifact`] takes a [`SameRepoCommit`], which only a pin
//! whose head repository is axio-sh/axio can give. Before it downloads, it
//! asks again: the pull request must still come from axio-sh/axio at the
//! picked commit ([`check_pull`]), and the run must be a successful
//! `pull_request` run of `pr-build.yml` for axio-sh/axio at that commit
//! ([`select_run`]). A failed check is handled as a fork is.
//!
//! A file axd writes is not given `com.apple.quarantine` (that attribute
//! is set by browsers and some other apps, not by ureq). If the attribute is
//! present anyway, axd stops and says how to clear it. It never strips
//! attributes itself.

use crate::github;
use crate::hash;
use crate::paths;
use crate::state::Pin;
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Main,
    Pull,
    /// One pull request from a fork: always compiled, never downloaded.
    Fork,
    Combine,
}

/// What `pulls` is: main, one pull request, one from a fork, or several.
pub fn kind(pulls: &[Pin]) -> Kind {
    match pulls {
        [] => Kind::Main,
        [pin] if pin.is_fork() => Kind::Fork,
        [_] => Kind::Pull,
        _ => Kind::Combine,
    }
}

/// `gh` on PATH, and whether `gh auth status` succeeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gh {
    Absent,
    Present,
    SignedIn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    DownloadRelease,
    DownloadArtifact,
    Build,
}

/// What to do for this choice. `has_dev_release` is whether a `-dev`
/// prerelease has this platform's asset. It only affects main.
pub fn method(kind: Kind, gh: Gh, has_dev_release: bool) -> Method {
    match kind {
        Kind::Combine | Kind::Fork => Method::Build,
        Kind::Pull => match gh {
            Gh::SignedIn => Method::DownloadArtifact,
            Gh::Absent | Gh::Present => Method::Build,
        },
        Kind::Main => {
            if has_dev_release {
                Method::DownloadRelease
            } else {
                Method::Build
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevRelease {
    pub tag: String,
    pub version: String,
    pub asset_url: String,
    pub sums_url: String,
    /// Commit the release was built from, when the release records one.
    /// A full SHA is kept in preference to a short one.
    pub commit: Option<String>,
}

/// The asset name in a release and in an Actions artifact. Same table as
/// `axio_core::update::asset` and `.github/workflows/release.yml`.
pub fn platform_asset() -> Option<&'static str> {
    asset_name(std::env::consts::ARCH, std::env::consts::OS)
}

pub fn asset_name(arch: &str, os: &str) -> Option<&'static str> {
    Some(match (arch, os) {
        ("aarch64", "macos") => "axio-aarch64-apple-darwin",
        ("x86_64", "macos") => "axio-x86_64-apple-darwin",
        ("x86_64", "linux") => "axio-x86_64-unknown-linux-musl",
        ("aarch64", "linux") => "axio-aarch64-unknown-linux-musl",
        ("x86_64", "windows") => "axio-x86_64-pc-windows-msvc.exe",
        _ => return None,
    })
}

/// The Actions artifact name is `axio-<target>` with no `.exe`.
pub fn artifact_name(asset: &str) -> &str {
    asset.strip_suffix(".exe").unwrap_or(asset)
}

/// Newest non-draft `-dev` prerelease that publishes `asset` and SHA256SUMS.
/// The release must be marked `prerelease` and its tag must contain `-dev`.
pub fn select_dev_release(list: &Value, asset: &str) -> Option<DevRelease> {
    let releases = list.as_array()?;
    let mut best: Option<((u64, u64, u64, u64), DevRelease)> = None;
    for release in releases {
        if release["draft"].as_bool().unwrap_or(false) {
            continue;
        }
        if !release["prerelease"].as_bool().unwrap_or(false) {
            continue;
        }
        let Some(tag) = release["tag_name"].as_str() else {
            continue;
        };
        if !tag.contains("-dev") {
            continue;
        }
        let Some(rank) = dev_rank(tag) else {
            continue;
        };
        let Some(assets) = release["assets"].as_array() else {
            continue;
        };
        let url = |name: &str| -> Option<String> {
            assets.iter().find_map(|item| {
                if item["name"].as_str() == Some(name) {
                    item["browser_download_url"].as_str().map(str::to_string)
                } else {
                    None
                }
            })
        };
        let (Some(asset_url), Some(sums_url)) = (url(asset), url("SHA256SUMS")) else {
            continue;
        };
        let found = DevRelease {
            tag: tag.to_string(),
            version: tag.trim_start_matches('v').to_string(),
            asset_url,
            sums_url,
            commit: release_commit(release),
        };
        if best.as_ref().is_none_or(|(have, _)| rank > *have) {
            best = Some((rank, found));
        }
    }
    best.map(|(_, release)| release)
}

/// The commit a dev release was built from.
///
/// A full SHA wins over a short one. Among equal lengths, `target_commitish`
/// wins, then the sha after `+` on the tag, then the notes line
/// `Commit <sha>`. A branch name in `target_commitish` is not a commit.
pub fn release_commit(release: &Value) -> Option<String> {
    let candidates = [
        release["target_commitish"].as_str().and_then(hex_sha),
        release["tag_name"].as_str().and_then(tag_sha),
        release["body"].as_str().and_then(notes_sha),
    ];
    let mut first = None;
    let mut full = None;
    for sha in candidates.into_iter().flatten() {
        if first.is_none() {
            first = Some(sha.clone());
        }
        if sha.len() == 40 && full.is_none() {
            full = Some(sha);
        }
    }
    full.or(first)
}

fn hex_sha(text: &str) -> Option<String> {
    let text = text.trim();
    if (7..=40).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(text.to_ascii_lowercase())
    } else {
        None
    }
}

fn tag_sha(tag: &str) -> Option<String> {
    hex_sha(tag.split_once('+')?.1)
}

fn notes_sha(body: &str) -> Option<String> {
    body.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("Commit ")?;
        hex_sha(rest.trim().trim_matches('`'))
    })
}

/// `v0.13.2-dev.4` or `0.13.2-dev.4+ff5c632` as (major, minor, patch, dev).
fn dev_rank(tag: &str) -> Option<(u64, u64, u64, u64)> {
    let tag = tag.strip_prefix('v').unwrap_or(tag);
    let tag = tag.split_once('+').map(|(t, _)| t).unwrap_or(tag);
    let (core, dev) = tag.split_once("-dev.")?;
    let mut n = core.split('.');
    let major = n.next()?.parse().ok()?;
    let minor = n.next()?.parse().ok()?;
    let patch = n.next()?.parse().ok()?;
    if n.next().is_some() {
        return None;
    }
    Some((major, minor, patch, dev.parse().ok()?))
}

pub fn checksum_matches(bytes: &[u8], sums: &str, asset: &str) -> Result<(), String> {
    let want = sums
        .lines()
        .filter_map(|line| line.split_once(char::is_whitespace))
        .find(|(_, file)| file.trim().trim_start_matches('*') == asset)
        .map(|(sum, _)| sum.to_ascii_lowercase())
        .ok_or_else(|| format!("SHA256SUMS does not list {asset}"))?;
    let got = hash::hex(bytes);
    if got != want {
        return Err(format!("downloaded {asset} does not match SHA256SUMS"));
    }
    Ok(())
}

pub fn stops(err: &str) -> bool {
    err.contains("com.apple.quarantine")
}

pub fn quarantine_notice(path: &Path) -> String {
    format!(
        "{} has com.apple.quarantine set, so macOS may refuse to run it. axd does not remove it. Clear it with: xattr -d com.apple.quarantine '{}'",
        path.display(),
        path.display()
    )
}

/// True when the attribute is set. Never deletes it.
pub fn quarantine_present(path: &Path) -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    Command::new("xattr")
        .args(["-p", "com.apple.quarantine"])
        .arg(path)
        .output()
        .is_ok_and(|out| out.status.success())
}

pub fn refuse_if_quarantined(present: bool, path: &Path) -> Result<(), String> {
    if present {
        Err(quarantine_notice(path))
    } else {
        Ok(())
    }
}

pub fn mark_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(path, perms).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

/// Writes `bytes` into place, marks it executable, and refuses a quarantined file.
///
/// The bytes go to a new temporary name (`create_new`, then rename). A
/// predictable `axio.partial` is not used: `std::fs::write` would follow a
/// symlink planted at that path.
pub fn place_binary(bytes: &[u8], dest: &Path) -> Result<(), String> {
    let Some(dir) = dest.parent() else {
        return Err(format!("refusing to write {}", dest.display()));
    };
    if std::fs::symlink_metadata(dir).is_ok_and(|meta| paths::metadata_is_link(&meta)) {
        return Err(format!(
            "refusing to use {}: it is a symlink",
            dir.display()
        ));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = paths::unique_temp(dir, "partial");
    let written = (|| -> Result<(), String> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        mark_executable(&tmp)?;
        paths::replace_file(&tmp, dest)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written?;
    refuse_if_quarantined(quarantine_present(dest), dest)
}

/// `gh`, pinned to github.com. GH_HOST, GH_REPO or an enterprise token in
/// the caller's environment would otherwise send the artifact checks and the
/// download to another GitHub server.
fn gh() -> Command {
    let mut cmd = Command::new("gh");
    cmd.env("GH_HOST", "github.com")
        .env("GH_PROMPT_DISABLED", "1")
        .env_remove("GH_REPO")
        .env_remove("GH_ENTERPRISE_TOKEN")
        .env_remove("GITHUB_ENTERPRISE_TOKEN");
    cmd
}

pub fn gh_auth() -> Gh {
    let version = gh().arg("--version").output();
    if !version.is_ok_and(|out| out.status.success()) {
        return Gh::Absent;
    }
    let status = gh()
        .args(["auth", "status", "--hostname", "github.com"])
        .output();
    if status.is_ok_and(|out| out.status.success()) {
        Gh::SignedIn
    } else {
        Gh::Present
    }
}

pub struct Artifact {
    pub run_id: u64,
    pub commit: String,
    pub path: std::path::PathBuf,
}

/// Workflow file that calls `build-binaries.yml` for a pull request.
/// `release.yml` and `dev-release.yml` upload the same artifact names, so the
/// run list has to name this file. `gh run download` has no workflow flag; it
/// receives the run id this list selected.
pub const PR_WORKFLOW: &str = "pr-build.yml";

/// The `path` GitHub gives a run of [`PR_WORKFLOW`].
pub const PR_WORKFLOW_PATH: &str = ".github/workflows/pr-build.yml";

/// A pull request whose head repository is axio-sh/axio, at its full commit.
/// The only way to name a pull request to [`download_pr_artifact`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SameRepoCommit {
    number: u64,
    sha: String,
}

impl SameRepoCommit {
    pub fn number(&self) -> u64 {
        self.number
    }

    pub fn sha(&self) -> &str {
        &self.sha
    }
}

/// `None` for a pin from a fork (or one whose head repository is unknown)
/// and for a short commit id.
pub fn same_repo_commit(pin: &Pin) -> Option<SameRepoCommit> {
    if pin.is_fork() {
        return None;
    }
    let sha = crate::github::full_sha(&pin.sha)?;
    Some(SameRepoCommit {
        number: pin.number,
        sha,
    })
}

/// Why a pull request's artifact is not downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoArtifact {
    /// There is none to take, or gh could not get it: build locally.
    Missing(String),
    /// The pull request or its run failed a check: handle it like a fork.
    Refused(String),
}

/// The pull request as GitHub gives it just before the download must still
/// come from axio-sh/axio and be at the picked commit.
pub fn check_pull(
    now: &crate::github::PullStatus,
    commit: &SameRepoCommit,
) -> Result<(), NoArtifact> {
    if crate::github::is_fork(now.head_repo.as_deref()) {
        return Err(NoArtifact::Refused(format!(
            "now comes from {}",
            now.head_repo.as_deref().unwrap_or("a deleted repository")
        )));
    }
    if crate::github::full_sha(&now.sha).as_deref() != Some(commit.sha()) {
        return Err(NoArtifact::Refused(format!(
            "is now at {}, not the picked commit {}",
            crate::check::short_sha(&now.sha),
            crate::check::short_sha(commit.sha())
        )));
    }
    Ok(())
}

/// `gh api` arguments that list the successful `pull_request` runs of
/// [`PR_WORKFLOW`] for this commit. The REST answer, unlike `gh run list`,
/// gives each run's head repository, workflow path and pull requests.
pub fn run_list_args(commit: &SameRepoCommit) -> Vec<String> {
    vec![
        "api".into(),
        "--method".into(),
        "GET".into(),
        format!(
            "repos/{}/actions/workflows/{PR_WORKFLOW}/runs",
            crate::github::REPO
        ),
        "-f".into(),
        format!("head_sha={}", commit.sha()),
        "-f".into(),
        "event=pull_request".into(),
        "-f".into(),
        "status=success".into(),
        "-f".into(),
        "per_page=10".into(),
    ]
}

/// The first listed run that passes every check in [`check_run`]. A list
/// with runs but none that passes is refused; an empty one is missing.
pub fn select_run(runs: &Value, commit: &SameRepoCommit) -> Result<u64, NoArtifact> {
    let list = runs["workflow_runs"]
        .as_array()
        .ok_or_else(|| NoArtifact::Missing("gh api did not return a run list".into()))?;
    let mut refused = None;
    for run in list {
        match check_run(run, commit) {
            Ok(id) => return Ok(id),
            Err(why) => {
                refused.get_or_insert(why);
            }
        }
    }
    Err(match refused {
        Some(why) => NoArtifact::Refused(why),
        None => NoArtifact::Missing("no successful pull-request artifact for this commit".into()),
    })
}

/// A run's id, when it is a successful `pull_request` run of
/// [`PR_WORKFLOW_PATH`] whose head is axio-sh/axio at the picked commit, and
/// whose pull requests, when GitHub lists any, include this one.
fn check_run(run: &Value, commit: &SameRepoCommit) -> Result<u64, String> {
    let id = run["id"].as_u64().ok_or("has a CI run without an id")?;
    let text = |field: &str| run[field].as_str().unwrap_or("none").to_string();
    if text("event") != "pull_request" {
        return Err(format!(
            "has CI run {id} from a {} event, not pull_request",
            text("event")
        ));
    }
    if text("path") != PR_WORKFLOW_PATH {
        return Err(format!(
            "has CI run {id} of {}, not {PR_WORKFLOW_PATH}",
            text("path")
        ));
    }
    if text("conclusion") != "success" {
        return Err(format!("has CI run {id} that did not succeed"));
    }
    let head_repo = run["head_repository"]["full_name"].as_str();
    if crate::github::is_fork(head_repo) {
        return Err(format!(
            "has CI run {id} for {}, not {}",
            head_repo.unwrap_or("a deleted repository"),
            crate::github::REPO
        ));
    }
    if crate::github::full_sha(&text("head_sha")).as_deref() != Some(commit.sha()) {
        return Err(format!(
            "has CI run {id} for {}, not the picked commit {}",
            crate::check::short_sha(&text("head_sha")),
            crate::check::short_sha(commit.sha())
        ));
    }
    // GitHub lists no pull requests for some runs; when it lists some, this
    // one must be among them.
    let listed: Vec<u64> = run["pull_requests"]
        .as_array()
        .map(|list| list.iter().filter_map(|pr| pr["number"].as_u64()).collect())
        .unwrap_or_default();
    if !listed.is_empty() && !listed.contains(&commit.number()) {
        return Err(format!(
            "has CI run {id} that belongs to {}",
            crate::picker::label(&listed)
        ));
    }
    Ok(id)
}

/// A new empty directory, mode 0700 on Unix, that no previous download shares.
pub fn prepare_download_dir(parent: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(parent)
            .map_err(|e| format!("{}: {e}", parent.display()))?
            .permissions();
        perms.set_mode(0o700);
        std::fs::set_permissions(parent, perms)
            .map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let dir = parent.join(format!(
        "run-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700);
        builder
            .create(&dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    if std::fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .next()
        .is_some()
    {
        return Err(format!("{} was not empty", dir.display()));
    }
    Ok(dir)
}

/// The artifact file itself, at the top of `dir`, named exactly `asset`.
/// `build-binaries.yml` uploads `dist/axio-<target>` (plus `.exe` on Windows),
/// and one `gh run download --name` extracts that file into the directory.
pub fn expected_artifact(dir: &Path, asset: &str) -> Result<PathBuf, String> {
    let path = dir.join(asset);
    let meta = std::fs::symlink_metadata(&path)
        .map_err(|_| format!("the artifact did not contain {asset}"))?;
    if !meta.file_type().is_file() || meta.file_type().is_symlink() {
        return Err(format!("the artifact did not contain {asset}"));
    }
    Ok(path)
}

/// Downloads the pull request's `axio-<target>` artifact for this exact
/// commit, after [`check_pull`] and [`select_run`] pass.
pub fn download_pr_artifact(
    parent: &Path,
    commit: &SameRepoCommit,
    asset: &str,
) -> Result<Artifact, NoArtifact> {
    let missing = NoArtifact::Missing;
    let now = crate::github::pull_status(
        &crate::github::api_base(),
        commit.number(),
        std::time::Duration::from_secs(15),
    )
    .map_err(missing)?;
    check_pull(&now, commit)?;
    let out = gh()
        .args(run_list_args(commit))
        .output()
        .map_err(|e| missing(format!("gh: {e}")))?;
    if !out.status.success() {
        return Err(missing(format!(
            "gh api: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let runs: Value =
        serde_json::from_slice(&out.stdout).map_err(|e| missing(format!("gh: {e}")))?;
    let run_id = select_run(&runs, commit)?;
    let dir = prepare_download_dir(parent).map_err(missing)?;
    let id = run_id.to_string();
    let downloaded = gh()
        .args([
            "run",
            "download",
            &id,
            "--repo",
            crate::github::REPO,
            "--name",
            artifact_name(asset),
            "-D",
        ])
        .arg(&dir)
        .output()
        .map_err(|e| missing(format!("gh: {e}")))?;
    if !downloaded.status.success() {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(missing(format!(
            "gh run download: {}",
            String::from_utf8_lossy(&downloaded.stderr).trim()
        )));
    }
    let path = match expected_artifact(&dir, asset) {
        Ok(path) => path,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(missing(err));
        }
    };
    Ok(Artifact {
        run_id,
        commit: commit.sha().to_string(),
        path,
    })
}

/// Refuses a quarantined source, then writes `dest`. The attribute is left
/// in place; the error tells the user the `xattr -d` command.
/// Returns the SHA-256 of the bytes that were written.
pub fn copy_artifact(src: &Path, dest: &Path) -> Result<String, String> {
    let meta = std::fs::symlink_metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
    if paths::metadata_is_link(&meta) || !meta.is_file() {
        return Err(format!(
            "refusing to install {}: it is not a regular file",
            src.display()
        ));
    }
    refuse_if_quarantined(quarantine_present(src), src)?;
    let bytes = std::fs::read(src).map_err(|e| format!("{}: {e}", src.display()))?;
    place_binary(&bytes, dest)?;
    Ok(hash::hex(&bytes))
}

/// Quarantine check for a binary that is about to be executed, including one
/// taken from the cache.
pub fn guard_launch(path: &Path) -> Result<(), String> {
    refuse_if_quarantined(quarantine_present(path), path)
}

/// Binds a cached binary to the digest stored when it was installed.
/// A missing digest is a build from before checksums were recorded.
pub fn guard_cached(path: &Path, digest: Option<&str>) -> Result<(), String> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err("the chosen build is missing; run axd --pick".into());
        }
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if paths::metadata_is_link(&meta) {
        return Err(format!(
            "refusing to run {}: it is a symlink; removed that build",
            path.display()
        ));
    }
    if !meta.is_file() {
        return Err(format!(
            "refusing to run {}: it is not a regular file",
            path.display()
        ));
    }
    let Some(want) = digest.map(str::trim).filter(|text| !text.is_empty()) else {
        return Err(
            "this build has no checksum, so it must be fetched again; run axd --update".into(),
        );
    };
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !hash::hex(&bytes).eq_ignore_ascii_case(want) {
        return Err(format!(
            "cached binary {} does not match its checksum and will not run; removed it, run axd --update to fetch it again",
            path.display()
        ));
    }
    guard_launch(path)
}

/// True when the cached build should be discarded instead of executed.
/// A quarantine stop is not one of these: the file is still the approved bytes.
pub fn rejects_cached(err: &str) -> bool {
    err.contains("symlink")
        || err.contains("no checksum")
        || err.contains("checksum")
        || err.contains("not a regular file")
}

/// Downloads the asset and its SHA256SUMS and installs `dest` only when they agree.
/// Returns the SHA-256 of the checksum-verified bytes.
pub fn install_release(
    release: &DevRelease,
    asset: &str,
    dest: &Path,
    timeout: Duration,
) -> Result<String, String> {
    let bytes = github::get_bytes(&release.asset_url, timeout)?;
    let sums = github::get_text(&release.sums_url, timeout)?;
    checksum_matches(&bytes, &sums, asset)?;
    place_binary(&bytes, dest)?;
    Ok(hash::hex(&bytes))
}

#[cfg(test)]
mod tests {

    #[test]
    fn every_gh_call_is_pinned_to_github_com() {
        // GH_HOST in the caller's environment must not move the artifact
        // checks or the download to another GitHub server.
        let cmd = gh();
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(
            envs.contains(&(
                std::ffi::OsStr::new("GH_HOST"),
                Some(std::ffi::OsStr::new("github.com"))
            )),
            "{envs:?}"
        );
        assert!(
            envs.contains(&(
                std::ffi::OsStr::new("GH_PROMPT_DISABLED"),
                Some(std::ffi::OsStr::new("1"))
            )),
            "{envs:?}"
        );
        for removed in ["GH_REPO", "GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN"] {
            assert!(
                envs.contains(&(std::ffi::OsStr::new(removed), None)),
                "{removed} is not cleared: {envs:?}"
            );
        }
    }
    use super::*;
    use serde_json::json;

    #[test]
    fn downloads_main_and_a_signed_in_pull_and_builds_the_rest() {
        assert_eq!(
            method(Kind::Main, Gh::Absent, true),
            Method::DownloadRelease
        );
        assert_eq!(method(Kind::Main, Gh::SignedIn, false), Method::Build);
        assert_eq!(
            method(Kind::Pull, Gh::SignedIn, false),
            Method::DownloadArtifact
        );
        assert_eq!(method(Kind::Pull, Gh::Absent, true), Method::Build);
        assert_eq!(method(Kind::Pull, Gh::Present, true), Method::Build);
        assert_eq!(method(Kind::Combine, Gh::SignedIn, true), Method::Build);
    }

    fn pin(head_repo: Option<&str>) -> Pin {
        Pin {
            number: 180,
            sha: "0123456789abcdef0123456789abcdef01234567".into(),
            head_repo: head_repo.map(str::to_string),
        }
    }

    #[test]
    fn with_allow_fork_a_fork_is_compiled_here_and_never_downloaded() {
        for fork in [pin(Some("someone/axio")), pin(None)] {
            let warning = crate::picker::fork_policy(std::slice::from_ref(&fork), true)
                .unwrap()
                .expect("a fork is built only after a warning");
            assert!(warning.contains("#180"), "{warning}");
            assert!(warning.contains("build.rs"), "{warning}");
            assert!(warning.contains("on this machine"), "{warning}");
            let pins = [fork.clone()];
            assert_eq!(kind(&pins), Kind::Fork);
            for gh in [Gh::Absent, Gh::Present, Gh::SignedIn] {
                assert_eq!(method(kind(&pins), gh, true), Method::Build);
            }
            // download_pr_artifact and run_list_args take a SameRepoCommit,
            // and a fork's pin cannot give one.
            assert_eq!(same_repo_commit(&fork), None);
        }
    }

    #[test]
    fn a_pull_from_axio_sh_axio_is_unaffected() {
        let same = pin(Some(crate::github::REPO));
        assert_eq!(
            crate::picker::fork_policy(std::slice::from_ref(&same), false),
            Ok(None)
        );
        assert_eq!(
            crate::picker::fork_policy(std::slice::from_ref(&same), true),
            Ok(None)
        );
        let pins = [same.clone()];
        assert_eq!(kind(&pins), Kind::Pull);
        assert_eq!(
            method(kind(&pins), Gh::SignedIn, false),
            Method::DownloadArtifact
        );
        let commit = same_repo_commit(&same).unwrap();
        assert_eq!(commit.sha(), same.sha);
        assert!(
            run_list_args(&commit)
                .windows(2)
                .any(|pair| pair == ["-f", &format!("head_sha={}", same.sha)])
        );
    }

    #[test]
    fn newest_dev_prerelease_is_chosen_and_drafts_are_not() {
        let list = json!([
            {"tag_name": "v0.13.1", "draft": false, "prerelease": false, "assets": []},
            {
                "tag_name": "v0.13.2-dev.3",
                "draft": false,
                "prerelease": true,
                "assets": [
                    {"name": "axio-test", "browser_download_url": "http://files/old"},
                    {"name": "SHA256SUMS", "browser_download_url": "http://files/old-sums"}
                ]
            },
            {
                "tag_name": "v0.13.2-dev.9",
                "draft": false,
                "prerelease": false,
                "assets": [
                    {"name": "axio-test", "browser_download_url": "http://files/not-pre"},
                    {"name": "SHA256SUMS", "browser_download_url": "http://files/not-pre-sums"}
                ]
            },
            {
                "tag_name": "v0.14.0",
                "draft": false,
                "prerelease": true,
                "assets": [
                    {"name": "axio-test", "browser_download_url": "http://files/stable"},
                    {"name": "SHA256SUMS", "browser_download_url": "http://files/stable-sums"}
                ]
            },
            {
                "tag_name": "v0.13.2-dev.4",
                "draft": false,
                "prerelease": true,
                "assets": [
                    {"name": "axio-test", "browser_download_url": "http://files/new"},
                    {"name": "SHA256SUMS", "browser_download_url": "http://files/new-sums"}
                ]
            },
            {
                "tag_name": "v0.13.3-dev.1",
                "draft": true,
                "prerelease": true,
                "assets": [
                    {"name": "axio-test", "browser_download_url": "http://files/draft"},
                    {"name": "SHA256SUMS", "browser_download_url": "http://files/draft-sums"}
                ]
            }
        ]);
        let got = select_dev_release(&list, "axio-test").unwrap();
        assert_eq!(got.version, "0.13.2-dev.4");
        assert_eq!(got.asset_url, "http://files/new");
        assert!(got.commit.is_none());
        assert!(select_dev_release(&json!([]), "axio-test").is_none());
        assert_eq!(
            asset_name("aarch64", "macos"),
            Some("axio-aarch64-apple-darwin")
        );
        assert_eq!(
            artifact_name("axio-x86_64-pc-windows-msvc.exe"),
            "axio-x86_64-pc-windows-msvc"
        );
    }

    #[test]
    fn a_release_commit_prefers_the_full_sha() {
        let full = "7b6081f42089ab1fef335551d8f316a42d746d40";
        let with_target = json!({
            "tag_name": "v0.13.2-dev.22",
            "target_commitish": full,
            "body": "Commit `7b6081f`\n"
        });
        assert_eq!(release_commit(&with_target).as_deref(), Some(full));
        let branch = json!({
            "tag_name": "v0.13.2-dev.22+7b6081f",
            "target_commitish": "main",
            "body": "Commit `abcdef0`\n"
        });
        assert_eq!(release_commit(&branch).as_deref(), Some("7b6081f"));
        let notes_only = json!({
            "tag_name": "v0.13.2-dev.22",
            "target_commitish": "main",
            "body": "Development build\n\nCommit `7b6081f`\n"
        });
        assert_eq!(release_commit(&notes_only).as_deref(), Some("7b6081f"));
        let tag_full = json!({
            "tag_name": format!("v0.13.2-dev.22+{full}"),
            "target_commitish": "main",
            "body": "Commit `7b6081f`\n"
        });
        assert_eq!(release_commit(&tag_full).as_deref(), Some(full));
        assert!(release_commit(&json!({"target_commitish": "main"})).is_none());
    }

    #[test]
    fn checksum_match_and_mismatch() {
        let body = b"axio-binary";
        let good = format!("{}  axio-test\n", hash::hex(body));
        checksum_matches(body, &good, "axio-test").unwrap();
        let bad = format!("{:0>64}  axio-test\n", "ab");
        let err = checksum_matches(body, &bad, "axio-test").unwrap_err();
        assert!(err.contains("SHA256SUMS"), "{err}");
        let missing = checksum_matches(body, "abc  other\n", "axio-test").unwrap_err();
        assert!(missing.contains("does not list"), "{missing}");
    }

    #[test]
    fn quarantine_is_reported_and_not_described_as_removed() {
        let path = Path::new("/tmp/axio-dev/bin/axio");
        let note = quarantine_notice(path);
        assert!(note.contains("com.apple.quarantine"));
        assert!(note.contains("xattr -d com.apple.quarantine"));
        assert!(note.contains("does not remove"));
        assert!(refuse_if_quarantined(false, path).is_ok());
        assert!(stops(&refuse_if_quarantined(true, path).unwrap_err()));
    }

    #[test]
    fn a_dev_release_from_the_api_is_installed_only_when_the_sums_match() {
        let body = b"#!/bin/sh\necho axio\n";
        let good = format!("{}  axio-test\n", hash::hex(body));
        let base = crate::github::fake::serve_with(|base| {
            vec![
                (
                    "/releases".into(),
                    release_list(
                        base,
                        &format!("{base}/axio-test"),
                        &format!("{base}/SHA256SUMS"),
                    ),
                ),
                ("/axio-test".into(), body.to_vec()),
                ("/SHA256SUMS".into(), good.into_bytes()),
            ]
        });
        let list: Value = serde_json::from_str(
            &crate::github::get_text(
                &format!("{base}/repos/axio-sh/axio/releases?per_page=30"),
                Duration::from_secs(2),
            )
            .unwrap(),
        )
        .unwrap();
        let release = select_dev_release(&list, "axio-test").unwrap();
        assert_eq!(release.version, "0.13.2-dev.4");
        let dest = std::env::temp_dir().join(format!("axd-sum-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dest);
        let file = dest.join("axio");
        install_release(&release, "axio-test", &file, Duration::from_secs(2)).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), body);

        let bad_base = crate::github::fake::serve(vec![(
            "/SHA256SUMS".into(),
            format!("{:0>64}  axio-test\n", "ff").into_bytes(),
        )]);
        let bad = DevRelease {
            sums_url: format!("{bad_base}/SHA256SUMS"),
            ..release
        };
        let other = dest.join("bad");
        let err = install_release(&bad, "axio-test", &other, Duration::from_secs(2)).unwrap_err();
        assert!(err.contains("SHA256SUMS"), "{err}");
        assert!(!other.exists(), "a mismatched download is not kept");
        let _ = std::fs::remove_dir_all(&dest);
    }

    fn release_list(base: &str, asset: &str, sums: &str) -> Vec<u8> {
        let _ = base;
        json!([{
            "tag_name": "v0.13.2-dev.4",
            "draft": false,
            "prerelease": true,
            "assets": [
                {"name": "axio-test", "browser_download_url": asset},
                {"name": "SHA256SUMS", "browser_download_url": sums}
            ]
        }])
        .to_string()
        .into_bytes()
    }

    /// A successful `pull_request` run of pr-build.yml for axio-sh/axio.
    fn run(id: u64, sha: &str) -> Value {
        json!({
            "id": id,
            "event": "pull_request",
            "path": ".github/workflows/pr-build.yml",
            "head_sha": sha,
            "head_repository": {"full_name": "axio-sh/axio"},
            "pull_requests": [],
            "status": "completed",
            "conclusion": "success"
        })
    }

    fn now(head_repo: Option<&str>, sha: &str) -> crate::github::PullStatus {
        crate::github::PullStatus {
            number: 180,
            sha: sha.into(),
            head_repo: head_repo.map(str::to_string),
            merged: false,
            state: "open".into(),
        }
    }

    #[test]
    fn a_run_from_a_fork_is_refused_though_the_pull_claims_axio_sh_axio() {
        let same = pin(Some(crate::github::REPO));
        let commit = same_repo_commit(&same).unwrap();
        assert_eq!(
            check_pull(&now(Some(crate::github::REPO), &same.sha), &commit),
            Ok(())
        );
        let mut forked = run(9, &same.sha);
        forked["head_repository"]["full_name"] = json!("someone/axio");
        let runs = json!({ "workflow_runs": [forked] });
        let Err(NoArtifact::Refused(why)) = select_run(&runs, &commit) else {
            panic!(
                "a fork's run was accepted: {:?}",
                select_run(&runs, &commit)
            );
        };
        assert!(why.contains("someone/axio"), "{why}");
        // Then it is handled like a fork: refused unless --allow-fork.
        let refused = crate::picker::unverified(180, &why, false).unwrap_err();
        assert!(refused.starts_with("#180 "), "{refused}");
        assert!(refused.contains("someone/axio"), "{refused}");
        assert!(
            refused.contains("Use --allow-fork to build it yourself"),
            "{refused}"
        );
        let warning = crate::picker::unverified(180, &why, true).unwrap();
        assert!(warning.contains("build.rs"), "{warning}");
    }

    #[test]
    fn the_pull_and_its_run_must_pass_every_check_before_a_download() {
        let same = pin(Some(crate::github::REPO));
        let commit = same_repo_commit(&same).unwrap();
        let other = "f".repeat(40);
        // The pull request as GitHub gives it just before the download.
        assert!(matches!(
            check_pull(&now(Some("someone/axio"), &same.sha), &commit),
            Err(NoArtifact::Refused(_))
        ));
        assert!(matches!(
            check_pull(&now(None, &same.sha), &commit),
            Err(NoArtifact::Refused(_))
        ));
        assert!(matches!(
            check_pull(&now(Some(crate::github::REPO), &other), &commit),
            Err(NoArtifact::Refused(_))
        ));
        // The run.
        let good = run(9, &same.sha);
        assert_eq!(
            select_run(&json!({ "workflow_runs": [good.clone()] }), &commit),
            Ok(9)
        );
        let mut listed = good.clone();
        listed["pull_requests"] = json!([{ "number": 180 }]);
        assert_eq!(
            select_run(&json!({ "workflow_runs": [listed] }), &commit),
            Ok(9)
        );
        let bad: Vec<(&str, Value)> = vec![
            ("event", json!("pull_request_target")),
            ("event", json!("push")),
            ("path", json!(".github/workflows/release.yml")),
            ("path", Value::Null),
            ("head_sha", json!(other)),
            ("head_repository", Value::Null),
            ("head_repository", json!({ "full_name": "someone/axio" })),
            ("pull_requests", json!([{ "number": 999 }])),
            ("conclusion", json!("failure")),
        ];
        for (field, value) in bad {
            let mut wrong = good.clone();
            wrong[field] = value.clone();
            let got = select_run(&json!({ "workflow_runs": [wrong] }), &commit);
            assert!(
                matches!(got, Err(NoArtifact::Refused(_))),
                "{field} = {value} gave {got:?}"
            );
        }
        // No run yet is not a refusal: the pull request is built locally.
        assert!(matches!(
            select_run(&json!({ "workflow_runs": [] }), &commit),
            Err(NoArtifact::Missing(_))
        ));
    }

    #[test]
    fn pr_runs_are_selected_by_workflow_and_the_full_head_sha() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let pin = Pin {
            number: 173,
            sha: sha.into(),
            head_repo: Some(crate::github::REPO.into()),
        };
        let commit = same_repo_commit(&pin).unwrap();
        let args = run_list_args(&commit);
        assert!(
            args.iter()
                .any(|arg| arg == "repos/axio-sh/axio/actions/workflows/pr-build.yml/runs")
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-f", &format!("head_sha={sha}")])
        );
        let runs = json!({"workflow_runs": [
            run(1, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
            run(9, sha)
        ]});
        assert_eq!(select_run(&runs, &commit), Ok(9));
        let other = json!({"workflow_runs": [run(1, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")]});
        assert!(select_run(&other, &commit).is_err());
        let short = Pin {
            sha: "abc1234".into(),
            ..pin
        };
        assert_eq!(same_repo_commit(&short), None);
    }

    #[test]
    fn an_artifact_must_be_the_exact_file_name_in_a_fresh_directory() {
        let root = std::env::temp_dir().join(format!(
            "axd-artifact-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let dir = prepare_download_dir(&root).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
        let again = prepare_download_dir(&root).unwrap();
        assert_ne!(dir, again);
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        std::fs::write(dir.join("nested").join("axio-test"), b"no").unwrap();
        std::fs::write(dir.join("axio-test.exe"), b"no").unwrap();
        assert!(expected_artifact(&dir, "axio-test").is_err());
        std::fs::write(dir.join("axio-test"), b"yes").unwrap();
        assert_eq!(
            expected_artifact(&dir, "axio-test").unwrap(),
            dir.join("axio-test")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_quarantined_artifact_is_not_copied_or_stripped() {
        let root = std::env::temp_dir().join(format!(
            "axd-quarantine-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let src = root.join("axio-test");
        std::fs::write(&src, b"binary").unwrap();
        let wrote = Command::new("xattr")
            .args(["-w", "com.apple.quarantine", "0083;00000000;axd-test;"])
            .arg(&src)
            .status()
            .unwrap();
        assert!(wrote.success());
        let dest = root.join("out").join("axio");
        let err = copy_artifact(&src, &dest).unwrap_err();
        assert!(stops(&err), "{err}");
        assert!(err.contains("xattr -d com.apple.quarantine"), "{err}");
        assert!(!dest.exists(), "a quarantined artifact was copied");
        let still = Command::new("xattr")
            .args(["-p", "com.apple.quarantine"])
            .arg(&src)
            .output()
            .unwrap();
        assert!(
            still.status.success(),
            "the quarantine attribute was stripped"
        );
        let cached = root.join("cached");
        std::fs::write(&cached, b"cached").unwrap();
        let marked = Command::new("xattr")
            .args(["-w", "com.apple.quarantine", "0083;00000000;axd-test;"])
            .arg(&cached)
            .status()
            .unwrap();
        assert!(marked.success());
        assert!(guard_launch(&cached).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn placing_a_binary_does_not_follow_a_partial_symlink() {
        let root = std::env::temp_dir().join(format!(
            "axd-partial-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let dest = root.join("bin").join("axio");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        let victim = root.join("victim");
        std::fs::write(&victim, b"secret").unwrap();
        std::os::unix::fs::symlink(&victim, dest.with_extension("partial")).unwrap();
        place_binary(b"approved-bytes", &dest).unwrap();
        assert_eq!(
            std::fs::read(&victim).unwrap(),
            b"secret",
            "the partial path was a symlink and its target was written"
        );
        assert_eq!(std::fs::read(&dest).unwrap(), b"approved-bytes");
        assert!(
            std::fs::symlink_metadata(&dest)
                .unwrap()
                .file_type()
                .is_file()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_cached_binary_must_match_its_recorded_digest() {
        let root = std::env::temp_dir().join(format!(
            "axd-digest-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("axio");
        std::fs::write(&path, b"approved").unwrap();
        let digest = hash::hex(b"approved");
        guard_cached(&path, Some(&digest)).unwrap();
        std::fs::write(&path, b"tampered").unwrap();
        let err = guard_cached(&path, Some(&digest)).unwrap_err();
        assert!(err.contains("checksum"), "{err}");
        assert!(rejects_cached(&err), "{err}");
        let missing = guard_cached(&path, None).unwrap_err();
        assert!(missing.contains("no checksum"), "{missing}");
        assert!(missing.contains("fetched again"), "{missing}");
        assert!(rejects_cached(&missing), "{missing}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_cached_binary_is_not_run() {
        let root = std::env::temp_dir().join(format!(
            "axd-run-link-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let outside = root.join("outside");
        std::fs::write(&outside, b"approved").unwrap();
        let path = root.join("axio");
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        let err = guard_cached(&path, Some(&hash::hex(b"approved"))).unwrap_err();
        assert!(err.contains("symlink"), "{err}");
        assert!(rejects_cached(&err), "{err}");
        assert_eq!(std::fs::read(&outside).unwrap(), b"approved");
        let _ = std::fs::remove_dir_all(&root);
    }
}
