//! The process door: the one way Axio starts a child process.
//!
//! [`Runtime::run_process`] hands a [`Spec`] to the I/O thread, which owns
//! the child from start to reaping. The spec names the program, its
//! arguments, working directory and complete environment; nothing is
//! inherited from Axio. Standard input is empty. Standard output and
//! error are read as they arrive into one [`Output`] bounded by [`Limits`].
//! [`Runtime::run_process_keeping`] also hands the whole of a cut output
//! to a [`Keep`] as it arrives, so the caller can store it elsewhere.
//!
//! On Unix the child leads a new session, so it and everything it starts
//! share a process group and have no controlling terminal. On Windows it
//! starts suspended and joins a job object before it runs, so every
//! descendant is in the job, and closing the job kills them all.
//!
//! The child ends by exiting, by running past its timeout, by its caller
//! cancelling or by the runtime shutting down. In every case the I/O
//! thread then ends what remains of the group or job: SIGTERM to the group
//! (with SIGCONT, so stopped members can act on it), a grace period, then
//! SIGKILL; on Windows the job is terminated at once. It reaps the child,
//! reads the output to its end and waits until no process of the group
//! or job is left before it reports, so when a command returns nothing
//! it started is left running. A cancelled caller returns at once with
//! the output so far while the I/O thread finishes the cleanup, and
//! shutdown waits for that cleanup. A deadline the cleanup misses is
//! reported in [`Cleanup`], and the child stays owned until it is
//! reaped. Nothing is detached.
//!
//! If Axio dies first, however it dies, every group still ends. On Unix
//! each child registers its group, before it runs its program, with a
//! watcher process that ends the groups it holds once Axio is gone. On
//! Windows the system closes Axio's handle to each job, which kills every
//! process in it.
//!
//! [`Runtime::start_process`] starts a child in the background instead
//! and returns a [`Background`] handle at once. The child has no timeout,
//! and its standard input is a pipe that the handle writes to. The handle
//! takes the output that arrived since it last looked, waits for more or
//! for the end, and stops the child; the I/O thread owns and cleans it up
//! in every case as it does a child it runs to the end, including when
//! the handle is dropped and when the runtime shuts down.
//!
//! On Unix a descendant that starts a session or group of its own leaves
//! the group and is not ended. Containment closes that gap later.
//!
//! [`Runtime::watch_process`] also shows the caller the latest output
//! while the child runs, at most once an interval, on the caller's own
//! thread, so how often it is told depends on the interval and not on
//! how fast the child writes.

use std::ffi::OsString;
use std::fmt;
use std::future::{Future, poll_fn};
use std::io;
use std::path::PathBuf;
use std::pin::{Pin, pin};
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::process::ChildStdin;
use tokio::sync::mpsc;
use tokio::time::sleep;

use crate::cancel::Wake;
use crate::{Cancel, Runtime, Work};

mod capture;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

pub use capture::{Keep, Kept, Limits, Output};

use capture::Capture;
#[cfg(unix)]
use unix::{Group, prepare};
#[cfg(windows)]
use windows::{Group, prepare};

/// The default time a child may run.
pub const TIMEOUT: Duration = Duration::from_secs(120);
/// How long a group asked to stop may take before it is killed.
pub const GRACE: Duration = Duration::from_secs(3);
/// The grace left to a group when the runtime shuts down.
const CLOSING_GRACE: Duration = Duration::from_millis(250);
/// How long a killed group may take to exit and close its output.
const REAP: Duration = Duration::from_secs(2);
/// How often to check whether a group has emptied.
const POLL: Duration = Duration::from_millis(10);
/// How often a running child's job lets go of the processes that ended.
#[cfg(windows)]
const TEND: Duration = Duration::from_secs(1);
/// The most read from one pipe at a time.
const READ: usize = 16 * 1024;
/// The most input a background child may have waiting to be written.
pub const QUEUED_INPUT: usize = 1024 * 1024;

/// The most output a [`Progress`] report holds.
pub const RECENT: usize = 4 * 1024;

/// What the child reads from standard input.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum Stdin {
    /// End of file at once.
    #[default]
    Null,
}

#[derive(Clone, Debug)]
enum Arg {
    Plain(OsString),
    #[cfg(windows)]
    Raw(OsString),
}

