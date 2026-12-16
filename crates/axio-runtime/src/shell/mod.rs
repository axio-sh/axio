//! The shell tool: one command line through the process door.
//!
//! On Unix the command runs with `/bin/bash -c` where bash is installed,
//! because models write bash syntax, and with `/bin/sh -c` elsewhere. On
//! Windows it runs with the platform's default command interpreter, the
//! `cmd.exe` that `ComSpec` names, as `cmd /d /s /c "<command>"`: `/d`
//! skips AutoRun commands from the registry and `/s` passes the command
//! line through unchanged. Neither reads startup files.
//!
//! A call with `background` starts the command through the door's
//! background start instead and returns its [handle](crate::background)
//! at once.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use axio_core::{Batch, Effect, Stop, Tool};
use serde_json::{Value, json};

use crate::background::{self, Processes};
use crate::cancel::Wake;
use crate::outputs::{self, Outputs};
use crate::process::{self, Cleanup, End, Kept, Limits, Outcome, Progress, Spec};
use crate::{Cancel, Runtime};

/// The tool's name in declarations and calls.
pub const NAME: &str = "shell";
/// The timeout of a call that sets none.
pub const TIMEOUT: Duration = Duration::from_secs(120);
/// The longest timeout a call may set.
pub const MAX_TIMEOUT: Duration = Duration::from_secs(600);
/// The most lines [`Shell::run_watched`] shows of a running command.
pub const LATEST_LINES: usize = 5;
/// The shortest time between two showings of a running command's lines.
pub const PROGRESS: Duration = Duration::from_millis(200);
/// Set to `1` in every command's environment, so scripts can tell that
/// Axio started them. A working name.
pub const MARKER: &str = "AXIO";

/// The variables Axio's provider credentials come from. Commands do not
/// receive them unless the user allows one by name.
const WITHHELD: [&str; 3] = crate::provider::CLOUD_KEYS;

/// The variables a command receives.
#[derive(Clone, Debug)]
pub struct Environment {
    vars: Vec<(OsString, OsString)>,
}

impl Environment {
    /// Axio's own environment without its provider credentials, except
    /// those `allow` names, plus the [`MARKER`].
    pub fn inherit(allow: &[&str]) -> Environment {
        Environment::from_vars(std::env::vars_os(), allow)
    }

    /// The same, starting from `vars` instead of Axio's own environment.
    pub fn from_vars(
        vars: impl IntoIterator<Item = (OsString, OsString)>,
        allow: &[&str],
    ) -> Environment {
        let withheld = |name: &OsStr| {
            WITHHELD.iter().any(|withheld| same_name(name, withheld))
                && !allow.iter().any(|allowed| same_name(name, allowed))
        };
        let mut vars: Vec<_> = vars
            .into_iter()
            .filter(|(name, _)| !withheld(name) && !same_name(name, MARKER))
            .collect();
        vars.push((MARKER.into(), "1".into()));
        Environment { vars }
    }

    /// Withholds `names` too, such as the variables the user's endpoints
    /// take their keys from.
    pub fn withhold(mut self, names: &[&str]) -> Environment {
        self.vars
            .retain(|(name, _)| !names.iter().any(|withheld| same_name(name, withheld)));
        self
    }
}

/// A session-local hint shared with the worker that launches commands.
#[derive(Clone, Debug, Default)]
pub struct ColourScheme(Arc<AtomicU8>);

impl ColourScheme {
    pub fn set_light(&self, light: bool) {
        self.0.store(if light { 2 } else { 1 }, Ordering::Relaxed);
    }

    fn value(&self) -> Option<&'static str> {
        match self.0.load(Ordering::Relaxed) {
            1 => Some("15;0"),
            2 => Some("0;15"),
            _ => None,
        }
    }
}

/// The settings of the shell tool.
#[derive(Clone, Debug)]
pub struct Shell {
    scheme: ColourScheme,
    program: OsString,
    dir: PathBuf,
    env: Vec<(OsString, OsString)>,
    timeout: Duration,
    max_timeout: Duration,
    limits: Limits,
    grace: Duration,
    outputs: Option<Outputs>,
    processes: Processes,
}

impl Shell {
    pub fn with_colour_scheme(mut self, scheme: ColourScheme) -> Self {
        self.scheme = scheme;
        self
    }

