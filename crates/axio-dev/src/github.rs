//! The public GitHub API for axio-sh/axio. No token: pulls and releases are
//! public. The origin is fixed: tests pass a loopback base to each call, and
//! nothing in the environment can point axd at another API.

use crate::picker::{self, Pull};
use serde::Deserialize;
use serde_json::Value;
use std::io::Read;
use std::time::Duration;

const MAX_BYTES: u64 = 256 << 20;

/// The repository axd builds. A pull request whose head is anywhere else is a fork.
pub const REPO: &str = "axio-sh/axio";

/// Whether a pull request with this head repository is a fork. A missing
/// head repository, as GitHub gives for a deleted fork, is one too.
pub fn is_fork(head_repo: Option<&str>) -> bool {
    !head_repo.is_some_and(|repo| repo.eq_ignore_ascii_case(REPO))
}

/// `head.repo.full_name` of a pull request; `None` when `head.repo` is null.
fn head_repo(pull: &Value) -> Option<String> {
    pull["head"]["repo"]["full_name"]
        .as_str()
        .map(str::to_string)
}

pub fn api_base() -> String {
    "https://api.github.com".into()
}

pub fn open_pulls(base: &str) -> Result<Vec<Pull>, String> {
    let timeout = Duration::from_secs(15);
    let mut url = format!(
        "{}/repos/axio-sh/axio/pulls?state=open&per_page=100",
        base.trim_end_matches('/')
    );
    let mut pulls = Vec::new();
    for _ in 0..5 {
        let (body, link) = get(&url, timeout, true)?;
        let text = String::from_utf8(body).map_err(|_| format!("{url}: response was not utf-8"))?;
        let value: Value = serde_json::from_str(&text).map_err(|e| format!("pulls: {e}"))?;
        pulls.extend(parse_pulls(&value)?);
        let Some(next) = next_link(&link) else {
            break;
        };
        if !next.starts_with("http://") && !next.starts_with("https://") {
            break;
        }
        url = next;
    }
    pulls.sort_by_key(|pr| pr.number);
    pulls.retain(|pr| pr.state == "open" || pr.state.is_empty());
    Ok(pulls)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compare {
    pub status: String,
    pub ahead_by: u64,
    pub behind_by: u64,
}

/// The most files GitHub lists in a comparison; a list this long may be cut.
pub const LISTED: usize = 300;

/// `base...head` on the public compare API. `ahead_by` is how many commits
/// `head` is ahead of `base`.
pub fn compare(base: &str, from: &str, to: &str, timeout: Duration) -> Result<Compare, String> {
    let url = format!(
        "{}/repos/axio-sh/axio/compare/{from}...{to}",
        base.trim_end_matches('/')
    );
    let (body, _) = get(&url, timeout, true)?;
    let text = String::from_utf8(body).map_err(|_| format!("{url}: response was not utf-8"))?;
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("compare: {e}"))?;
    Ok(Compare {
        status: value["status"].as_str().unwrap_or("").to_string(),
        ahead_by: value["ahead_by"].as_u64().unwrap_or(0),
        behind_by: value["behind_by"].as_u64().unwrap_or(0),
    })
}

#[derive(Deserialize)]
struct FilesReply {
    status: String,
    ahead_by: u64,
    behind_by: u64,
    files: Vec<FileEntry>,
}

#[derive(Deserialize)]
struct FileEntry {
    filename: String,
    #[serde(default)]
    previous_filename: Option<String>,
}

/// Every path `from...to` changed, a renamed file under both names (a file
/// moved out of a folder changed that folder too). The answer must be
/// complete and agree with itself: a known status, both counts, a `files`
/// array whose entries each name a file, and counts that fit the status.
/// Anything else is an error, which callers read as "may change anything".
pub fn changed_files(
    base: &str,
    from: &str,
    to: &str,
    timeout: Duration,
) -> Result<Vec<String>, String> {
    let url = format!(
        "{}/repos/axio-sh/axio/compare/{from}...{to}",
        base.trim_end_matches('/')
    );
    let (body, _) = get(&url, timeout, true)?;
    let reply: FilesReply = serde_json::from_slice(&body).map_err(|e| format!("compare: {e}"))?;
    let (ahead, behind, listed) = (reply.ahead_by, reply.behind_by, !reply.files.is_empty());
    let consistent = match reply.status.as_str() {
        "identical" => ahead == 0 && behind == 0 && !listed,
        "ahead" => ahead > 0 && behind == 0,
        "behind" => ahead == 0 && behind > 0 && !listed,
        "diverged" => ahead > 0 && behind > 0,
        _ => false,
    };
    if !consistent {
        return Err(format!(
            "compare: an answer that does not add up ({} ahead {ahead} behind {behind})",
            reply.status
        ));
    }
    let mut paths = Vec::new();
    for file in reply.files {
        if file.filename.is_empty() {
            return Err("compare: a file without a name".into());
        }
        paths.push(file.filename);
        paths.extend(file.previous_filename.filter(|p| !p.is_empty()));
    }
    Ok(paths)
}

