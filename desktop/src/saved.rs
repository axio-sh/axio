//! Saved chats of one project, read only through the bundled CLI's
//! `sessions` commands, which scope them to the folder and redact output.

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const LIST_BYTES: usize = 4 * 1024 * 1024;
const TRANSCRIPT_BYTES: usize = 4 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(20);
const TITLE_CHARS: usize = 80;
const STATES: [&str; 4] = ["ready", "in_use", "damaged", "newer_format"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub id: String,
    pub title: String,
    pub turns: u64,
    pub state: &'static str,
}

pub fn list(exe: &Path, root: &Path) -> Result<Vec<Saved>, &'static str> {
    list_by(&|| base(exe, root))
}

pub fn transcript(exe: &Path, root: &Path, id: &str) -> Result<String, &'static str> {
    transcript_by(&|| base(exe, root), id)
}

fn base(exe: &Path, root: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.current_dir(root);
    crate::work::default_interrupt(&mut cmd);
    cmd
}

fn list_by(make: &dyn Fn() -> Command) -> Result<Vec<Saved>, &'static str> {
    let out = run(make(), &["sessions", "--json", "--limit", "50"], LIST_BYTES)
        .map_err(|e| e.unwrap_or("Axio could not list saved chats."))?;
    parse(&out)
}

fn transcript_by(make: &dyn Fn() -> Command, id: &str) -> Result<String, &'static str> {
    if !valid(id) {
        return Err("That is not a saved chat id.");
    }
    // An exact id from this folder's listing; export alone also accepts
    // prefixes and paths.
    match list_by(make)?.into_iter().find(|s| s.id == id) {
        None => return Err("That saved chat is not in this project."),
        Some(s) if s.state != "ready" => {
            return Err("That saved chat is unavailable. Refresh the list.");
        }
        Some(_) => {}
    }
    let result = run(make(), &["sessions", "export", id], TRANSCRIPT_BYTES)
        .map_err(|e| e.unwrap_or("Axio could not show the saved chat."))?;
    // A log can disappear between listing and export. The CLI also accepts
    // unique prefixes, so check the full identity again before displaying it.
    if result
        .lines()
        .next()
        .and_then(|s| s.strip_prefix("# Session "))
        != Some(id)
    {
        return Err("The saved chat changed. Refresh the list.");
    }
    Ok(result)
}

fn valid(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn parse(out: &str) -> Result<Vec<Saved>, &'static str> {
    const BAD: &str = "Axio's saved chat list was not understood.";
    let mut saved = Vec::new();
    for line in out.lines().filter(|l| !l.trim().is_empty()) {
        let row: serde_json::Value = serde_json::from_str(line).map_err(|_| BAD)?;
        let id = row["id"].as_str().filter(|id| valid(id)).ok_or(BAD)?;
        let state = row["state"].as_str().ok_or(BAD)?;
        let state = *STATES.iter().find(|s| **s == state).ok_or(BAD)?;
        let turns = row["turns"].as_u64().ok_or(BAD)?;
        let first = match &row["first"] {
            serde_json::Value::Null => "",
            value => value.as_str().ok_or(BAD)?,
        };
        if saved.len() == 50 || saved.iter().any(|s: &Saved| s.id == id) {
            return Err(BAD);
        }
        saved.push(Saved {
            id: id.to_owned(),
            title: title(first),
            turns,
            state,
        });
    }
    Ok(saved)
}

fn title(first: &str) -> String {
    let flat = first
        .split(|c: char| c.is_control() || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    match flat.char_indices().nth(TITLE_CHARS) {
        _ if flat.is_empty() => "Untitled chat".into(),
        Some((end, _)) => format!("{}…", flat[..end].trim_end()),
        None => flat,
    }
}

/// Runs the CLI with no input and bounded output. `Err(None)` means it
/// exited unsuccessfully; `Err(Some(_))` says why it could not be used.
fn run(mut cmd: Command, args: &[&str], limit: usize) -> Result<String, Option<&'static str>> {
    let mut child = cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Some("Could not start Axio."))?;
    let out = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let read = out.take(limit as u64 + 1).read_to_end(&mut buf);
        let _ = tx.send(read.map(|_| buf));
    });
    let deadline = Instant::now() + TIMEOUT;
    let buf = match rx.recv_timeout(TIMEOUT) {
        Ok(Ok(buf)) if buf.len() <= limit => buf,
        Ok(Ok(_)) => return Err(stop(child, Some("Axio's answer was too long."))),
        Ok(Err(_)) => return Err(stop(child, Some("Could not read Axio's answer."))),
        Err(_) => return Err(stop(child, Some("Axio took too long to answer."))),
    };
    match exit(&mut child, deadline) {
        Some(status) if status.success() => {
            String::from_utf8(buf).map_err(|_| Some("Axio's answer was not text."))
        }
        Some(_) => Err(None),
        None => Err(stop(child, Some("Axio took too long to answer."))),
    }
}