/// Everything the door needs to start one child. Nothing is inherited
/// from Axio: the environment holds only the variables given here.
#[derive(Clone, Debug)]
pub struct Spec {
    program: OsString,
    args: Vec<Arg>,
    dir: PathBuf,
    env: Vec<(OsString, OsString)>,
    stdin: Stdin,
    limits: Limits,
    timeout: Duration,
    grace: Duration,
    /// A background child reads a pipe its handle writes to.
    piped: bool,
}

impl Spec {
    /// Runs `program` in `dir` with an empty environment, empty input, the
    /// default output limits, [`TIMEOUT`] and [`GRACE`].
    pub fn new(program: impl Into<OsString>, dir: impl Into<PathBuf>) -> Spec {
        Spec {
            program: program.into(),
            args: Vec::new(),
            dir: dir.into(),
            env: Vec::new(),
            stdin: Stdin::Null,
            limits: Limits::default(),
            timeout: TIMEOUT,
            grace: GRACE,
            piped: false,
        }
    }

    pub fn arg(mut self, arg: impl Into<OsString>) -> Spec {
        self.args.push(Arg::Plain(arg.into()));
        self
    }

    /// Appends text to the command line without quoting, for programs
    /// such as `cmd.exe` that parse their command line themselves.
    #[cfg(windows)]
    pub fn raw_arg(mut self, text: impl Into<OsString>) -> Spec {
        self.args.push(Arg::Raw(text.into()));
        self
    }

    pub fn env(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Spec {
        self.env.push((name.into(), value.into()));
        self
    }

    pub fn envs<K, V>(mut self, vars: impl IntoIterator<Item = (K, V)>) -> Spec
    where
        K: Into<OsString>,
        V: Into<OsString>,
    {
        self.env.extend(
            vars.into_iter()
                .map(|(name, value)| (name.into(), value.into())),
        );
        self
    }

    pub fn stdin(mut self, stdin: Stdin) -> Spec {
        self.stdin = stdin;
        self
    }

    pub fn limits(mut self, limits: Limits) -> Spec {
        self.limits = limits;
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Spec {
        self.timeout = timeout;
        self
    }

    pub fn grace(mut self, grace: Duration) -> Spec {
        self.grace = grace;
        self
    }

    fn command(&self) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(&self.program);
        for arg in &self.args {
            match arg {
                Arg::Plain(arg) => command.arg(arg),
                #[cfg(windows)]
                Arg::Raw(text) => command.raw_arg(text),
            };
        }
        let stdin = match self.stdin {
            _ if self.piped => Stdio::piped(),
            Stdin::Null => Stdio::null(),
        };
        command
            .current_dir(&self.dir)
            .env_clear()
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }
}

/// How a child ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum End {
    /// It exited with this code.
    Exited(i32),
    /// A signal it did not handle ended it (Unix).
    Signal(i32),
    /// It ran past its timeout and was stopped.
    TimedOut,
    /// Its caller or the runtime cancelled it, and it was stopped.
    Cancelled,
}

/// What happened to everything the child started once it ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cleanup {
    /// Every process of its group or job ended, and the child was reaped.
    Done,
    /// The caller was cancelled and returned at once. The I/O thread is
    /// still ending the group or job.
    Pending,
    /// A deadline passed first, for the reason given. The I/O thread keeps
    /// the child and reaps it if it ever exits.
    Missed(&'static str),
}

#[derive(Debug)]
#[non_exhaustive]
pub struct Outcome {
    pub end: End,
    /// From the start until the child exited or was told to stop. Cleanup
    /// is not included.
    pub elapsed: Duration,
    pub output: Output,
    pub cleanup: Cleanup,
    /// Where the whole output went, for a cut output of a child run with
    /// a keeper. `None` when nothing was cut or no keeper was given.
    pub kept: Option<Kept>,
}

/// What a running child has written so far, as
/// [`Runtime::watch_process`] reports it.
#[derive(Debug)]
#[non_exhaustive]
pub struct Progress<'a> {
    /// Since the call started the child.
    pub elapsed: Duration,
    /// Every byte the child has written so far, kept or not.
    pub written: u64,
    /// The latest output kept, at most [`RECENT`] bytes. It may begin
    /// inside a line or a character.
    pub recent: &'a [u8],
}

