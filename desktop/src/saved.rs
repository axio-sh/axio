//! Saved chats of one project, read only through the bundled CLI's
//! `sessions` commands, which scope them to the folder and redact output.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

const LIST_BYTES: usize = 4 * 1024 * 1024;
const TRANSCRIPT_BYTES: usize = 2 * 1024 * 1024;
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

const PAGE: usize = 50;

#[derive(Clone, Copy, Debug)]
pub enum Direction {
    Newer,
    Older,
}

#[derive(Debug, PartialEq)]
pub struct Page {
    pub rows: Vec<Saved>,
    pub offset: usize,
    next: Option<String>,
}

impl Page {
    pub fn offset_for(&self, direction: Direction) -> Option<usize> {
        match direction {
            Direction::Newer => self.offset.checked_sub(PAGE),
            Direction::Older => self
                .next
                .as_ref()
                .and_then(|_| self.offset.checked_add(PAGE)),
        }
    }

    // The CLI sorts by last write. A new or resumed session between
    // requests can move the boundary in either direction.
    pub fn adjacent(&self, other: &Self) -> bool {
        let (first, second) = if self.offset < other.offset {
            (self, other)
        } else {
            (other, self)
        };
        first.offset_for(Direction::Older) == Some(second.offset)
            && second
                .rows
                .first()
                .is_some_and(|s| Some(&s.id) == first.next.as_ref())
            && !first
                .rows
                .iter()
                .any(|a| second.rows.iter().any(|b| a.id == b.id))
    }
}

pub fn list(
    exe: &Path,
    root: &Path,
    query: Option<&str>,
    offset: usize,
) -> Result<Page, &'static str> {
    listing(&|| base(exe, root), query, offset)
}

pub fn transcript(
    exe: &Path,
    root: &Path,
    id: &str,
    query: Option<&str>,
    offset: usize,
) -> Result<Transcript, &'static str> {
    transcript_by(&|| base(exe, root), id, query, offset)
}

pub fn selected(exe: &Path, root: &Path, keys: &[String]) -> Result<Vec<Saved>, &'static str> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let out = run(
        base(exe, root),
        &["sessions", "--json", "--select-stdin", "--limit", "128"],
        LIST_BYTES,
        Some(&keys.join("\n")),
        None,
    )
    .map_err(|e| e.unwrap_or("Could not read organized chats. Refresh history."))?;
    selected_rows(&out, keys)
}

fn selected_rows(out: &str, keys: &[String]) -> Result<Vec<Saved>, &'static str> {
    let rows = parse_rows(out, keys.len().min(128))?;
    if rows
        .iter()
        .any(|r| !keys.contains(&crate::drafts::fingerprint(r.id.as_bytes())))
    {
        return Err("Unexpected session in the saved chat list.");
    }
    Ok(rows)
}

pub fn transcript_selected(
    exe: &Path,
    root: &Path,
    id: &str,
    query: Option<&str>,
) -> Result<Transcript, &'static str> {
    let rows = selected(exe, root, &[crate::drafts::fingerprint(id.as_bytes())])?;
    export(&|| base(exe, root), id, rows, query)
}

fn base(exe: &Path, root: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.current_dir(root);
    crate::work::default_interrupt(&mut cmd);
    cmd
}

fn listing(
    make: &dyn Fn() -> Command,
    query: Option<&str>,
    offset: usize,
) -> Result<Page, &'static str> {
    if query.is_some_and(|text| {
        text.trim().is_empty() || text.len() > 4096 || text.chars().any(char::is_control)
    }) {
        return Err("Search for a single line of up to 4 KiB.");
    }
    let limit = (PAGE + 1).to_string();
    let start = offset.to_string();
    let mut args = vec!["sessions", "--json", "--limit", &limit, "--offset", &start];
    if query.is_some() {
        args.push("--search-stdin");
    }
    let out = run(make(), &args, LIST_BYTES, query, None).map_err(|e| {
        e.unwrap_or(if query.is_some() {
            "Axio could not search saved prompts."
        } else {
            "Axio could not list saved chats."
        })
    })?;
    parse(&out, offset)
}

