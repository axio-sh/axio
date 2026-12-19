// The shipped Axio executable owns credentials, project policy, tools and
// session storage. Desktop consumes the versioned stream, never a TUI screen.
use crate::markdown;
use serde_json::Value;
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

#[path = "../../src/ask/review_text.rs"]
mod review_text;

// The engine gets two seconds to stop tools and one to write its result.
const STOP_GRACE: Duration = Duration::from_millis(3500);
const LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    ReadOnly,
    Review,
}

pub fn command(exe: &Path, root: &Path, model: Option<&str>, mode: Mode) -> Command {
    let mut cmd = Command::new(exe);
    cmd.current_dir(root)
        .args(["--print", "--json", "--strict"]);
    match mode {
        Mode::ReadOnly => cmd.args([
            "--deny",
            "shell",
            "--deny",
            "write_file",
            "--deny",
            "edit_file",
        ]),
        Mode::Review => cmd.arg("--desktop-review"),
    };
    if let Some(model) = model {
        cmd.args(["--model", model]);
    }
    cmd
}

/// One tool call of a turn: what it was and what it acted on.
#[derive(Default, Debug, Clone, Hash)]
pub struct Step {
    pub name: &'static str,
    // Untrusted text from the model, cleaned to one short line.
    pub target: String,
    // The project file it names, as `markdown::target` classified it.
    pub file: Option<String>,
    pub(crate) id: u64,
    pub(crate) call_id: String,
    pub result: &'static str,
    pub output: String,
}

#[derive(Debug, Hash)]
pub struct Review {
    pub request: u64,
    pub path: String,
    pub preview: String,
    pub open: bool,
}

impl Review {
    pub fn shell(&self) -> bool {
        self.path.is_empty()
    }
    fn parse(v: &Value, expected: u64) -> Result<Self, ()> {
        let path = v["path"].as_str().ok_or(())?;
        let preview = v["preview"].as_str().ok_or(())?;
        if v["request"] != expected
            || preview.len() > 32768
            || !review_text::visible(preview, !path.is_empty())
            || path.len() > 512
            || (!path.is_empty() && !review_text::visible(path, false))
        {
            return Err(());
        }
        match v["tool"].as_str() {
            Some("shell") if path.is_empty() && preview.len() <= 4096 => {}
            Some("write_file" | "edit_file") if crate::project::visible(Path::new(path)) => {}
            _ => return Err(()),
        }
        Ok(Self {
            request: expected,
            path: path.into(),
            preview: preview.into(),
            open: false,
        })
    }
}