/// What [`Runtime::watch_process`] calls with each report.
type Watcher<'w> = dyn FnMut(Progress<'_>) + 'w;

#[derive(Debug)]
pub enum StartError {
    /// The I/O thread has stopped.
    Closed,
    /// The system could not start the program or give it a group or job
    /// of its own, or the working directory does not exist.
    Os(io::Error),
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StartError::Closed => f.write_str("the I/O thread has stopped"),
            StartError::Os(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for StartError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StartError::Closed => None,
            StartError::Os(error) => Some(error),
        }
    }
}

impl Runtime {
    /// Starts a child through the process door and blocks until it has
    /// ended and everything it started has been cleaned up, or until
    /// `cancel` fires. A cancelled call returns at once with the output so
    /// far and [`Cleanup::Pending`]; one cancelled before the child starts
    /// starts nothing.
    pub fn run_process(&self, spec: Spec, cancel: &Cancel) -> Result<Outcome, StartError> {
        self.run_child(spec, None, cancel, None)
    }

    /// Runs a child as [`run_process`](Self::run_process) does, and calls
    /// `watch` on this thread with the latest output whenever the child
    /// has written more, at most once each `every`. Nothing it sees
    /// changes the outcome.
    pub fn watch_process(
        &self,
        spec: Spec,
        cancel: &Cancel,
        every: Duration,
        watch: &mut dyn FnMut(Progress<'_>),
    ) -> Result<Outcome, StartError> {
        self.run_child(spec, None, cancel, Some((every, watch)))
    }

    /// Runs a child as [`Runtime::run_process`] does and, when its output
    /// is cut, hands all of it to `keep` as it arrives, so the outcome can
    /// say where the whole output went. A cancelled call keeps the output
    /// read so far.
    pub fn run_process_keeping(
        &self,
        spec: Spec,
        keep: Box<dyn Keep>,
        cancel: &Cancel,
    ) -> Result<Outcome, StartError> {
        self.run_child(spec, Some(keep), cancel, None)
    }

    pub(crate) fn run_child(
        &self,
        spec: Spec,
        keep: Option<Box<dyn Keep>>,
        cancel: &Cancel,
        mut watch: Option<(Duration, &mut Watcher<'_>)>,
    ) -> Result<Outcome, StartError> {
        let started = Instant::now();
        let capture = match keep {
            Some(keep) => Capture::keeping(spec.limits, keep),
            None => Capture::new(spec.limits),
        };
        let handoff = Arc::new(Handoff::new(capture));
        let stop = Cancel::new();
        let wake: Arc<Wake> = {
            let (handoff, stop) = (handoff.clone(), stop.clone());
            Arc::new(move || {
                stop.cancel();
                handoff.wake();
            })
        };
        if !cancel.register(&wake) {
            return Ok(Outcome::not_started());
        }
        let jobs = self.jobs.as_ref().ok_or(StartError::Closed)?;
        let job = Job {
            spec,
            stop: stop.clone(),
            reply: Reply(handoff.clone()),
            feed: None,
        };
        jobs.send(Work::Process(job))
            .map_err(|_| StartError::Closed)?;
        let mut seen = 0;
        let mut recent = Vec::new();
        let mut next = None;
        let waited = loop {
            if let Some((every, _)) = &watch {
                next = Some(next.unwrap_or(started) + *every);
            }
            if let Some(waited) = handoff.wait(cancel, next) {
                break waited;
            }
            let Some((_, watch)) = &mut watch else {
                continue;
            };
            let written = {
                let capture = handoff.capture.lock().unwrap();
                let written = capture.written();
                if written > seen {
                    capture.recent(RECENT, &mut recent);
                }
                written
            };
            if written > seen {
                seen = written;
                watch(Progress {
                    elapsed: started.elapsed(),
                    written,
                    recent: &recent,
                });
                // The next report is an interval after this one, however
                // long the watcher took.
                next = Some(Instant::now());
            }
        };
        match waited {
            Waited::Done(result) => {
                let mut outcome = result.map_err(StartError::Os)?;
                let keep = handoff.capture.lock().unwrap().take_keep();
                outcome.kept = keep.map(|keep| keep.finish());
                Ok(outcome)
            }
            Waited::Cancelled => {
                // The wake may not have run yet, and once this call returns
                // it never will, so stop the child here as well.
                stop.cancel();
                let (output, keep) = handoff.cancelled_output();
                Ok(Outcome {
                    end: End::Cancelled,
                    elapsed: started.elapsed(),
                    output,
                    cleanup: Cleanup::Pending,
                    kept: keep.map(|keep| keep.finish()),
                })
            }
            Waited::Gone => Err(StartError::Closed),
        }
    }
}

impl Runtime {
    /// Starts a child through the process door in the background and
    /// returns its handle once it runs, or why it could not start. The
    /// child has no timeout, reads its input from the handle and is
    /// cleaned up like any child once it ends, is stopped, its handle is
    /// dropped or the runtime shuts down. With `keep`, a cut output goes
    /// whole to the keeper as it arrives, as for
    /// [`Runtime::run_process_keeping`].
    pub fn start_process(
        &self,
        mut spec: Spec,
        keep: Option<Box<dyn Keep>>,
    ) -> Result<Background, StartError> {
        // A deadline past what the clock can hold never fires.
        spec.timeout = Duration::MAX;
        spec.piped = true;
        let capture = match keep {
            Some(keep) => Capture::keeping(spec.limits, keep),
            None => Capture::new(spec.limits),
        }
        .tracking(spec.limits);
        let handoff = Arc::new(Handoff::new(capture));
        let stop = Cancel::new();
        let (input, feed) = mpsc::unbounded_channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let jobs = self.jobs.as_ref().ok_or(StartError::Closed)?;
        let job = Job {
            spec,
            stop: stop.clone(),
            reply: Reply(handoff.clone()),
            feed: Some(Feed {
                stdin: None,
                queue: feed,
                pending: Vec::new(),
                at: 0,
                ending: false,
                queued: queued.clone(),
            }),
        };
        jobs.send(Work::Process(job))
            .map_err(|_| StartError::Closed)?;
        let background = Background {
            handoff,
            #[cfg(test)]
            after_take: None,
            stop,
            input: Mutex::new(Some(input)),
            queued,
        };
        let mut slot = background.handoff.slot.lock().unwrap();
        loop {
            if slot.since.is_some() {
                break;
            }
            match slot.result.take() {
                Some(Err(error)) => return Err(StartError::Os(error)),
                // Shutdown began before the child could start.
                Some(Ok(_)) => return Err(StartError::Closed),
                None if slot.gone => return Err(StartError::Closed),
                None => slot = background.handoff.changed.wait(slot).unwrap(),
            }
        }
        drop(slot);
        Ok(background)
    }
}

/// A child running in the background, started by
/// [`Runtime::start_process`]. Dropping the handle stops the child.
pub struct Background {
    handoff: Arc<Handoff>,
    #[cfg(test)]
    after_take: Option<fn(&Handoff)>,
    stop: Cancel,
    /// `None` once the input is closed.
    input: Mutex<Option<mpsc::UnboundedSender<Input>>>,
    /// Bytes sent and not yet written or dropped.
    queued: Arc<AtomicUsize>,
}

/// How a background child ended, once it has.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Exit {
    pub end: End,
    /// From the start until the child exited or was told to stop.
    pub elapsed: Duration,
    pub cleanup: Cleanup,
}

/// Why input could not be sent to a background child.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputError {
    /// The child has ended or is being stopped.
    Ended,
    /// Its input was closed earlier.
    Closed,
    /// More than [`QUEUED_INPUT`] bytes would wait to be written.
    Full,
}

