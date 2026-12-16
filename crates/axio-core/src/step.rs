//! The step machine: a turn that runs tool calls between requests.

use std::collections::HashSet;
use std::io;
use std::sync::Arc;

use crate::context::{Entry, Prompt};
use crate::tool::{Entry as Planning, Planned, plan};
use crate::{Event, Item, ItemId, Reason, State, Status, Stop, StopToken, Stream, Tool, Turn};

/// A finite default for the number of requests in one turn. Hosts may
/// choose another limit for each turn.
pub const STEP_LIMIT: u32 = 200;

/// What the provider receives for one step.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Request<'a> {
    /// Standing instructions, such as the system prompt and instruction
    /// files. Empty when the host gives none.
    pub instructions: &'a str,
    /// The conversation before `prompt`, in order.
    pub history: &'a [Entry],
    /// The user text the turn's items follow: the turn's prompt, or once
    /// [`Request::compacted`] cut inside the turn, the summary that
    /// replaced its older items.
    pub prompt: &'a str,
    pub tools: &'a [Tool],
    /// Every finished item of the turn so far, in order, or its newest
    /// ones after a compaction. Each tool call is followed by its result.
    pub items: &'a [Item],
    /// This request's number, counting from 1.
    pub step: u32,
}

impl<'a> Request<'a> {
    /// This request with its conversation as `conversation` holds it: the
    /// whole conversation, this turn's prompt and items included, after a
    /// host compacted it during the turn. The items at its end must be the
    /// last of this request's items. The prompt or summary before them is
    /// sent as the prompt, and everything earlier as history, so a
    /// summary that replaced older items of the turn follows the turn's
    /// prompt as it does in the session's history. Providers send prompts
    /// and summaries alike, as user text.
    pub fn compacted<'b>(&self, conversation: &'b [Entry]) -> Request<'b>
    where
        'a: 'b,
    {
        let kept = conversation
            .iter()
            .rev()
            .take_while(|entry| matches!(entry, Entry::Item(_)))
            .count();
        let split = conversation.len() - kept;
        let Some((Entry::Prompt(prompt) | Entry::Summary(prompt), history)) =
            conversation[..split].split_last()
        else {
            return *self;
        };
        Request {
            history,
            prompt,
            items: &self.items[self.items.len().saturating_sub(kept)..],
            ..*self
        }
    }
}

/// A validated tool call for the executor. The arguments are exactly the
/// text the model sent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Call<'a> {
    pub call_id: &'a str,
    pub name: &'a str,
    pub arguments: &'a str,
}

/// How a turn with tools ended.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Ended {
    pub outcome: Result<(), Stop>,
    /// The number of requests sent.
    pub steps: u32,
    /// Every item of the turn in order, each tool call followed by exactly
    /// one result, so the transcript can be sent again.
    pub items: Vec<Item>,
}

/// The executor's handle to one batch of calls. Core starts a result
/// item for each call before handing over the batch. The executor may run
/// the calls in any order or together, and reports each result once.
/// Returning without reporting every call fails the turn with
/// [`Stop::Tool`], and each call left unanswered is marked interrupted.
pub struct Batch<'a> {
    state: &'a Arc<State>,
    emit: &'a mut dyn FnMut(Event<'_>) -> io::Result<()>,
    calls: Vec<Call<'a>>,
    ids: Vec<ItemId>,
    open: &'a mut Vec<(ItemId, Item)>,
    done: &'a mut Vec<(ItemId, Item)>,
}