#[derive(Default)]
pub struct Answer {
    pub prompt: String,
    pub text: String,
    pub status: &'static str,
    pub tools: Vec<Step>,
    pub review: Option<Review>,
    last_request: u64,
    // Why a turn that did not complete ended, in one plain line.
    pub cause: &'static str,
    // The engine's error output after `redact`.
    pub diagnostic: String,
    // Whether the conversation shows the diagnostic.
    pub details: bool,
    root: PathBuf,
    session: Option<String>,
    outcome: Option<&'static str>,
    ended: Option<String>,
    stop: Option<&'static str>,
}
impl Answer {
    pub fn complete(&self) -> bool {
        self.status == "Complete"
    }
    fn event(&mut self, line: &[u8]) -> Result<(), ()> {
        let v: Value = serde_json::from_slice(line).map_err(|_| ())?;
        let kind = v["type"].as_str().ok_or(())?;
        if self.outcome.is_some() || self.review.is_some() {
            return Err(());
        }
        match kind {
            "turn.started" => {
                if v["version"] != 1 || self.session.is_some() {
                    return Err(());
                }
                let id = v["session"].as_str().ok_or(())?;
                if id.is_empty()
                    || id.len() > 128
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    return Err(());
                }
                self.session = Some(id.into());
                self.status = "Thinking";
            }
            "item.delta" if v["kind"] == "message" => {
                if self.ended.is_some() || self.session.is_none() {
                    return Err(());
                }
                let delta = v["delta"].as_str().ok_or(())?;
                if self.text.len() + delta.len() > LIMIT {
                    return Err(());
                }
                self.text.push_str(delta);
                self.status = "Responding";
            }
            "item.started" if v["item"]["type"] == "tool_call" => {
                let name = match v["item"]["name"].as_str() {
                    Some("read_file") => "Read file",
                    Some("find_files") => "Find files",
                    Some("search_files") => "Search files",
                    Some("shell") => "Shell requested",
                    Some("edit_file" | "write_file") => "Write requested",
                    _ => "Tool requested",
                };
                self.status = name;
                if self.tools.len() < 128 {
                    self.tools.push(Step {
                        name,
                        id: v["id"].as_u64().ok_or(())?,
                        ..Default::default()
                    });
                }
            }
            // The arguments are complete only once the call is.
            "item.completed" if v["item"]["type"] == "tool_call" => {
                let id = v["id"].as_u64().ok_or(())?;
                let name = v["item"]["name"].as_str().unwrap_or_default();
                let arguments: Value =
                    serde_json::from_str(v["item"]["arguments"].as_str().unwrap_or_default())
                        .unwrap_or_default();
                let field = |key: &str| arguments[key].as_str().unwrap_or_default();
                let (target, path) = match name {
                    "read_file" | "edit_file" | "write_file" => {
                        (field("path").into(), field("path"))
                    }
                    "find_files" | "search_files" if !field("path").is_empty() => {
                        (format!("{} in {}", field("pattern"), field("path")), "")
                    }
                    "find_files" | "search_files" => (field("pattern").into(), ""),
                    "shell" => (field("command").into(), ""),
                    _ => (String::new(), ""),
                };
                if let Some(step) = self.tools.iter_mut().find(|s| s.id == id) {
                    step.call_id = v["item"]["call_id"].as_str().unwrap_or_default().into();
                    step.target = one_line(&target, 80);
                    step.file = match markdown::target(&self.root, path) {
                        markdown::Target::File(file) if !path.is_empty() => Some(file),
                        _ => None,
                    };
                }
            }
            "desktop.review" => {
                if self.session.is_none() || self.ended.is_some() {
                    return Err(());
                }
                let next = self.last_request.checked_add(1).ok_or(())?;
                self.review = Some(Review::parse(&v, next)?);
                self.last_request = next;
                self.status = "Needs review";
            }
            "item.completed" if v["item"]["type"] == "tool_result" => {
                let item = &v["item"];
                let call = item["call_id"].as_str().ok_or(())?;
                if let Some(step) = self
                    .tools
                    .iter_mut()
                    .rev()
                    .find(|s| s.call_id == call && s.result.is_empty())
                {
                    step.result = match item["status"].as_str() {
                        Some("done") => "Done",
                        Some("failed") => "Failed",
                        Some("not_run") => "Skipped",
                        Some("interrupted") => "Stopped",
                        _ => return Err(()),
                    };
                    if step.name == "Shell requested" || step.result != "Done" {
                        step.output = redact(
                            item["output"].as_str().unwrap_or_default(),
                            std::env::home_dir().as_deref(),
                        );
                    }
                    step.name = match step.name {
                        "Shell requested" => "Command",
                        "Write requested" => "File change",
                        name => name,
                    };
                }
                self.status = "Thinking";
            }
            // Calls from a reply that is sent again never ran.
            "step.retrying" => {
                let void = v["discarded"].as_array().ok_or(())?;
                self.tools
                    .retain(|s| !void.iter().any(|id| id.as_u64() == Some(s.id)));
            }
            "turn.ended" => {
                if self.ended.is_some() || self.session.is_none() {
                    return Err(());
                }
                let outcome = v["outcome"].as_str().ok_or(())?;
                self.ended = Some(outcome.to_owned());
                self.stop = stop(&v["stop"]);
            }
            "result" => {
                if v["version"] != 1
                    || self.ended.is_none()
                    || self.ended.as_deref() != v["turn_outcome"].as_str()
                    || self.session.as_deref() != v["session"].as_str()
                {
                    return Err(());
                }
                self.stop = stop(&v["stop"]).or(self.stop);
                self.outcome = Some(
                    if v["refusals"]
                        .as_array()
                        .is_some_and(|list| !list.is_empty())
                    {
                        "Tool refused"
                    } else if v["outcome"] == "completed"
                        && v["turn_outcome"] == "completed"
                        && v["exit_code"] == 0
                        && v["cleanup"] == "complete"
                    {
                        "Complete"
                    } else if v["turn_outcome"] == "completed"
                        && v["strict"] == true
                        && v["exit_code"] == 1
                        && v["cleanup"] == "complete"
                        && self.tools.iter().any(|s| s.result == "Failed")
                    {
                        "Finished with errors"
                    } else if v["outcome"] == "interrupted" {
                        "Stopped"
                    } else {
                        "Turn failed"
                    },
                );
            }
            _ => {}
        }
        Ok(())
    }
}