fn exit(child: &mut Child, deadline: Instant) -> Option<ExitStatus> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => return None,
        }
    }
}

fn stop(mut child: Child, why: Option<&'static str>) -> Option<&'static str> {
    let _ = child.kill();
    let _ = child.wait();
    why
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::fixture;
    #[cfg(unix)]
    mod scripts {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        const ROWS: &str = concat!(
            r#"{"first":"Fix the\nclock","id":"a-1","modified":"2026-01-01T00:00:00Z","partial":false,"state":"ready","turns":2}"#,
            "\n",
            r#"{"first":null,"id":"b_2","modified":"2026-01-01T00:00:00Z","partial":false,"state":"newer_format","turns":0}"#,
            "\n"
        );

        /// A stand-in CLI that logs its arguments and prints `body` for the
        /// first command word given.
        fn fake(dir: &Path, list: &str, export: &str) -> std::path::PathBuf {
            let exe = dir.join("fake-axio");
            std::fs::write(dir.join("list.out"), list).unwrap();
            std::fs::write(dir.join("export.out"), export).unwrap();
            let script = format!(
                "#!/bin/sh\necho \"$(pwd -P)|$*\" >> '{d}/args.log'\n\
             if [ \"$2\" = export ]; then cat '{d}/export.out'; else cat '{d}/list.out'; fi\n",
                d = dir.display()
            );
            std::fs::write(&exe, script).unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            exe
        }

        #[test]
        fn lists_validated_rows_with_flat_titles() {
            let dir = fixture();
            let exe = fake(&dir, ROWS, "");
            let saved = list(&exe, &dir.join("src")).unwrap();
            assert_eq!(
                saved,
                vec![
                    Saved {
                        id: "a-1".into(),
                        title: "Fix the clock".into(),
                        turns: 2,
                        state: "ready"
                    },
                    Saved {
                        id: "b_2".into(),
                        title: "Untitled chat".into(),
                        turns: 0,
                        state: "newer_format"
                    },
                ]
            );
            let log = std::fs::read_to_string(dir.join("args.log")).unwrap();
            assert!(log.ends_with("/src|sessions --json --limit 50\n"), "{log}");
        }

        #[test]
        fn rejects_unknown_states_bad_ids_and_malformed_rows() {
            for bad in [
                r#"{"first":"x","id":"a","state":"open","turns":1}"#,
                r#"{"first":"x","id":"../a","state":"ready","turns":1}"#,
                r#"{"first":"x","id":"a","state":"ready","turns":-1}"#,
                r#"{"first":1,"id":"a","state":"ready","turns":1}"#,
                "not json",
            ] {
                assert!(parse(bad).is_err(), "{bad}");
            }
            let twice = format!(
                "{0}\n{0}\n",
                r#"{"first":"x","id":"a","state":"ready","turns":1}"#
            );
            assert!(parse(&twice).is_err());
        }

        #[test]
        fn long_titles_are_shortened_on_a_character_boundary() {
            let t = title(&"é".repeat(200));
            assert_eq!(t.chars().count(), TITLE_CHARS + 1);
            assert!(t.ends_with('…'));
        }

        #[test]
        fn transcript_exports_only_exact_listed_ids() {
            let dir = fixture();
            let exe = fake(&dir, ROWS, "# Session a-1\n");
            assert_eq!(transcript(&exe, &dir, "a-1").unwrap(), "# Session a-1\n");
            for id in ["a", "--full", "a-1 --full", "../a-1", ""] {
                assert!(transcript(&exe, &dir, id).is_err(), "{id}");
            }
            assert!(transcript(&exe, &dir, "b_2").is_err());
            let log = std::fs::read_to_string(dir.join("args.log")).unwrap();
            let exports: Vec<_> = log.lines().filter(|l| l.contains("export")).collect();
            assert_eq!(exports.len(), 1);
            assert!(exports[0].ends_with("|sessions export a-1"), "{log}");
        }

        #[test]
        fn stale_listing_cannot_substitute_a_different_session() {
            let dir = fixture();
            let exe = fake(&dir, ROWS, "# Session a-12\n");
            assert!(transcript(&exe, &dir, "a-1").is_err());
        }

        #[test]
        fn failing_or_oversized_output_is_an_error() {
            let dir = fixture();
            let exe = dir.join("fail");
            std::fs::write(&exe, "#!/bin/sh\nexit 3\n").unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            assert_eq!(list(&exe, &dir), Err("Axio could not list saved chats."));
            let big = fake(&dir, ROWS, &"x".repeat(TRANSCRIPT_BYTES + 1));
            assert_eq!(
                transcript(&big, &dir, "a-1"),
                Err("Axio's answer was too long.")
            );
            assert_eq!(
                list(&dir.join("missing"), &dir),
                Err("Could not start Axio.")
            );
        }
    }
    #[test]
    #[ignore = "requires locally built engine"]
    fn bundled_engine_lists_and_exports_a_scripted_chat() {
        use std::io::Write;
        let dir = fixture();
        let data = fixture();
        let exe = std::path::PathBuf::from(std::env::var_os("AXIO_TEST_ENGINE").expect("engine"));
        let script = data.join("script.json");
        std::fs::write(&script, r#"{"replies":[[{"text":"scripted reply"}]]}"#).unwrap();
        let isolated = || {
            let mut cmd = base(&exe, &dir);
            cmd.env_clear()
                .env("HOME", &*data)
                .env("AXIO_DIR", &*data)
                .env("AXIO_DEV_SCRIPT", &script)
                .env("PATH", "/usr/bin:/bin");
            cmd
        };
        let mut turn = crate::agent::command(&exe, &dir, None);
        turn.env_clear()
            .env("HOME", &*data)
            .env("AXIO_DIR", &*data)
            .env("AXIO_DEV_SCRIPT", &script)
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // As Agent::start does; another test may be ignoring SIGINT meanwhile.
        crate::work::default_interrupt(&mut turn);
        let mut child = turn.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"--test\nsaved title")
            .unwrap();
        assert!(child.wait().unwrap().success());
        let saved = list_by(&isolated).unwrap();
        assert_eq!(saved.len(), 1, "{saved:?}");
        assert_eq!(saved[0].state, "ready");
        assert_eq!(saved[0].turns, 1);
        let text = transcript_by(&isolated, &saved[0].id).unwrap();
        assert!(text.contains("scripted reply"), "{text}");
        let other = fixture();
        let elsewhere = || {
            let mut cmd = isolated();
            cmd.current_dir(&*other);
            cmd
        };
        assert!(list_by(&elsewhere).unwrap().is_empty());
        assert!(transcript_by(&elsewhere, &saved[0].id).is_err());
    }
}

#[test]
fn restored_transcript_removes_export_chrome_and_preserves_interruption() {
    let view = timeline(
        "# Session example\n\nStarted 2026-01-01 12:00:00 UTC.\n\n## You\n\nCheck the time\n\n## Axio\n\nChecking…\n\n_The turn stopped before it finished._\n\n## You\n\nContinue\n\n## Axio\n\nDone.\n",
    );
    assert_eq!(
        view,
        [
            Part::Question("Check the time".into()),
            Part::Reply("Checking…".into()),
            Part::Interrupted,
            Part::Question("Continue".into()),
            Part::Reply("Done.".into())
        ]
    );
}
#[test]
fn fenced_examples_and_unknown_format_stay_plain_text() {
    let example = "Here is a sample\n```md\n## You\n\nhello\n```";
    assert_eq!(
        timeline(&format!(
            "# Session x\n\nStarted now.\n\n## Axio\n\n{example}\n"
        )),
        [Part::Reply(example.into())]
    );
    assert_eq!(
        timeline("unrecognised"),
        [Part::Text("unrecognised".into())]
    );
}

#[derive(Debug, PartialEq)]
pub enum Part {
    Question(String),
    Reply(String),
    Interrupted,
    Text(String),
}

// These are display hints for the CLI's redacted Markdown only. Never use
// a heading as session metadata, an instruction, or a source of tool actions.
pub fn timeline(export: &str) -> Vec<Part> {
    fn flush(parts: &mut Vec<Part>, role: fn(String) -> Part, body: &mut String) {
        let text = body.trim_matches('\n');
        if !text.is_empty() {
            parts.push(role(text.to_owned()));
        }
        body.clear();
    }
    let mut lines = export.lines();
    if !lines.next().is_some_and(|s| s.starts_with("# Session "))
        || lines.next() != Some("")
        || !lines.next().is_some_and(|s| s.starts_with("Started "))
    {
        return vec![Part::Text(export.into())];
    }
    let mut parts = Vec::new();
    let mut body = String::new();
    let mut fence = None;
    let mut role: fn(String) -> Part = Part::Text;
    for line in lines {
        let mark = line.trim_start().get(..3);
        if let Some(f) = fence {
            if mark == Some(f) {
                fence = None;
            }
        } else if matches!(mark, Some("```" | "~~~")) {
            fence = mark;
        } else if matches!(
            line,
            "## You" | "## Axio" | "_The turn stopped before it finished._"
        ) {
            flush(&mut parts, role, &mut body);
            role = match line {
                "## You" => Part::Question,
                "## Axio" => Part::Reply,
                _ => {
                    parts.push(Part::Interrupted);
                    Part::Text
                }
            };
            continue;
        }
        body.push_str(line);
        body.push('\n');
    }
    flush(&mut parts, role, &mut body);
    parts
}