    /// Runs commands in `dir` with `environment`, the default timeouts and
    /// the door's default output limits and grace.
    pub fn new(dir: impl Into<PathBuf>, environment: Environment) -> Shell {
        Shell {
            scheme: Default::default(),
            program: interpreter(),
            dir: dir.into(),
            env: environment.vars,
            timeout: TIMEOUT,
            max_timeout: MAX_TIMEOUT,
            limits: Limits::default(),
            grace: process::GRACE,
            outputs: None,
            processes: Processes::new(),
        }
    }

    /// The commands this shell started in the background, which the
    /// `process` tool works with. Clones of the shell share them.
    pub fn processes(&self) -> &Processes {
        &self.processes
    }

    /// Saves the whole output of each command whose result is cut in
    /// `outputs`, so the model can read it back by handle.
    pub fn outputs(mut self, outputs: Outputs) -> Shell {
        self.outputs = Some(outputs);
        self
    }

    /// The timeout of a call that sets none, and the most a call may set.
    /// Both are whole seconds and the default is at most the maximum.
    pub fn timeouts(mut self, default: Duration, max: Duration) -> Shell {
        assert!(default <= max, "the default timeout exceeds the maximum");
        self.timeout = default;
        self.max_timeout = max;
        self
    }

    pub fn limits(mut self, limits: Limits) -> Shell {
        self.limits = limits;
        self
    }

    /// How long a command asked to stop may take before it is killed.
    pub fn grace(mut self, grace: Duration) -> Shell {
        self.grace = grace;
        self
    }

    /// The shell that runs each command.
    pub fn interpreter(&self) -> &std::path::Path {
        std::path::Path::new(&self.program)
    }