enum Input {
    Bytes(Vec<u8>),
    End,
}

impl Background {
    /// From the start until now, or until the child ended.
    pub fn elapsed(&self) -> Duration {
        let slot = self.handoff.slot.lock().unwrap();
        match &slot.result {
            Some(Ok(outcome)) => outcome.elapsed,
            _ => slot.since.map_or(Duration::ZERO, |since| since.elapsed()),
        }
    }

    /// A bounded preview that leaves the next poll and saved output intact.
    pub(crate) fn recent(&self, limit: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        self.handoff
            .capture
            .lock()
            .unwrap()
            .recent(limit, &mut bytes);
        bytes
    }

    pub(crate) fn stopping(&self) -> bool {
        self.stop.is_cancelled()
    }

    /// The output that arrived since the last call, cut in the middle when
    /// it is longer than the spec's limits.
    pub fn take_output(&self) -> Output {
        let output = self.handoff.capture.lock().unwrap().take_fresh();
        #[cfg(test)]
        if let Some(after_take) = self.after_take {
            after_take(&self.handoff);
        }
        output
    }

    /// How the child ended, or `None` while it runs or is being stopped.
    /// `Err` holds why its exit status is unknown.
    pub fn exit(&self) -> Option<Result<Exit, String>> {
        let slot = self.handoff.slot.lock().unwrap();
        if slot.gone && slot.result.is_none() {
            return Some(Err("the I/O thread has stopped".into()));
        }
        slot.result.as_ref().map(|result| match result {
            Ok(outcome) => Ok(Exit {
                end: outcome.end,
                elapsed: outcome.elapsed,
                cleanup: outcome.cleanup,
            }),
            Err(error) => Err(error.to_string()),
        })
    }