fn stop(value: &Value) -> Option<&'static str> {
    ["provider", "tool", "step_limit", "output", "input"]
        .into_iter()
        .find(|s| value == s)
}

// Untrusted text as one line of at most `limit` characters, with nothing
// that could hide, reorder or restyle it.
fn one_line(text: &str, limit: usize) -> String {
    let flat = markdown::clean(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    match flat.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", &flat[..end]),
        None => flat,
    }
}

/// Why a turn that did not complete ended, in plain language.
fn cause(status: &str, stop: Option<&str>, hint: Option<&'static str>) -> &'static str {
    if matches!(status, "Complete" | "Stopped") {
        return "";
    }
    if let Some(hint) = hint {
        return hint;
    }
    match (status, stop) {
        ("Tool refused", _) => "An action was declined or blocked by the current permissions.",
        ("Finished with errors", _) => {
            "The agent finished, but at least one tool failed. Check each result, including any retry."
        }
        ("Invalid engine stream", _) => "The engine sent output that this app could not read.",
        (_, Some("provider")) => "The model provider returned an error or could not be reached.",
        (_, Some("step_limit")) => {
            "The turn reached its step limit while the model was still using tools."
        }
        (_, Some("tool")) => "A tool stopped before it answered.",
        (_, Some("output")) => "The engine could not write its reply.",
        (_, Some("input")) => "The engine could not read the prompt.",
        ("Could not start", _) => "The engine stopped before the turn began.",
        ("Engine failed", _) => "The engine reported a result but exited with an error.",
        _ => "The engine ended without a complete reply.",
    }
}

// Setup problems the engine reports on stderr, said plainly.
fn hint(stderr: &str) -> Option<&'static str> {
    if stderr.contains("No model is configured") {
        Some("No model is configured. Choose ChatGPT or set a default model for Axio.")
    } else if stderr.contains("auth login") || stderr.contains("sign in") {
        Some("You are not signed in. Run axio auth login chatgpt in the terminal.")
    } else if stderr.contains("API key") || stderr.contains("auth set") {
        Some("The provider has no usable API key. Run axio auth set in the terminal.")
    } else {
        None
    }
}

const SHOWN_LINES: usize = 24;
const SHOWN_BYTES: usize = 2000;