    /// The declaration to offer the model.
    pub fn tool(&self) -> Tool {
        let program = std::path::Path::new(&self.program);
        let program = program.file_name().unwrap_or(program.as_os_str());
        let description = format!(
            "Runs a command line with {} in the session's working directory and returns its \
             exit status, how long it ran and its combined standard output and error. \
             Standard input is empty. Long output keeps its start and end, and when the \
             session can save it, the result names a handle to read the whole output with \
             read_output. The command and \
             every process it started are stopped when it exits, when it runs past its \
             timeout and when the turn is cancelled, so nothing keeps running afterwards. \
             With background, the command starts and the result names a handle such as bg-1 \
             at once, for servers, watchers and other commands that keep running or wait \
             for input; {} polls its output, writes to its input and stops it. A background \
             command has no timeout and stops when the session ends.",
            program.display(),
            background::NAME
        );
        let parameters = json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "The command line to run."
                },
                "timeout": {
                    "type": "integer",
                    "description": format!(
                        "Seconds to let the command run, from 1 to {}. The default is {}.",
                        self.max_timeout.as_secs(),
                        self.timeout.as_secs()
                    )
                },
                "background": {
                    "type": "boolean",
                    "description": "Start the command in the background and return its handle at once."
                }
            },
            "required": ["command"],
            "additionalProperties": false
        });
        Tool::new(NAME, description, parameters, Effect::Mutating)
            .expect("the declaration uses only what Core checks")
    }

    /// Runs one call's arguments to the end, or starts the command in the
    /// background, and describes the result for the model, with notes on
    /// background commands that ended. A command that exits with 0 or
    /// starts in the background is `Ok`; any other end, including
    /// arguments it cannot use, is `Err`.
    pub fn run(
        &self,
        runtime: &Runtime,
        arguments: &str,
        cancel: &Cancel,
    ) -> Result<String, String> {
        self.processes
            .noted(self.execute(runtime, arguments, cancel, None))
    }

    /// Runs a call as [`run`](Self::run) does, and shows `watch` the
    /// command's latest lines, at most [`LATEST_LINES`] of them, whenever
    /// it has written more, at most once each [`PROGRESS`]. They are for
    /// people: the result the model receives is unchanged.
    pub fn run_watched(
        &self,
        runtime: &Runtime,
        arguments: &str,
        cancel: &Cancel,
        watch: &mut dyn FnMut(&str),
    ) -> Result<String, String> {
        self.processes
            .noted(self.execute(runtime, arguments, cancel, Some(watch)))
    }

    fn execute(
        &self,
        runtime: &Runtime,
        arguments: &str,
        cancel: &Cancel,
        watch: Option<&mut dyn FnMut(&str)>,
    ) -> Result<String, String> {
        let Arguments {
            command,
            timeout,
            background,
        } = self.arguments(arguments)?;
        let spec = Spec::new(&self.program, &self.dir)
            .envs(self.env.iter().cloned())
            .limits(self.limits)
            .timeout(timeout)
            .grace(self.grace);
        let spec = match self.scheme.value() {
            Some(value)
                if !self
                    .env
                    .iter()
                    .any(|(name, _)| same_name(name, "COLORFGBG")) =>
            {
                spec.env("COLORFGBG", value)
            }
            _ => spec,
        };
        #[cfg(unix)]
        let spec = spec.arg("-c").arg(&command);
        #[cfg(windows)]
        let spec = spec.raw_arg(format!("/d /s /c \"{command}\""));
        if background {
            self.processes.has_room()?;
            if cancel.is_cancelled() {
                return Err("The command was cancelled before it started.".into());
            }
            let keep = self.outputs.as_ref().map(Outputs::keeper);
            let started = runtime
                .start_process(spec, keep)
                .map_err(|error| format!("The command could not start: {error}."))?;
            return Ok(self.processes.add(started, &command, self.grace));
        }
        let keep = self.outputs.as_ref().map(Outputs::keeper);
        let outcome = match watch {
            None => runtime.run_child(spec, keep, cancel, None),
            Some(watch) => {
                let mut show = |progress: Progress<'_>| {
                    let whole = progress.written == progress.recent.len() as u64;
                    watch(&latest(progress.recent, whole, LATEST_LINES));
                };
                runtime.run_child(spec, keep, cancel, Some((PROGRESS, &mut show)))
            }
        };
        let outcome = outcome.map_err(|error| format!("The command could not start: {error}."))?;
        let text = describe(&outcome);
        match outcome.end {
            End::Exited(0) => Ok(text),
            _ => Err(text),
        }
    }

    fn arguments(&self, arguments: &str) -> Result<Arguments, String> {
        let arguments: Value = serde_json::from_str(arguments)
            .map_err(|error| format!("The arguments are not valid JSON: {error}."))?;
        let command = match arguments.get("command") {
            Some(Value::String(command)) if !command.trim().is_empty() => command.clone(),
            _ => return Err("The arguments need a nonblank \"command\" string.".into()),
        };
        let background = match arguments.get("background") {
            None => false,
            Some(Value::Bool(background)) => *background,
            Some(_) => return Err("\"background\" must be true or false.".into()),
        };
        if background && arguments.get("timeout").is_some() {
            return Err(
                "A background command has no timeout; leave out \"timeout\", and stop it \
                 with process when it is no longer needed."
                    .into(),
            );
        }
        let max = self.max_timeout.as_secs();
        let timeout = match arguments.get("timeout") {
            None => self.timeout,
            Some(seconds) => match seconds.as_u64() {
                Some(seconds) if (1..=max).contains(&seconds) => Duration::from_secs(seconds),
                _ => {
                    return Err(format!(
                        "The timeout must be a whole number of seconds from 1 to {max}."
                    ));
                }
            },
        };
        Ok(Arguments {
            command,
            timeout,
            background,
        })
    }

    /// Answers the shell call at `index` of the batch. Cancelling the turn
    /// or `scope` stops the command and the whole tree it started.
    pub fn answer(
        &self,
        runtime: &Runtime,
        batch: &mut Batch<'_>,
        index: usize,
        scope: &Cancel,
    ) -> Result<(), Stop> {
        self.answer_shown(runtime, batch, index, scope, &mut |_, _| {})
    }

    /// Answers the call as [`answer`](Self::answer) does, and shows `seen`
    /// the result before the model receives it, and whether the turn has
    /// stopped.
    pub fn answer_shown(
        &self,
        runtime: &Runtime,
        batch: &mut Batch<'_>,
        index: usize,
        scope: &Cancel,
        seen: &mut dyn FnMut(&Result<String, String>, bool),
    ) -> Result<(), Stop> {
        let arguments = batch
            .calls()
            .get(index)
            .ok_or(Stop::Tool)?
            .arguments
            .to_owned();
        let cancel = Cancel::new();
        let forward: Arc<Wake> = {
            let cancel = cancel.clone();
            Arc::new(move || cancel.cancel())
        };
        if !scope.register(&forward) {
            cancel.cancel();
        }
        let registration = batch.stop_token().register({
            let cancel = cancel.clone();
            move || cancel.cancel()
        })?;
        let result = self.run(runtime, &arguments, &cancel);
        drop(registration);
        seen(&result, batch.check().is_err());
        batch.report(index, result)
    }
}