    /// Blocks until the child has ended, for at most `limit`, or until
    /// `cancel` fires. With `output`, new output ends the wait too.
    /// Returns whether the child has ended.
    pub fn wait(&self, limit: Duration, output: bool, cancel: &Cancel) -> bool {
        let wake: Arc<Wake> = {
            let handoff = self.handoff.clone();
            Arc::new(move || handoff.wake())
        };
        let registered = cancel.register(&wake);
        let deadline = Instant::now() + limit;
        let mut slot = self.handoff.slot.lock().unwrap();
        loop {
            if slot.result.is_some() || slot.gone {
                return true;
            }
            let fresh = output && self.handoff.capture.lock().unwrap().has_fresh();
            let left = deadline.saturating_duration_since(Instant::now());
            if fresh || !registered || cancel.is_cancelled() || left.is_zero() {
                return false;
            }
            slot = self.handoff.changed.wait_timeout(slot, left).unwrap().0;
        }
    }

    /// Queues `bytes` for the child's input and, with `end`, closes it
    /// after them.
    pub fn write(&self, bytes: &[u8], end: bool) -> Result<(), InputError> {
        if self.stop.is_cancelled() || self.exit().is_some() {
            return Err(InputError::Ended);
        }
        let mut input = self.input.lock().unwrap();
        let Some(sender) = input.as_ref() else {
            return Err(InputError::Closed);
        };
        if self.queued.load(Ordering::SeqCst) + bytes.len() > QUEUED_INPUT {
            return Err(InputError::Full);
        }
        if !bytes.is_empty() {
            self.queued.fetch_add(bytes.len(), Ordering::SeqCst);
            if sender.send(Input::Bytes(bytes.to_vec())).is_err() {
                self.queued.fetch_sub(bytes.len(), Ordering::SeqCst);
                return Err(InputError::Ended);
            }
        }
        if end {
            let _ = sender.send(Input::End);
            *input = None;
        }
        Ok(())
    }

    /// Asks the I/O thread to stop the child and everything it started:
    /// a request to stop, the spec's grace period, then a kill.
    pub fn stop(&self) {
        self.stop.cancel();
        self.handoff.wake();
    }

    /// Where the whole output went, once the child has ended and its
    /// output was cut. Only the first call after the end can say.
    pub fn kept(&self) -> Option<Kept> {
        let keep = self
            .exit()
            .and_then(|_| self.handoff.capture.lock().unwrap().take_keep())?;
        Some(keep.finish())
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl fmt::Debug for Background {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Background")
            .field("exit", &self.exit())
            .finish_non_exhaustive()
    }
}

impl Outcome {
    fn not_started() -> Outcome {
        Outcome {
            end: End::Cancelled,
            elapsed: Duration::ZERO,
            output: Output::default(),
            cleanup: Cleanup::Done,
            kept: None,
        }
    }
}

/// The meeting point of a caller and the I/O thread for one child.
struct Handoff {
    slot: Mutex<Slot>,
    changed: Condvar,
    /// Shared so a cancelled caller can return the output so far.
    capture: Mutex<Capture>,
}

#[derive(Default)]
struct Slot {
    result: Option<io::Result<Outcome>>,
    gone: bool,
    /// When a background child started running, once it has.
    since: Option<Instant>,
}

enum Waited {
    Done(io::Result<Outcome>),
    Cancelled,
    Gone,
}

impl Handoff {
    // The process may still be draining. Detach the keeper at exactly the
    // same byte as the inline result, then finish it outside the lock.
    fn cancelled_output(&self) -> (Output, Option<Box<dyn Keep>>) {
        let mut capture = self.capture.lock().unwrap();
        (capture.output(), capture.take_keep())
    }