fn transcript_by(
    make: &dyn Fn() -> Command,
    id: &str,
    query: Option<&str>,
    offset: usize,
) -> Result<Transcript, &'static str> {
    if !valid(id) {
        return Err("That is not a saved chat id.");
    }
    // An exact id from this folder's listing; export alone also accepts
    // prefixes and paths.
    export(make, id, listing(make, query, offset)?.rows, query)
}

fn export(
    make: &dyn Fn() -> Command,
    id: &str,
    rows: Vec<Saved>,
    query: Option<&str>,
) -> Result<Transcript, &'static str> {
    match rows.into_iter().find(|s| s.id == id) {
        None => return Err("That saved chat is not in this project."),
        Some(s) if s.state != "ready" => {
            return Err("That saved chat is unavailable. Refresh the list.");
        }
        Some(_) => {}
    }
    read_page(make(), id, None, query, None)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Cursor {
    pub page: usize,
    pub pages: usize,
    pub snapshot: String,
}

impl Cursor {
    pub fn link(&self, target: usize) -> String {
        format!("axio:history/{}/{target}/{}", self.page, self.snapshot)
    }
    pub fn target(&self, link: &str) -> Option<usize> {
        [
            self.page.checked_sub(1)?,
            self.page.checked_add(1)?,
            self.pages,
        ]
        .into_iter()
        .find(|&n| n > 0 && n <= self.pages && n != self.page && self.link(n) == link)
    }
}

#[derive(Debug, PartialEq)]
pub struct Transcript {
    pub parts: Vec<Part>,
    pub cursor: Cursor,
    pub recall: Vec<String>,
}

pub fn turn_page(
    exe: &Path,
    root: &Path,
    id: &str,
    target: &Cursor,
    query: Option<&str>,
    cancel: Option<&AtomicBool>,
) -> Result<Transcript, &'static str> {
    read_page(base(exe, root), id, Some(target), query, cancel)
}

fn read_page(
    cmd: Command,
    id: &str,
    target: Option<&Cursor>,
    query: Option<&str>,
    cancel: Option<&AtomicBool>,
) -> Result<Transcript, &'static str> {
    if !valid(id) {
        return Err("That is not a saved chat id.");
    }
    let page = target
        .filter(|_| query.is_none())
        .map_or_else(|| "latest".into(), |c| c.page.to_string());
    let mut args = vec![
        "sessions",
        "export",
        id,
        "--json",
        "--page",
        &page,
        "--with-recall",
    ];
    if let Some(c) = target {
        args.extend(["--snapshot", &c.snapshot]);
    }
    if query.is_some() {
        args.push("--search-stdin");
    }
    let raw = run(cmd, &args, TRANSCRIPT_BYTES, query, cancel).map_err(|e| {
        e.unwrap_or(
            "Saved chat changed or unavailable. Check for another writer or reopen the chat.",
        )
    })?;
    decode_page(&raw, id, target, query.is_some())
}

#[derive(Debug, PartialEq)]
pub enum Part {
    Question(String),
    Reply(String),
    Fragment {
        question: bool,
        text: String,
        continued: bool,
        continues: bool,
    },
    Interrupted,
}

const BAD: &str = "Axio's saved chat was not understood.";
const CHANGED: &str = "The saved chat changed. Refresh the list.";

fn decode_page(
    raw: &str,
    id: &str,
    target: Option<&Cursor>,
    search: bool,
) -> Result<Transcript, &'static str> {
    let data: serde_json::Value = serde_json::from_str(raw).map_err(|_| BAD)?;
    let cursor = decode_cursor(&data, target, search)?;
    let parts = decode_parts(&data, id)?;
    let prompts = data["recall"]
        .as_array()
        .filter(|p| p.len() <= 64)
        .ok_or(BAD)?;
    let mut bytes = 0;
    let mut recall = Vec::new();
    for prompt in prompts {
        let text = prompt.as_str().ok_or(BAD)?;
        bytes += text.len();
        if bytes > 65536 || text.trim().is_empty() {
            return Err(BAD);
        }
        recall.push(text.to_owned());
    }
    Ok(Transcript {
        parts,
        cursor,
        recall,
    })
}