/// Marks each pull request whose files, compared with main, change nothing
/// the binary is built from. A pull whose files cannot be listed keeps
/// `changes_binary`.
pub fn mark_binary_changes(base: &str, pulls: &mut [Pull]) {
    let timeout = Duration::from_secs(15);
    // A few at a time: one request each, on the unauthenticated rate limit.
    for chunk in pulls.chunks_mut(8) {
        std::thread::scope(|scope| {
            let asks: Vec<_> = chunk
                .iter()
                .map(|pr| {
                    let sha = full_sha(&pr.sha);
                    scope.spawn(move || {
                        let sha = sha?;
                        changed_files(base, "main", &sha, timeout).ok()
                    })
                })
                .collect();
            for (pr, ask) in chunk.iter_mut().zip(asks) {
                if let Ok(Some(files)) = ask.join() {
                    pr.changes_binary = picker::changes_binary(&files);
                }
            }
        });
    }
}

pub fn commit_sha(base: &str, rev: &str, timeout: Duration) -> Result<String, String> {
    let url = format!(
        "{}/repos/axio-sh/axio/commits/{rev}",
        base.trim_end_matches('/')
    );
    let (body, _) = get(&url, timeout, true)?;
    let text = String::from_utf8(body).map_err(|_| format!("{url}: response was not utf-8"))?;
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("commit: {e}"))?;
    value["sha"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "commit has no sha".into())
}

pub struct PullStatus {
    pub number: u64,
    pub sha: String,
    pub head_repo: Option<String>,
    pub merged: bool,
    pub state: String,
}

/// A full git commit id: forty hexadecimal digits. Short ids are for display.
pub fn full_sha(sha: &str) -> Option<String> {
    let sha = sha.trim().to_ascii_lowercase();
    if sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(sha)
    } else {
        None
    }
}

pub fn pull_status(base: &str, number: u64, timeout: Duration) -> Result<PullStatus, String> {
    let url = format!(
        "{}/repos/axio-sh/axio/pulls/{number}",
        base.trim_end_matches('/')
    );
    let (body, _) = get(&url, timeout, true)?;
    let text = String::from_utf8(body).map_err(|_| format!("{url}: response was not utf-8"))?;
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("pull: {e}"))?;
    Ok(PullStatus {
        number: value["number"].as_u64().unwrap_or(number),
        sha: value["head"]["sha"].as_str().unwrap_or("").to_string(),
        head_repo: head_repo(&value),
        merged: value["merged"].as_bool().unwrap_or(false),
        state: value["state"].as_str().unwrap_or("").to_string(),
    })
}

pub fn releases(base: &str, timeout: Duration) -> Result<Value, String> {
    let url = format!(
        "{}/repos/axio-sh/axio/releases?per_page=30",
        base.trim_end_matches('/')
    );
    let (body, _) = get(&url, timeout, true)?;
    let text = String::from_utf8(body).map_err(|_| format!("{url}: response was not utf-8"))?;
    serde_json::from_str(&text).map_err(|e| format!("releases: {e}"))
}

pub fn get_text(url: &str, timeout: Duration) -> Result<String, String> {
    let (body, _) = get(url, timeout, false)?;
    String::from_utf8(body).map_err(|_| format!("{url}: response was not utf-8"))
}

pub fn get_bytes(url: &str, timeout: Duration) -> Result<Vec<u8>, String> {
    Ok(get(url, timeout, false)?.0)
}

fn get(url: &str, timeout: Duration, api: bool) -> Result<(Vec<u8>, String), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .https_only(url.starts_with("https://"))
        .timeout_global(Some(timeout))
        .max_redirects(5)
        .build()
        .into();
    let accept = if api {
        "application/vnd.github+json"
    } else {
        "application/octet-stream"
    };
    let resp = agent
        .get(url)
        .header("user-agent", "axd")
        .header("accept", accept)
        .call()
        .map_err(|e| format!("{url}: {e}"))?;
    let status = resp.status().as_u16();
    let link = resp
        .headers()
        .get("link")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if !(200..300).contains(&status) {
        return Err(format!("{url}: HTTP {status}"));
    }
    let mut body = Vec::new();
    resp.into_body()
        .into_reader()
        .take(MAX_BYTES)
        .read_to_end(&mut body)
        .map_err(|e| format!("{url}: {e}"))?;
    Ok((body, link))
}

