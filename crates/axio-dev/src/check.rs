//! Whether the chosen source moved, at most once an hour.
//!
//! Main may be rebuilt in the background: it is reviewed code. The newest
//! `-dev` prerelease is used only when its commit is still main's head.
//! When main has moved past that commit, main is built locally. A pull
//! request is approved only at the commit that was picked, so a newer head
//! is a notice and `--update` is what builds it. A merged pull keeps running
//! until a main build is actually installed.

use crate::github::{self, PullStatus};
use crate::state::{Pin, Source};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const HOUR: u64 = 3600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    None,
    /// Main moved. Safe to build in the background.
    Rebuild {
        label: String,
        sha: String,
    },
    /// A selected pull request has new commits. Do not build them unasked.
    Ahead {
        label: String,
        sha: String,
        pulls: Vec<Pin>,
    },
    Fallback {
        number: u64,
        merged: bool,
        main_sha: Option<String>,
    },
    /// Main's head is not the commit the newest dev prerelease was built from.
    /// `sha` is main's head. Build that commit locally.
    Local {
        line: String,
        sha: String,
    },
    /// The dev prerelease could not be compared with main's head.
    Unchecked {
        line: String,
    },
}

/// What the hourly check does with a [`Notice`].
#[derive(Debug, PartialEq, Eq)]
pub enum FollowUp {
    Nothing,
    /// Print `line` and leave the running build alone.
    Notice(String),
    /// Print `line` and build main in the background.
    BuildMain {
        line: String,
    },
    /// Remember a fallback and build main. The running build stays put.
    StartFallback {
        line: String,
        number: u64,
        merged: bool,
        sha: String,
    },
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn check_due(last: Option<u64>, now: u64) -> bool {
    last.is_none_or(|t| now.saturating_sub(t) >= HOUR)
}

pub fn same_commit(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    let n = a.len().min(b.len());
    n >= 7
        && a.is_char_boundary(n)
        && b.is_char_boundary(n)
        && a.as_bytes()[..n] == b.as_bytes()[..n]
}

/// Seven hex digits, or the whole string when it is a dev version rather than a sha.
pub fn short_sha(sha: &str) -> &str {
    let sha = sha.trim();
    if sha.len() >= 7 && sha.chars().all(|c| c.is_ascii_hexdigit()) {
        &sha[..7]
    } else {
        sha
    }
}

pub fn format_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let (y, mo, d) = civil_from_days(days);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02}:{s:02}Z")
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

pub fn rebuild_line(label: &str, sha: &str) -> String {
    format!(
        "axd: rebuilding {label} at {} in the background; next launch uses it",
        short_sha(sha)
    )
}

pub fn ahead_line(label: &str, sha: &str) -> String {
    format!(
        "axd: {label} has new commits ({}); run axd --update to build them",
        short_sha(sha)
    )
}

pub fn follow_up(source: &Source, notice: Notice) -> FollowUp {
    match notice {
        Notice::None => FollowUp::Nothing,
        Notice::Ahead { label, sha, .. } => FollowUp::Notice(ahead_line(&label, &sha)),
        Notice::Rebuild { label, sha } => {
            if source.pulls.is_empty() {
                FollowUp::BuildMain {
                    line: rebuild_line(&label, &sha),
                }
            } else {
                FollowUp::Notice(ahead_line(&label, &sha))
            }
        }
        Notice::Fallback {
            number,
            merged,
            main_sha,
        } => FollowUp::StartFallback {
            line: fallback_line(number, merged),
            number,
            merged,
            sha: main_sha.unwrap_or_default(),
        },
        Notice::Local { line, .. } => {
            if source.pulls.is_empty() {
                FollowUp::BuildMain { line }
            } else {
                FollowUp::Notice(line)
            }
        }
        Notice::Unchecked { line } => FollowUp::Notice(line),
    }
}