    fn new(capture: Capture) -> Handoff {
        Handoff {
            slot: Mutex::default(),
            changed: Condvar::new(),
            capture: Mutex::new(capture),
        }
    }

    /// Blocks until the result, cancellation or the I/O thread dropping
    /// the job, or returns `None` once `until` has passed. A result
    /// already waiting wins over cancellation.
    fn wait(&self, cancel: &Cancel, until: Option<Instant>) -> Option<Waited> {
        let mut slot = self.slot.lock().unwrap();
        loop {
            if let Some(result) = slot.result.take() {
                return Some(Waited::Done(result));
            }
            if cancel.is_cancelled() {
                return Some(Waited::Cancelled);
            }
            if slot.gone {
                return Some(Waited::Gone);
            }
            slot = match until {
                None => self.changed.wait(slot).unwrap(),
                Some(until) => {
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return None;
                    }
                    self.changed.wait_timeout(slot, left).unwrap().0
                }
            };
        }
    }

    fn wake(&self) {
        let _slot = self.slot.lock().unwrap();
        self.changed.notify_all();
    }

    fn started(&self, since: Instant) {
        let mut slot = self.slot.lock().unwrap();
        slot.since = Some(since);
        self.changed.notify_all();
    }

    fn publish(&self, result: io::Result<Outcome>) {
        let mut slot = self.slot.lock().unwrap();
        slot.result = Some(result);
        self.changed.notify_all();
    }
}

/// The I/O side of a handoff. Dropping it, as when the I/O thread stops
/// before the job runs, releases a caller still waiting.
struct Reply(Arc<Handoff>);

impl Drop for Reply {
    fn drop(&mut self) {
        let mut slot = self.0.slot.lock().unwrap();
        slot.gone = true;
        self.0.changed.notify_all();
    }
}

pub(crate) struct Job {
    spec: Spec,
    stop: Cancel,
    reply: Reply,
    /// The input of a background child.
    feed: Option<Feed>,
}

/// Runs one child on the I/O thread. `closing` fires when the runtime
/// shuts down, which shortens any grace period still running.
pub(crate) async fn run(job: Job, closing: Cancel) {
    let Job {
        spec,
        stop,
        reply,
        feed,
    } = job;
    supervise(spec, feed, &stop, &closing, &reply.0).await;
}