impl Batch<'_> {
    /// The calls in reply order.
    pub fn calls(&self) -> &[Call<'_>] {
        &self.calls
    }

    /// Observe a stop without reporting anything.
    pub fn check(&self) -> Result<(), Stop> {
        self.state.check()
    }

    /// Lets a blocking executor register a wake for cancellation.
    pub fn stop_token(&self) -> StopToken {
        StopToken(Arc::downgrade(self.state))
    }

    /// Reports the tool's output for the call at `index`, or with `Err`
    /// the failure the tool reported. A result offered after the turn has
    /// stopped is refused, and the call stays interrupted. Reporting a
    /// call twice or an index outside the batch fails the turn.
    pub fn report(&mut self, index: usize, result: Result<String, String>) -> Result<(), Stop> {
        match result {
            Ok(text) => self.answer(index, Status::Done, text),
            Err(text) => self.answer(index, Status::Failed, text),
        }
    }

    /// Answers the call at `index` without running it, because the
    /// approval rules did not let it run. `message` tells the model why.
    /// It is otherwise reported like [`Batch::report`].
    pub fn refuse(&mut self, index: usize, message: String) -> Result<(), Stop> {
        self.answer(index, Status::NotRun(Reason::Refused), message)
    }

    fn answer(&mut self, index: usize, done: Status, text: String) -> Result<(), Stop> {
        self.state.check()?;
        let position = self
            .ids
            .get(index)
            .and_then(|id| self.open.iter().position(|(open, _)| open == id))
            .ok_or_else(|| self.state.fail(Stop::Tool))?;
        let (id, mut item) = self.open.remove(position);
        if let Item::ToolResult { status, output, .. } = &mut item {
            *status = done;
            *output = text;
        }
        let sent = (self.emit)(Event::ItemCompleted {
            id,
            item: &item,
            stop: None,
        });
        self.done.push((id, item));
        if sent.is_err() {
            return Err(self.state.fail(Stop::Output));
        }
        self.state.check()
    }
}

impl Turn {
    /// Runs a turn that may span several requests. Each reply's tool calls
    /// are validated against `tools` in reply order before any runs. Valid
    /// calls go to the executor in batches: adjacent read-only calls share
    /// one, and each mutating call has its own, so mutations run one at a
    /// time in order. A tool call the provider leaves open when its reply
    /// ends was cut off: it is completed as it stands and never runs.
    /// Every call gets a result item, and the next request carries the
    /// whole transcript after the prompt's instructions and history. The turn ends when a reply has no tool
    /// calls, when the reply of request number `limit` still has some
    /// ([`Stop::StepLimit`]), or at the first stop. A limit of 0 sends no
    /// request.
    ///
    /// The provider and executor run on this thread. Core checks for a stop
    /// before each request and each batch, and an executor that blocks
    /// observes cancellation through [`Batch::stop_token`]. Whatever the
    /// outcome, each tool call in [`Ended::items`] is followed by exactly one
    /// result: a call that never ran gets a result written by Axio that says
    /// why. Events follow [`Turn::run_events`], with `StepStarted` before
    /// each request; result items start as [`Status::Running`] when their
    /// batch is handed over.
    pub fn run_steps<'p>(
        self,
        prompt: impl Into<Prompt<'p>>,
        tools: &[Tool],
        limit: u32,
        mut provider: impl FnMut(&Request<'_>, &mut Stream<'_>) -> Result<(), Stop>,
        mut executor: impl FnMut(&mut Batch<'_>) -> Result<(), Stop>,
        mut emit: impl FnMut(Event<'_>) -> io::Result<()>,
    ) -> Ended {
        if let Err(stop) = self.0.check() {
            return Ended {
                outcome: Err(stop),
                steps: 0,
                items: Vec::new(),
            };
        }
        let mut run = Run {
            state: &self.0,
            emit: &mut emit,
            next: 1,
            steps: 0,
            items: Vec::new(),
            step: Vec::new(),
            open: Vec::new(),
        };
        let prompt = prompt.into();
        let result = run.steps(&prompt, tools, limit, &mut provider, &mut executor);
        let outcome = self.0.finish(result);
        run.close(outcome);
        Ended {
            outcome,
            steps: run.steps,
            items: run.items,
        }
    }
}

type Provider<'p> = dyn FnMut(&Request<'_>, &mut Stream<'_>) -> Result<(), Stop> + 'p;
type Executor<'p> = dyn FnMut(&mut Batch<'_>) -> Result<(), Stop> + 'p;

struct Run<'a> {
    state: &'a Arc<State>,
    emit: &'a mut dyn FnMut(Event<'_>) -> io::Result<()>,
    next: u32,
    steps: u32,
    /// Finished items of earlier steps, in order.
    items: Vec<Item>,
    /// Finished items of the current step, in completion order.
    step: Vec<(ItemId, Item)>,
    /// Started items that are not finished.
    open: Vec<(ItemId, Item)>,
}

const INTERRUPTED: &str = "The turn stopped while this call was running, so its outcome is \
                           unknown and it may have partly run.";

fn not_run(stop: Stop) -> &'static str {
    match stop {
        Stop::Cancelled => "The turn was interrupted before this call ran.",
        Stop::StepLimit => "The turn reached its step limit before this call ran.",
        _ => "The turn stopped before this call ran.",
    }
}

