//! The session's worker thread. It runs each prompt as a turn with the
//! same engine, tools, rules and session records as `axio ask`, and asks
//! the user where `ask` would refuse. Each turn continues the
//! conversation, which compaction shortens on request. It reports what
//! happens to the interface thread as owned [`Update`]s.

use std::cell::RefCell;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axio_core::permission::{Decision, Rules};
use axio_core::{
    Batch, Entry, Event, History, Item, Kind, Prompt, STEP_LIMIT, Stop, StopToken, Tool, Turn,
    summary,
};
use axio_runtime::files::walk::Stopped;
use axio_runtime::files::{self, Files, Preview};
use axio_runtime::session::{Branch, Checkpoint, Point, Store, Writer};
use axio_runtime::shell::Shell;
use axio_runtime::usage::{self, Spent, Totals};
use axio_runtime::{Cancel, Runtime};

use super::Message;
use super::wording::{self, Call, Shade};
use crate::provider::Provider;
use crate::{ask, context};

/// What the model is told when the user declines a call.
const DECLINED: &str = "Declined: the user said no to this call, so nothing ran. Do not try \
                        the same call again unless the user asks for it.";
/// Lines of a failed or stopped command's result shown below its row.
const RESULT_TAIL: usize = 5;
/// The most estimated tokens compaction keeps verbatim at the end of the
/// conversation. It keeps at most a quarter of it, so a short
/// conversation still has older entries to replace.
const KEEP: u64 = 20_000;

/// Work for the worker. A prompt and a compaction come with the turn
/// that can stop them.
pub(super) enum Job {
    /// A prompt to run as one turn after the earlier ones.
    Prompt { prompt: String, turn: Turn },
    /// Compact the conversation, with the user's note on what to keep.
    Compact { note: String, turn: Turn },
    /// Go back to just before the prompt at this position of the active
    /// branch. The next prompt starts a branch there.
    Branch(usize),
}

/// What the worker tells the interface.
pub(super) enum Update {
    /// Assistant text arrived; it starts a text block if none is open.
    Text(String),
    /// The assistant message ended.
    TextEnd,
    /// A command started; Esc stops it.
    Started { key: u64, title: String },
    /// A call ended, or was refused or declined, with text below its row.
    Finished {
        key: u64,
        title: String,
        failed: bool,
        body: String,
    },
    /// A call waits for the user.
    Approval(Approval),
    /// A compaction ended: the done row's title, or why it did not happen.
    Compacted(Result<String, Uncompacted>),
    /// The turn ended. `failure` says why, when it failed, and `usage`
    /// what its replies used and cost.
    Ended {
        outcome: Result<(), Stop>,
        failure: Option<String>,
        usage: Option<String>,
    },
    /// Something failed outside a turn.
    Failure(String),
    /// The worker stopped, after its commands and the session closed.
    /// `spent` is what the whole session used and cost.
    Closed {
        lingering: bool,
        failure: Option<String>,
        spent: Option<String>,
    },
}

/// Why a compaction did not happen.
pub(super) enum Uncompacted {
    /// Nothing older than the entries kept as they are could be replaced.
    Nothing,
    /// The summary would not be smaller than the entries it replaces.
    Larger,
    /// It stopped, or failed and the turn's failure says why.
    Stopped,
}

/// A call that needs the user's approval.
pub(super) struct Approval {
    pub(super) title: String,
    pub(super) rows: Vec<(String, Shade)>,
    pub(super) reply: Sender<Answer>,
}

/// The user's answer to an approval.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Answer {
    Yes,
    No,
    /// The turn stopped, or the interface went away.
    Stopped,
}

/// The command running now, which Esc stops while the turn goes on.
#[derive(Default)]
pub(super) struct Running {
    cancel: Mutex<Option<Cancel>>,
    stopped: AtomicBool,
}

impl Running {
    /// Stops the running command, if there is one.
    pub(super) fn stop(&self) {
        let cancel = self.slot().take();
        if let Some(cancel) = cancel {
            self.stopped.store(true, Ordering::Release);
            cancel.cancel();
        }
    }