/// Bound diagnostic and tool output, strip controls and mask likely secrets.
/// An unlabelled value can still show. Never use this to preview a command
/// for approval, since that needs the exact original text.
pub fn redact(text: &str, home: Option<&Path>) -> String {
    const NAMES: [&str; 10] = [
        "key",
        "token",
        "secret",
        "passw",
        "pwd",
        "auth",
        "credential",
        "cookie",
        "signature",
        "private",
    ];
    let home = home
        .and_then(Path::to_str)
        .filter(|h| h.len() > 1)
        .map(|h| h.trim_end_matches('/'));
    let mut out = String::new();
    let mut lines = 0;
    for line in text.lines() {
        let mut line = markdown::clean(line).replace('\t', " ");
        if let Some(home) = home {
            let mut from = 0;
            while let Some(at) = line[from..].find(home).map(|at| at + from) {
                let end = at + home.len();
                if line[end..].starts_with(|c: char| c.is_alphanumeric() || "._-".contains(c)) {
                    from = end;
                } else {
                    line.replace_range(at..end, "~");
                    from = at + 1;
                }
            }
        }
        for base in ["/Users/", "/home/", r"\Users\"] {
            while let Some(at) = line.find(base) {
                let rest = &line[at + base.len()..];
                let end = if base.starts_with('\\') {
                    rest.find(['\\', '/', '"', '\'', ')'])
                } else {
                    rest.find(['/', ' ', '"', '\'', ')'])
                }
                .unwrap_or(rest.len());
                line.replace_range(at..at + base.len() + end, "~");
            }
        }
        let mut shown = Vec::new();
        let mut previous = String::new();
        for word in line.split_whitespace() {
            // A named value, as in `token=…`, `"api_key": …` or `?key=…`.
            let named = word.match_indices(['=', ':']).find(|(at, _)| {
                let name = word[..*at]
                    .rsplit(|c: char| !(c.is_alphanumeric() || "_-.\"'".contains(c)))
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                NAMES.iter().any(|s| name.contains(s))
            });
            if let Some((at, _)) = named {
                // The value may run on, as in `Authorization: Bearer …`.
                let gap = if at + 1 == word.len() { " " } else { "" };
                shown.push(format!("{}{gap}[redacted]", &word[..=at]));
                break;
            }
            if matches!(previous.as_str(), "bearer" | "basic") || word.contains('@') {
                shown.push("[redacted]".into());
            } else {
                shown.push(tokens(word));
            }
            previous = word.to_ascii_lowercase();
        }
        let line = shown.join(" ");
        if line.is_empty() {
            continue;
        }
        if lines == SHOWN_LINES || out.len() + line.len() > SHOWN_BYTES {
            let room = SHOWN_BYTES.saturating_sub(out.len());
            if lines < SHOWN_LINES && room > 0 {
                out.extend(line.chars().scan(0, |n, c| {
                    *n += c.len_utf8();
                    (*n <= room).then_some(c)
                }));
            }
            out.push('…');
            break;
        }
        out.push_str(&line);
        out.push('\n');
        lines += 1;
    }
    out.trim_end_matches('\n').to_owned()
}