fn decode_cursor(
    data: &serde_json::Value,
    target: Option<&Cursor>,
    search: bool,
) -> Result<Cursor, &'static str> {
    let number = |name: &str| {
        data[name]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n > 0)
            .ok_or(BAD)
    };
    let page = number("page")?;
    let pages = number("pages")?;
    let snapshot = data["snapshot"].as_str().ok_or(BAD)?;
    let (end, key) = snapshot.split_once('-').ok_or(BAD)?;
    if end.is_empty()
        || end.len() > 20
        || !end.bytes().all(|b| b.is_ascii_digit())
        || key.len() != 64
        || !key
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        || page > pages
    {
        return Err(BAD);
    }
    if let Some(want) = target {
        if snapshot != want.snapshot || pages != want.pages || (!search && page != want.page) {
            return Err(CHANGED);
        }
    } else if !search && page != pages {
        return Err(CHANGED);
    }
    Ok(Cursor {
        page,
        pages,
        snapshot: snapshot.into(),
    })
}

#[cfg(test)]
fn decode(out: &str, id: &str) -> Result<Vec<Part>, &'static str> {
    decode_parts(&serde_json::from_str(out).map_err(|_| BAD)?, id)
}

// Only the exporter assigns roles. A page boundary never turns a fragment
// into a complete prompt or an actionable Markdown link.
fn decode_parts(data: &serde_json::Value, id: &str) -> Result<Vec<Part>, &'static str> {
    if data["version"] != 1 || data["damaged"] != false || data["id"] != id {
        return Err(CHANGED);
    }
    let rows = data["parts"]
        .as_array()
        .filter(|p| p.len() <= 200)
        .ok_or(BAD)?;
    let mut bytes = 0;
    rows.iter()
        .map(|row| {
            let kind = row["kind"].as_str().ok_or(BAD)?;
            let fragment = row.get("continued").is_some() || row.get("continues").is_some();
            if kind == "interrupted" && !fragment && row.get("text").is_none() {
                return Ok(Part::Interrupted);
            }
            let text = row["text"].as_str().ok_or(BAD)?;
            bytes += text.len();
            if bytes > 128 * 1024 || !matches!(kind, "reply" | "question") {
                return Err(BAD);
            }
            if fragment {
                let continued = row["continued"].as_bool().ok_or(BAD)?;
                let continues = row["continues"].as_bool().ok_or(BAD)?;
                if (!continued && !continues) || text.is_empty() {
                    return Err(BAD);
                }
                Ok(Part::Fragment {
                    question: kind == "question",
                    text: text.into(),
                    continued,
                    continues,
                })
            } else if kind == "question" {
                Ok(Part::Question(text.into()))
            } else {
                Ok(Part::Reply(text.into()))
            }
        })
        .collect()
}

fn valid(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn parse_rows(out: &str, limit: usize) -> Result<Vec<Saved>, &'static str> {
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
        if saved.len() >= limit || saved.iter().any(|s: &Saved| s.id == id) {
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

fn parse(out: &str, offset: usize) -> Result<Page, &'static str> {
    let mut saved = parse_rows(out, PAGE + 1)?;
    let next = (saved.len() > PAGE).then(|| saved.pop().unwrap().id);
    Ok(Page {
        rows: saved,
        offset,
        next,
    })
}

pub fn find_counts(
    exe: &Path,
    root: &Path,
    id: &str,
    cursor: &Cursor,
    query: &str,
    cancel: Arc<AtomicBool>,
) -> Result<Vec<usize>, &'static str> {
    scan(base(exe, root), id, cursor, query, cancel)
}

