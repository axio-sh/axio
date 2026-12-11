use crate::compact;
use crate::message::{Block, Message};
use serde_json::{Value, json};
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

/// An append-only JSONL transcript: a header line, then one line per message.
pub struct Session {
    pub path: PathBuf,
    file: File,
}

impl Session {
    pub fn create(dir: &Path, cwd: &Path) -> Result<Session, String> {
        crate::private::dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let path = dir.join(format!(
            "{:013}-{}.jsonl",
            now.as_millis(),
            std::process::id()
        ));
        let mut session = Session::open(path)?;
        session.write_line(&json!({
            "type": "session",
            "version": 1,
            "cwd": cwd.display().to_string(),
            "created_ms": now.as_millis() as u64,
        }))?;
        Ok(session)
    }

    pub fn open(path: PathBuf) -> Result<Session, String> {
        let err = |e: std::io::Error| format!("{}: {e}", path.display());
        // A crash can leave a half-written last line; start ours on a fresh one.
        let torn = last_byte(&path).is_some_and(|c| c != b'\n');
        let mut file = crate::private::append(&path).map_err(err)?;
        if torn {
            file.write_all(b"\n").map_err(err)?;
        }
        Ok(Session { path, file })
    }

    pub fn append(&mut self, m: &Message) -> Result<(), String> {
        self.write_line(&json!({"type": "message", "message": m}))
    }

    /// The conversation goes back to its first `keep` messages.
    pub fn rewind(&mut self, keep: usize) -> Result<(), String> {
        self.write_line(&json!({"type": "rewind", "keep": keep}))
    }

    pub fn compaction(&mut self, summary: &str) -> Result<(), String> {
        self.write_line(&json!({"type": "compaction", "summary": summary}))
    }

    fn write_line(&mut self, v: &Value) -> Result<(), String> {
        writeln!(self.file, "{v}").map_err(|e| format!("{}: {e}", self.path.display()))
    }
}

/// One step of a session as it was said, for reading back.
pub enum Entry {
    Said(Message),
    /// The history before this was replaced by this summary.
    Compacted(String),
}

/// Loads a transcript. Compaction entries replay the same summary the live
/// session applied, and a tool call left without a result by an interrupted
/// run is closed wherever it sits, so the provider accepts the history.
pub fn load(path: &Path) -> Result<Vec<Message>, String> {
    Ok(replay(path, false)?.0)
}

/// Everything said in a session, in order: what came before a compaction is
/// kept and the compaction marked, and what a rewind took back is left out.
/// `load` gives the history the model continues from instead.
pub fn history(path: &Path) -> Result<Vec<Entry>, String> {
    Ok(replay(path, true)?.1)
}

/// Reads a transcript once for both views, so they cannot disagree about
/// what a line means. `said` is filled only when `keep_said`.
fn replay(path: &Path, keep_said: bool) -> Result<(Vec<Message>, Vec<Entry>), String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut messages = Vec::new();
    // Each entry with the history's length once it was in, which is what a
    // rewind counts in.
    let mut said: Vec<(usize, Entry)> = Vec::new();
    // Entries before this predate the last compaction; no rewind reaches them.
    let mut floor = 0;
    for line in BufReader::new(file).lines() {
        let line = line.map_err(|e| e.to_string())?;
        let Ok(mut v) = serde_json::from_str::<Value>(&line) else {
            continue; // a line cut short by a crash
        };
        // The tag is copied into a word before the message is taken out,
        // so the strings in the message are moved, not cloned.
        enum Kind {
            Message,
            Compaction,
            Rewind,
            Other,
        }
        let kind = match v.get("type").and_then(Value::as_str) {
            Some("message") => Kind::Message,
            Some("compaction") => Kind::Compaction,
            Some("rewind") => Kind::Rewind,
            _ => Kind::Other,
        };
        match kind {
            Kind::Message => {
                let Some(raw) = v.as_object_mut().and_then(|o| o.remove("message")) else {
                    continue;
                };
                if let Some(m) = Message::from_stored(raw) {
                    close_open_calls(&mut messages, Some(&m));
                    if keep_said {
                        compact::append(&mut messages, m.clone());
                        said.push((messages.len(), Entry::Said(m)));
                    } else {
                        compact::append(&mut messages, m);
                    }
                }
            }
            Kind::Compaction => {
                if let Some(summary) = v["summary"].as_str() {
                    close_open_calls(&mut messages, None);
                    compact::apply(&mut messages, summary);
                    if keep_said {
                        said.push((messages.len(), Entry::Compacted(summary.into())));
                        floor = said.len();
                    }
                }
            }
            Kind::Rewind => {
                if let Some(keep) = v["keep"].as_u64() {
                    messages.truncate(keep as usize);
                    let cut = said[floor..]
                        .iter()
                        .position(|(len, _)| *len > keep as usize)
                        .map_or(said.len(), |i| floor + i);
                    said.truncate(cut);
                }
            }
            _ => {}
        }
    }
    close_open_calls(&mut messages, None);
    Ok((messages, said.into_iter().map(|(_, e)| e).collect()))
}