fn parse_pulls(value: &Value) -> Result<Vec<Pull>, String> {
    let list = value.as_array().ok_or("pull list was not an array")?;
    let mut out = Vec::new();
    for item in list {
        let number = item["number"].as_u64().ok_or("pull has no number")?;
        out.push(Pull {
            number,
            title: item["title"].as_str().unwrap_or("").to_string(),
            author: item["user"]["login"]
                .as_str()
                .unwrap_or("unknown")
                .to_string(),
            draft: item["draft"].as_bool().unwrap_or(false),
            state: item["state"].as_str().unwrap_or("open").to_string(),
            sha: item["head"]["sha"].as_str().unwrap_or("").to_string(),
            head_repo: head_repo(item),
            changes_binary: true,
        });
    }
    Ok(out)
}

fn next_link(header: &str) -> Option<String> {
    header.split(',').find_map(|part| {
        let part = part.trim();
        if !part.contains("rel=\"next\"") {
            return None;
        }
        let url = part.split('<').nth(1)?.split('>').next()?;
        Some(url.to_string())
    })
}

/// A loopback server for tests. `serve_with` builds the bodies once the base
/// URL is known, so a release can point at its own asset URLs.
#[cfg(test)]
pub mod fake {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    pub fn serve(files: Vec<(String, Vec<u8>)>) -> String {
        serve_with(move |_| files)
    }

