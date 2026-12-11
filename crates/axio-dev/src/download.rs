//! Prefer a published binary over a local build.
//!
//! Latest main uses the newest `-dev` prerelease when that commit is still
//! main's head (never GitHub's "latest"), checked against that release's
//! SHA256SUMS. One pull request uses its
//! Actions artifact when `gh` is installed and signed in. Combined pull
//! requests, and anything missing, are built from source.
//!
//! A file ax-dev writes is not given `com.apple.quarantine` (that attribute
//! is set by browsers and some other apps, not by ureq). If the attribute is
//! present anyway, ax-dev stops and says how to clear it. It never strips
//! attributes itself.

use crate::github;
use crate::hash;
use crate::paths;
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Main,
    Pull,
    Combine,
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
        Kind::Combine => Method::Build,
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
        "{} has com.apple.quarantine set, so macOS may refuse to run it. ax-dev does not remove it. Clear it with: xattr -d com.apple.quarantine '{}'",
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

pub fn gh_auth() -> Gh {
    let version = Command::new("gh").arg("--version").output();
    if !version.is_ok_and(|out| out.status.success()) {
        return Gh::Absent;
    }
    let status = Command::new("gh")
        .args(["auth", "status"])
        .env("GH_PROMPT_DISABLED", "1")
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

pub fn run_list_args(commit: &str) -> Vec<String> {
    vec![
        "run".into(),
        "list".into(),
        "--repo".into(),
        "axio-sh/axio".into(),
        "--workflow".into(),
        PR_WORKFLOW.into(),
        "--commit".into(),
        commit.into(),
        "--status".into(),
        "success".into(),
        "--json".into(),
        "databaseId,headSha,conclusion,workflowName".into(),
        "--limit".into(),
        "10".into(),
    ]
}

/// The first successful run whose full head SHA is exactly `commit`.
pub fn select_run(runs: &Value, commit: &str) -> Result<(u64, String), String> {
    let want =
        crate::github::full_sha(commit).ok_or("the pull request commit is not a full sha")?;
    let list = runs.as_array().ok_or("gh run list did not return a list")?;
    for run in list {
        let Some(head) = run["headSha"].as_str().and_then(crate::github::full_sha) else {
            continue;
        };
        if head != want {
            continue;
        }
        let Some(id) = run["databaseId"].as_u64() else {
            continue;
        };
        return Ok((id, head));
    }
    Err("no successful pull-request artifact for this commit".into())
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
/// commit. Fails when `gh` cannot see one, so the caller builds locally.
pub fn download_pr_artifact(parent: &Path, commit: &str, asset: &str) -> Result<Artifact, String> {
    let commit =
        crate::github::full_sha(commit).ok_or("the pull request commit is not a full sha")?;
    let name = artifact_name(asset);
    let args = run_list_args(&commit);
    let out = Command::new("gh")
        .args(&args)
        .env("GH_PROMPT_DISABLED", "1")
        .output()
        .map_err(|e| format!("gh: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "gh run list: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let runs: Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("gh: {e}"))?;
    let (run_id, head) = select_run(&runs, &commit)?;
    let dir = prepare_download_dir(parent)?;
    let id = run_id.to_string();
    let downloaded = Command::new("gh")
        .args([
            "run",
            "download",
            &id,
            "--repo",
            "axio-sh/axio",
            "--name",
            name,
            "-D",
        ])
        .arg(&dir)
        .env("GH_PROMPT_DISABLED", "1")
        .output()
        .map_err(|e| format!("gh: {e}"))?;
    if !downloaded.status.success() {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(format!(
            "gh run download: {}",
            String::from_utf8_lossy(&downloaded.stderr).trim()
        ));
    }
    let path = match expected_artifact(&dir, asset) {
        Ok(path) => path,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(err);
        }
    };
    Ok(Artifact {
        run_id,
        commit: head,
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
            return Err("the chosen build is missing; run ax-dev --pick".into());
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
            "this build has no checksum, so it must be fetched again; run ax-dev --update".into(),
        );
    };
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !hash::hex(&bytes).eq_ignore_ascii_case(want) {
        return Err(format!(
            "cached binary {} does not match its checksum and will not run; removed it, run ax-dev --update to fetch it again",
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
        let dest = std::env::temp_dir().join(format!("ax-dev-sum-{}", std::process::id()));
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

    #[test]
    fn pr_runs_are_selected_by_workflow_and_the_full_head_sha() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let args = run_list_args(sha);
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--workflow", "pr-build.yml"])
        );
        assert!(args.windows(2).any(|pair| pair == ["--commit", sha]));
        let runs = json!([
            {"databaseId": 1, "headSha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "conclusion": "success"},
            {"databaseId": 9, "headSha": sha, "conclusion": "success"}
        ]);
        assert_eq!(select_run(&runs, sha).unwrap(), (9, sha.to_string()));
        let other = json!([
            {"databaseId": 1, "headSha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "conclusion": "success"}
        ]);
        assert!(select_run(&other, sha).is_err());
        assert!(select_run(&runs, "abc1234").is_err());
    }

    #[test]
    fn an_artifact_must_be_the_exact_file_name_in_a_fresh_directory() {
        let root = std::env::temp_dir().join(format!(
            "ax-dev-artifact-{}",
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
            "ax-dev-quarantine-{}",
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
            .args(["-w", "com.apple.quarantine", "0083;00000000;ax-dev-test;"])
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
            .args(["-w", "com.apple.quarantine", "0083;00000000;ax-dev-test;"])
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
            "ax-dev-partial-{}",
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
            "ax-dev-digest-{}",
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
            "ax-dev-run-link-{}",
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