/// What to do with main once its head has been compared with the dev release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MainChoice {
    /// The release commit is main's head. Install that prerelease.
    Release,
    /// Build `sha` locally. `line` is the sentence shown to the user.
    Local { sha: String, line: String },
    /// Main's head could not be read. Do not call the release up to date.
    Unchecked { line: String },
}

/// `compare` is absent when that request failed. The ahead line then has no count.
pub fn choose_main(
    version: &str,
    release_sha: Option<&str>,
    head: Option<&str>,
    compare: Option<&github::Compare>,
) -> MainChoice {
    let (Some(release_sha), Some(head)) = (release_sha, head) else {
        return MainChoice::Unchecked {
            line: unchecked_line(version),
        };
    };
    if same_commit(release_sha, head) {
        return MainChoice::Release;
    }
    let line = match compare.map(relation) {
        Some(Relation::Behind) => behind_line(version, head),
        Some(Relation::Diverged) => diverged_line(version, head),
        Some(Relation::Ahead(n)) => ahead_of_dev(version, head, n),
        None => ahead_of_dev(version, head, None),
    };
    MainChoice::Local {
        sha: head.to_string(),
        line,
    }
}

pub fn main_choice(
    base: &str,
    version: &str,
    release_sha: Option<&str>,
    timeout: Duration,
) -> MainChoice {
    let head = github::commit_sha(base, "main", timeout)
        .ok()
        .and_then(|sha| github::full_sha(&sha));
    let compare = match (release_sha, head.as_deref()) {
        (Some(from), Some(to)) if !same_commit(from, to) => {
            github::compare(base, from, to, timeout).ok()
        }
        _ => None,
    };
    choose_main(version, release_sha, head.as_deref(), compare.as_ref())
}

pub fn unchecked_line(version: &str) -> String {
    format!("axd: could not check whether main has moved past {version}")
}

fn ahead_of_dev(version: &str, head: &str, ahead_by: Option<u64>) -> String {
    let at = short_sha(head);
    match ahead_by {
        Some(n) => {
            let word = if n == 1 { "commit" } else { "commits" };
            format!(
                "axd: main is {n} {word} ahead of the newest dev build ({version}); building main at {at} locally"
            )
        }
        None => format!(
            "axd: main is ahead of the newest dev build ({version}); building main at {at} locally"
        ),
    }
}

fn behind_line(version: &str, head: &str) -> String {
    format!(
        "axd: main is behind the newest dev build ({version}); building main at {} locally",
        short_sha(head)
    )
}

fn diverged_line(version: &str, head: &str) -> String {
    format!(
        "axd: main has diverged from the newest dev build ({version}); building main at {} locally",
        short_sha(head)
    )
}

enum Relation {
    Ahead(Option<u64>),
    Behind,
    Diverged,
}

fn relation(compare: &github::Compare) -> Relation {
    if compare.ahead_by > 0 && compare.behind_by > 0 || compare.status == "diverged" {
        Relation::Diverged
    } else if compare.behind_by > 0 || compare.status == "behind" {
        Relation::Behind
    } else if compare.ahead_by > 0 {
        Relation::Ahead(Some(compare.ahead_by))
    } else {
        Relation::Ahead(None)
    }
}

