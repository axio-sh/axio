// The shipped Axio executable owns credentials, project policy, tools and
// session storage. Desktop consumes the versioned stream, never a TUI screen.
use serde_json::Value;
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

// The engine gets two seconds to stop tools and one to write its result.
const STOP_GRACE: Duration = Duration::from_millis(3500);
const LIMIT: usize = 4 * 1024 * 1024;

pub fn command(exe: &Path, root: &Path, model: Option<&str>) -> Command {
    let mut cmd = Command::new(exe);
    cmd.current_dir(root).args([
        "--print",
        "--json",
        "--strict",
        "--deny",
        "shell",
        "--deny",
        "write_file",
        "--deny",
        "edit_file",
    ]);
    if let Some(model) = model {
        cmd.args(["--model", model]);
    }
    cmd
}

#[derive(Default)]
pub struct Answer {
    pub prompt: String,
    pub text: String,
    pub status: &'static str,
    pub tools: Vec<String>,
    session: Option<String>,
    outcome: Option<&'static str>,
    ended: Option<String>,
}
impl Answer {
    pub fn complete(&self) -> bool {
        self.status == "Complete"
    }
    fn event(&mut self, line: &[u8]) -> Result<(), ()> {
        let v: Value = serde_json::from_slice(line).map_err(|_| ())?;
        let kind = v["type"].as_str().ok_or(())?;
        if self.outcome.is_some() {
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
                    self.tools.push(name.into());
                }
            }
            "turn.ended" => {
                if self.ended.is_some() || self.session.is_none() {
                    return Err(());
                }
                let outcome = v["outcome"].as_str().ok_or(())?;
                self.ended = Some(outcome.to_owned());
            }
            "result" => {
                if v["version"] != 1
                    || self.ended.is_none()
                    || self.ended.as_deref() != v["turn_outcome"].as_str()
                    || self.session.as_deref() != v["session"].as_str()
                {
                    return Err(());
                }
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

enum Output {
    Line(Vec<u8>),
    Problem(&'static str),
}
struct Flight {
    child: Child,
    events: Receiver<Output>,
    stopped: Option<Instant>,
    error: Option<&'static str>,
}
impl Drop for Flight {
    fn drop(&mut self) {
        // Keep draining the channel while the engine flushes the interrupted turn.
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
    pub history: Vec<Answer>,
    pub session: Option<String>,
    pub chatgpt: bool,
    flight: Option<Flight>,
}
impl Agent {
    pub fn running(&self) -> bool {
        self.flight.is_some()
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
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut diagnostic = child.stderr.take().unwrap();
        let (tx, events) = mpsc::sync_channel(64);
        let flight = Flight {
            child,
            events,
            stopped: None,
            error: None,
        };
        let text = prompt.to_owned();
        let err = tx.clone();
        std::thread::Builder::new()
            .name("axio-input".into())
            .spawn(move || {
                let _ = input.write_all(text.as_bytes());
                drop(input);
            })?;
        std::thread::Builder::new()
            .name("axio-status".into())
            .spawn(move || {
                // Classify setup errors without retaining or presenting raw stderr.
                let mut buf = Vec::new();
                let _ = diagnostic.by_ref().take(16384).read_to_end(&mut buf);
                let _ = io::copy(&mut diagnostic, &mut io::sink());
                let s = String::from_utf8_lossy(&buf);
                let hint = if s.contains("No model is configured") {
                    "Choose ChatGPT or configure an Axio default model"
                } else if s.contains("auth login") || s.contains("sign in") {
                    "Sign in with axio auth login chatgpt"
                } else if s.contains("API key") || s.contains("auth set") {
                    "Configure the provider in Axio"
                } else {
                    return;
                };
                let _ = err.send(Output::Problem(hint));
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
        self.flight = Some(flight);
        self.history.push(Answer {
            prompt: prompt.to_owned(),
            status: "Starting",
            ..Default::default()
        });
        if self.history.len() > 100 {
            self.history.remove(0);
        }
        Ok(())
    }
    pub fn stop(&mut self) {
        if let Some(f) = &mut self.flight
            && f.stopped.is_none()
        {
            // This unreaped child still owns its PID. Let the engine flush its session first.
            unsafe {
                libc::kill(f.child.id() as i32, libc::SIGINT);
            }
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
        let answer = self.history.last_mut().unwrap();
        let mut changed = false;
        for _ in 0..128 {
            match f.events.try_recv() {
                Ok(Output::Line(line)) => {
                    if answer.event(&line).is_err()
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
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let status = match f.child.try_wait() {
                        Ok(None) => break,
                        Ok(Some(s)) => s.success(),
                        Err(_) => false,
                    };
                    answer.status = if f.stopped.is_some() {
                        "Stopped"
                    } else if let Some(e) = f.error {
                        e
                    } else {
                        match answer.outcome {
                            Some("Complete") if !status => "Engine failed",
                            Some(s) => s,
                            None if answer.session.is_none() => {
                                "Could not start · check axio doctor"
                            }
                            None => "Incomplete reply",
                        }
                    };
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
