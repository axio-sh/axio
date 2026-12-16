//! The session's worker thread. It runs each prompt as a turn with the
//! same engine, rules and session records as `axio ask`, adds a task list and asks
//! the user where `ask` would refuse. Each turn continues the
//! conversation, which compaction shortens on request. It reports what
//! happens to the interface thread as owned [`Update`]s.

use std::cell::{RefCell, RefMut};
use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use axio_core::permission::{Decision, Rule, Rules};
use axio_core::{Batch, Entry, Event, Item, Kind, Measure, Prompt, Stop, StopToken, Tool, Turn};
use axio_runtime::background::Processes;
use axio_runtime::files::mention::{self, Spec};
use axio_runtime::files::walk::Stopped;
use axio_runtime::files::{
    self, Files, Preview, Seen, Snapshot, UndoChoice, UndoOutcome, UndoPlan,
};
use axio_runtime::outputs::Outputs;
use axio_runtime::provider::Retry;
use axio_runtime::reasoning::Level;
use axio_runtime::session::{
    Branch, CommandChanges, FileEdit, Point, Store, TurnChanges, UndoRecord, Writer,
};
use axio_runtime::shell::Shell;
use axio_runtime::usage::{self, Totals};
use axio_runtime::{Cancel, Runtime};

use super::Message;
use super::permissions::Approved;
use super::undo;
use super::wording::{self, Call, Shade};
use crate::compaction::{self, Automatic, Hooks, Progress, Trigger, Uncompacted};
use crate::provider::Provider;
use crate::{ask, context, reasoning, session};

#[cfg(test)]
mod tests;

/// What the model is told when the user declines a call.
const DECLINED: &str = "Declined: the user said no to this call, so nothing ran. Do not try \
                        the same call again unless the user asks for it.";
/// A command's result when Esc or the turn stopped it before it started.
const NOT_STARTED: &str = "The command was cancelled before it started.";
/// Lines of a failed or stopped command's result shown below its row.
const RESULT_TAIL: usize = 5;

/// Why a mention was not attached.
enum AttachError {
    /// The user stopped while a read was waiting for approval.
    Stopped,
    /// Tell the user this, and send nothing.
    Failed(String),
}

/// A mention read, kept so the session log can record what the model saw.
struct Attached {
    spec: Spec,
    output: String,
    seen: Seen,
}

/// Work for the worker. A prompt and a compaction come with the turn
/// that can stop them.
pub(super) enum Job {
    /// A prompt to run as one turn after the earlier ones. `reads` are the
    /// `@path` mentions to attach as real reads before the model is asked.
    Prompt {
        prompt: String,
        reads: Vec<Spec>,
        turn: Turn,
    },
    /// Compact the conversation, with the user's note on what to keep.
    Compact {
        note: String,
        turn: Turn,
    },
    /// Go back to just before the prompt at this position of the active
    /// branch. The next prompt starts a branch there.
    Branch(usize),
    Search(super::session_search::Request),
    /// Reason at this level, or the model's own with `None`, from the next
    /// request on.
    Reasoning(Option<Level>),
    /// Send the next requests with this provider, whose model the user
    /// chose, and the user's compaction threshold for it.
    Model {
        provider: Box<Provider>,
        threshold_setting: Option<u64>,
    },
    /// Inspect a numbered change set or undo the latest clean set.
    Undo(undo::Request),
    /// Carry out the user's choice (`r` or `d`) on a conflicted `/undo`.
    UndoChoice {
        plan: Box<UndoPlan>,
        action: undo::Action,
    },
}

/// Result of an `/undo` request reported to the interface thread.
pub(super) enum UndoUpdate {
    List(undo::List),
    Nothing,
    UntrackedOnly {
        earlier: bool,
        paths: Vec<PathBuf>,
        incomplete: bool,
    },
    Review(Box<UndoPlan>, Option<usize>),
    Unavailable(String),
    Diff(String),
    Applied {
        outcome: UndoOutcome,
        command_paths: Vec<PathBuf>,
        command_incomplete: bool,
    },
}

/// What the worker tells the interface.
pub(super) enum Update {
    Steered,
    Tasks(axio_runtime::tasks::Plan),
    Branch(Result<usize, String>),
    Meter(super::status::Status),
    /// Assistant text arrived; it starts a text block if none is open.
    Text(String),
    /// The assistant message ended.
    TextEnd,
    Thinking,
    Summary(String),
    /// A request's reply begins.
    Step,
    /// The reply in progress broke off and is sent again: none of it is
    /// part of the answer.
    Discarded,
    /// The provider sends its request again after a wait.
    Retrying(Retrying),
    /// A command started; Esc stops it.
    Started {
        search: bool,
        key: u64,
        title: String,
    },
    /// A running command's latest lines, which replace those shown.
    Progress {
        key: u64,
        lines: String,
    },
    /// A call ended, or was refused or declined, with text below its row
    /// and the details its row opens to.
    Finished {
        operation: Option<super::activity::Operation>,
        key: u64,
        title: String,
        failed: bool,
        body: String,
        details: String,
        patch_path: Option<String>,
    },
    /// An attempted change can affect the picker even when a command fails.
    RefreshFiles,
    /// A call waits for the user.
    Approval(Approval),
    /// An automatic compaction started, with its row's title.
    Compacting(String),
    /// A compaction ended: its row's title, the text below it and whether
    /// it failed.
    Compacted {
        title: String,
        body: String,
        failed: bool,
    },
    /// The turn ended. `failure` says why, when it failed, and `usage`
    /// what its replies used and cost, with only what is known.
    /// `details` is the latest turn's usage, the session's and the
    /// context use, saying what is unknown, for `/usage`.
    Ended {
        outcome: Result<(), Stop>,
        failure: Option<String>,
        usage: Option<String>,
        details: Option<String>,
    },
    /// A prompt was not sent. `message` is why, or `None` when the user
    /// stopped it. The draft is `prompt`.
    Refused {
        prompt: String,
        message: Option<String>,
    },
    /// Something failed outside a turn.
    Failure(String),
    /// Progress or result of `/undo`.
    Undo(UndoUpdate),
    /// The worker stopped, after its commands and the session closed.
    /// `spent` is what the whole session used and cost.
    Closed {
        lingering: bool,
        failure: Option<String>,
        spent: Option<String>,
    },
}