/// Lines `--status` adds for main: the commit that is running, when the
/// stored id is a dev version, and whether main's head has moved past it.
pub fn main_status(base: &str, source: &Source, recorded: Option<&str>) -> Vec<String> {
    if source.label != "main" {
        return Vec::new();
    }
    let timeout = Duration::from_secs(2);
    let release = crate::download::platform_asset().and_then(|asset| {
        github::releases(base, timeout)
            .ok()
            .and_then(|list| crate::download::select_dev_release(&list, asset))
    });
    let head = github::commit_sha(base, "main", timeout)
        .ok()
        .and_then(|sha| github::full_sha(&sha));
    let release_sha = release
        .as_ref()
        .and_then(|release| release.commit.clone())
        .or_else(|| recorded_commit(recorded));
    let running = if is_hex_sha(&source.sha) {
        Some(source.sha.clone())
    } else {
        release_sha
    };
    let mut lines = Vec::new();
    if !is_hex_sha(&source.sha)
        && let Some(sha) = running.as_deref()
    {
        lines.push(format!("commit  {}", short_sha(sha)));
    }
    let Some(head) = head else {
        lines.push("main    could not be checked".into());
        return lines;
    };
    let Some(running) = running else {
        lines.push("main    could not be checked".into());
        return lines;
    };
    if same_commit(&running, &head) {
        lines.push("main    matches this build".into());
        return lines;
    }
    let compare = github::compare(base, &running, &head, timeout).ok();
    lines.push(format!(
        "main    {}",
        status_phrase(&head, compare.as_ref())
    ));
    lines
}

fn recorded_commit(recorded: Option<&str>) -> Option<String> {
    let recorded = recorded?;
    github::full_sha(recorded).or_else(|| is_hex_sha(recorded).then(|| recorded.to_string()))
}