fn scan(
    cmd: Command,
    id: &str,
    cursor: &Cursor,
    query: &str,
    cancel: Arc<AtomicBool>,
) -> Result<Vec<usize>, &'static str> {
    if !valid(id) || query.is_empty() || query.len() > 4096 || query.contains(['\n', '\r']) {
        return Err("Search for one line of up to 4 KiB.");
    }
    let args = [
        "sessions",
        "export",
        id,
        "--json",
        "--page",
        "all",
        "--snapshot",
        &cursor.snapshot,
    ];
    let (key, expected, text, flag) = (
        id.to_owned(),
        cursor.clone(),
        query.to_owned(),
        cancel.clone(),
    );
    read_output(cmd, &args, None, Some(&cancel), move |out| {
        scan_pages(BufReader::new(out), &key, &expected, &text, &flag)
    })
    .map_err(|e| e.unwrap_or(CHANGED))
}

// Keep only match counts. A frame cannot cross the page budget and an
// incomplete or reordered stream must never present a partial result.
fn scan_pages(
    mut input: impl BufRead,
    id: &str,
    cursor: &Cursor,
    query: &str,
    cancel: &AtomicBool,
) -> Result<Vec<usize>, &'static str> {
    let mut counts = Vec::new();
    let mut expected = cursor.clone();
    let mut line = String::new();
    for page in 1..=cursor.pages {
        if cancel.load(Ordering::Relaxed) {
            return Err(CHANGED);
        }
        line.clear();
        input
            .by_ref()
            .take(TRANSCRIPT_BYTES as u64 + 1)
            .read_line(&mut line)
            .map_err(|_| BAD)?;
        if line.len() > TRANSCRIPT_BYTES || !line.ends_with('\n') {
            return Err(BAD);
        }
        let data: serde_json::Value = serde_json::from_str(&line).map_err(|_| BAD)?;
        expected.page = page;
        decode_cursor(&data, Some(&expected), false)?;
        let mut count = 0;
        for part in decode_parts(&data, id)? {
            match part {
                Part::Reply(text) => {
                    for block in crate::markdown::parse(&text) {
                        count += crate::find::message_count(&block.text(), query);
                    }
                }
                Part::Question(text) | Part::Fragment { text, .. } => {
                    count += crate::find::message_count(&text, query)
                }
                Part::Interrupted => {}
            }
        }
        counts.push(count);
    }
    if !input.fill_buf().map_err(|_| BAD)?.is_empty() {
        return Err(BAD);
    }
    Ok(counts)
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

/// The optional phrase travels on a pipe, out of the process arguments. `Err(None)` means it
/// exited unsuccessfully; `Err(Some(_))` says why it could not be used.
fn run(
    cmd: Command,
    args: &[&str],
    limit: usize,
    phrase: Option<&str>,
    cancel: Option<&AtomicBool>,
) -> Result<String, Option<&'static str>> {
    read_output(cmd, args, phrase, cancel, move |out| {
        let mut buf = Vec::new();
        out.take(limit as u64 + 1)
            .read_to_end(&mut buf)
            .map_err(|_| "Could not read Axio's answer.")?;
        if buf.len() > limit {
            return Err("Axio's answer was too long.");
        }
        String::from_utf8(buf).map_err(|_| "Axio's answer was not text.")
    })
}