    fn begin(&self, cancel: Cancel) {
        self.stopped.store(false, Ordering::Release);
        *self.slot() = Some(cancel);
    }

    /// Ends the command and says whether the user stopped it.
    fn end(&self) -> bool {
        self.slot().take();
        self.stopped.swap(false, Ordering::AcqRel)
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Cancel>> {
        self.cancel.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Everything a turn needs, owned by the worker thread.
pub(super) struct Worker {
    pub(super) provider: Provider,
    /// The store the session's log is in, read again to branch.
    pub(super) store: Store,
    pub(super) session: Writer,
    /// The active branch: the conversation every request carries, marked
    /// with session sequence numbers, and where its prompts are.
    pub(super) branch: Branch,
    pub(super) runtime: Runtime,
    pub(super) tools: Tools,
    /// The built-in prompt and instruction files, sent with every turn.
    pub(super) instructions: String,
    /// What every reply of the session used and cost, earlier runs too.
    pub(super) spent: Totals,
}

/// The executor's state, kept across turns so the file ledger guards
/// later changes with earlier reads. A branch restores the ledger as the
/// log holds it at the branch's start.
pub(super) struct Tools {
    pub(super) rules: Rules,
    pub(super) files: Files,
    pub(super) shell: Shell,
    pub(super) running: Arc<Running>,
    pub(super) out: Sender<Message>,
    /// The key of the latest call's row.
    pub(super) next: u64,
}

impl Worker {
    /// Runs jobs until the interface closes the channel, then stops the
    /// runtime's commands and commits the session.
    pub(super) fn run(mut self, jobs: Receiver<Job>) {
        let declared = [Files::tools(), vec![self.tools.shell.tool()]].concat();
        for job in jobs {
            let (outcome, failure, usage) = match job {
                Job::Prompt { prompt, turn } => self.turn(prompt, turn, &declared),
                Job::Compact { note, turn } => {
                    let (outcome, failure) = self.compact(&note, turn);
                    (outcome, failure, None)
                }
                Job::Branch(index) => {
                    if let Err(error) = self.branch(index) {
                        let failure = format!("Could not record the session: {error}.");
                        self.tools.send(Update::Failure(failure));
                    }
                    continue;
                }
            };
            self.tools.send(Update::Ended {
                outcome,
                failure,
                usage,
            });
        }
        let failure = self
            .session
            .commit()
            .err()
            .map(|error| format!("Could not record the session: {error}."));
        let lingering = self.runtime.shutdown(ask::SHUTDOWN_GRACE).is_err();
        self.tools.send(Update::Closed {
            lingering,
            failure,
            spent: crate::usage::total(&self.spent),
        });
    }

    /// Runs one prompt and returns how it ended, why it failed and what
    /// its replies used and cost.
    fn turn(
        &mut self,
        prompt: String,
        turn: Turn,
        declared: &[Tool],
    ) -> (Result<(), Stop>, Option<String>, Option<String>) {
        let parent = self.session.head();
        let seq = match self.session.prompt(&prompt) {
            Ok(seq) => seq,
            Err(error) => {
                let stop = turn.reject();
                return (
                    Err(stop),
                    Some(format!("Could not record the session: {error}.")),
                    None,
                );
            }
        };
        let Worker {
            provider,
            session,
            branch,
            runtime,
            tools,
            instructions,
            spent,
            ..
        } = self;
        let mut replies = Totals::default();
        let out = tools.out.clone();
        let runtime = &*runtime;
        let mut problem = None;
        let mut ended = false;
        // The executor notes what each file call saw, and the events write
        // it with the call's result, so both need the writer.
        let recorder = RefCell::new(&mut *session);
        let result = turn.run_steps(
            Prompt {
                instructions,
                history: branch.history.entries(),
                text: &prompt,
            },
            declared,
            STEP_LIMIT,
            |request, stream| {
                provider.step(runtime, request, stream)?;
                if let Some(reply) = provider.spent(usage::TURN) {
                    recorder.borrow_mut().usage(&reply);
                    replies.add(&reply);
                }
                Ok(())
            },
            |batch| tools.answer(batch, runtime, &recorder),
            |event| {
                if let Err(error) = recorder.borrow_mut().record(event) {
                    problem.get_or_insert_with(|| error.to_string());
                }
                ended |= matches!(event, Event::TurnEnded { .. });
                show(&out, event);
                // A step that cannot be recorded must not go on to run tools.
                match problem {
                    Some(_) => Err(io::Error::other("the session could not be recorded")),
                    None => Ok(()),
                }
            },
        );
        if !ended {
            // A turn stopped before it started reports no events.
            let event = Event::TurnEnded {
                outcome: result.outcome,
            };
            if let Err(error) = session.record(event) {
                problem.get_or_insert_with(|| error.to_string());
            }
        }
        if let Err(error) = session.commit() {
            problem.get_or_insert_with(|| error.to_string());
        }
        // The next turn continues from what the log holds.
        branch.history.push(seq, Entry::Prompt(prompt));
        for (item, seq) in result.items.into_iter().zip(session.turn_items()) {
            branch.history.push(*seq, Entry::Item(item));
        }
        branch.prompts.push(Point { seq, parent });
        let failure = match (problem, result.outcome) {
            (Some(problem), _) => Some(format!("Could not record the session: {problem}.")),
            (None, Ok(()) | Err(Stop::Cancelled)) => None,
            (None, Err(stop)) => Some(ask::stopped(stop, provider)),
        };
        spent.merge(&replies);
        (result.outcome, failure, crate::usage::line(&replies, spent))
    }

    /// Goes back to just before the prompt at `index` of the active branch.
    /// The branch is rebuilt from the log, so a compaction recorded after
    /// that prompt no longer applies.
    fn branch(&mut self, index: usize) -> Result<(), axio_runtime::session::Error> {
        let Some(point) = self.branch.prompts.get(index).copied() else {
            return Ok(());
        };
        self.session.commit()?;
        let log = self.store.read(self.session.id())?;
        self.session.branch(point.parent)?;
        self.branch = log.branch_from(point.parent);
        self.tools.files.restore(&self.branch.seen);
        Ok(())
    }

    /// Replaces older entries of the conversation with a summary the
    /// model writes, and records the checkpoint. The summary request has
    /// no tools and no part in the conversation.
    fn compact(&mut self, note: &str, turn: Turn) -> (Result<(), Stop>, Option<String>) {
        let started = Instant::now();
        let before = self.branch.history.tokens();
        let Some(cut) = self.branch.history.plan(KEEP.min(before / 4)) else {
            let _ = turn.reject();
            self.tools
                .send(Update::Compacted(Err(Uncompacted::Nothing)));
            return (Ok(()), None);
        };
        let entries = &self.branch.history.entries()[..cut];
        let previous = entries.iter().rev().find_map(|entry| match entry {
            Entry::Summary(text) => Some(text.as_str()),
            _ => None,
        });
        let request = summary::request(entries, note);
        let provider = &mut self.provider;
        let runtime = &self.runtime;
        let mut used: Option<Spent> = None;
        let result = turn.run_steps(
            Prompt {
                instructions: summary::INSTRUCTIONS,
                history: &[],
                text: &request,
            },
            &[],
            1,
            |request, stream| {
                provider.step(runtime, request, stream)?;
                used = provider.spent(usage::COMPACTION);
                Ok(())
            },
            |_| Err(Stop::Tool),
            |_| Ok(()),
        );
        // A summary request costs the same whether or not it is kept.
        if let Some(used) = &used {
            self.session.usage(used);
            self.spent.add(used);
        }
        let reply = result.items.iter().rev().find_map(|item| match item {
            Item::Message { text } if !text.trim().is_empty() => Some(text.as_str()),
            _ => None,
        });
        let reply = match (result.outcome, reply) {
            (Ok(()), Some(reply)) => reply,
            (outcome, _) => {
                self.tools
                    .send(Update::Compacted(Err(Uncompacted::Stopped)));
                let failure = match outcome {
                    Ok(()) => Some("The model wrote no summary, so nothing was compacted.".into()),
                    Err(Stop::Cancelled) => None,
                    Err(Stop::StepLimit | Stop::Tool) => Some(
                        "The model called a tool instead of writing the summary, so nothing \
                         was compacted."
                            .into(),
                    ),
                    Err(stop) => Some(ask::stopped(stop, &self.provider)),
                };
                let recorded = self.record_usage();
                let failure = failure.or(recorded);
                return (outcome.and(Err(Stop::Provider)), failure);
            }
        };
        let text = summary::summary(reply, previous);
        let mark = self.session.next_seq();
        let boundary = self
            .branch
            .history
            .marks()
            .get(cut)
            .copied()
            .unwrap_or(mark);
        let mut after = self.branch.history.clone();
        after.compact(cut, mark, text.clone());
        // A summary that outweighs what it replaces would only lengthen
        // every later request.
        if after.tokens() >= before {
            self.tools.send(Update::Compacted(Err(Uncompacted::Larger)));
            return match self.record_usage() {
                Some(failure) => (Err(Stop::Output), Some(failure)),
                None => (Ok(()), None),
            };
        }
        let checkpoint = Checkpoint {
            boundary,
            before,
            after: after.tokens(),
            summary: text,
        };
        let recorded = self
            .session
            .compaction(&checkpoint)
            .and_then(|_| self.session.commit());
        if let Err(error) = recorded {
            self.tools
                .send(Update::Compacted(Err(Uncompacted::Stopped)));
            return (
                Err(Stop::Output),
                Some(format!("Could not record the session: {error}.")),
            );
        }
        let items = |history: &History| {
            history
                .entries()
                .iter()
                .filter(|entry| matches!(entry, Entry::Item(_)))
                .count()
        };
        let dropped = items(&self.branch.history) - items(&after);
        self.branch.history = after;
        let title = done(
            dropped,
            checkpoint.before,
            checkpoint.after,
            started.elapsed(),
            used.as_ref(),
        );
        self.tools.send(Update::Compacted(Ok(title)));
        (Ok(()), None)
    }

    /// Commits a compaction's usage when no checkpoint does, and returns
    /// the failure if it cannot be recorded.
    fn record_usage(&mut self) -> Option<String> {
        self.session
            .commit()
            .err()
            .map(|error| format!("Could not record the session: {error}."))
    }
}

/// The done row of a compaction, with what its summary request used and
/// cost.
fn done(
    dropped: usize,
    before: u64,
    after: u64,
    elapsed: Duration,
    reply: Option<&Spent>,
) -> String {
    let items = if dropped == 1 { "item" } else { "items" };
    let mut title = format!(
        "Compacted {dropped} {items} · ~{} → ~{} tokens · {:.1} s",
        context::grouped(before),
        context::grouped(after),
        elapsed.as_secs_f64()
    );
    if let Some(reply) = reply
        && let Some(usage) = reply.usage
    {
        title.push_str(&format!(
            " · used {} tokens · {}",
            context::grouped(usage.total),
            crate::usage::cost(reply.cost)
        ));
    }
    title
}

/// Passes assistant text on as it streams.
fn show(out: &Sender<Message>, event: Event<'_>) {
    let update = match event {
        Event::ItemDelta {
            kind: Kind::Message,
            delta,
            ..
        } => Update::Text(delta.to_owned()),
        Event::ItemCompleted {
            item: Item::Message { .. },
            ..
        } => Update::TextEnd,
        _ => return,
    };
    let _ = out.send(Message::Worker(update));
}

impl Tools {
    fn send(&self, update: Update) {
        let _ = self.out.send(Message::Worker(update));
    }

    fn finish(&self, key: u64, title: String, failed: bool, body: String) {
        self.send(Update::Finished {
            key,
            title,
            failed,
            body,
        });
    }

    /// The executor: checks each call against the rules, asks the user
    /// about calls that need approval and runs what is allowed.
    fn answer(
        &mut self,
        batch: &mut Batch<'_>,
        runtime: &Runtime,
        session: &RefCell<&mut Writer>,
    ) -> Result<(), Stop> {
        for index in 0..batch.calls().len() {
            batch.check()?;
            let call = batch.calls()[index];
            let call = Call::new(call.call_id, call.name, call.arguments);
            self.next += 1;
            let key = self.next;
            let verdict = match ask::gate(&self.rules, &self.files, &call.name, &call.arguments) {
                Ok(verdict) => verdict,
                // The path is unusable; the tool would fail the same way.
                Err(failure) => {
                    self.finish(key, wording::failed(&call), true, failure.clone());
                    batch.report(index, Err(failure))?;
                    continue;
                }
            };
            if verdict.decision == Decision::Deny {
                let (_, model) = ask::refusal(&call.id, &call.name, &verdict);
                let title = format!("Refused: {} · {}", wording::action(&call), verdict.reason);
                self.finish(key, title, false, String::new());
                batch.refuse(index, model)?;
                continue;
            }
            // A change is worked out first, to show it and to fail early.
            let preview = match self.files.preview(&call.name, &call.arguments) {
                None => None,
                Some(Ok(preview)) => Some(preview),
                Some(Err(failure)) => {
                    let failure = failure.to_string();
                    self.finish(key, wording::failed(&call), true, failure.clone());
                    batch.report(index, Err(failure))?;
                    continue;
                }
            };
            if verdict.decision == Decision::Ask {
                match self.ask(&batch.stop_token(), &call, preview.as_ref())? {
                    Answer::Yes => {}
                    Answer::No => {
                        let title = format!("Declined: {}", wording::action(&call));
                        self.finish(key, title, false, String::new());
                        batch.refuse(index, DECLINED.into())?;
                        continue;
                    }
                    Answer::Stopped => {
                        batch.check()?;
                        return Err(Stop::Cancelled);
                    }
                }
                // The approval covers the change as shown and nothing else.
                if let Some(shown) = &preview
                    && self.files.preview(&call.name, &call.arguments) != Some(Ok(shown.clone()))
                {
                    self.finish(key, wording::withdrawn(&call), true, String::new());
                    let message = format!(
                        "{} changed after the user was shown this change, so nothing was \
                         written. Read it again before changing it.",
                        call.path()
                    );
                    batch.report(index, Err(message))?;
                    continue;
                }
            }
            if call.is_shell() {
                self.command(batch, index, key, &call, runtime)?;
            } else {
                self.file(batch, index, key, &call, preview.as_ref(), session)?;
            }
        }
        Ok(())
    }

    /// Shows the call and waits for the user's answer, or for the turn to
    /// stop.
    fn ask(
        &self,
        token: &StopToken,
        call: &Call,
        preview: Option<&Preview>,
    ) -> Result<Answer, Stop> {
        let (reply, answers) = mpsc::channel();
        let wake = reply.clone();
        let _registration = token.register(move || {
            let _ = wake.send(Answer::Stopped);
        })?;
        let mut rows = Vec::new();
        if let Some(preview) = preview {
            rows = wording::diff_rows(&preview.diff);
        } else if call.is_shell() {
            for line in call.command_lines() {
                rows.push((format!("  {line}"), Shade::Context));
            }
            let dir = self.files.root().display();
            rows.push((format!("in {dir}"), Shade::Path));
            rows.push(("no sandbox".into(), Shade::Note));
        }
        let approval = Approval {
            title: wording::proposal(call, preview),
            rows,
            reply,
        };
        if self
            .out
            .send(Message::Worker(Update::Approval(approval)))
            .is_err()
        {
            return Ok(Answer::Stopped);
        }
        Ok(answers.recv().unwrap_or(Answer::Stopped))
    }

    /// Runs a command. Esc stops it through [`Running`] and the turn goes
    /// on; stopping the turn stops it too.
    fn command(
        &self,
        batch: &mut Batch<'_>,
        index: usize,
        key: u64,
        call: &Call,
        runtime: &Runtime,
    ) -> Result<(), Stop> {
        let started = Instant::now();
        self.send(Update::Started {
            key,
            title: wording::running(call),
        });
        let cancel = Cancel::new();
        let registration = batch.stop_token().register({
            let cancel = cancel.clone();
            move || cancel.cancel()
        });
        let registration = match registration {
            Ok(registration) => registration,
            Err(stop) => {
                let title = wording::ran(call, started.elapsed(), false, true);
                self.finish(key, title, false, String::new());
                return Err(stop);
            }
        };
        self.running.begin(cancel.clone());
        let result = self.shell.run(runtime, &call.arguments, &cancel);
        let by_user = self.running.end();
        drop(registration);
        let elapsed = started.elapsed();
        let stopped = result.is_err() && (by_user || batch.check().is_err());
        let (title, body) = match &result {
            Ok(_) => (wording::ran(call, elapsed, true, false), String::new()),
            Err(text) => (
                wording::ran(call, elapsed, false, stopped),
                wording::tail(text, RESULT_TAIL),
            ),
        };
        self.finish(key, title, result.is_err() && !stopped, body);
        let result = match result {
            Err(text) if stopped && by_user => Err(format!("Stopped by the user. {text}")),
            result => result,
        };
        batch.report(index, result)
    }

    /// Runs a file call and shows an applied change as its diff. A search
    /// shows a row while it runs, and Esc stops it through [`Running`] as
    /// it stops a command.
    fn file(
        &mut self,
        batch: &mut Batch<'_>,
        index: usize,
        key: u64,
        call: &Call,
        preview: Option<&Preview>,
        session: &RefCell<&mut Writer>,
    ) -> Result<(), Stop> {
        let search = [files::FIND, files::SEARCH].contains(&call.name.as_str());
        let cancel = Cancel::new();
        let mut registration = None;
        if search {
            registration = Some(batch.stop_token().register({
                let cancel = cancel.clone();
                move || cancel.cancel()
            })?);
            self.send(Update::Started {
                key,
                title: wording::running(call),
            });
            self.running.begin(cancel.clone());
        }
        let result = self
            .files
            .call(&call.name, &call.arguments, &cancel, &self.rules);
        let by_user = search && self.running.end();
        drop(registration);
        let result = match result {
            Some(Ok(done)) => {
                if let Some(seen) = &done.seen {
                    session.borrow_mut().seen(&call.id, seen);
                }
                Ok(done)
            }
            Some(Err(failure)) => Err(failure.to_string()),
            None => Err(format!("{} is not a file tool.", call.name)),
        };
        let mut stopped = false;
        match &result {
            Ok(done) => {
                let title = match &done.found {
                    Some(found) => {
                        stopped = by_user && found.stopped == Some(Stopped::Cancelled);
                        wording::searched(call, found, stopped)
                    }
                    None => wording::done(call, preview),
                };
                let body = preview
                    .map(|preview| fold(&preview.diff))
                    .unwrap_or_default();
                self.finish(key, title, false, body);
            }
            Err(failure) => self.finish(key, wording::failed(call), true, failure.clone()),
        }
        let result = result.map(|done| match stopped {
            true => format!("Stopped by the user.\n{}", done.output),
            false => done.output,
        });
        batch.report(index, result)
    }
}

/// Rows of an applied diff shown in the transcript before it folds.
const APPLIED_ROWS: usize = 20;

/// An applied diff as transcript text, folded after [`APPLIED_ROWS`].
fn fold(diff: &str) -> String {
    let rows = wording::diff_rows(diff);
    let mut text: Vec<&str> = rows
        .iter()
        .take(APPLIED_ROWS)
        .map(|(row, _)| row.as_str())
        .collect();
    let more = rows.len().saturating_sub(APPLIED_ROWS);
    let note = format!("… {more} more lines");
    if more > 0 {
        text.push(&note);
    }
    text.join("\n")
}