async fn supervise(
    spec: Spec,
    mut feed: Option<Feed>,
    stop: &Cancel,
    closing: &Cancel,
    handoff: &Handoff,
) {
    if stop.is_cancelled() || closing.is_cancelled() {
        handoff.publish(Ok(Outcome::not_started()));
        return;
    }
    if !spec.dir.is_dir() {
        handoff.publish(Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "the working directory {} does not exist",
                spec.dir.display()
            ),
        )));
        return;
    }
    let mut command = spec.command();
    let ticket = match prepare(&mut command) {
        Ok(ticket) => ticket,
        Err(error) => return handoff.publish(Err(error)),
    };
    let started = Instant::now();
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return handoff.publish(Err(error)),
    };
    let mut group = match Group::adopt(&child, ticket) {
        Ok(group) => group,
        Err(error) => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            return handoff.publish(Err(error));
        }
    };
    let pipes = [
        child.stdout.take().map(|pipe| Box::pin(pipe) as Pipe),
        child.stderr.take().map(|pipe| Box::pin(pipe) as Pipe),
    ];
    if let Some(feed) = &mut feed {
        feed.stdin = child.stdin.take().map(Box::pin);
        handoff.started(started);
    }
    let notify = feed.is_some();
    let mut wait = pin!(child.wait());
    let mut watch = Watch {
        wait: wait.as_mut(),
        status: None,
        pipes,
        buffer: vec![0; READ].into_boxed_slice(),
        handoff,
        notify,
    };
    let mut stopped = pin!(stop.cancelled());
    let mut stopped = Once::new(stopped.as_mut());
    let mut closed = pin!(closing.cancelled());
    let mut closed = Once::new(closed.as_mut());

    let mut timeout = pin!(sleep(spec.timeout));
    #[cfg(windows)]
    let mut tend = pin!(sleep(TEND));
    let end = poll_fn(|cx| {
        watch.poll(cx);
        if let Some(feed) = &mut feed {
            feed.poll(cx);
        }
        #[cfg(windows)]
        while tend.as_mut().poll(cx).is_ready() {
            group.tend();
            tend.as_mut().reset(tokio::time::Instant::now() + TEND);
        }
        if let Some(status) = &watch.status {
            return Poll::Ready(status.as_ref().map(|status| exit(*status)).ok());
        }
        if stopped.poll(cx) || closed.poll(cx) {
            return Poll::Ready(Some(End::Cancelled));
        }
        if timeout.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Some(End::TimedOut));
        }
        Poll::Pending
    })
    .await;
    let elapsed = started.elapsed();
    // Input still waiting goes nowhere, and a child waiting for more sees
    // its end.
    drop(feed);

    // The child may have left members behind, or still be running.
    if watch.status.is_none() || !group.is_empty() {
        group.terminate();
    }
    let mut shortened = false;
    let mut grace = pin!(sleep(spec.grace));
    let mut check = pin!(sleep(POLL));
    let ended = poll_fn(|cx| {
        watch.poll(cx);
        if !shortened && closed.poll(cx) {
            shortened = true;
            let sooner = tokio::time::Instant::now() + CLOSING_GRACE;
            if sooner < grace.deadline() {
                grace.as_mut().reset(sooner);
            }
        }
        if poll_ended(&watch, &mut group, check.as_mut(), cx).is_ready() {
            return Poll::Ready(true);
        }
        poll_grace(grace.as_mut(), cx)
    })
    .await;

    let cleanup = if ended {
        Cleanup::Done
    } else {
        group.kill();
        let mut reap = pin!(sleep(REAP));
        let ended = poll_fn(|cx| {
            watch.poll(cx);
            if poll_ended(&watch, &mut group, check.as_mut(), cx).is_ready() {
                return Poll::Ready(true);
            }
            reap.as_mut().poll(cx).map(|()| false)
        })
        .await;
        if ended {
            Cleanup::Done
        } else if watch.status.is_none() {
            Cleanup::Missed("the command did not exit after it was killed")
        } else if !watch.settled() {
            Cleanup::Missed("a process outside its group kept its output open")
        } else {
            Cleanup::Missed("a process of its group did not end after it was killed")
        }
    };

    let output = handoff.capture.lock().unwrap().output();
    let exited = watch.status.is_some();
    handoff.publish(match (end, watch.status.take()) {
        (Some(end), _) => Ok(Outcome {
            end,
            elapsed,
            output,
            cleanup,
            kept: None,
        }),
        (None, Some(Err(error))) => Err(error),
        (None, _) => Err(io::Error::other("the child's exit status was lost")),
    });
    drop(watch);
    if !exited {
        // Keep the child until it exits, so it is reaped and shutdown
        // waits for it rather than leaving it behind.
        let _ = wait.await;
    }
}

fn poll_grace(grace: Pin<&mut tokio::time::Sleep>, cx: &mut Context<'_>) -> Poll<bool> {
    grace.poll(cx).map(|()| false)
}

/// Ready once the child has exited, its output has closed and no process
/// of its group or job is left. A closed output alone does not show that:
/// a process closes its handles before it has ended.
fn poll_ended<W: Future<Output = io::Result<ExitStatus>>>(
    watch: &Watch<'_, W>,
    group: &mut Group,
    mut check: Pin<&mut tokio::time::Sleep>,
    cx: &mut Context<'_>,
) -> Poll<()> {
    if !watch.settled() {
        return Poll::Pending;
    }
    while !group.is_empty() {
        std::task::ready!(check.as_mut().poll(cx));
        check.as_mut().reset(tokio::time::Instant::now() + POLL);
    }
    Poll::Ready(())
}

fn exit(status: ExitStatus) -> End {
    if let Some(code) = status.code() {
        return End::Exited(code);
    }
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return End::Signal(signal);
    }
    End::Exited(-1)
}

type Pipe = Pin<Box<dyn AsyncRead + Send>>;