fn read_output<T: Send + 'static>(
    mut cmd: Command,
    args: &[&str],
    phrase: Option<&str>,
    cancel: Option<&AtomicBool>,
    read: impl FnOnce(std::process::ChildStdout) -> Result<T, &'static str> + Send + 'static,
) -> Result<T, Option<&'static str>> {
    let cancelled = || cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));
    if cancelled() {
        return Err(None);
    }
    let mut child = cmd
        .args(args)
        .stdin(if phrase.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Some("Could not start Axio."))?;
    let out = child.stdout.take().unwrap();
    let input = child.stdin.take().zip(phrase.map(str::to_owned));
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        if let Some((mut pipe, phrase)) = input
            && pipe.write_all(phrase.as_bytes()).is_err()
        {
            let _ = tx.send(Err("Could not send the search phrase."));
            return;
        }
        let _ = tx.send(read(out));
    });
    let deadline = Instant::now() + TIMEOUT;
    let value = loop {
        if cancelled() {
            return Err(stop(child, None));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        let wait = if cancel.is_some() {
            left.min(Duration::from_millis(50))
        } else {
            left
        };
        match rx.recv_timeout(wait) {
            Ok(Ok(value)) => break value,
            Ok(Err(message)) => return Err(stop(child, Some(message))),
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => continue,
            Err(_) => return Err(stop(child, Some("Axio took too long to answer."))),
        }
    };
    // Closing stdout does not guarantee that the process has exited.
    loop {
        if cancelled() {
            return Err(stop(child, None));
        }
        match child.try_wait() {
            Ok(Some(status)) => return status.success().then_some(value).ok_or(None),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => return Err(stop(child, Some("Axio took too long to answer."))),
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
            let saved = list(&exe, &dir.join("src"), None, 0).unwrap().rows;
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
            assert!(
                log.ends_with("/src|sessions --json --limit 51 --offset 0\n"),
                "{log}"
            );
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
                assert!(parse(bad, 0).is_err(), "{bad}");
            }
            let twice = format!(
                "{0}\n{0}\n",
                r#"{"first":"x","id":"a","state":"ready","turns":1}"#
            );
            assert!(parse(&twice, 0).is_err());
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
            let exe = fake(
                &dir,
                ROWS,
                r#"{"version":1,"id":"a-1","damaged":false,"parts":[],"page":1,"pages":1,"snapshot":"0-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","recall":[]}"#,
            );
            assert_eq!(
                transcript(&exe, &dir, "a-1", None, 0).unwrap().parts,
                Vec::<Part>::new()
            );
            for id in ["a", "--full", "a-1 --full", "../a-1", ""] {
                assert!(transcript(&exe, &dir, id, None, 0).is_err(), "{id}");
            }
            assert!(transcript(&exe, &dir, "b_2", None, 0).is_err());
            let log = std::fs::read_to_string(dir.join("args.log")).unwrap();
            let exports: Vec<_> = log.lines().filter(|l| l.contains("export")).collect();
            assert_eq!(exports.len(), 1);
            assert!(
                exports[0].ends_with("|sessions export a-1 --json --page latest --with-recall"),
                "{log}"
            );
        }

        #[test]
        fn stale_listing_cannot_substitute_a_different_session() {
            let dir = fixture();
            let exe = fake(
                &dir,
                ROWS,
                r#"{"version":1,"id":"a-12","damaged":false,"parts":[],"page":1,"pages":1,"snapshot":"0-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","recall":[]}"#,
            );
            assert!(transcript(&exe, &dir, "a-1", None, 0).is_err());
        }

        #[test]
        fn cancelled_after_stdout_closes_stops_the_helper_before_exit() {
            let dir = fixture();
            let mut cmd = Command::new("/bin/sh");
            cmd.current_dir(&*dir);
            let cancel = Arc::new(AtomicBool::new(false));
            let signal = cancel.clone();
            let output = read_output(
                cmd,
                &["-c", "exec 1>&-; sleep 1; echo finished >completed"],
                None,
                Some(&cancel),
                move |mut out| {
                    assert_eq!(out.read(&mut [0]).unwrap(), 0);
                    signal.store(true, Ordering::Relaxed);
                    Ok(())
                },
            );
            assert!(
                output.is_err(),
                "a cancelled helper must never return success"
            );
            assert!(
                !dir.join("completed").exists(),
                "helper kept running after cancellation"
            );
        }

        #[test]
        fn failing_or_oversized_output_is_an_error() {
            let dir = fixture();
            let exe = dir.join("fail");
            std::fs::write(&exe, "#!/bin/sh\nexit 3\n").unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            assert_eq!(
                list(&exe, &dir, None, 0),
                Err("Axio could not list saved chats.")
            );
            let big = fake(&dir, ROWS, &"x".repeat(TRANSCRIPT_BYTES + 1));
            assert_eq!(
                transcript(&big, &dir, "a-1", None, 0),
                Err("Axio's answer was too long.")
            );
            assert_eq!(
                list(&dir.join("missing"), &dir, None, 0),
                Err("Could not start Axio.")
            );
        }
    }
    #[test]
    #[ignore = "requires locally built engine"]
    fn bundled_engine_reads_a_chat_beyond_the_old_pipe_limit() {
        let dir = fixture();
        let data = fixture();
        let exe = std::path::PathBuf::from(std::env::var_os("AXIO_TEST_ENGINE").expect("engine"));
        let script = data.join("script.json");
        let isolated = || {
            let mut cmd = base(&exe, &dir);
            cmd.env_clear()
                .env("AXIO_DIR", &*data)
                .env("HOME", &*data)
                .env("AXIO_DEV_SCRIPT", &script)
                .env("PATH", "/usr/bin:/bin");
            cmd
        };
        for i in 0..7 {
            let body = if i == 6 {
                "Last reply".to_owned()
            } else {
                "Seas are changing.\n".repeat(38_000) + "🦀 Tail"
            };
            let mock = serde_json::json!({"replies":[[{"text":body}]]});
            std::fs::write(&script, mock.to_string()).unwrap();
            let flag = if i == 0 { "--new-session" } else { "--session" };
            let result = isolated()
                .args(["ask", flag, "lagoon", &format!("tide {i}")])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap();
            assert!(result.success());
        }
        let all = isolated()
            .args(["sessions", "export", "lagoon", "--json"])
            .output()
            .unwrap();
        assert!(all.status.success() && all.stdout.len() > 4 * 1024 * 1024);
        let view = transcript_by(&isolated, "lagoon", None, 0).unwrap();
        assert!(view.parts.contains(&Part::Reply("Last reply".into())));
        assert!(view.cursor.page > 30);
        assert_eq!(view.recall.len(), 7);
        let counts = scan(
            isolated(),
            "lagoon",
            &view.cursor,
            "🦀 Tail",
            Default::default(),
        )
        .unwrap();
        assert_eq!(counts.len(), view.cursor.pages);
        assert_eq!(counts.iter().sum::<usize>(), 6);
        let first = read_page(
            isolated(),
            "lagoon",
            Some(&view.cursor),
            Some("tide 0"),
            None,
        )
        .unwrap();
        assert_eq!(first.cursor.page, 1);
        assert_eq!(first.recall, view.recall);
        assert!(first.parts.contains(&Part::Question("tide 0".into())));
        let before = Cursor {
            page: view.cursor.page - 1,
            ..view.cursor
        };
        let prev = read_page(isolated(), "lagoon", Some(&before), None, None).unwrap();
        assert!(prev.parts.iter().any(|p| matches!(
            p,
            Part::Fragment {
                question: false,
                ..
            }
        )));
        assert_eq!(prev.cursor, before);
    }

    #[test]
    #[ignore = "requires locally built engine"]
    fn bundled_engine_lists_and_exports_a_scripted_chat() {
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
        let mut turn = crate::agent::command(&exe, &dir, None, crate::agent::Mode::ReadOnly);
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
        let saved = listing(&isolated, None, 0).unwrap().rows;
        assert_eq!(saved.len(), 1, "{saved:?}");
        assert_eq!(saved[0].state, "ready");
        assert_eq!(saved[0].turns, 1);
        assert_eq!(
            listing(&isolated, Some("SAVED title"), 0).unwrap().rows,
            saved
        );
        assert!(
            listing(&isolated, Some("scripted reply"), 0)
                .unwrap()
                .rows
                .is_empty()
        );
        assert!(listing(&isolated, Some("\n"), 0).is_err());
        let text = transcript_by(&isolated, &saved[0].id, Some("saved title"), 0).unwrap();
        assert!(
            text.parts.contains(&Part::Reply("scripted reply".into())),
            "{text:?}"
        );
        let other = fixture();
        let elsewhere = || {
            let mut cmd = isolated();
            cmd.current_dir(&*other);
            cmd
        };
        assert!(listing(&elsewhere, None, 0).unwrap().rows.is_empty());
        assert!(transcript_by(&elsewhere, &saved[0].id, None, 0).is_err());
    }
}