/// Adds error results for calls in the last message that `next` does not answer.
fn close_open_calls(messages: &mut Vec<Message>, next: Option<&Message>) {
    let Some(last) = messages.last() else { return };
    let answered: Vec<&str> = match next {
        Some(Message::User { content }) => content
            .iter()
            .filter_map(|b| match b {
                Block::ToolResult { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let open: Vec<Block> = last
        .tool_calls()
        .into_iter()
        .filter(|(id, _, _)| !answered.contains(id))
        .map(|(id, _, _)| Block::ToolResult {
            id: id.to_string(),
            output: "interrupted before the tool ran".into(),
            is_error: true,
        })
        .collect();
    if !open.is_empty() {
        messages.push(Message::User { content: open });
    }
}

/// Session `id`'s transcript, in whichever working directory's folder.
pub fn find(home: &Path, id: &str) -> Option<PathBuf> {
    let folders = std::fs::read_dir(home.join("sessions")).ok()?;
    folders
        .flatten()
        .map(|f| f.path().join(format!("{id}.jsonl")))
        .find(|p| p.is_file())
}

/// The session `--session` names: a transcript's path, or a session's id as
/// `axio acp` and the session list give it.
pub fn named(home: &Path, given: &Path) -> Result<PathBuf, String> {
    if given.is_file() {
        return Ok(given.to_path_buf());
    }
    let id = given.to_str().filter(|id| {
        !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    });
    id.and_then(|id| find(home, id)).ok_or_else(|| {
        format!(
            "no session {}: give a session file or a session's id",
            given.display()
        )
    })
}

/// A new session for `cwd` that starts with `parent`'s history: its own
/// header, then the parent's lines as they are. The parent is only read.
pub fn fork(home: &Path, parent: &Path, cwd: &Path) -> Result<PathBuf, String> {
    let lines =
        std::fs::read_to_string(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let mut session = Session::create(&dir_for(home, cwd), cwd)?;
    if session.path == parent {
        return Err("the fork would write over its parent".into());
    }
    for line in lines.lines().skip(1).filter(|l| !l.trim().is_empty()) {
        writeln!(session.file, "{line}").map_err(|e| format!("{}: {e}", session.path.display()))?;
    }
    Ok(session.path)
}

/// Sessions are grouped by working directory, like `--Users-me-project--`.
pub fn dir_for(home: &Path, cwd: &Path) -> PathBuf {
    let slug: String = cwd
        .display()
        .to_string()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    home.join("sessions").join(format!("-{slug}-"))
}

/// The session in `dir` used most recently.
pub fn latest(dir: &Path) -> Option<PathBuf> {
    by_last_use(dir).into_iter().next()
}

/// Session files in `dir`, most recently used first, without reading them.
fn by_last_use(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    files.sort_by(|a, b| b.cmp(a));
    files.into_iter().map(|(_, p)| p).collect()
}

fn last_byte(path: &Path) -> Option<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    f.seek(SeekFrom::End(-1)).ok()?;
    let mut b = [0u8];
    f.read_exact(&mut b).ok()?;
    Some(b[0])
}

/// A saved session, for choosing one to continue.
pub struct Summary {
    pub path: PathBuf,
    pub modified: std::time::SystemTime,
    pub first_prompt: String,
    pub messages: usize,
}

/// The sessions in `dir`, most recently used first.
pub fn recent(dir: &Path, limit: usize) -> Vec<Summary> {
    // Only the newest few are read, however many sessions there are.
    by_last_use(dir)
        .into_iter()
        .filter_map(|path| {
            let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
            let messages = load(&path).ok()?;
            let first_prompt = messages
                .iter()
                .find_map(|m| match m {
                    Message::User { content } => content.iter().find_map(|b| match b {
                        Block::Text { text } if !text.starts_with('[') => Some(text.clone()),
                        _ => None,
                    }),
                    Message::Assistant { .. } => None,
                })
                .unwrap_or_default();
            Some(Summary {
                path,
                modified,
                first_prompt,
                messages: messages.len(),
            })
        })
        .filter(|s| s.messages > 0)
        .take(limit)
        .collect()
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn sessions_are_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("axio-session-perm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = Session::create(&dir.join("sessions/-x-"), &dir).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&s.path), 0o600);
        assert_eq!(mode(&dir.join("sessions/-x-")), 0o700);
    }

    use crate::message::Message as M;

    #[test]
    fn a_session_is_named_by_its_path_or_its_id() {
        let home = std::env::temp_dir().join(format!("axio-named-session-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let cwd = home.join("work");
        let s = Session::create(&dir_for(&home, &cwd), &cwd).unwrap();
        let id = s.path.file_stem().unwrap().to_str().unwrap().to_string();
        assert_eq!(named(&home, &s.path).unwrap(), s.path);
        assert_eq!(named(&home, Path::new(&id)).unwrap(), s.path);
        let missing = named(&home, Path::new("nope")).unwrap_err();
        assert!(missing.contains("no session nope"), "{missing}");
        assert!(named(&home, Path::new("../escape")).is_err());
        assert!(named(&home, Path::new("")).is_err());
    }

    #[test]
    fn a_rewind_line_replays_on_load() {
        let dir = std::env::temp_dir().join(format!("axio-rewind-session-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Session::create(&dir, &dir).unwrap();
        for m in [
            M::user_text("one"),
            M::Assistant {
                content: vec![crate::message::Block::Text { text: "a".into() }],
            },
            M::user_text("two"),
        ] {
            s.append(&m).unwrap();
        }
        s.rewind(2).unwrap();
        s.append(&M::user_text("three")).unwrap();
        let loaded = load(&s.path).unwrap();
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded[2].text(), "three");
    }
    use super::*;

    #[test]
    fn latest_is_the_one_used_last() {
        let dir = std::env::temp_dir().join(format!("axio-latest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (old, new) = (dir.join("100-1.jsonl"), dir.join("200-1.jsonl"));
        std::fs::write(&new, "{}\n").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&old, "{}\n").unwrap();
        assert_eq!(
            latest(&dir),
            Some(old),
            "used after the newer-named one was created"
        );
        assert_eq!(last_byte(&new), Some(b'\n'));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn round_trips_and_repairs_interrupted_tool_calls() {
        let dir = std::env::temp_dir().join(format!("axio-session-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Session::create(&dir, Path::new("/w")).unwrap();
        s.append(&Message::user_text("hi")).unwrap();
        s.append(&Message::Assistant {
            content: vec![Block::ToolCall {
                id: "t1".into(),
                name: "bash".into(),
                input: json!({"command": "ls"}),
            }],
        })
        .unwrap();
        let path = s.path.clone();
        drop(s);
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{\"type\":\"mess")
            .unwrap();

        let loaded = load(&path).unwrap();
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded[0], Message::user_text("hi"));
        assert!(matches!(
            &loaded[2],
            Message::User { content } if matches!(&content[0], Block::ToolResult { id, is_error: true, .. } if id == "t1")
        ));
        assert_eq!(latest(&dir), Some(path));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_bad_message_is_skipped_and_a_compaction_still_applies() {
        let dir = std::env::temp_dir().join(format!("axio-session-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = Session::create(&dir, Path::new("/w")).unwrap();
        let path = s.path.clone();
        drop(s);
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(
                b"{\"type\":\"message\",\"message\":1}\n\
                  {\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"kept\"}]}}\n\
                  {\"type\":\"compaction\",\"summary\":\"sum\",\"message\":1}\n",
            )
            .unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!(loaded.len(), 1);
        assert!(loaded[0].text().contains("sum"), "{}", loaded[0].text());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn readers_agree(line: &str) -> bool {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return true;
        };
        if v.get("type").and_then(Value::as_str) != Some("message") {
            return true;
        }
        let raw = v.get("message").cloned().unwrap_or(Value::Null);
        let via_serde = serde_json::from_value::<Message>(raw.clone());
        let via_reader = Message::from_stored(raw);
        match (via_serde, via_reader) {
            (Ok(a), Some(b)) => a == b,
            (Err(_), None) => true,
            _ => false,
        }
    }

    fn bench_shaped_transcript(turns: usize) -> String {
        let prose = "The parser reads one token at a time and keeps a small stack of open brackets so that it can report the first unbalanced one. ";
        let listing = (0..60)
            .map(|n| format!("{n:4} | let value_{n} = compute(input, {n}) + offset; // keep"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut out = String::from(
            "{\"type\":\"session\",\"version\":1,\"cwd\":\"/work\",\"created_ms\":1}\n",
        );
        for t in 0..turns {
            let call = format!("call_{t}");
            for message in [
                json!({"role": "user", "content": [{"type": "text", "text": format!("Step {t}: {prose}{prose}")}]}),
                json!({"role": "assistant", "content": [{"type": "tool_call", "id": call, "name": "Bash", "input": {"command": format!("sed -n 1,60p src/part_{t}.rs")}}]}),
                json!({"role": "user", "content": [{"type": "tool_result", "id": call, "output": listing, "is_error": false}]}),
                json!({"role": "assistant", "content": [{"type": "text", "text": format!("## Step {t}\n\n{prose}{prose}{prose}{prose}{prose}{prose}")}]}),
            ] {
                out.push_str(
                    &serde_json::to_string(&json!({"type": "message", "message": message}))
                        .unwrap(),
                );
                out.push('\n');
            }
        }
        out
    }

    #[test]
    fn saved_sessions_decode_like_serde() {
        let mut compared = 0;
        let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/axio-gui/tests/sessions");
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&golden).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
                files.push(path);
            }
        }
        files.sort();
        assert!(
            !files.is_empty(),
            "no golden sessions in {}",
            golden.display()
        );
        for path in &files {
            let text = std::fs::read_to_string(path).unwrap();
            for (n, line) in text.lines().enumerate() {
                if !line.contains("\"message\"") {
                    continue;
                }
                assert!(readers_agree(line), "{}:{} {line}", path.display(), n + 1);
                compared += 1;
            }
        }
        let shaped = bench_shaped_transcript(2);
        for (n, line) in shaped.lines().enumerate() {
            assert!(readers_agree(line), "bench shape line {n}");
            if line.contains("\"message\"") {
                compared += 1;
            }
        }
        // A message field that is not an object is rejected by both.
        assert!(readers_agree(r#"{"type":"message","message":1}"#));
        assert!(compared > 8, "compared {compared} messages");
    }

    fn call(id: &str) -> Message {
        Message::Assistant {
            content: vec![Block::ToolCall {
                id: id.into(),
                name: "bash".into(),
                input: json!({"command": "ls"}),
            }],
        }
    }

    #[test]
    fn closes_calls_left_open_mid_history_and_replays_compaction() {
        let dir = std::env::temp_dir().join(format!("axio-session-mid-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Session::create(&dir, Path::new("/w")).unwrap();
        s.append(&Message::user_text("one")).unwrap();
        s.append(&call("t1")).unwrap();
        let path = s.path.clone();
        drop(s);
        // A crash mid-line, then a resumed run carries on in the same file.
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{\"ty")
            .unwrap();
        let mut s = Session::open(path.clone()).unwrap();
        s.append(&Message::user_text("two")).unwrap();
        s.append(&Message::Assistant {
            content: vec![Block::Text { text: "ok".into() }],
        })
        .unwrap();

        let loaded = load(&path).unwrap();
        assert_eq!(loaded.len(), 4);
        let Message::User { content } = &loaded[2] else {
            panic!()
        };
        assert!(matches!(&content[0], Block::ToolResult { id, is_error: true, .. } if id == "t1"));
        assert_eq!(content[1], Block::Text { text: "two".into() });

        s.compaction("did one").unwrap();
        let compacted = load(&path).unwrap();
        assert_eq!(compacted.len(), 1);
        let Message::User { content } = &compacted[0] else {
            panic!()
        };
        assert!(content.iter().all(|b| matches!(b, Block::Text { .. })));
        assert!(compacted[0].text().contains("two") && compacted[0].text().contains("did one"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