/// A request the provider sends again: its name, the wait and when the
/// wait ends.
pub(super) struct Retrying {
    pub(super) name: String,
    pub(super) retry: Retry,
    pub(super) until: Instant,
}

/// A call that needs the user's approval.
pub(super) struct Approval {
    pub(super) can_explain: bool,
    pub(super) full_diff: Option<axio_runtime::files::ReviewDiff>,
    pub(super) title: String,
    pub(super) rows: Vec<(String, Shade)>,
    /// The exact rules that would let the call run without asking, which
    /// `s` approves for the session, when any could.
    pub(super) session: Option<Vec<Rule>>,
    pub(super) reply: Sender<Answer>,
}

/// The user's answer to an approval.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum Answer {
    Yes,
    No(Option<String>),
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
        let mut slot = self.slot();
        if let Some(cancel) = slot.take() {
            // Under the lock, so an `end` that finds the slot empty sees
            // the stop.
            self.stopped.store(true, Ordering::Release);
            drop(slot);
            cancel.cancel();
        }
    }

    /// Announces a command, prepares it and launches it with `cancel`.
    /// Returns what preparation made, the launch's result if it launched,
    /// and whether the user stopped it.
    fn launch<P>(
        &self,
        cancel: &Cancel,
        announce: impl FnOnce(),
        prepare: impl FnOnce(&Cancel) -> P,
        launch: impl FnOnce() -> Result<String, String>,
    ) -> Launched<P> {
        // Esc acts on the row as soon as it shows, so the command must be
        // stoppable before then, and a stop during preparation must keep
        // it from starting.
        self.begin(cancel.clone());
        announce();
        let prepared = prepare(cancel);
        let result = (!cancel.is_cancelled()).then(launch);
        Launched {
            prepared,
            result,
            by_user: self.end(),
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

/// A command [`Running::launch`] prepared, and launched unless stopped.
struct Launched<P> {
    prepared: P,
    /// `None` when Esc or the turn stopped the command before it started.
    result: Option<Result<String, String>>,
    by_user: bool,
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
    /// The user's compaction threshold for the model, if any. Without one
    /// the threshold follows the output limit of the turn's level.
    pub(super) threshold_setting: Option<u64>,
    /// The most requests one turn may send.
    pub(super) max_steps: u32,
    /// The context use the latest turn ended with, as its replies counted
    /// it. `None` until a turn ends, and after a compaction or a branch,
    /// when the next turn's first request is estimated whole.
    pub(super) context: Option<u64>,
}

/// The executor's state, kept across turns so the file ledger guards
/// later changes with earlier reads. A branch restores the ledger as the
/// log holds it at the branch's start.
pub(super) struct Tools {
    /// The settings' rules.
    pub(super) rules: Rules,
    /// The commands approved for the session, which judge calls too.
    pub(super) approved: Arc<Approved>,
    pub(super) files: Files,
    pub(super) shell: Shell,
    /// The session's saved command output, which `read_output` reads.
    pub(super) outputs: Outputs,
    pub(super) running: Arc<Running>,
    pub(super) out: Sender<Message>,
    /// The key of the latest call's row.
    pub(super) next: u64,
}

impl Worker {
    /// Runs jobs until the interface closes the channel, then stops the
    /// runtime's commands and commits the session.
    pub(super) fn run(mut self, jobs: Receiver<Job>) {
        let declared = [
            Files::tools(),
            vec![
                self.tools.shell.tool(),
                Processes::tool(),
                Outputs::tool(),
                axio_runtime::tasks::tool(),
            ],
        ]
        .concat();
        for job in jobs {
            let (outcome, failure, usage, details) = match job {
                Job::Prompt {
                    prompt,
                    reads,
                    turn,
                } => match self.attach(&turn, &prompt, &reads) {
                    Ok((model_prompt, attached)) => {
                        self.turn(model_prompt, prompt.len(), attached, turn, &declared)
                    }
                    Err(AttachError::Stopped) => {
                        let _ = turn.reject();
                        self.tools.send(Update::Refused {
                            prompt,
                            message: None,
                        });
                        continue;
                    }
                    Err(AttachError::Failed(message)) => {
                        let stop = turn.reject();
                        let message = (stop != Stop::Cancelled).then_some(message);
                        self.tools.send(Update::Refused { prompt, message });
                        continue;
                    }
                },
                Job::Compact { note, turn } => {
                    let (outcome, failure) = self.compact(&note, turn);
                    let details = crate::usage::details(None, &self.spent, None);
                    (outcome, failure, None, Some(details))
                }
                Job::Search(request) => {
                    request.run(
                        &self.store,
                        self.session.id(),
                        self.session.head(),
                        &self.tools.out,
                    );
                    continue;
                }
                Job::Branch(index) => {
                    let result = self
                        .branch(index)
                        .map(|()| index)
                        .map_err(|error| format!("Could not record the session: {error}."));
                    self.tools.send(Update::Branch(result));
                    continue;
                }
                Job::Reasoning(level) => {
                    self.provider.set_reasoning(level);
                    continue;
                }
                Job::Model {
                    provider,
                    threshold_setting,
                } => {
                    self.provider = provider.session(self.session.id());
                    self.threshold_setting = threshold_setting;
                    // The new model counts tokens its own way, so the next
                    // turn estimates its context afresh.
                    self.context = None;
                    continue;
                }
                Job::Undo(request) => {
                    self.undo(request);
                    continue;
                }
                Job::UndoChoice { plan, action } => {
                    self.undo_choice(*plan, action);
                    continue;
                }
            };
            self.tools.send(Update::Ended {
                outcome,
                failure,
                usage,
                details,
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

    /// Reads each selected mention through the file tools. A deny rule or a
    /// failed read returns [`AttachError::Failed`] and reads nothing
    /// further. Asking is declined the same way. Stopping returns
    /// [`AttachError::Stopped`].
    fn attach(
        &mut self,
        turn: &Turn,
        prompt: &str,
        specs: &[Spec],
    ) -> Result<(String, Vec<Attached>), AttachError> {
        if specs.is_empty() {
            return Ok((prompt.to_owned(), Vec::new()));
        }
        let rules = self.tools.approved.with(&self.tools.rules);
        let mut attached = Vec::with_capacity(specs.len());
        for spec in specs {
            let arguments = spec.arguments();
            let verdict = ask::gate(&rules, &self.tools.files, files::READ, &arguments)
                .map_err(|failure| AttachError::Failed(format!("{failure} Nothing was sent.")))?;
            if verdict.decision == Decision::Deny {
                return Err(AttachError::Failed(format!(
                    "{} Nothing was sent.",
                    verdict.reason
                )));
            }
            if verdict.decision == Decision::Ask {
                let call = Call::new("mention", files::READ, &arguments);
                match self
                    .tools
                    .ask(&turn.stop_token(), &call, None, None, None, None)
                {
                    Ok(Answer::Yes) => {}
                    Ok(Answer::No(_)) => {
                        return Err(AttachError::Failed(format!(
                            "Declined reading {}. Nothing was sent.",
                            spec.path
                        )));
                    }
                    Ok(Answer::Stopped) | Err(_) => return Err(AttachError::Stopped),
                }
            }
            let read = mention::read(&mut self.tools.files, spec)
                .map_err(|failure| AttachError::Failed(format!("{failure} Nothing was sent.")))?;
            attached.push(Attached {
                spec: spec.clone(),
                output: read.output,
                seen: read.seen,
            });
        }
        let pairs: Vec<_> = attached
            .iter()
            .map(|read| (&read.spec, read.output.as_str()))
            .collect();
        let model = mention::with_reads(prompt, &pairs);
        if model.len() > crate::MAX_PROMPT {
            return Err(AttachError::Failed(
                "The attached file makes the prompt longer than 65,536 bytes. Mention a shorter \
                 range, then send it again. Nothing was sent."
                    .into(),
            ));
        }
        Ok((model, attached))
    }

    /// Runs one prompt and returns how it ended, why it failed and what
    /// its replies used and cost. `attached` was read before the model was
    /// asked; it is recorded on the session once the prompt is.
    fn turn(
        &mut self,
        mut prompt: String,
        draft_bytes: usize,
        attached: Vec<Attached>,
        turn: Turn,
        declared: &[Tool],
    ) -> (
        Result<(), Stop>,
        Option<String>,
        Option<String>,
        Option<String>,
    ) {
        let recorded = reasoning::record(
            &self.provider,
            &mut self.session,
            &mut self.branch.reasoning,
        );
        if let Err(error) = recorded {
            let stop = turn.reject();
            return (
                Err(stop),
                Some(format!("Could not record the session: {error}.")),
                None,
                None,
            );
        }
        let parent = self.session.head();
        let reads: Vec<_> = attached.into_iter().map(|read| read.seen).collect();
        let seq = match context::record_prompt(
            &self.provider,
            &mut self.session,
            &mut self.branch,
            &mut prompt,
            draft_bytes,
            &reads,
        ) {
            Ok(seq) => seq,
            Err(error) => {
                let stop = turn.reject();
                return (
                    Err(stop),
                    Some(format!("Could not record the session: {error}.")),
                    None,
                    None,
                );
            }
        };
        let Worker {
            provider,
            store,
            session,
            branch,
            runtime,
            tools,
            instructions,
            spent,
            threshold_setting,
            max_steps,
            context,
        } = self;
        let mut replies = Totals::default();
        let out = tools.out.clone();
        let name = provider.name().to_owned();
        // Only Responses decodes reasoning exclusively from summary_text.
        let summaries = matches!(provider, Provider::Responses { .. });
        let runtime = &*runtime;
        let store = &*store;
        let problem = RefCell::new(None);
        let turn_changes = RefCell::new(TurnCollector::new(seq));
        let mut ended = false;
        let measure = match context.take() {
            Some(tokens) => Measure::new(tokens.saturating_add(Measure::estimate(prompt.len())), 0),
            None => {
                Measure::estimated(instructions, declared, branch.history.entries(), &prompt, 0)
            }
        };
        let threshold = provider.threshold(*threshold_setting);
        let mut automatic = Automatic::new(threshold, &branch.history, runtime, measure, seq);
        // The executor notes what each file call saw, and the events write
        // it with the call's result, so both need the writer.
        let recorder = RefCell::new(&mut *session);
        let writer = || RefMut::map(recorder.borrow_mut(), |writer| &mut **writer);
        let result = turn.run_steps(
            Prompt {
                instructions,
                history: branch.history.entries(),
                text: &prompt,
            },
            declared,
            *max_steps,
            |request, stream| {
                automatic.step(
                    request,
                    stream,
                    provider,
                    &writer,
                    &mut Hooks {
                        progress: &mut |progress| {
                            compacting(&out, progress, &mut replies, &problem);
                        },
                        retry: &mut |retry| retrying(&out, &name, retry),
                        summary_retry: &mut |retry| retrying(&out, &name, retry),
                    },
                )?;
                let reply = provider.spent(usage::TURN);
                automatic.replied(request.items, reply.as_ref());
                if let Some(reply) = reply {
                    recorder.borrow_mut().usage(&reply);
                    replies.add(&reply);
                }
                Ok(())
            },
            |batch| tools.answer(batch, runtime, store, &recorder, &turn_changes, &problem),
            |event| {
                if let Err(error) = recorder.borrow_mut().record(event) {
                    problem
                        .borrow_mut()
                        .get_or_insert_with(|| error.to_string());
                }
                ended |= matches!(event, Event::TurnEnded { .. });
                show(&out, event, summaries);
                // A step that cannot be recorded must not go on to run tools.
                match *problem.borrow() {
                    Some(_) => Err(io::Error::other("the session could not be recorded")),
                    None => Ok(()),
                }
            },
        );
        let mut problem = problem.into_inner();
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
        // The next turn continues from what the log holds, with what the
        // turn compacted.
        *context = Some(automatic.tokens(&result.items));
        // The script has no model, so no context to fill.
        let used = (provider.model().is_some())
            .then(|| automatic.context(&result.items, provider.window()));
        let overflow = automatic.failure().map(str::to_owned);
        let synced = match automatic.into_compacted() {
            Some((history, synced)) => {
                branch.history = history;
                synced
            }
            None => {
                branch.history.push(seq, Entry::Prompt(prompt));
                0
            }
        };
        let items = result.items.into_iter().zip(session.turn_items());
        for (item, seq) in items.skip(synced) {
            branch.history.push(*seq, Entry::Item(item));
        }
        branch.prompts.push(Point {
            seq,
            parent,
            draft_bytes,
        });
        if let Some(collected) = turn_changes.into_inner().finish() {
            branch.changes.push(collected);
        }
        let failure = match (problem, result.outcome) {
            (Some(problem), _) => Some(format!("Could not record the session: {problem}.")),
            (None, Ok(()) | Err(Stop::Cancelled)) => None,
            (None, Err(Stop::Provider)) if overflow.is_some() => overflow,
            (None, Err(stop)) => Some(ask::stopped(stop, provider, *max_steps)),
        };
        spent.merge(&replies);
        let line = crate::usage::brief(&replies, spent, used.as_ref());
        let details = crate::usage::details(Some(&replies), spent, used.as_ref());
        tools.send(Update::Meter(super::status::Status {
            context: used,
            cost: spent.cost(),
        }));
        (result.outcome, failure, line, Some(details))
    }

    /// Goes back to just before the prompt at `index` of the active branch.
    /// The branch is rebuilt from the log, so a compaction recorded after
    /// that prompt no longer applies.
    fn branch(&mut self, index: usize) -> Result<(), axio_runtime::session::Error> {
        let Some(point) = self.branch.prompts.get(index).copied() else {
            return Err(axio_runtime::session::Error::NoRecord);
        };
        self.session.commit()?;
        let log = self.store.read(self.session.id())?;
        self.session.branch(point.parent)?;
        self.branch = log.branch_from(point.parent);
        self.tools.send(Update::Tasks(self.branch.tasks.clone()));
        self.context = None;
        self.tools.files.restore(&self.branch.seen);
        Ok(())
    }

    /// A numbered change set always gets a review, even when clean.
    fn undo(&mut self, request: undo::Request) {
        let number = match request {
            undo::Request::Latest => None,
            undo::Request::Review(n) => Some(n),
            undo::Request::List => {
                let changes = &self.branch.changes;
                let result = if changes.is_empty() {
                    UndoUpdate::Nothing
                } else {
                    UndoUpdate::List(undo::List::new(changes, self.tools.files.root()))
                };
                self.tools.send(Update::Undo(result));
                return;
            }
        };
        let latest = match number {
            Some(n) => match earlier_change(&self.branch.changes, n, self.tools.files.root()) {
                Ok(change) => Some(change),
                Err(reason) => {
                    self.tools
                        .send(Update::Undo(UndoUpdate::Unavailable(reason)));
                    return;
                }
            },
            None => self.branch.changes.last(),
        };
        let Some(latest) = latest else {
            self.tools.send(Update::Undo(UndoUpdate::Nothing));
            return;
        };
        if number.is_none() && latest.files.is_empty() {
            self.tools.send(Update::Undo(UndoUpdate::UntrackedOnly {
                earlier: self.branch.changes.len() > 1,
                paths: latest.command_paths.clone(),
                incomplete: latest.command_incomplete,
            }));
            return;
        }
        let plan = files::inspect_undo(&self.store, latest);
        if number.is_some() || plan.has_conflicts() {
            self.tools
                .send(Update::Undo(UndoUpdate::Review(Box::new(plan), number)));
            return;
        }
        match files::apply_undo(&self.store, &plan, UndoChoice::All) {
            Ok(outcome) => self.finish_undo(
                plan.turn,
                outcome,
                plan.command_paths,
                plan.command_incomplete,
            ),
            Err(conflicted) => self
                .tools
                .send(Update::Undo(UndoUpdate::Review(Box::new(conflicted), None))),
        }
    }

    /// Handles `r` (restore clean files) or `d` (show difference) on an open
    /// `/undo` conflict prompt.
    fn undo_choice(&mut self, plan: UndoPlan, action: undo::Action) {
        match action {
            undo::Action::Stay => {}
            undo::Action::ShowDiff => {
                let root = self.tools.files.root();
                let mut diffs = Vec::new();
                for item in plan
                    .items
                    .iter()
                    .filter(|item| undo::is_conflict(&item.status))
                {
                    let shown = session::display_path(root, &item.path);
                    diffs.push(files::conflict_diff(&self.store, item, &shown));
                }
                self.tools
                    .send(Update::Undo(UndoUpdate::Diff(diffs.join("\n"))));
            }
            undo::Action::RestoreClean => {
                let outcome = match files::apply_undo(&self.store, &plan, UndoChoice::RestoreClean)
                {
                    Ok(outcome) => outcome,
                    Err(_) => return,
                };
                self.finish_undo(
                    plan.turn,
                    outcome,
                    plan.command_paths,
                    plan.command_incomplete,
                );
            }
        }
    }

    fn finish_undo(
        &mut self,
        turn: u64,
        outcome: UndoOutcome,
        command_paths: Vec<PathBuf>,
        command_incomplete: bool,
    ) {
        if !outcome.restored.is_empty() {
            for path in &outcome.restored {
                self.tools.files.forget(path);
            }
            let record = UndoRecord {
                turn,
                restored: outcome.restored.clone(),
                kept: outcome.kept.clone(),
            };
            if let Err(error) = self
                .session
                .undo(&record)
                .and_then(|_| self.session.commit())
            {
                self.tools.send(Update::Failure(format!(
                    "Could not record the undo in the session log: {error}."
                )));
            }
            self.branch.changes.retain_mut(|entry| {
                record.retain_changes(entry.turn, &mut entry.files)
                    || !entry.command_paths.is_empty()
                    || entry.command_incomplete
            });
        }
        self.tools.send(Update::Undo(UndoUpdate::Applied {
            outcome,
            command_paths,
            command_incomplete,
        }));
    }

    /// Replaces older entries of the conversation with a summary the
    /// model writes, and records the checkpoint. The summary request has
    /// no tools and no part in the conversation.
    fn compact(&mut self, note: &str, turn: Turn) -> (Result<(), Stop>, Option<String>) {
        // A level chosen since the last request is recorded before the
        // summary request, which carries it, at most high.
        let recorded = reasoning::record(
            &self.provider,
            &mut self.session,
            &mut self.branch.reasoning,
        );
        if let Err(error) = recorded {
            let stop = turn.reject();
            self.tools.send(Update::Compacted {
                title: "Did not compact the conversation".into(),
                body: String::new(),
                failed: true,
            });
            return (
                Err(stop),
                Some(format!("Could not record the session: {error}.")),
            );
        }
        let name = self.provider.name().to_owned();
        let out = &self.tools.out;
        let recorder = RefCell::new(&mut self.session);
        let compaction = compaction::compact(
            &self.branch.history,
            note,
            None,
            turn,
            &mut self.provider,
            &self.runtime,
            &|| RefMut::map(recorder.borrow_mut(), |writer| &mut **writer),
            &mut |retry| retrying(out, &name, retry),
        );
        if let Some(used) = &compaction.used {
            self.spent.add(used);
        }
        let (title, failed) = match &compaction.result {
            Ok(done) => {
                let tokens = (done.checkpoint.before, done.checkpoint.after);
                let used = compaction.used.as_ref();
                let title = compaction::done(done.dropped, false, tokens, compaction.elapsed, used);
                (title, false)
            }
            Err(Uncompacted::Nothing) => (
                "Nothing older than the recent work to compact.".into(),
                false,
            ),
            Err(Uncompacted::Larger) => (
                "Not compacted: the summary would not be smaller than what it replaces.".into(),
                false,
            ),
            Err(Uncompacted::Failed(_) | Uncompacted::Stopped) => {
                ("Did not compact the conversation".into(), true)
            }
        };
        self.tools.send(Update::Compacted {
            title,
            body: String::new(),
            failed,
        });
        let failure = match compaction.result {
            Ok(done) => {
                self.branch.history = done.history;
                self.context = None;
                None
            }
            Err(Uncompacted::Failed(reason)) => Some(reason),
            Err(_) => None,
        };
        let unrecorded = compaction
            .unrecorded
            .map(|problem| format!("Could not record the session: {problem}."));
        (compaction.outcome, failure.or(unrecorded))
    }
}

/// Shows an automatic compaction as a row, and counts its summary request
/// with the turn's replies.
fn compacting(
    out: &Sender<Message>,
    progress: Progress<'_>,
    replies: &mut Totals,
    problem: &RefCell<Option<String>>,
) {
    let update = match progress {
        Progress::Started {
            tokens,
            threshold,
            trigger,
            ..
        } => Update::Compacting(match (trigger, threshold) {
            (Trigger::Threshold, Some(threshold)) => format!(
                "Compacting automatically: ~{} tokens, over the threshold of {}",
                context::grouped(tokens),
                context::grouped(threshold)
            ),
            _ => format!(
                "Compacting automatically: the request was too long for the model at ~{} tokens",
                context::grouped(tokens)
            ),
        }),
        Progress::Ended(report) => {
            if let Some(used) = &report.used {
                replies.add(used);
            }
            if let Some(unrecorded) = &report.unrecorded {
                problem
                    .borrow_mut()
                    .get_or_insert_with(|| unrecorded.clone());
            }
            let (title, body, failed) = report.row();
            Update::Compacted {
                title,
                body,
                failed,
            }
        }
    };
    let _ = out.send(Message::Worker(update));
}

/// Tells the interface that the request is sent again after a wait.
fn retrying(out: &Sender<Message>, name: &str, retry: &Retry) {
    let update = Update::Retrying(Retrying {
        name: name.to_owned(),
        retry: *retry,
        until: Instant::now() + retry.delay,
    });
    let _ = out.send(Message::Worker(update));
}

/// Passes assistant text on as it streams, with where each reply starts
/// and whether it was discarded.
fn show(out: &Sender<Message>, event: Event<'_>, summaries: bool) {
    let update = match event {
        Event::ItemStarted {
            item: Item::Reasoning { .. },
            ..
        } if summaries => Update::Thinking,
        Event::ItemCompleted {
            item: Item::Reasoning { text },
            stop,
            ..
        } if summaries => {
            let summary = if stop.is_none() {
                let end = text.floor_char_boundary(4096);
                let mut clean = axio_term::sanitize(&text[..end]).replace('\t', "    ");
                if end < text.len() {
                    clean.push('…');
                }
                clean
            } else {
                String::new()
            };
            Update::Summary(summary)
        }
        Event::ItemStarted {
            item: Item::Steer { .. },
            ..
        } => Update::Steered,
        Event::StepStarted { .. } => Update::Step,
        Event::ReplyDiscarded { .. } => Update::Discarded,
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

    fn finish(&self, key: u64, title: String, failed: bool, body: String, details: String) {
        self.send(Update::Finished {
            patch_path: None,
            operation: None,
            key,
            title,
            failed,
            body,
            details,
        });
    }

    /// The executor: checks each call against the rules, asks the user
    /// about calls that need approval and runs what is allowed.
    fn answer(
        &mut self,
        batch: &mut Batch<'_>,
        runtime: &Runtime,
        store: &Store,
        session: &RefCell<&mut Writer>,
        turn_changes: &RefCell<TurnCollector>,
        problem: &RefCell<Option<String>>,
    ) -> Result<(), Stop> {
        for index in 0..batch.calls().len() {
            batch.check()?;
            let call = batch.calls()[index];
            let call = Call::new(call.call_id, call.name, call.arguments);
            self.next += 1;
            let key = self.next;
            let rules = self.approved.with(&self.rules);
            let verdict = match ask::gate(&rules, &self.files, &call.name, &call.arguments) {
                Ok(verdict) => verdict,
                // The path is unusable; the tool would fail the same way.
                Err(failure) => {
                    let details = wording::details(&call, &failure, None);
                    self.finish(key, wording::failed(&call), true, failure.clone(), details);
                    batch.report(index, Err(failure))?;
                    continue;
                }
            };
            if verdict.decision == Decision::Deny {
                let (_, model) = ask::refusal(&call.id, &call.name, &verdict);
                let title = format!("Refused: {} · {}", wording::action(&call), verdict.reason);
                let details = wording::details(&call, &model, None);
                self.finish(key, title, false, String::new(), details);
                batch.refuse(index, model)?;
                continue;
            }
            // A change is worked out first, to show it and to fail early.
            let planned = if verdict.decision == Decision::Ask {
                self.files.review_preview(&call.name, &call.arguments)
            } else {
                self.files
                    .preview(&call.name, &call.arguments)
                    .map(|r| r.map(|p| (p, None)))
            };
            let (preview, full_diff) = match planned {
                None => (None, None),
                Some(Ok((preview, full))) => (Some(preview), full),
                Some(Err(failure)) => {
                    let failure = failure.to_string();
                    let details = wording::details(&call, &failure, None);
                    self.finish(key, wording::failed(&call), true, failure.clone(), details);
                    batch.report(index, Err(failure))?;
                    continue;
                }
            };
            if verdict.decision == Decision::Ask {
                let session = ask::exact_rules(&rules, &self.files, &call.name, &call.arguments);
                match self.ask(
                    &batch.stop_token(),
                    &call,
                    preview.as_ref(),
                    session,
                    full_diff,
                    Some(&verdict.reason),
                )? {
                    Answer::Yes => {}
                    Answer::No(reason) => {
                        let title = format!("Declined: {}", wording::action(&call));
                        let mut refusal = DECLINED.to_owned();
                        if let Some(reason) = reason {
                            refusal.push_str("\nUser reason: ");
                            refusal.push_str(&reason);
                        }
                        let details = wording::details(&call, &refusal, None);
                        self.finish(key, title, false, String::new(), details);
                        batch.refuse(index, refusal)?;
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
                    let message = format!(
                        "{} changed after the user was shown this change, so nothing was \
                         written. Read it again before changing it.",
                        call.path()
                    );
                    let details = wording::details(&call, &message, None);
                    self.finish(key, wording::withdrawn(&call), true, String::new(), details);
                    batch.report(index, Err(message))?;
                    continue;
                }
            }
            let outcome = if call.name == axio_runtime::tasks::NAME {
                match axio_runtime::tasks::Plan::parse(&call.arguments) {
                    Ok(plan) => {
                        batch.report(index, Ok("Task list updated.".into()))?;
                        self.send(Update::Tasks(plan));
                        Ok(())
                    }
                    Err(message) => batch.report(index, Err(message)),
                }
            } else if call.is_shell() {
                self.command(
                    batch,
                    index,
                    key,
                    &call,
                    runtime,
                    &rules,
                    session,
                    turn_changes,
                    problem,
                )
            } else if call.is_process() {
                self.process(batch, index, key, &call)
            } else if call.is_saved_output() {
                self.saved(batch, index, key, &call)
            } else {
                self.file(
                    batch,
                    index,
                    key,
                    &call,
                    preview.as_ref(),
                    store,
                    session,
                    turn_changes,
                    problem,
                )
            };
            if may_change_files(&call) {
                self.send(Update::RefreshFiles);
            }
            outcome?;
        }
        Ok(())
    }

    /// Shows the call, and what `session` would approve for the session,
    /// and waits for the user's answer, or for the turn to stop.
    fn ask(
        &self,
        token: &StopToken,
        call: &Call,
        preview: Option<&Preview>,
        session: Option<Vec<Rule>>,
        full_diff: Option<axio_runtime::files::ReviewDiff>,
        why: Option<&str>,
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
        } else if call.is_process() {
            for line in call.input_lines() {
                rows.push((format!("  {line}"), Shade::Context));
            }
        }
        if let Some(rules) = &session {
            rows.push((
                "s allows these for the rest of this session, exactly as written:".into(),
                Shade::Note,
            ));
            for rule in rules {
                let text = rule.pattern().unwrap_or_default();
                rows.push((format!("  {text}"), Shade::Context));
            }
        }
        if let Some(why) = why {
            rows.push((format!("Why · {why}"), Shade::Note));
        }
        let approval = Approval {
            can_explain: why.is_some(),
            full_diff,
            title: wording::proposal(call, preview),
            rows,
            session,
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
    #[allow(clippy::too_many_arguments)]
    fn command(
        &self,
        batch: &mut Batch<'_>,
        index: usize,
        key: u64,
        call: &Call,
        runtime: &Runtime,
        rules: &Rules,
        session: &RefCell<&mut Writer>,
        turn_changes: &RefCell<TurnCollector>,
        problem: &RefCell<Option<String>>,
    ) -> Result<(), Stop> {
        let started = Instant::now();
        let cancel = Cancel::new();
        let registration = batch.stop_token().register({
            let cancel = cancel.clone();
            move || cancel.cancel()
        });
        let registration = match registration {
            Ok(registration) => registration,
            Err(stop) => {
                self.send(Update::Started {
                    search: false,
                    key,
                    title: wording::running(call),
                });
                let title = wording::ran(call, started.elapsed(), false, true);
                self.finish(key, title, false, String::new(), String::new());
                return Err(stop);
            }
        };
        let ledger_paths = self.files.seen_paths();
        let mut show = |lines: &str| {
            self.send(Update::Progress {
                key,
                lines: lines.to_owned(),
            });
        };
        let Launched {
            prepared: before,
            result,
            by_user,
        } = self.running.launch(
            &cancel,
            || {
                self.send(Update::Started {
                    search: false,
                    key,
                    title: wording::running(call),
                });
            },
            |cancel| Snapshot::capture(self.files.root(), rules, &ledger_paths, cancel),
            || {
                self.shell
                    .run_watched(runtime, &call.arguments, &cancel, &mut show)
            },
        );
        drop(registration);
        let elapsed = started.elapsed();
        let turn_stopping = batch.check().is_err();
        let Some(result) = result else {
            let text = NOT_STARTED.to_owned();
            let title = wording::ran(call, elapsed, false, true);
            let details = wording::details(call, &text, None);
            self.finish(
                key,
                title,
                false,
                wording::tail(&text, RESULT_TAIL),
                details,
            );
            let text = if by_user {
                format!("Stopped by the user. {text}")
            } else {
                text
            };
            return batch.report(index, Err(text));
        };
        let after = if turn_stopping {
            Snapshot::capture_ledger_only(&ledger_paths)
        } else {
            Snapshot::capture(self.files.root(), rules, &ledger_paths, &Cancel::new())
        };
        let diff = before.diff(&after, self.files.root(), rules);
        if !diff.paths.is_empty() || diff.incomplete {
            turn_changes
                .borrow_mut()
                .command(&diff.paths, diff.incomplete);
            if let Err(error) = session.borrow_mut().command_changes(&CommandChanges {
                call_id: call.id.clone(),
                paths: diff.paths,
                incomplete: diff.incomplete,
            }) {
                problem
                    .borrow_mut()
                    .get_or_insert_with(|| error.to_string());
            }
        }
        let stopped = result.is_err() && (by_user || turn_stopping);
        let (title, body) = match &result {
            Ok(_) => (wording::ran(call, elapsed, true, false), String::new()),
            Err(text) => (
                wording::ran(call, elapsed, false, stopped),
                wording::tail(text, RESULT_TAIL),
            ),
        };
        let failed = result.is_err() && !stopped;
        let result = match result {
            Err(text) if stopped && by_user => Err(format!("Stopped by the user. {text}")),
            result => result,
        };
        let (Ok(text) | Err(text)) = &result;
        self.finish(key, title, failed, body, wording::details(call, text, None));
        batch.report(index, result)
    }

    /// Polls, writes to or stops a background command. Esc or stopping
    /// the turn ends a wait, never the command.
    fn process(
        &self,
        batch: &mut Batch<'_>,
        index: usize,
        key: u64,
        call: &Call,
    ) -> Result<(), Stop> {
        let cancel = Cancel::new();
        let registration = batch.stop_token().register({
            let cancel = cancel.clone();
            move || cancel.cancel()
        })?;
        self.running.begin(cancel.clone());
        self.send(Update::Started {
            search: false,
            key,
            title: wording::running(call),
        });
        let result = self.shell.processes().call(&call.arguments, &cancel);
        self.running.end();
        drop(registration);
        let (Ok(text) | Err(text)) = &result;
        let details = wording::details(call, text, None);
        match &result {
            Ok(_) => self.finish(
                key,
                wording::done(call, None),
                false,
                String::new(),
                details,
            ),
            Err(failure) => self.finish(key, wording::failed(call), true, failure.clone(), details),
        }
        batch.report(index, result)
    }

    /// Reads saved output. Stopping the turn stops a search of it.
    fn saved(
        &self,
        batch: &mut Batch<'_>,
        index: usize,
        key: u64,
        call: &Call,
    ) -> Result<(), Stop> {
        let cancel = Cancel::new();
        let registration = batch.stop_token().register({
            let cancel = cancel.clone();
            move || cancel.cancel()
        })?;
        let result = self.outputs.call(&call.arguments, &cancel);
        let result = self.shell.processes().noted(result);
        drop(registration);
        let (Ok(text) | Err(text)) = &result;
        let details = wording::details(call, text, None);
        match &result {
            Ok(_) => self.finish(
                key,
                wording::done(call, None),
                false,
                String::new(),
                details,
            ),
            Err(failure) => self.finish(key, wording::failed(call), true, failure.clone(), details),
        }
        batch.report(index, result)
    }

    /// Runs a file call and shows an applied change as its diff. A search
    /// shows a row while it runs, and Esc stops it through [`Running`] as
    /// it stops a command.
    #[allow(clippy::too_many_arguments)]
    fn file(
        &mut self,
        batch: &mut Batch<'_>,
        index: usize,
        key: u64,
        call: &Call,
        preview: Option<&Preview>,
        store: &Store,
        session: &RefCell<&mut Writer>,
        turn_changes: &RefCell<TurnCollector>,
        problem: &RefCell<Option<String>>,
    ) -> Result<(), Stop> {
        let search = [files::FIND, files::SEARCH].contains(&call.name.as_str());
        let cancel = Cancel::new();
        let mut registration = None;
        if search {
            registration = Some(batch.stop_token().register({
                let cancel = cancel.clone();
                move || cancel.cancel()
            })?);
            self.running.begin(cancel.clone());
            self.send(Update::Started {
                search,
                key,
                title: wording::running(call),
            });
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
                if let Some(applied) = &done.change {
                    turn_changes.borrow_mut().file(applied);
                    if let Err(error) = session::record_file_change(
                        store,
                        &mut session.borrow_mut(),
                        &call.id,
                        applied,
                    ) {
                        problem
                            .borrow_mut()
                            .get_or_insert_with(|| error.to_string());
                    }
                }
                Ok(done)
            }
            Some(Err(failure)) => Err(failure.to_string()),
            None => Err(format!("{} is not a file tool.", call.name)),
        };
        use super::activity::Operation;
        let operation = match &result {
            Ok(done) if call.name == files::READ => {
                // Each returned source line ends with LF before the range note.
                Some(Operation::Read(
                    done.output.bytes().filter(|&b| b == b'\n').count(),
                ))
            }
            Ok(done)
                if search
                    && !by_user
                    && done
                        .found
                        .as_ref()
                        .is_some_and(|found| found.stopped.is_none()) =>
            {
                Some(Operation::Search)
            }
            _ => None,
        };
        let (title, failed, body, result) = match result {
            Ok(done) => {
                let mut stopped = false;
                let title = match &done.found {
                    Some(found) => {
                        stopped = by_user && found.stopped == Some(Stopped::Cancelled);
                        wording::searched(call, found, stopped)
                    }
                    None => wording::done(call, preview),
                };
                let body = preview
                    .map(|preview| wording::applied(&preview.diff))
                    .unwrap_or_default();
                let output = match stopped {
                    true => format!("Stopped by the user.\n{}", done.output),
                    false => done.output,
                };
                (title, false, body, Ok(output))
            }
            Err(failure) => (wording::failed(call), true, failure.clone(), Err(failure)),
        };
        let (Ok(text) | Err(text)) = &result;
        let diff = preview
            .filter(|_| !failed)
            .map(|preview| preview.diff.as_str());
        self.send(Update::Finished {
            key,
            title,
            failed,
            body,
            details: wording::details(call, text, diff),
            patch_path: diff
                .filter(|s| !s.is_empty())
                .map(|_| call.path().to_owned()),
            operation,
        });
        batch.report(index, self.shell.processes().noted(result))
    }
}

/// Collects file-tool edits and command changes within one running turn so
/// `Branch::changes` stays current in memory (including if the turn stops early).
struct TurnCollector {
    turn: u64,
    files: Vec<FileEdit>,
    command_paths: BTreeSet<PathBuf>,
    command_incomplete: bool,
}

impl TurnCollector {
    fn new(turn: u64) -> TurnCollector {
        TurnCollector {
            turn,
            files: Vec::new(),
            command_paths: BTreeSet::new(),
            command_incomplete: false,
        }
    }

    fn file(&mut self, applied: &files::Applied) {
        if let Some(existing) = self.files.iter_mut().find(|edit| edit.path == applied.path) {
            existing.after = applied.after;
        } else {
            self.files.push(FileEdit {
                path: applied.path.clone(),
                before: applied.before,
                after: applied.after,
            });
        }
    }

    fn command(&mut self, paths: &[PathBuf], incomplete: bool) {
        for path in paths {
            self.command_paths.insert(path.clone());
        }
        self.command_incomplete |= incomplete;
    }

    fn finish(mut self) -> Option<TurnChanges> {
        self.files.retain(|edit| edit.before != Some(edit.after));
        if self.files.is_empty() && self.command_paths.is_empty() && !self.command_incomplete {
            return None;
        }
        Some(TurnChanges {
            turn: self.turn,
            files: self.files,
            command_paths: self.command_paths.into_iter().collect(),
            command_incomplete: self.command_incomplete,
        })
    }
}

fn may_change_files(call: &Call) -> bool {
    call.is_shell() || call.is_process() || matches!(call.name.as_str(), files::WRITE | files::EDIT)
}

/// Numbered reviews count outstanding change sets, including command-only turns.
/// Matching bytes alone cannot distinguish an older write from a newer one.
fn earlier_change<'a>(
    changes: &'a [TurnChanges],
    number: usize,
    root: &std::path::Path,
) -> Result<&'a TurnChanges, String> {
    if number == 0 {
        return Err("Change sets start at 1.".into());
    }
    let Some(index) = changes.len().checked_sub(number) else {
        return Err(match changes.len() {
            0 => "Nothing to undo.".into(),
            1 => "Only 1 change set remains.".into(),
            count => format!("Only {count} change sets remain."),
        });
    };
    let selected = &changes[index];
    let paths: BTreeSet<_> = selected.files.iter().map(|edit| &edit.path).collect();
    for newer in &changes[index + 1..] {
        if newer.command_incomplete {
            return Err("A newer command's file list is incomplete. Nothing was restored.".into());
        }
        for path in newer
            .files
            .iter()
            .map(|edit| &edit.path)
            .chain(&newer.command_paths)
        {
            if paths.contains(path) {
                let shown = session::display_path(root, path);
                return Err(format!(
                    "A newer change set also touched {shown}. Nothing was restored."
                ));
            }
        }
    }
    Ok(selected)
}
