//! Background commands: what `shell` started with `background`, kept
//! under handles such as `bg-1` that the `process` tool polls, writes to
//! and stops.
//!
//! Each command runs through the process door as a [`Background`] child
//! of the session's runtime, so it ends with its whole process group or
//! job when it is stopped, when the runtime shuts down and when Axio dies.
//! A handle stays open until a poll or stop has reported how its command
//! ended, and at most [`OPEN`] are open at once. No command outlives
//! the run, but a session's log keeps naming the handles its earlier runs
//! and branches gave, so a continued session counts on after the highest
//! of them, [`Branch::background`](crate::session::Branch::background),
//! and a handle never names a second command in one session.
//!
//! A command that ends between calls is announced once, after the result
//! of the next call of any tool, so the model learns of the exit without
//! polling for it.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axio_core::{Effect, Tool};
use serde_json::{Value, json};

use crate::process::{Background, Cleanup, End, Exit, InputError, Kept, Output, QUEUED_INPUT};
use crate::{Cancel, outputs};

#[cfg(test)]
mod tests;

/// The tool's name in declarations and calls.
pub const NAME: &str = "process";
/// The most handles open at once.
pub const OPEN: usize = 16;
/// The longest a poll may wait, in seconds.
pub const MAX_WAIT: u64 = 60;
/// The most input one call sends.
pub const INPUT: usize = 64 << 10;
/// How long a stop waits beyond the command's grace period for it to end.
const SETTLE: Duration = Duration::from_secs(5);
/// The most of a command line shown with its handle.
const LABEL: usize = 80;
/// What follows the handle in the result of a start.
const STARTED: &str = ". Use process with this handle to poll its new output, write to its input \
                       or stop it. It stops when the session ends.";

/// The background commands of one session's runtime. Clones share them.
#[derive(Clone, Default)]
pub struct Processes(Arc<Mutex<Inner>>);

impl std::fmt::Debug for Processes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Processes").field(&self.handles()).finish()
    }
}

#[derive(Default)]
struct Inner {
    /// The number of the last handle given.
    last: u64,
    open: Vec<Open>,
}

struct Open {
    handle: String,
    label: String,
    process: Arc<Background>,
    /// How long the door gives the command to stop before killing it.
    grace: Duration,
    /// Its end was announced.
    announced: bool,
}

/// Inspect session jobs without extending the lifetime of their process table.
#[derive(Default)]
pub struct Monitor(std::sync::Weak<Mutex<Inner>>);

pub struct Job {
    pub handle: String,
    pub label: String,
    pub status: String,
    pub running: bool,
}

impl Monitor {
    pub fn jobs(&self) -> Vec<Job> {
        let Some(inner) = self.0.upgrade() else {
            return Vec::new();
        };
        Processes(inner)
            .inner()
            .open
            .iter()
            .map(|open| {
                let process = &open.process;
                let (status, running) = match process.exit() {
                    Some(exit) => (format!("{} {}", open.handle, ended(&exit)), false),
                    None if process.stopping() => (format!("{} stopping", open.handle), false),
                    None => (
                        format!(
                            "{} running · {} s",
                            open.handle,
                            process.elapsed().as_secs()
                        ),
                        true,
                    ),
                };
                Job {
                    handle: open.handle.clone(),
                    label: open.label.clone(),
                    status,
                    running,
                }
            })
            .collect()
    }

    fn find(&self, handle: &str) -> Option<Arc<Background>> {
        Processes(self.0.upgrade()?)
            .inner()
            .open
            .iter()
            .find(|open| open.handle == handle)
            .map(|open| open.process.clone())
    }

    /// The most recent 8 KiB, independent of the model's poll cursor.
    pub fn preview(&self, handle: &str) -> Option<String> {
        Some(String::from_utf8_lossy(&self.find(handle)?.recent(8192)).into_owned())
    }

    /// Signal the process door without waiting for cleanup on the UI thread.
    pub fn stop(&self, handle: &str) {
        if let Some(process) = self.find(handle) {
            process.stop();
        }
    }
}

impl Processes {
    pub fn monitor(&self) -> Monitor {
        Monitor(Arc::downgrade(&self.0))
    }