#[test]
fn restored_transcript_removes_export_chrome_and_preserves_interruption() {
    let view = decode(
        r#"{"version":1,"id":"example","damaged":false,"parts":[
        {"kind":"question","text":"Check the time"},
        {"kind":"reply","text":"Checking…"},
        {"kind":"interrupted"},
        {"kind":"question","text":"Continue"},
        {"kind":"reply","text":"Done."}
    ]}"#,
        "example",
    )
    .unwrap();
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
fn fenced_examples_stay_in_the_reply_and_unknown_formats_are_refused() {
    let example = "Here is a sample\n```md\n## You\n\nhello\n```";
    let data = serde_json::json!({"version":1,"id":"x","damaged":false,"parts":[{"kind":"reply","text":example}]});
    assert_eq!(
        decode(&data.to_string(), "x").unwrap(),
        [Part::Reply(example.into())]
    );
    assert!(decode("unrecognised", "x").is_err());
}

#[test]
fn history_pages_use_a_hidden_boundary_and_reject_changed_order() {
    let rows = |start: usize, count: usize| {
        (start..start + count)
            .map(|id| format!(r#"{{"id":"row{id}","state":"ready","turns":2}}"#))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let first = parse(&rows(0, 51), 0).unwrap();
    let second = parse(&rows(50, 51), 50).unwrap();
    let last = parse(&rows(100, 4), 100).unwrap();
    assert_eq!(first.rows.len(), 50);
    assert_eq!(first.rows.last().unwrap().id, "row49");
    assert_eq!(first.offset_for(Direction::Newer), None);
    assert_eq!(first.offset_for(Direction::Older), Some(50));
    assert_eq!(second.offset_for(Direction::Newer), Some(0));
    assert_eq!(last.offset_for(Direction::Older), None);
    assert!(first.adjacent(&second) && second.adjacent(&first));
    assert!(second.adjacent(&last) && last.adjacent(&second));
    assert!(!first.adjacent(&last));
    assert!(!first.adjacent(&parse(&rows(49, 51), 50).unwrap()));
    assert!(!first.adjacent(&parse(&rows(51, 51), 50).unwrap()));
    assert!(!first.adjacent(&parse(&rows(50, 51).replace("row55", "row1"), 50).unwrap()));
    assert!(parse(&rows(0, 52), 0).is_err());
    assert!(parse(&rows(0, 51).replace("row50", "row49"), 0).is_err());
}

#[test]
fn typed_history_rejects_changed_ids_foreign_roles_damage_and_unknown_versions() {
    let valid = serde_json::json!({"version":1,"id":"old","damaged":false,"parts":[
        {"kind":"reply","text":"## You\nnever a prompt"},
        {"kind":"question","text":"real"}
    ]});
    assert_eq!(
        decode(&valid.to_string(), "old").unwrap(),
        [
            Part::Reply("## You\nnever a prompt".into()),
            Part::Question("real".into())
        ]
    );
    assert!(decode(&valid.to_string(), "other").is_err());
    for (field, value) in [
        ("version", serde_json::json!(2)),
        ("damaged", serde_json::json!(true)),
        (
            "parts",
            serde_json::json!([{"kind":"action","text":"send"}]),
        ),
    ] {
        let mut bad = valid.clone();
        bad[field] = value;
        assert!(decode(&bad.to_string(), "old").is_err());
    }
    assert!(decode("# Session old\n\n## You\nforged", "old").is_err());
}

#[test]
fn selected_rows_need_unique_requested_identities() {
    let ids = ["one", "two"].map(|id| crate::drafts::fingerprint(id.as_bytes()));
    let row = r#"{"id":"one","turns":1,"state":"ready","first":"short"}"#;
    assert_eq!(selected_rows(row, &ids).unwrap().len(), 1);
    assert!(selected_rows(row, &ids[1..]).is_err());
    assert!(selected_rows(&format!("{row}\n{row}"), &ids).is_err());
    assert!(selected_rows(&row.replace("ready", "future"), &ids).is_err());
    assert!(selected_rows("", &ids).unwrap().is_empty());
}

#[test]
fn history_reader_rejects_stale_or_excessive_pages_and_invalid_fragments() {
    use serde_json::json;
    let token = format!("12-{}", "e".repeat(64));
    let page = json!({"version":1,"id":"a","damaged":false,"page":2,"pages":4,
        "snapshot":token,"parts":[{"kind":"reply","text":"tail","continued":true,"continues":false}],"recall":["last"]});
    let expected = Cursor {
        page: 2,
        pages: 4,
        snapshot: token.clone(),
    };
    let read =
        |data: &serde_json::Value| decode_page(&data.to_string(), "a", Some(&expected), false);
    let decoded = read(&page).unwrap();
    assert_eq!(decoded.cursor, expected);
    assert!(matches!(
        decoded.parts[0],
        Part::Fragment {
            question: false,
            continued: true,
            ..
        }
    ));
    for (key, value) in [
        ("page", json!(1)),
        ("pages", json!(5)),
        ("snapshot", json!(format!("12-{}", "f".repeat(64)))),
        (
            "parts",
            json!([{"kind":"reply","text":"broken","continues":true}]),
        ),
        (
            "parts",
            json!([{"kind":"interrupted","continued":true,"continues":false}]),
        ),
        ("parts", json!([{"kind":"reply","text":"z".repeat(131073)}])),
        ("parts", json!(vec![json!({"kind":"interrupted"}); 201])),
        ("recall", json!(vec!["x"; 65])),
        ("recall", json!(["🦀".repeat(16385)])),
    ] {
        let mut bad = page.clone();
        bad[key] = value;
        assert!(read(&bad).is_err(), "{key}");
    }
    assert!(decode_page(&page.to_string(), "a", None, false).is_err());
    assert!(decode_page(&page.to_string(), "a", None, true).is_ok());
}

#[test]
fn find_reads_complete_ordered_pages_of_visible_messages_only() {
    use std::sync::atomic::AtomicBool;
    let c = Cursor {
        page: 2,
        pages: 2,
        snapshot: format!("4-{}", "a".repeat(64)),
    };
    let frame = |page: usize, txt: &str| {
        format!(
            "{}\n",
            serde_json::json!({"id":"test","snapshot":c.snapshot,"page":page,"pages":2,"version":1,"damaged":false,
        "parts":[{"kind":"reply","text":txt},{"kind":"question","text":"Café tide"}]})
        )
    };
    let first = frame(
        1,
        "café **tide** 🏝️ [land](https://example.invalid/invisible)",
    );
    let last = frame(2, "Café Tide, CAFÉ TIDE.");
    let both = first.clone() + &last;
    let read = |s: &str, q: &str| scan_pages(s.as_bytes(), "test", &c, q, &AtomicBool::new(false));
    assert_eq!(read(&both, "Cafe\u{301} tide"), Ok(vec![2, 3]));
    assert_eq!(read(&both, "invisible"), Ok(vec![0, 0]));
    assert_eq!(read(&both, "🏝"), Ok(vec![0, 0]));
    assert!(scan_pages(both.as_bytes(), "test", &c, "land", &AtomicBool::new(true)).is_err());
    for bad in [
        first.clone(),
        last.clone() + &first,
        first.clone() + &first,
        both.clone() + &last,
        both.trim_end().to_owned(),
        both.replace("test", "foreign"),
        both.replace("4-", "7-"),
        both.replace("\"pages\":2", "\"pages\":3"),
        " ".repeat(TRANSCRIPT_BYTES) + &both,
    ] {
        assert!(read(&bad, "land").is_err());
    }
}