/// The child's exit and its output pipes, polled together.
struct Watch<'a, W> {
    wait: Pin<&'a mut W>,
    status: Option<io::Result<ExitStatus>>,
    pipes: [Option<Pipe>; 2],
    buffer: Box<[u8]>,
    handoff: &'a Handoff,
    /// Wake a background handle waiting for output.
    notify: bool,
}

impl<W: Future<Output = io::Result<ExitStatus>>> Watch<'_, W> {
    /// Notes an exit and reads whatever output is ready, until each pipe
    /// would block or ends.
    fn poll(&mut self, cx: &mut Context<'_>) {
        if self.status.is_none()
            && let Poll::Ready(status) = self.wait.as_mut().poll(cx)
        {
            self.status = Some(status);
        }
        for slot in &mut self.pipes {
            while let Some(pipe) = slot {
                let mut read = ReadBuf::new(&mut self.buffer);
                match pipe.as_mut().poll_read(cx, &mut read) {
                    Poll::Pending => break,
                    Poll::Ready(Ok(())) if read.filled().is_empty() => *slot = None,
                    Poll::Ready(Ok(())) => {
                        self.handoff.capture.lock().unwrap().push(read.filled());
                        if self.notify {
                            self.handoff.wake();
                        }
                    }
                    Poll::Ready(Err(error)) if error.kind() == io::ErrorKind::Interrupted => {}
                    Poll::Ready(Err(_)) => *slot = None,
                }
            }
        }
    }

    /// The child has exited and every holder of its output has closed it.
    fn settled(&self) -> bool {
        self.status.is_some() && self.pipes.iter().all(Option::is_none)
    }
}

/// A background child's input: what its handle sent, written in order.
struct Feed {
    stdin: Option<Pin<Box<ChildStdin>>>,
    queue: mpsc::UnboundedReceiver<Input>,
    /// The bytes being written, from `at`.
    pending: Vec<u8>,
    at: usize,
    /// Close the input once `pending` is written.
    ending: bool,
    queued: Arc<AtomicUsize>,
}

impl Feed {
    /// Writes what it can without blocking. A child that closed its input
    /// gets nothing more, and what was waiting for it is dropped.
    fn poll(&mut self, cx: &mut Context<'_>) {
        loop {
            let Some(stdin) = &mut self.stdin else {
                return;
            };
            if self.at < self.pending.len() {
                match stdin.as_mut().poll_write(cx, &self.pending[self.at..]) {
                    Poll::Pending => return,
                    Poll::Ready(Ok(written)) if written > 0 => {
                        self.at += written;
                        self.queued.fetch_sub(written, Ordering::SeqCst);
                    }
                    Poll::Ready(Err(error)) if error.kind() == io::ErrorKind::Interrupted => {}
                    Poll::Ready(_) => self.close(),
                }
                continue;
            }
            if self.ending {
                self.close();
                return;
            }
            match self.queue.poll_recv(cx) {
                Poll::Pending => return,
                Poll::Ready(Some(Input::Bytes(bytes))) => {
                    self.pending = bytes;
                    self.at = 0;
                }
                Poll::Ready(Some(Input::End) | None) => self.ending = true,
            }
        }
    }

    fn close(&mut self) {
        self.stdin = None;
        self.ending = true;
        self.discard();
    }

    fn discard(&mut self) {
        let left = self.pending.len() - self.at;
        self.queued.fetch_sub(left, Ordering::SeqCst);
        self.pending.clear();
        self.at = 0;
        while let Ok(input) = self.queue.try_recv() {
            if let Input::Bytes(bytes) = input {
                self.queued.fetch_sub(bytes.len(), Ordering::SeqCst);
            }
        }
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.queue.close();
        self.discard();
    }
}

/// A future polled until it completes and then reported as complete
/// without being polled again.
struct Once<'a, F> {
    future: Option<Pin<&'a mut F>>,
}

impl<'a, F: Future> Once<'a, F> {
    fn new(future: Pin<&'a mut F>) -> Self {
        Once {
            future: Some(future),
        }
    }

    fn poll(&mut self, cx: &mut Context<'_>) -> bool {
        if let Some(future) = &mut self.future {
            if future.as_mut().poll(cx).is_pending() {
                return false;
            }
            self.future = None;
        }
        true
    }
}

#[cfg(test)]
mod tests;