    pub fn new() -> Processes {
        Processes::default()
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Numbers the next handles after `last`, the highest an earlier run
    /// or branch of the session gave, unless this run is past it already.
    pub fn follow(&self, last: u64) {
        let mut inner = self.inner();
        inner.last = inner.last.max(last);
    }

    /// Whether another command may start.
    pub(crate) fn has_room(&self) -> Result<(), String> {
        let inner = self.inner();
        if inner.last == u64::MAX {
            return Err(
                "This session has used every background handle number. Start a new session \
                 to run another command in the background."
                    .into(),
            );
        }
        if inner.open.len() >= OPEN {
            return Err(format!(
                "{OPEN} background commands are open. Stop one, or poll one that ended, \
                 before starting another."
            ));
        }
        Ok(())
    }

    /// Keeps a started command and describes it for the model.
    pub(crate) fn add(&self, process: Background, command: &str, grace: Duration) -> String {
        let label = label(command);
        let mut inner = self.inner();
        inner.last = inner.last.saturating_add(1);
        let handle = format!("bg-{}", inner.last);
        let text = format!("Started {label} in the background as {handle}{STARTED}");
        inner.open.push(Open {
            handle,
            label,
            process: Arc::new(process),
            grace,
            announced: false,
        });
        text
    }

    /// The handles open now, in the order their commands started.
    pub fn handles(&self) -> Vec<String> {
        self.inner()
            .open
            .iter()
            .map(|open| open.handle.clone())
            .collect()
    }

    /// The declaration to offer the model.
    pub fn tool() -> Tool {
        let description = format!(
            "Works with a command that shell started in the background, by the handle its \
             result named, such as bg-1. action is one of poll, write or stop. poll returns \
             whether the command is running or how it ended, and the output that arrived \
             since the last poll, never repeating earlier output; with wait, it first waits \
             up to that many seconds (at most {MAX_WAIT}) for new output or for the command \
             to end. write sends input as written to the command's standard input, at most \
             {} KiB a call; end_input then closes it. stop ends the command and every process \
             it started, then reports like poll. A handle stays open until a poll or stop \
             reports how its command ended. When a command ends between calls, a note after \
             the next result says so. Every background command stops when the session ends.",
            INPUT >> 10
        );
        let parameters = json!({
            "type": "object",
            "properties": {
                "handle": { "type": "string", "description": "The handle shell named, such as bg-1." },
                "action": { "type": "string", "description": "poll, write or stop." },
                "wait": { "type": "integer", "description": format!("For poll: seconds to wait for new output or the end, from 0 to {MAX_WAIT}. The default is 0.") },
                "input": { "type": "string", "description": "For write: the text to send, including any line break the command expects." },
                "end_input": { "type": "boolean", "description": "For write: close the input after sending, so the command reads its end." }
            },
            "required": ["handle", "action"],
            "additionalProperties": false
        });
        Tool::new(NAME, description, parameters, Effect::Mutating)
            .expect("the declaration uses only what Core checks")
    }

    /// Runs one call's arguments and describes the result for the model,
    /// with notes on other commands that ended. Cancelling stops a wait,
    /// never the command.
    pub fn call(&self, arguments: &str, cancel: &Cancel) -> Result<String, String> {
        let result = self.answer(arguments, cancel);
        self.noted(result)
    }

    fn answer(&self, arguments: &str, cancel: &Cancel) -> Result<String, String> {
        let arguments: Value = serde_json::from_str(arguments)
            .map_err(|error| format!("The arguments are not valid JSON: {error}."))?;
        let text = |key: &str| arguments.get(key).and_then(Value::as_str);
        let Some(handle) = text("handle") else {
            return Err("The arguments need a \"handle\" string.".into());
        };
        let (process, grace) = {
            let inner = self.inner();
            let open = inner
                .open
                .iter()
                .find(|open| open.handle == handle)
                .ok_or_else(|| {
                    format!(
                        "No background command is open as {handle}. A handle closes once a \
                         poll or stop reports how its command ended, and every background \
                         command stops when Axio exits."
                    )
                })?;
            (open.process.clone(), open.grace)
        };
        match text("action") {
            Some("poll") => {
                let wait = match arguments.get("wait") {
                    None => 0,
                    Some(seconds) => match seconds.as_u64() {
                        Some(seconds) if seconds <= MAX_WAIT => seconds,
                        _ => {
                            return Err(format!(
                                "wait must be a whole number of seconds from 0 to {MAX_WAIT}."
                            ));
                        }
                    },
                };
                if wait > 0 {
                    process.wait(Duration::from_secs(wait), true, cancel);
                }
                Ok(self.report(handle, &process))
            }
            Some("write") => {
                let input = text("input").unwrap_or("");
                let end = arguments.get("end_input").and_then(Value::as_bool) == Some(true);
                if input.is_empty() && !end {
                    return Err("write needs nonempty \"input\", or end_input.".into());
                }
                if input.len() > INPUT {
                    return Err(format!(
                        "The input is {} bytes; send at most {INPUT} bytes a call.",
                        input.len()
                    ));
                }
                match process.write(input.as_bytes(), end) {
                    Ok(()) => {
                        let mut text =
                            format!("Sent {} bytes to the input of {handle}.", input.len());
                        if end {
                            text.pop();
                            text.push_str(" and closed it.");
                        }
                        Ok(text)
                    }
                    Err(InputError::Ended) => Err(format!(
                        "{handle} has ended or is stopping, so it takes no input. Poll it to \
                         see how it ended."
                    )),
                    Err(InputError::Closed) => Err(format!(
                        "The input of {handle} was closed, so it takes no more."
                    )),
                    Err(InputError::Full) => Err(format!(
                        "{handle} has not read what was sent before, and at most {} KiB may \
                         wait. Poll it, or stop it if it is stuck.",
                        QUEUED_INPUT >> 10
                    )),
                }
            }
            Some("stop") => {
                if process.exit().is_none() {
                    process.stop();
                    process.wait(grace + SETTLE, false, cancel);
                }
                Ok(self.report(handle, &process))
            }
            _ => Err("action must be poll, write or stop.".into()),
        }
    }

    /// How the command stands and its new output. Once it has ended, the
    /// handle closes.
    fn report(&self, handle: &str, process: &Background) -> String {
        // Exit is published after the pipes drain. Observe it first so
        // bytes arriving just after the read cannot lose their handle.
        let exit = process.exit();
        let output = process.take_output();
        let elapsed = seconds(process.elapsed());
        let mut text = match &exit {
            None => format!("{handle} is running after {elapsed}."),
            Some(exit) => format!("{handle} {}", ended(exit)),
        };
        let kept = exit.as_ref().and_then(|_| process.kept());
        describe(&mut text, &output, exit.is_some(), kept.as_ref());
        if exit.is_some() {
            self.inner().open.retain(|open| open.handle != handle);
        }
        text
    }

    /// Notes on commands that ended since the last note, once each.
    pub fn notices(&self) -> Option<String> {
        let mut inner = self.inner();
        let notes: Vec<String> = inner
            .open
            .iter_mut()
            .filter(|open| !open.announced)
            .filter_map(|open| {
                let exit = open.process.exit()?;
                open.announced = true;
                Some(format!(
                    "[Background command {} ({}) {} Poll it for its last output.]",
                    open.handle,
                    open.label,
                    ended(&exit)
                ))
            })
            .collect();
        (!notes.is_empty()).then(|| notes.join("\n"))
    }

    /// `result` with notes on commands that ended after it.
    pub fn noted(&self, result: Result<String, String>) -> Result<String, String> {
        let Some(notes) = self.notices() else {
            return result;
        };
        let add = |mut text: String| {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&notes);
            text
        };
        result.map(add).map_err(add)
    }
}