/// A shell call's arguments.
struct Arguments {
    command: String,
    timeout: Duration,
    background: bool,
}

/// The result for the model: how the command ended, then its output.
fn describe(outcome: &Outcome) -> String {
    let elapsed = format!("{:.2} s", outcome.elapsed.as_secs_f64());
    let mut text = match outcome.end {
        End::Exited(code) => format!("Exit code {code} after {elapsed}."),
        End::Signal(signal) => format!("Ended by signal {signal} after {elapsed}."),
        End::TimedOut => format!("The command timed out after {elapsed} and was stopped."),
        End::Cancelled => format!("The command was cancelled after {elapsed} and was stopped."),
    };
    if let Cleanup::Missed(reason) = outcome.cleanup {
        text.push_str(&format!(
            " Some processes it started may still be running: {reason}."
        ));
    }
    let output = &outcome.output;
    if output.is_empty() {
        text.push_str(" No output.");
        return text;
    }
    text.push_str("\n\n");
    text.push_str(&String::from_utf8_lossy(output.head()));
    if output.is_cut() {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        const NARROW: &str = "run the command again with its output narrowed, for example \
                              with grep, head or tail";
        let hint = match &outcome.kept {
            Some(Kept::Saved {
                handle,
                complete: true,
                ..
            }) => format!(
                "The whole output is saved as {handle}: read it with {} by line range, or \
                 search it with a pattern.",
                outputs::NAME
            ),
            Some(Kept::Saved { handle, bytes, .. }) => format!(
                "The first {bytes} bytes of the output are saved as {handle}: read them with \
                 {} by line range, or search them with a pattern. To see the rest, {NARROW}.",
                outputs::NAME
            ),
            Some(Kept::Failed(reason)) => {
                format!("The whole output could not be saved: {reason}. To see them, {NARROW}.")
            }
            None => format!("To see them, {NARROW}."),
        };
        text.push_str(&format!(
            "[{} lines ({} bytes) cut from the middle. {hint}]\n",
            output.omitted_lines(),
            output.omitted_bytes()
        ));
        text.push_str(&String::from_utf8_lossy(output.tail()));
    }
    text
}

/// At most the last `count` lines of `recent`, the end of a command's
/// output, as a terminal would show them: a carriage return starts its
/// line again, and invalid UTF-8 is replaced. Unless `whole`, the output
/// before `recent` is gone, so a first line cut short is left out, as is
/// a character cut short at the start.
fn latest(recent: &[u8], whole: bool, count: usize) -> String {
    let mut recent = recent;
    if !whole {
        let continuing = recent
            .iter()
            .take(3)
            .take_while(|byte| **byte & 0xC0 == 0x80)
            .count();
        recent = &recent[continuing..];
        if let Some(end) = recent.iter().position(|byte| *byte == b'\n') {
            recent = &recent[end + 1..];
        }
    }
    let text = String::from_utf8_lossy(recent);
    let text = text.strip_suffix('\n').unwrap_or(&text);
    let lines: Vec<&str> = text
        .split('\n')
        .map(|line| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            line.rsplit('\r').next().unwrap_or(line)
        })
        .collect();
    lines[lines.len().saturating_sub(count)..].join("\n")
}

#[cfg(unix)]
fn interpreter() -> OsString {
    if std::path::Path::new("/bin/bash").is_file() {
        "/bin/bash".into()
    } else {
        "/bin/sh".into()
    }
}

#[cfg(windows)]
fn interpreter() -> OsString {
    std::env::var_os("ComSpec")
        .filter(|path| std::path::Path::new(path).is_absolute())
        .unwrap_or_else(|| {
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
            PathBuf::from(root).join("System32").join("cmd.exe").into()
        })
}

/// Windows names variables without regard to case.
fn same_name(name: &OsStr, other: &str) -> bool {
    if cfg!(windows) {
        name.eq_ignore_ascii_case(other)
    } else {
        name == other
    }
}

#[cfg(test)]
mod tests;