fn is_hex_sha(sha: &str) -> bool {
    let sha = sha.trim();
    (7..=40).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

fn status_phrase(head: &str, compare: Option<&github::Compare>) -> String {
    let at = short_sha(head);
    match compare.map(relation) {
        Some(Relation::Ahead(Some(n))) => {
            let word = if n == 1 { "commit" } else { "commits" };
            format!("{n} {word} ahead ({at})")
        }
        Some(Relation::Behind) => format!("behind the dev build ({at})"),
        Some(Relation::Diverged) => format!("diverged from the dev build ({at})"),
        Some(Relation::Ahead(None)) | None => format!("ahead ({at})"),
    }
}

pub fn fallback_line(number: u64, merged: bool) -> String {
    let why = if merged { "merged" } else { "closed" };
    format!("axd: #{number} {why}; falling back to main")
}

fn notice_main_release(
    source: &Source,
    release: &crate::download::DevRelease,
    choice: MainChoice,
) -> Notice {
    match choice {
        MainChoice::Release => {
            if on_this_release(source, release) {
                Notice::None
            } else {
                Notice::Rebuild {
                    label: "main".into(),
                    sha: release.version.clone(),
                }
            }
        }
        MainChoice::Local { sha, line } => {
            if same_commit(&source.sha, &sha) {
                Notice::None
            } else {
                Notice::Local { line, sha }
            }
        }
        MainChoice::Unchecked { line } => {
            if source.dev_version.as_deref() != Some(release.version.as_str()) {
                Notice::Rebuild {
                    label: "main".into(),
                    sha: release.version.clone(),
                }
            } else {
                Notice::Unchecked { line }
            }
        }
    }
}

fn on_this_release(source: &Source, release: &crate::download::DevRelease) -> bool {
    source.dev_version.as_deref() == Some(release.version.as_str())
        || release
            .commit
            .as_deref()
            .is_some_and(|sha| same_commit(&source.sha, sha))
}

pub fn notice_main(built: &str, remote: &str) -> Notice {
    if same_commit(built, remote) {
        Notice::None
    } else {
        Notice::Rebuild {
            label: "main".into(),
            sha: remote.to_string(),
        }
    }
}

pub fn notice_pulls(source: &Source, remote: &[PullStatus]) -> Notice {
    for pin in &source.pulls {
        if let Some(found) = remote.iter().find(|r| r.number == pin.number)
            && (found.merged || found.state == "closed")
        {
            return Notice::Fallback {
                number: pin.number,
                merged: found.merged,
                main_sha: None,
            };
        }
    }
    let mut pulls = source.pulls.clone();
    let mut moved = None;
    for pin in &mut pulls {
        let Some(found) = remote.iter().find(|r| r.number == pin.number) else {
            continue;
        };
        // What GitHub says now decides whether this is a fork, not the
        // state file, which may predate recording it.
        pin.head_repo = found.head_repo.clone();
        if !same_commit(&pin.sha, &found.sha) {
            if moved.is_none() {
                moved = Some(found.sha.clone());
            }
            pin.sha = found.sha.clone();
        }
    }
    if let Some(sha) = moved {
        return Notice::Ahead {
            label: source.label.clone(),
            sha,
            pulls,
        };
    }
    Notice::None
}

/// One short look at the public API. A failure is the caller's to treat as offline.
pub fn inspect(base: &str, source: &Source) -> Result<Notice, String> {
    let timeout = Duration::from_secs(2);
    if source.label == "release" {
        return Ok(Notice::None);
    }
    if source.pulls.is_empty() {
        if let Ok(list) = github::releases(base, timeout)
            && let Some(asset) = crate::download::platform_asset()
            && let Some(release) = crate::download::select_dev_release(&list, asset)
        {
            let choice = main_choice(base, &release.version, release.commit.as_deref(), timeout);
            return Ok(notice_main_release(source, &release, choice));
        }
        let sha = github::commit_sha(base, "main", timeout)?;
        return Ok(notice_main(&source.sha, &sha));
    }
    let mut remote = Vec::new();
    for pin in &source.pulls {
        remote.push(github::pull_status(base, pin.number, timeout)?);
    }
    let mut notice = notice_pulls(source, &remote);
    if let Notice::Fallback { main_sha, .. } = &mut notice {
        *main_sha = github::commit_sha(base, "main", timeout).ok();
    }
    Ok(notice)
}

pub fn age(then: u64, now: u64) -> String {
    let secs = now.saturating_sub(then);
    if secs < 60 {
        "just now".into()
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else {
        format!("{}h ago", secs / 3600)
    }
}

/// Pins for a rebuild job: numbers, and shas when the check already knows them.
pub fn pins_from(source: &Source) -> Vec<Pin> {
    source.pulls.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(label: &str, sha: &str, pulls: Vec<Pin>) -> Source {
        Source {
            label: label.into(),
            sha: sha.into(),
            pulls,
            dev_version: None,
        }
    }

    #[test]
    fn a_moved_pull_asks_for_a_background_rebuild() {
        let chosen = source(
            "#173",
            "1111111aaaaaaaa",
            vec![Pin {
                number: 173,
                sha: "1111111aaaaaaaa".into(),
                head_repo: None,
            }],
        );
        let notice = notice_pulls(
            &chosen,
            &[PullStatus {
                number: 173,
                sha: "abc1234ffff".into(),
                head_repo: Some(github::REPO.into()),
                merged: false,
                state: "open".into(),
            }],
        );
        match notice {
            Notice::Ahead { label, sha, pulls } => {
                assert_eq!(
                    ahead_line(&label, &sha),
                    "axd: #173 has new commits (abc1234); run axd --update to build them"
                );
                assert_eq!(pulls[0].sha, "abc1234ffff");
                assert_eq!(
                    follow_up(&chosen, Notice::Ahead { label, sha, pulls }),
                    FollowUp::Notice(
                        "axd: #173 has new commits (abc1234); run axd --update to build them"
                            .into()
                    )
                );
            }
            other => panic!("{other:?}"),
        }
        let main = source("main", "0000000aaaaaaaa", vec![]);
        match follow_up(
            &main,
            Notice::Rebuild {
                label: "main".into(),
                sha: "deadbeef".into(),
            },
        ) {
            FollowUp::BuildMain { line } => {
                assert!(line.contains("rebuilding main"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_update_takes_the_head_repository_github_reports_now() {
        // Written before head repositories were recorded, then a deleted fork.
        let chosen = source(
            "#173+#180",
            "1111111aaaaaaaa",
            vec![
                Pin {
                    number: 173,
                    sha: "1111111aaaaaaaa".into(),
                    head_repo: None,
                },
                Pin {
                    number: 180,
                    sha: "2222222bbbbbbbb".into(),
                    head_repo: Some("someone/axio".into()),
                },
            ],
        );
        let remote = [
            PullStatus {
                number: 173,
                sha: "abc1234ffff".into(),
                head_repo: Some(github::REPO.into()),
                merged: false,
                state: "open".into(),
            },
            PullStatus {
                number: 180,
                sha: "2222222bbbbbbbb".into(),
                head_repo: None,
                merged: false,
                state: "open".into(),
            },
        ];
        let Notice::Ahead { pulls, .. } = notice_pulls(&chosen, &remote) else {
            panic!("expected new commits");
        };
        assert_eq!(pulls[0].head_repo.as_deref(), Some(github::REPO));
        assert!(!pulls[0].is_fork());
        assert_eq!(pulls[1].head_repo, None);
        assert!(pulls[1].is_fork());
    }

    #[test]
    fn a_merged_pull_falls_back_to_main() {
        let chosen = source(
            "#173",
            "abc1234ffff",
            vec![Pin {
                number: 173,
                sha: "abc1234ffff".into(),
                head_repo: None,
            }],
        );
        let notice = notice_pulls(
            &chosen,
            &[PullStatus {
                number: 173,
                sha: "abc1234ffff".into(),
                head_repo: Some(github::REPO.into()),
                merged: true,
                state: "closed".into(),
            }],
        );
        match notice {
            Notice::Fallback { number, merged, .. } => {
                assert_eq!(
                    fallback_line(number, merged),
                    "axd: #173 merged; falling back to main"
                );
            }
            other => panic!("{other:?}"),
        }
        assert!(!check_due(Some(1_000), 1_000 + HOUR - 1));
        assert!(check_due(Some(1_000), 1_000 + HOUR));
        assert_eq!(format_utc(0), "1970-01-01 00:00:00Z");
    }

    #[test]
    fn inspect_reads_a_local_api() {
        let base = crate::github::fake::serve(vec![
            ("/releases".into(), b"[]".to_vec()),
            (
                "/commits/main".into(),
                br#"{"sha":"deadbeefcafebabe"}"#.to_vec(),
            ),
            (
                "/pulls/173".into(),
                br#"{"number":173,"state":"closed","merged":true,"head":{"sha":"abc1234ffff"}}"#
                    .to_vec(),
            ),
        ]);
        let main = source("main", "0000000aaaaaaaa", vec![]);
        match inspect(&base, &main).unwrap() {
            Notice::Rebuild { label, sha } => {
                assert_eq!(label, "main");
                assert_eq!(short_sha(&sha), "deadbee");
            }
            other => panic!("{other:?}"),
        }
        let pr = source(
            "#173",
            "abc1234ffff",
            vec![Pin {
                number: 173,
                sha: "abc1234ffff".into(),
                head_repo: None,
            }],
        );
        match inspect(&base, &pr).unwrap() {
            Notice::Fallback {
                number,
                merged,
                main_sha,
            } => {
                assert_eq!(number, 173);
                assert!(merged);
                assert_eq!(main_sha.as_deref(), Some("deadbeefcafebabe"));
            }
            other => panic!("{other:?}"),
        }
    }

    fn pad(prefix: &str) -> String {
        let mut sha = prefix.to_string();
        while sha.len() < 40 {
            sha.push('a');
        }
        sha
    }

    fn dev_release(asset: &str, commit: &str) -> Vec<u8> {
        serde_json::json!([{
            "tag_name": "v0.13.2-dev.22",
            "draft": false,
            "prerelease": true,
            "target_commitish": commit,
            "body": "Development build - not a release\n\nCommit `7b6081f`\n",
            "assets": [
                {"name": asset, "browser_download_url": "http://127.0.0.1/axio"},
                {"name": "SHA256SUMS", "browser_download_url": "http://127.0.0.1/SHA256SUMS"}
            ]
        }])
        .to_string()
        .into_bytes()
    }

    fn on_dev_release() -> Source {
        Source {
            label: "main".into(),
            sha: "0.13.2-dev.22".into(),
            pulls: vec![],
            dev_version: Some("0.13.2-dev.22".into()),
        }
    }

    #[test]
    fn main_equal_to_the_dev_release_keeps_that_release() {
        let asset = crate::download::platform_asset().expect("platform asset");
        let sha = pad("7b6081f");
        let base = crate::github::fake::serve(vec![
            ("/releases".into(), dev_release(asset, &sha)),
            (
                "/commits/main".into(),
                format!(r#"{{"sha":"{sha}"}}"#).into_bytes(),
            ),
        ]);
        let source = on_dev_release();
        match inspect(&base, &source).unwrap() {
            Notice::None => {}
            other => panic!("expected the verified dev release, got {other:?}"),
        }
        let text = main_status(&base, &source, None).join("\n");
        assert!(text.contains("commit  7b6081f"), "{text}");
        assert!(text.contains("main    matches this build"), "{text}");
        assert!(!text.contains("ahead"), "{text}");
    }

    #[test]
    fn a_newer_dev_release_is_still_taken_when_main_cannot_be_checked() {
        let asset = crate::download::platform_asset().expect("platform asset");
        let base = crate::github::fake::serve(vec![(
            "/releases".into(),
            dev_release(asset, &pad("7b6081f")),
        )]);
        let older = source("main", "0000000aaaaaaaa", vec![]);
        match inspect(&base, &older).unwrap() {
            Notice::Rebuild { label, sha } => {
                assert_eq!(label, "main");
                assert_eq!(sha, "0.13.2-dev.22");
            }
            other => panic!("expected the newer dev release, got {other:?}"),
        }
    }

    #[test]
    fn main_ahead_of_the_dev_release_builds_locally() {
        let asset = crate::download::platform_asset().expect("platform asset");
        let release = pad("7b6081f");
        let head = pad("abc1234");
        let compare = format!("/compare/{release}...{head}");
        let base = crate::github::fake::serve(vec![
            ("/releases".into(), dev_release(asset, &release)),
            (
                "/commits/main".into(),
                format!(r#"{{"sha":"{head}"}}"#).into_bytes(),
            ),
            (
                compare,
                br#"{"status":"ahead","ahead_by":5,"behind_by":0}"#.to_vec(),
            ),
        ]);
        let source = on_dev_release();
        match inspect(&base, &source).unwrap() {
            Notice::Local { line, sha } => {
                assert_eq!(
                    line,
                    "axd: main is 5 commits ahead of the newest dev build (0.13.2-dev.22); building main at abc1234 locally"
                );
                assert_eq!(sha, head);
                assert!(
                    !line.contains("up to date"),
                    "an ahead main was called up to date: {line}"
                );
                match follow_up(&source, Notice::Local { line, sha }) {
                    FollowUp::BuildMain { line } => {
                        assert!(line.contains("5 commits ahead"), "{line}");
                        assert!(line.contains("building main at abc1234 locally"), "{line}");
                    }
                    other => panic!("expected a local build, got {other:?}"),
                }
            }
            other => panic!("expected a local build, got {other:?}"),
        }
    }

    #[test]
    fn main_ahead_without_a_compare_count_omits_the_number() {
        let asset = crate::download::platform_asset().expect("platform asset");
        let release = pad("7b6081f");
        let head = pad("abc1234");
        let base = crate::github::fake::serve(vec![
            ("/releases".into(), dev_release(asset, &release)),
            (
                "/commits/main".into(),
                format!(r#"{{"sha":"{head}"}}"#).into_bytes(),
            ),
        ]);
        let line = match inspect(&base, &on_dev_release()).unwrap() {
            Notice::Local { line, sha } => {
                assert_eq!(sha, head);
                line
            }
            other => panic!("expected a local build, got {other:?}"),
        };
        assert_eq!(
            line,
            "axd: main is ahead of the newest dev build (0.13.2-dev.22); building main at abc1234 locally"
        );
        assert!(!line.contains("commits ahead"), "{line}");
    }

    #[test]
    fn main_behind_or_diverged_from_the_dev_release_builds_locally() {
        let asset = crate::download::platform_asset().expect("platform asset");
        let release = pad("7b6081f");
        let head = pad("abc1234");
        let behind = crate::github::fake::serve(vec![
            ("/releases".into(), dev_release(asset, &release)),
            (
                "/commits/main".into(),
                format!(r#"{{"sha":"{head}"}}"#).into_bytes(),
            ),
            (
                format!("/compare/{release}...{head}"),
                br#"{"status":"behind","ahead_by":0,"behind_by":2}"#.to_vec(),
            ),
        ]);
        match inspect(&behind, &on_dev_release()).unwrap() {
            Notice::Local { line, .. } => assert_eq!(
                line,
                "axd: main is behind the newest dev build (0.13.2-dev.22); building main at abc1234 locally"
            ),
            other => panic!("{other:?}"),
        }
        let diverged = crate::github::fake::serve(vec![
            ("/releases".into(), dev_release(asset, &release)),
            (
                "/commits/main".into(),
                format!(r#"{{"sha":"{head}"}}"#).into_bytes(),
            ),
            (
                format!("/compare/{release}...{head}"),
                br#"{"status":"diverged","ahead_by":1,"behind_by":1}"#.to_vec(),
            ),
        ]);
        match inspect(&diverged, &on_dev_release()).unwrap() {
            Notice::Local { line, .. } => assert_eq!(
                line,
                "axd: main has diverged from the newest dev build (0.13.2-dev.22); building main at abc1234 locally"
            ),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_unreachable_main_api_is_not_called_up_to_date() {
        let asset = crate::download::platform_asset().expect("platform asset");
        let base = crate::github::fake::serve(vec![(
            "/releases".into(),
            dev_release(asset, &pad("7b6081f")),
        )]);
        match inspect(&base, &on_dev_release()).unwrap() {
            Notice::Unchecked { line } => {
                assert_eq!(
                    line,
                    "axd: could not check whether main has moved past 0.13.2-dev.22"
                );
                assert!(!line.contains("up to date"), "{line}");
            }
            other => panic!("expected an unchecked main, got {other:?}"),
        }
        let lines = main_status(&base, &on_dev_release(), None);
        let text = lines.join("\n");
        assert!(text.contains("could not be checked"), "{text}");
        assert!(!text.contains("up to date"), "{text}");
    }

    #[test]
    fn status_names_the_running_commit_and_how_far_main_moved() {
        let asset = crate::download::platform_asset().expect("platform asset");
        let release = pad("7b6081f");
        let head = pad("abc1234");
        let base = crate::github::fake::serve(vec![
            ("/releases".into(), dev_release(asset, &release)),
            (
                "/commits/main".into(),
                format!(r#"{{"sha":"{head}"}}"#).into_bytes(),
            ),
            (
                format!("/compare/{release}...{head}"),
                br#"{"status":"ahead","ahead_by":5,"behind_by":0}"#.to_vec(),
            ),
        ]);
        let source = on_dev_release();
        let lines = main_status(&base, &source, None);
        let text = format!(
            "source  {}\nsha     {}\n{}",
            source.label,
            short_sha(&source.sha),
            lines.join("\n")
        );
        assert!(text.contains("source  main"), "{text}");
        assert!(text.contains("sha     0.13.2-dev.22"), "{text}");
        assert!(text.contains("commit  7b6081f"), "{text}");
        assert!(text.contains("main    5 commits ahead (abc1234)"), "{text}");
    }
}