fn call_id(item: &Item) -> &str {
    match item {
        Item::ToolCall { call_id, .. } | Item::ToolResult { call_id, .. } => call_id,
        _ => "",
    }
}

impl Run<'_> {
    fn offer(&mut self, event: Event<'_>) -> Result<(), Stop> {
        if (self.emit)(event).is_err() {
            return Err(self.state.fail(Stop::Output));
        }
        self.state.check()
    }

    fn steps(
        &mut self,
        prompt: &Prompt<'_>,
        tools: &[Tool],
        limit: u32,
        provider: &mut Provider<'_>,
        executor: &mut Executor<'_>,
    ) -> Result<(), Stop> {
        self.offer(Event::TurnStarted)?;
        loop {
            if self.steps >= limit {
                return Err(self.state.fail(Stop::StepLimit));
            }
            self.state.check()?;
            self.steps += 1;
            self.offer(Event::StepStarted { step: self.steps })?;
            let cut = self.reply(prompt, tools, provider)?;
            let calls: Vec<(usize, bool)> = self
                .flush()
                .into_iter()
                .map(|(index, id)| (index, cut.contains(&id)))
                .collect();
            if calls.is_empty() {
                return Ok(());
            }
            if self.steps >= limit {
                return Err(self.state.fail(Stop::StepLimit));
            }
            self.answer(tools, &calls, executor)?;
            self.flush();
            // Claim one at a time so cancellation leaves later drafts editable.
            loop {
                let next = {
                    let progress = self.state.outcome.lock().unwrap();
                    if let Some(result) = progress.result {
                        return result;
                    }
                    self.state.steering.pending.lock().unwrap().pop_front()
                };
                let Some((_, text)) = next else { break };
                let id = self.start(Item::Steer { text })?;
                self.complete(id)?;
                self.flush();
            }
        }
    }

    /// Plays one reply. Items it leaves open are completed when it ends;
    /// the ids of tool calls among them are returned, as they were cut off.
    fn reply(
        &mut self,
        prompt: &Prompt<'_>,
        tools: &[Tool],
        provider: &mut Provider<'_>,
    ) -> Result<Vec<ItemId>, Stop> {
        let request = Request {
            instructions: prompt.instructions,
            history: prompt.history,
            prompt: prompt.text,
            tools,
            items: &self.items,
            step: self.steps,
        };
        let mut stream = Stream::new(self.state, &mut *self.emit, self.next, true);
        let mut result = provider(&request, &mut stream);
        let mut cut = Vec::new();
        while result.is_ok()
            && let Some((id, item)) = stream.open.first()
        {
            let id = *id;
            if item.kind() == crate::Kind::ToolCall {
                cut.push(id);
            }
            result = stream.complete(id);
        }
        let Stream {
            open, done, next, ..
        } = stream;
        self.next = next;
        self.open = open;
        self.step.extend(done.into_iter().flatten());
        result.map(|()| cut)
    }

    /// Moves the current step's items to the transcript in start order and
    /// returns the position and id of each tool call among them.
    fn flush(&mut self) -> Vec<(usize, ItemId)> {
        self.step.sort_by_key(|(id, _)| *id);
        let mut calls = Vec::new();
        for (id, item) in self.step.drain(..) {
            if item.kind() == crate::Kind::ToolCall {
                calls.push((self.items.len(), id));
            }
            self.items.push(item);
        }
        calls
    }

    fn answer(
        &mut self,
        tools: &[Tool],
        calls: &[(usize, bool)],
        executor: &mut Executor<'_>,
    ) -> Result<(), Stop> {
        let planned: Vec<_> = calls
            .iter()
            .map(|&(index, cut)| match &self.items[index] {
                Item::ToolCall {
                    name, arguments, ..
                } => Planned {
                    name,
                    arguments,
                    cut,
                },
                _ => unreachable!("only tool calls are planned"),
            })
            .collect();
        let entries = plan(tools, &planned);
        for entry in entries {
            self.state.check()?;
            match entry {
                Planning::Refuse {
                    call,
                    reason,
                    message,
                } => {
                    let call_id = call_id(&self.items[calls[call].0]).to_owned();
                    let id = self.start(Item::ToolResult {
                        call_id,
                        status: Status::NotRun(reason),
                        output: message,
                    })?;
                    self.complete(id)?;
                }
                Planning::Run(batch) => {
                    let indices: Vec<_> = batch.iter().map(|&call| calls[call].0).collect();
                    self.batch(&indices, executor)?;
                }
            }
        }
        Ok(())
    }

    fn batch(&mut self, indices: &[usize], executor: &mut Executor<'_>) -> Result<(), Stop> {
        let mut ids = Vec::new();
        for &index in indices {
            let item = Item::ToolResult {
                call_id: call_id(&self.items[index]).to_owned(),
                status: Status::Running,
                output: String::new(),
            };
            match self.start(item) {
                Ok(id) => ids.push(id),
                Err(stop) => {
                    // These calls were never handed to the executor.
                    for (_, item) in &mut self.open {
                        if let Item::ToolResult { status, output, .. } = item
                            && *status == Status::Running
                        {
                            *status = Status::NotRun(Reason::Stopped(stop));
                            *output = not_run(stop).into();
                        }
                    }
                    return Err(stop);
                }
            }
        }
        let calls = indices
            .iter()
            .map(|&index| match &self.items[index] {
                Item::ToolCall {
                    call_id,
                    name,
                    arguments,
                } => Call {
                    call_id,
                    name,
                    arguments,
                },
                _ => unreachable!("only tool calls run"),
            })
            .collect();
        let mut batch = Batch {
            state: self.state,
            emit: &mut *self.emit,
            calls,
            ids,
            open: &mut self.open,
            done: &mut self.step,
        };
        let result = executor(&mut batch);
        let unanswered = batch
            .ids
            .iter()
            .any(|id| batch.open.iter().any(|(open, _)| open == id));
        result?;
        if unanswered {
            return Err(self.state.fail(Stop::Tool));
        }
        self.state.check()
    }

    fn start(&mut self, item: Item) -> Result<ItemId, Stop> {
        let id = ItemId(self.next);
        self.next = self
            .next
            .checked_add(1)
            .ok_or_else(|| self.state.fail(Stop::Tool))?;
        self.open.push((id, item));
        let (_, item) = self.open.last().unwrap();
        if (self.emit)(Event::ItemStarted { id, item }).is_err() {
            return Err(self.state.fail(Stop::Output));
        }
        self.state.check().map(|()| id)
    }

    fn complete(&mut self, id: ItemId) -> Result<(), Stop> {
        let index = self.open.iter().position(|(open, _)| *open == id).unwrap();
        let (id, item) = self.open.remove(index);
        let sent = (self.emit)(Event::ItemCompleted {
            id,
            item: &item,
            stop: None,
        });
        self.step.push((id, item));
        if sent.is_err() {
            return Err(self.state.fail(Stop::Output));
        }
        self.state.check()
    }

    /// Finishes every open item with the stop, answers each call that has
    /// no result, then reports the outcome. These events are offered once
    /// and their errors ignored, because the outcome is already decided.
    fn close(&mut self, outcome: Result<(), Stop>) {
        if let Err(stop) = outcome {
            for (id, mut item) in std::mem::take(&mut self.open) {
                if let Item::ToolResult { status, output, .. } = &mut item
                    && *status == Status::Running
                {
                    *status = Status::Interrupted;
                    *output = INTERRUPTED.into();
                }
                let _ = (self.emit)(Event::ItemCompleted {
                    id,
                    item: &item,
                    stop: Some(stop),
                });
                self.step.push((id, item));
            }
            self.flush();
            let answered: HashSet<&str> = self
                .items
                .iter()
                .filter(|item| item.kind() == crate::Kind::ToolResult)
                .map(call_id)
                .collect();
            let missing: Vec<String> = self
                .items
                .iter()
                .filter(|item| item.kind() == crate::Kind::ToolCall)
                .map(call_id)
                .filter(|call_id| !answered.contains(call_id))
                .map(str::to_owned)
                .collect();
            for call_id in missing {
                let id = ItemId(self.next);
                // Ids are exhausted only after four billion items; reuse
                // the last rather than leave a call unanswered.
                self.next = self.next.saturating_add(1);
                let item = Item::ToolResult {
                    call_id,
                    status: Status::NotRun(Reason::Stopped(stop)),
                    output: not_run(stop).into(),
                };
                let _ = (self.emit)(Event::ItemStarted { id, item: &item });
                let _ = (self.emit)(Event::ItemCompleted {
                    id,
                    item: &item,
                    stop: Some(stop),
                });
                self.items.push(item);
            }
        }
        let _ = (self.emit)(Event::TurnEnded { outcome });
    }
}
