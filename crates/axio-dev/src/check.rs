//! Whether the chosen source moved, at most once an hour. The launch that
//! notices prints one line and rebuilds in the background; the next launch
//! uses the new build.

use crate::github::{self, PullStatus};
use crate::state::{Pin, Source};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const HOUR: u64 = 3600;

#[derive(Debug, PartialEq, Eq)]
pub enum Notice {
    None,
    Rebuild {
        label: String,
        sha: String,
    },
    Fallback {
        number: u64,
        merged: bool,
        main_sha: Option<String>,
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
        "ax-dev: rebuilding {label} at {} in the background; next launch uses it",
        short_sha(sha)
    )
}

pub fn fallback_line(number: u64, merged: bool) -> String {
    let why = if merged { "merged" } else { "closed" };
    format!("ax-dev: #{number} {why}; falling back to main")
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
    for pin in &source.pulls {
        if let Some(found) = remote.iter().find(|r| r.number == pin.number)
            && !same_commit(&pin.sha, &found.sha)
        {
            return Notice::Rebuild {
                label: source.label.clone(),
                sha: found.sha.clone(),
            };
        }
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
            if source.dev_version.as_deref() != Some(release.version.as_str()) {
                return Ok(Notice::Rebuild {
                    label: "main".into(),
                    sha: release.version,
                });
            }
            return Ok(Notice::None);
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
            }],
        );
        let notice = notice_pulls(
            &chosen,
            &[PullStatus {
                number: 173,
                sha: "abc1234ffff".into(),
                merged: false,
                state: "open".into(),
            }],
        );
        match notice {
            Notice::Rebuild { label, sha } => {
                assert_eq!(
                    rebuild_line(&label, &sha),
                    "ax-dev: rebuilding #173 at abc1234 in the background; next launch uses it"
                );
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_merged_pull_falls_back_to_main() {
        let chosen = source(
            "#173",
            "abc1234ffff",
            vec![Pin {
                number: 173,
                sha: "abc1234ffff".into(),
            }],
        );
        let notice = notice_pulls(
            &chosen,
            &[PullStatus {
                number: 173,
                sha: "abc1234ffff".into(),
                merged: true,
                state: "closed".into(),
            }],
        );
        match notice {
            Notice::Fallback { number, merged, .. } => {
                assert_eq!(
                    fallback_line(number, merged),
                    "ax-dev: #173 merged; falling back to main"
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
}