// Replaces each long run of key-like characters that mixes letters and
// digits, or is long enough to be a key without digits.
fn tokens(word: &str) -> String {
    let keyish = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '/' | '=');
    let mut out = String::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        let digits = run.chars().any(|c| c.is_ascii_digit());
        let letters = run.chars().any(|c| c.is_ascii_alphabetic());
        if run.len() >= 32 || run.len() >= 20 && digits && letters {
            out.push_str("[redacted]");
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in word.chars() {
        if keyish(c) {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

enum Output {
    Line(Vec<u8>),
    Problem(&'static str),
    Diagnostic(Option<&'static str>, String),
}
struct Flight {
    id: u64,
    started: Instant,
    child: Child,
    events: Receiver<Output>,
    replies: Option<mpsc::SyncSender<(u64, bool)>>,
    stopped: Option<Instant>,
    error: Option<&'static str>,
    hint: Option<&'static str>,
    diagnostic: String,
}
impl Drop for Flight {
    fn drop(&mut self) {
        self.replies.take();
        // Keep draining the channel while the engine flushes the interrupted turn.
        #[cfg(windows)]
        {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        #[cfg(unix)]
        crate::work::shutdown(&mut self.child, libc::SIGINT, STOP_GRACE, || {
            for _ in 0..128 {
                if self.events.try_recv().is_err() {
                    break;
                }
            }
        });
    }
}
#[derive(Default)]
pub struct Agent {
    pub latest_id: u64,
    elapsed_seconds: u64,
    last_update: u64,
    pub history: Vec<Answer>,
    pub session: Option<String>,
    pub chatgpt: bool,
    flight: Option<Flight>,
}
fn elapsed(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

impl Agent {
    pub fn elapsed(&self) -> String {
        elapsed(self.elapsed_seconds)
    }
    pub fn activity(&self) -> String {
        let status = self.history.last().map_or("Idle", |turn| turn.status);
        let quiet = self.elapsed_seconds - self.last_update;
        if self.running() && self.pending_review().is_none() && quiet >= 15 {
            format!("{status} · {} · quiet {}", self.elapsed(), elapsed(quiet))
        } else {
            format!("{status} · {}", self.elapsed())
        }
    }

    pub fn running(&self) -> bool {
        self.flight.is_some()
    }
    pub fn pending_prompt(&self) -> Option<&str> {
        let answer = self.history.last()?;
        (answer.session.is_none() && (self.running() || answer.status == "Could not start"))
            .then_some(answer.prompt.as_str())
    }
    pub fn model(&self) -> Option<&'static str> {
        self.chatgpt.then_some("chatgpt:gpt-6-luna")
    }
    #[cfg(test)]
    fn last(&self) -> &Answer {
        self.history.last().unwrap()
    }
    pub fn start(&mut self, mut cmd: Command, prompt: &str) -> io::Result<()> {
        if self.running()
            || prompt.trim().is_empty()
            || prompt.len() > 65536
            || prompt.contains('\0')
        {
            return Err(io::Error::other(
                "Use a non-empty prompt up to 64 KiB and wait for the current turn.",
            ));
        }
        if let Some(id) = &self.session {
            cmd.args(["--session", id]);
        }
        crate::work::default_interrupt(&mut cmd);
        let root = cmd
            .get_current_dir()
            .map(Path::to_owned)
            .unwrap_or_default();
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut diagnostic = child.stderr.take().unwrap();
        let (tx, events) = mpsc::sync_channel(64);
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let review = cmd.get_args().any(|arg| arg == "--desktop-review");
        let (replies, decisions) = mpsc::sync_channel::<(u64, bool)>(1);
        let flight = Flight {
            replies: review.then_some(replies),
            started: Instant::now(),
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            child,
            events,
            stopped: None,
            error: None,
            hint: None,
            diagnostic: String::new(),
        };
        let text = prompt.to_owned();
        let err = tx.clone();
        std::thread::Builder::new()
            .name("axio-input".into())
            .spawn(move || {
                if review {
                    let prompt = serde_json::Value::String(text);
                    if writeln!(input, "{prompt}").is_err() {
                        return;
                    }
                    for (request, allow) in decisions {
                        let reply = serde_json::json!({"request":request,"allow":allow});
                        if writeln!(input, "{reply}").is_err() {
                            break;
                        }
                    }
                } else {
                    let _ = input.write_all(text.as_bytes());
                }
            })?;
        std::thread::Builder::new()
            .name("axio-status".into())
            .spawn(move || {
                // Raw stderr is classified and redacted here and never kept.
                let mut buf = Vec::new();
                let _ = diagnostic.by_ref().take(16384).read_to_end(&mut buf);
                if io::copy(&mut diagnostic, &mut io::sink()).is_ok_and(|n| n > 0) {
                    // The cut can fall inside a secret, so drop the partial line.
                    let whole = buf.iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1);
                    buf.truncate(whole);
                }
                let s = String::from_utf8_lossy(&buf);
                let shown = redact(&s, std::env::home_dir().as_deref());
                let _ = err.send(Output::Diagnostic(hint(&s), shown));
            })?;
        std::thread::Builder::new()
            .name("axio-stream".into())
            .spawn(move || {
                loop {
                    let mut line = Vec::new();
                    match output
                        .by_ref()
                        .take((LIMIT + 1) as u64)
                        .read_until(b'\n', &mut line)
                    {
                        Ok(0) => break,
                        Ok(n) if n <= LIMIT && line.last() == Some(&b'\n') => {
                            if tx.send(Output::Line(line)).is_err() {
                                break;
                            }
                        }
                        _ => {
                            let _ = tx.send(Output::Problem("Invalid engine stream"));
                            break;
                        }
                    }
                }
            })?;
        self.latest_id = flight.id;
        self.elapsed_seconds = 0;
        self.last_update = 0;
        self.flight = Some(flight);
        self.history.push(Answer {
            prompt: prompt.to_owned(),
            status: "Starting",
            root,
            ..Default::default()
        });
        if self.history.len() > 100 {
            self.history.remove(0);
        }
        Ok(())
    }
    // The child PID can be recycled while a confirmation is on screen.
    pub fn target(&self) -> Option<u64> {
        self.flight
            .as_ref()
            .filter(|f| f.stopped.is_none())
            .map(|f| f.id)
    }
    pub fn reviewing(&self) -> bool {
        self.flight.as_ref().is_some_and(|f| f.replies.is_some())
    }

    pub fn pending_review(&self) -> Option<(u64, &Review)> {
        let id = self.target()?;
        self.flight.as_ref()?.replies.as_ref()?;
        Some((id, self.history.last()?.review.as_ref()?))
    }

    pub fn show_review(&mut self, id: u64, request: u64, open: bool) {
        if self
            .pending_review()
            .is_some_and(|(run, r)| run == id && r.request == request)
        {
            self.history
                .last_mut()
                .unwrap()
                .review
                .as_mut()
                .unwrap()
                .open = open;
        }
    }

    pub fn decide(&mut self, id: u64, request: u64, allow: bool) -> bool {
        if !self
            .pending_review()
            .is_some_and(|(run, r)| run == id && r.request == request && (!allow || r.open))
        {
            return false;
        }
        let Some(sender) = self.flight.as_ref().and_then(|f| f.replies.as_ref()) else {
            return false;
        };
        if sender.try_send((request, allow)).is_err() {
            self.stop();
            return false;
        }
        let answer = self.history.last_mut().unwrap();
        answer.review = None;
        answer.status = if allow { "Running action" } else { "Declined" };
        true
    }

    pub fn stop_target(&mut self, id: u64) -> bool {
        if self.target() != Some(id) {
            return false;
        }
        self.stop();
        true
    }
    fn stop(&mut self) {
        if let Some(f) = &mut self.flight
            && f.stopped.is_none()
        {
            // This unreaped child still owns its PID. Let the engine flush its session first.
            #[cfg(windows)]
            let _ = f.child.kill();
            #[cfg(unix)]
            unsafe {
                libc::kill(f.child.id() as i32, libc::SIGINT);
            }
            f.replies.take();
            self.history.last_mut().unwrap().review = None;
            f.stopped = Some(Instant::now());
            self.history.last_mut().unwrap().status = "Stopping";
        }
    }
    pub fn pump(&mut self) -> bool {
        let Some(f) = self.flight.as_mut() else {
            return false;
        };
        if f.stopped.is_some_and(|at| at.elapsed() >= STOP_GRACE) {
            let _ = f.child.kill();
        }
        let seconds = f.started.elapsed().as_secs();
        let mut changed = seconds != self.elapsed_seconds;
        self.elapsed_seconds = seconds;
        let answer = self.history.last_mut().unwrap();
        for _ in 0..128 {
            match f.events.try_recv() {
                Ok(Output::Line(line)) => {
                    self.last_update = seconds;
                    if answer.event(&line).is_err()
                        || (answer.review.is_some() && f.replies.is_none())
                        || (self.session.is_some()
                            && answer.session.is_some()
                            && self.session != answer.session)
                    {
                        f.error = Some("Invalid engine stream");
                        let _ = f.child.kill();
                    }
                    if self.session.is_none() {
                        self.session.clone_from(&answer.session)
                    }
                    changed = true;
                }
                Ok(Output::Problem(e)) => {
                    f.error = Some(e);
                    let _ = f.child.kill();
                }
                Ok(Output::Diagnostic(hint, text)) => {
                    f.hint = hint;
                    f.diagnostic = text;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let status = match f.child.try_wait() {
                        Ok(None) => break,
                        Ok(Some(s)) => s.success(),
                        Err(_) => false,
                    };
                    answer.review = None;
                    answer.status = if f.stopped.is_some() {
                        "Stopped"
                    } else if let Some(e) = f.error {
                        e
                    } else {
                        match answer.outcome {
                            Some("Complete") if !status => "Engine failed",
                            Some(s) => s,
                            None if answer.session.is_none() => "Could not start",
                            None => "Incomplete reply",
                        }
                    };
                    answer.cause = cause(answer.status, answer.stop, f.hint);
                    if !answer.cause.is_empty() {
                        answer.diagnostic = std::mem::take(&mut f.diagnostic);
                    }
                    self.flight = None;
                    return true;
                }
            }
        }
        changed
    }
}
#[cfg(test)]
mod tests;