/// How a command ended, as the rest of a sentence about it.
fn ended(exit: &Result<Exit, String>) -> String {
    let exit = match exit {
        Ok(exit) => exit,
        Err(reason) => return format!("ended, but how is unknown: {reason}."),
    };
    let elapsed = seconds(exit.elapsed);
    let mut text = match exit.end {
        End::Exited(code) => format!("exited with code {code} after {elapsed}."),
        End::Signal(signal) => format!("was ended by signal {signal} after {elapsed}."),
        End::TimedOut => format!("timed out after {elapsed} and was stopped."),
        End::Cancelled => format!("was stopped after {elapsed}."),
    };
    if let Cleanup::Missed(reason) = exit.cleanup {
        text.push_str(&format!(
            " Some processes it started may still be running: {reason}."
        ));
    }
    text
}

fn seconds(elapsed: Duration) -> String {
    format!("{:.2} s", elapsed.as_secs_f64())
}

/// Appends new output to `text`, with where to find what a cut left out.
fn describe(text: &mut String, output: &Output, ended: bool, kept: Option<&Kept>) {
    let saved = match kept {
        Some(Kept::Saved {
            handle,
            complete: true,
            ..
        }) => format!(
            "The whole output is saved as {handle}: read it with {} by line range, or search \
             it with a pattern.",
            outputs::NAME
        ),
        Some(Kept::Saved { handle, bytes, .. }) => format!(
            "The first {bytes} bytes of the output are saved as {handle}: read them with {} by \
             line range, or search them with a pattern.",
            outputs::NAME
        ),
        Some(Kept::Failed(reason)) => format!("The whole output could not be saved: {reason}."),
        None => String::new(),
    };
    if output.is_empty() {
        text.push_str(" No new output.");
    } else {
        text.push_str("\n\n");
        text.push_str(&String::from_utf8_lossy(output.head()));
        if output.is_cut() {
            if !text.ends_with('\n') {
                text.push('\n');
            }
            let hint = if ended {
                saved.clone()
            } else {
                "Poll more often to see all of it.".into()
            };
            text.push_str(&format!(
                "[{} lines ({} bytes) cut from the middle of the new output.{}{hint}]\n",
                output.omitted_lines(),
                output.omitted_bytes(),
                if hint.is_empty() { "" } else { " " },
            ));
            text.push_str(&String::from_utf8_lossy(output.tail()));
            return;
        }
    }
    if !saved.is_empty() {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&format!("[{saved}]"));
    }
}

/// The number of the handle a tool result names as started, read from
/// its first line exactly as [`Processes::add`] writes it, so output a
/// command printed is not taken for a handle.
pub(crate) fn started(result: &str) -> Option<u64> {
    let line = result.lines().next()?;
    let named = line.strip_prefix("Started ")?.strip_suffix(STARTED)?;
    let (_, number) = named.rsplit_once(" in the background as bg-")?;
    if !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    number.parse().ok()
}

/// The command's first line, shortened to [`LABEL`] characters.
fn label(command: &str) -> String {
    let command = command.trim();
    let first = command.lines().next().unwrap_or_default();
    let mut label: String = first.chars().take(LABEL).collect();
    if label.len() < command.len() {
        label.push('…');
    }
    label
}