    pub fn serve_with(make: impl FnOnce(&str) -> Vec<(String, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let files = make(&base);
        std::thread::spawn(move || {
            for _ in 0..12 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut reader = BufReader::new(match stream.try_clone() {
                    Ok(s) => s,
                    Err(_) => continue,
                });
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                let path = head.split_whitespace().nth(1).unwrap_or("/");
                let path = path.split('?').next().unwrap_or(path);
                let body = files
                    .iter()
                    .find(|(key, _)| path.ends_with(key.as_str()))
                    .map(|(_, body)| body.as_slice())
                    .unwrap_or(b"");
                let header = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(body);
            }
        });
        base
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn repository_names_match_without_regard_to_case() {
        // GitHub repository paths are case-insensitive, so a recased name is
        // the same repository, not a fork.
        assert!(!is_fork(Some("axio-sh/Axio")));
        assert!(!is_fork(Some("AXIO-SH/AXIO")));
        assert!(is_fork(Some("axio-sh/axio-fork")));
        assert!(is_fork(Some("someone/axio")));
        assert!(is_fork(None));
    }
    use super::*;

    /// Prints `api_base()` when run as the child of the test below.
    #[test]
    fn api_base_in_a_child() {
        if std::env::var_os("AX_DEV_API_PROBE").is_some() {
            println!("API={}", api_base());
        }
    }

    #[test]
    fn the_environment_cannot_move_the_api_origin() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "github::tests::api_base_in_a_child",
                "--nocapture",
            ])
            .env("AX_DEV_API_PROBE", "1")
            .env("AXIO_DEV_API", "http://127.0.0.1:9")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{text}");
        assert!(
            text.contains("API=https://api.github.com\n"),
            "the API origin followed the environment: {text}"
        );
    }

    #[test]
    fn a_pull_records_its_head_repository_and_one_from_elsewhere_is_a_fork() {
        let list = serde_json::json!([
            {"number": 173, "head": {"sha": "a", "repo": {"full_name": "axio-sh/axio"}}},
            {"number": 180, "head": {"sha": "b", "repo": {"full_name": "someone/axio"}}},
        ]);
        let pulls = parse_pulls(&list).unwrap();
        assert_eq!(pulls[0].head_repo.as_deref(), Some("axio-sh/axio"));
        assert!(!pulls[0].pin().is_fork());
        assert_eq!(pulls[1].head_repo.as_deref(), Some("someone/axio"));
        assert!(pulls[1].pin().is_fork());
        // The branch name is not what decides.
        assert!(is_fork(Some("someone/axio-sh")));
        assert!(!is_fork(Some(REPO)));
    }

    #[test]
    fn a_null_head_repository_counts_as_a_fork() {
        let list = serde_json::json!([
            {"number": 181, "head": {"sha": "c", "ref": "main", "repo": null}},
        ]);
        let pulls = parse_pulls(&list).unwrap();
        assert_eq!(pulls[0].head_repo, None);
        assert!(pulls[0].pin().is_fork());
        let refused = picker::fork_policy(&[pulls[0].pin()], false).unwrap_err();
        assert!(
            refused.starts_with("#181 comes from a fork (deleted repository)"),
            "{refused}"
        );
        let base = fake::serve(vec![(
            "/pulls/181".into(),
            br#"{"number":181,"state":"open","head":{"sha":"c","repo":null}}"#.to_vec(),
        )]);
        let status = pull_status(&base, 181, Duration::from_secs(5)).unwrap();
        assert_eq!(status.head_repo, None);
        let base = fake::serve(vec![(
            "/pulls/173".into(),
            br#"{"number":173,"state":"open","head":{"sha":"a","repo":{"full_name":"axio-sh/axio"}}}"#.to_vec(),
        )]);
        let status = pull_status(&base, 173, Duration::from_secs(5)).unwrap();
        assert_eq!(status.head_repo.as_deref(), Some(REPO));
    }

    #[test]
    fn a_comparison_lists_every_path_it_changed_including_renames() {
        let body = br#"{"status":"ahead","ahead_by":2,"behind_by":0,"files":[
            {"filename":".github/workflows/ci.yml","status":"modified"},
            {"filename":"crates/axio-core/src/new.rs","status":"renamed",
             "previous_filename":"crates/axio-dev/src/old.rs"}]}"#;
        let base = fake::serve(vec![("/compare/a...b".into(), body.to_vec())]);
        let got = changed_files(&base, "a", "b", Duration::from_secs(5)).unwrap();
        assert_eq!(
            got,
            [
                ".github/workflows/ci.yml",
                "crates/axio-core/src/new.rs",
                "crates/axio-dev/src/old.rs"
            ]
        );
    }

    #[test]
    fn a_pull_whose_files_are_not_known_still_counts_as_a_change() {
        let ci = "c".repeat(40);
        let core = "d".repeat(40);
        let unknown = "e".repeat(40);
        let base = fake::serve(vec![
            (
                format!("/compare/main...{ci}"),
                br#"{"status":"ahead","ahead_by":1,"behind_by":0,"files":[{"filename":".github/workflows/ci.yml"}]}"#.to_vec(),
            ),
            (
                format!("/compare/main...{core}"),
                br#"{"status":"ahead","ahead_by":1,"behind_by":0,"files":[{"filename":"crates/axio-core/src/agent.rs"}]}"#
                    .to_vec(),
            ),
        ]);
        let pull = |number: u64, sha: &str| Pull {
            number,
            title: String::new(),
            author: String::new(),
            draft: false,
            state: "open".into(),
            sha: sha.into(),
            head_repo: Some(REPO.into()),
            changes_binary: true,
        };
        let mut pulls = vec![
            pull(1, &ci),
            pull(2, &core),
            pull(3, &unknown),
            pull(4, "short"),
        ];
        mark_binary_changes(&base, &mut pulls);
        let marks: Vec<bool> = pulls.iter().map(|p| p.changes_binary).collect();
        assert_eq!(marks, [false, true, true, true]);
    }

    #[test]
    fn an_incomplete_or_inconsistent_comparison_counts_as_a_binary_change() {
        let bodies: Vec<(String, &[u8])> = vec![
            // A complete answer that changes only CI: the control.
            (
                "a".repeat(40),
                br#"{"status":"ahead","ahead_by":1,"behind_by":0,"files":[{"filename":".github/x.yml"}]}"#,
            ),
            ("b".repeat(40), br#"{"status":"ahead","ahead_by":1,"behind_by":0}"#),
            ("c".repeat(40), br#"{"ahead_by":1,"behind_by":0,"files":[]}"#),
            ("d".repeat(40), br#"{"status":"sideways","ahead_by":1,"behind_by":0,"files":[]}"#),
            (
                "e".repeat(40),
                br#"{"status":"ahead","ahead_by":1,"behind_by":0,"files":[{"name":"x"}]}"#,
            ),
            (
                "f".repeat(40),
                br#"{"status":"identical","ahead_by":0,"behind_by":0,"files":[{"filename":"README.md"}]}"#,
            ),
            (
                "0".repeat(40),
                br#"{"status":"ahead","ahead_by":0,"behind_by":0,"files":[{"filename":"README.md"}]}"#,
            ),
            ("1".repeat(40), br#"{"status":"ahead","ahead_by":1,"behind_by":0,"files":{}}"#),
        ];
        let base = fake::serve(
            bodies
                .iter()
                .map(|(sha, body)| (format!("/compare/main...{sha}"), body.to_vec()))
                .collect(),
        );
        let mut pulls: Vec<Pull> = bodies
            .iter()
            .enumerate()
            .map(|(i, (sha, _))| Pull {
                number: i as u64,
                title: String::new(),
                author: String::new(),
                draft: false,
                state: "open".into(),
                sha: sha.clone(),
                head_repo: Some(REPO.into()),
                changes_binary: true,
            })
            .collect();
        mark_binary_changes(&base, &mut pulls);
        let marks: Vec<bool> = pulls.iter().map(|p| p.changes_binary).collect();
        assert_eq!(marks, [false, true, true, true, true, true, true, true]);
    }
}
