//! Compaction for both hosts. `/compact` replaces older entries of the
//! conversation between turns. Before each request of a turn whose context
//! use is over the model's threshold, [`Automatic`] compacts the
//! conversation, the turn's items included, first, and after a request
//! the provider refused as too long it compacts and sends it once more.
//! Either way a summary request goes to the session's model with no tools
//! and no part in the conversation, at the turn's reasoning level up to
//! high and the usual output limit, and the session records its
//! checkpoint and what it used.

use std::cell::RefMut;
use std::time::{Duration, Instant};

use axio_core::{Entry, History, Item, Measure, Prompt, Request, Stop, Stream, Turn, summary};
use axio_runtime::Runtime;
use axio_runtime::provider::{Reason, Retry};
use axio_runtime::session::{Checkpoint, Writer};
use axio_runtime::usage::{self, Spent};

use crate::ask;
use crate::context::grouped;
use crate::provider::Provider;

/// The most estimated tokens compaction keeps verbatim at the end of the
/// conversation, or for automatic compaction a quarter of the threshold
/// when that is more, so one step of large reads on a large window does
/// not leave nothing kept. It keeps at most a quarter of the
/// conversation, so a short conversation still has older entries to
/// replace.
const KEEP: u64 = 20_000;

/// A compaction that happened. The session has recorded its checkpoint.
pub(crate) struct Done {
    /// The conversation after it.
    pub(crate) history: History,
    pub(crate) checkpoint: Checkpoint,
    /// How many items it replaced.
    pub(crate) dropped: usize,
}

/// Why a compaction did not happen.
pub(crate) enum Uncompacted {
    /// Nothing older than the entries kept as they are could be replaced.
    Nothing,
    /// The summary would not be smaller than the entries it replaces.
    Larger,
    /// The summary request failed, for this reason.
    Failed(String),
    /// The summary request was interrupted, or the session could not
    /// record the compaction, as [`Compaction::unrecorded`] says.
    Stopped,
}

/// What one compaction did.
pub(crate) struct Compaction {
    pub(crate) result: Result<Done, Uncompacted>,
    /// How the summary request ended, or `Err(Stop::Output)` when the
    /// session could not record the compaction.
    pub(crate) outcome: Result<(), Stop>,
    /// What the summary request used, which the session records.
    pub(crate) used: Option<Spent>,
    pub(crate) elapsed: Duration,
    /// Why the session could not record the compaction or its usage.
    pub(crate) unrecorded: Option<String>,
}

/// Replaces older entries of `history` with a summary the model writes,
/// with the user's `note` on what to keep, and records the checkpoint and
/// what the summary request used. An automatic compaction passes its
/// `threshold`, which sets how much it keeps. `turn` runs the request, and
/// is rejected when there is nothing to compact. `session` reaches the
/// writer only to record, so `notice`, told before each wait to send the
/// request again, may reach what holds it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compact<'w>(
    history: &History,
    note: &str,
    threshold: Option<u64>,
    turn: Turn,
    provider: &mut Provider,
    runtime: &Runtime,
    session: &dyn Fn() -> RefMut<'w, Writer>,
    notice: &mut dyn FnMut(&Retry),
) -> Compaction {
    let started = Instant::now();
    let finish = |result, outcome, used, unrecorded| Compaction {
        result,
        outcome,
        used,
        elapsed: started.elapsed(),
        unrecorded,
    };
    let before = history.tokens();
    let Some(cut) = plan(history, threshold) else {
        let _ = turn.reject();
        return finish(Err(Uncompacted::Nothing), Ok(()), None, None);
    };
    let entries = &history.entries()[..cut];
    let previous = entries.iter().rev().find_map(|entry| match entry {
        Entry::Summary(text) => Some(text.as_str()),
        _ => None,
    });
    let request = summary::request(entries, &history.entries()[cut..], note);
    let mut used = None;
    provider.summarising(true);
    let ended = turn.run_steps(
        Prompt {
            instructions: summary::INSTRUCTIONS,
            history: &[],
            text: &request,
        },
        &[],
        1,
        |request, stream| {
            provider.step(runtime, request, stream, &mut *notice)?;
            used = provider.spent(usage::COMPACTION);
            Ok(())
        },
        |_| Err(Stop::Tool),
        |_| Ok(()),
    );
    provider.summarising(false);
    // A summary request costs the same whether or not it is kept.
    if let Some(used) = &used {
        session().usage(used);
    }
    let reply = ended.items.iter().rev().find_map(|item| match item {
        Item::Message { text } if !text.trim().is_empty() => Some(text.as_str()),
        _ => None,
    });
    let reply = match (ended.outcome, reply) {
        (Ok(()), Some(reply)) => reply,
        (outcome, _) => {
            let why = match outcome {
                Ok(()) => Uncompacted::Failed(
                    "The model wrote no summary, so nothing was compacted.".into(),
                ),
                Err(Stop::Cancelled) => Uncompacted::Stopped,
                Err(Stop::StepLimit | Stop::Tool) => Uncompacted::Failed(
                    "The model called a tool instead of writing the summary, so nothing was \
                     compacted."
                        .into(),
                ),
                // The summary is one request.
                Err(stop) => Uncompacted::Failed(ask::stopped(stop, provider, 1)),
            };
            let unrecorded = commit(&mut session());
            let outcome = outcome.and(Err(Stop::Provider));
            return finish(Err(why), outcome, used, unrecorded);
        }
    };
    let text = summary::summary(reply, previous);
    let mark = session().next_seq();
    let boundary = history.marks().get(cut).copied().unwrap_or(mark);
    let mut after = history.clone();
    after.compact(cut, mark, text.clone());
    // A summary that outweighs what it replaces would only lengthen every
    // later request.
    if after.tokens() >= before {
        let unrecorded = commit(&mut session());
        let outcome = match unrecorded {
            Some(_) => Err(Stop::Output),
            None => Ok(()),
        };
        return finish(Err(Uncompacted::Larger), outcome, used, unrecorded);
    }
    let checkpoint = Checkpoint {
        boundary,
        before,
        after: after.tokens(),
        summary: text,
    };
    let recorded = {
        let mut session = session();
        session
            .compaction(&checkpoint)
            .and_then(|_| session.commit())
    };
    if let Err(error) = recorded {
        let unrecorded = Some(error.to_string());
        return finish(
            Err(Uncompacted::Stopped),
            Err(Stop::Output),
            used,
            unrecorded,
        );
    }
    let dropped = items(history) - items(&after);
    let done = Done {
        history: after,
        checkpoint,
        dropped,
    };
    finish(Ok(done), Ok(()), used, None)
}

/// Where compaction cuts `history`, for an automatic compaction at
/// `threshold`, or `None` when nothing older than what it keeps could go.
fn plan(history: &History, threshold: Option<u64>) -> Option<usize> {
    let keep = threshold.map_or(KEEP, |threshold| KEEP.max(threshold / 4));
    history.plan(keep.min(history.tokens() / 4))
}

/// Commits a compaction's usage when no checkpoint does, and returns why
/// it could not.
fn commit(session: &mut Writer) -> Option<String> {
    session.commit().err().map(|error| error.to_string())
}

fn items(history: &History) -> usize {
    history
        .entries()
        .iter()
        .filter(|entry| matches!(entry, Entry::Item(_)))
        .count()
}

/// The done row of a compaction that replaced `dropped` items, with the
/// tokens before and after it, its time and what its summary request used
/// and cost.
pub(crate) fn done(
    dropped: usize,
    automatic: bool,
    tokens: (u64, u64),
    elapsed: Duration,
    used: Option<&Spent>,
) -> String {
    let items = if dropped == 1 { "item" } else { "items" };
    let how = if automatic { " automatically" } else { "" };
    let mut title = format!(
        "Compacted {dropped} {items}{how} · ~{} → ~{} tokens · {:.1} s",
        grouped(tokens.0),
        grouped(tokens.1),
        elapsed.as_secs_f64()
    );
    if let Some(used) = used
        && let Some(usage) = used.usage
    {
        title.push_str(&format!(
            " · used {} tokens · {}",
            grouped(usage.total),
            crate::usage::cost(used.cost)
        ));
    }
    title
}

/// Automatic compaction for the requests of one turn. Before each request
/// whose context use, as a [`Measure`] counts it, is over the threshold,
/// it compacts the conversation, the turn's items included, and the
/// request goes out with the result. Requests are made only once every
/// call before them has its result, and the planner never cuts between a
/// call and its result, so the two always stay together.
///
/// It compacts at most once before each request, and only when something
/// older than the newest work could go; otherwise the request goes out as
/// it is and the next one checks again. A compaction that does not happen,
/// or leaves the context over the threshold, says so and turns automatic
/// compaction off for the rest of the turn, so it never repeats one that
/// cannot help.
///
/// A request the provider refuses as too long, before any of its reply,
/// compacts the conversation whatever the threshold and is sent once
/// more, once in a turn. Nothing of the refused attempt reached Core, so
/// nothing of it is sent again or recorded, and no tool runs again.
pub(crate) struct Automatic<'t> {
    /// The context use over which a request compacts first, or `None` for
    /// a model without one.
    threshold: Option<u64>,
    /// The conversation before the turn.
    history: &'t History,
    runtime: &'t Runtime,
    measure: Measure,
    /// The sequence number of the turn's prompt record.
    prompt: u64,
    /// The conversation once compacted during the turn, marked with
    /// record sequence numbers, and how many of the turn's items it has.
    compacted: Option<(History, usize)>,
    off: bool,
    /// Whether the turn has recovered from an overflow, which it does once.
    recovered: bool,
    /// Why the turn stopped, when an overflow it could not recover from
    /// ended it. A summary request made in between may have replaced the
    /// provider's own account of the failure.
    failure: Option<String>,
}

/// What made a compaction start.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Trigger {
    /// The request's context use was over the threshold.
    Threshold,
    /// The provider refused the request as too long for the model.
    Overflow,
}

impl Trigger {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Trigger::Threshold => "threshold",
            Trigger::Overflow => "overflow",
        }
    }
}

/// One automatic compaction, as the hosts show it.
pub(crate) struct Report {
    /// The request it came before.
    pub(crate) step: u32,
    pub(crate) trigger: Trigger,
    /// The threshold, or `None` for a model without one, which compacts
    /// only after an overflow.
    pub(crate) threshold: Option<u64>,
    /// The context use that crossed the threshold, or the refused
    /// request's.
    pub(crate) before: u64,
    /// The estimated context use after it, when it compacted.
    pub(crate) after: Option<u64>,
    /// How many items it replaced, or why it did not compact.
    pub(crate) result: Result<usize, Uncompacted>,
    pub(crate) used: Option<Spent>,
    pub(crate) elapsed: Duration,
    /// Why the session could not record it, which stops the turn.
    pub(crate) unrecorded: Option<String>,
}

/// What a host is told of an automatic compaction.
pub(crate) enum Progress<'a> {
    /// It starts before request `step`, at `tokens` of context use.
    Started {
        step: u32,
        tokens: u64,
        threshold: Option<u64>,
        trigger: Trigger,
    },
    Ended(&'a Report),
}

/// How a host hears of a turn's requests and their compactions.
pub(crate) struct Hooks<'h> {
    pub(crate) progress: &'h mut dyn FnMut(Progress<'_>),
    /// Told before each wait to send the turn's request again, and before
    /// it is sent once more after an overflow.
    pub(crate) retry: &'h mut dyn FnMut(&Retry),
    /// Told before each wait to send a summary request again.
    pub(crate) summary_retry: &'h mut dyn FnMut(&Retry),
}

impl<'t> Automatic<'t> {
    /// For a turn that continues `history` after its prompt's record
    /// `prompt`, and whose first request `measure` counts.
    pub(crate) fn new(
        threshold: Option<u64>,
        history: &'t History,
        runtime: &'t Runtime,
        measure: Measure,
        prompt: u64,
    ) -> Automatic<'t> {
        Automatic {
            threshold,
            history,
            runtime,
            measure,
            prompt,
            compacted: None,
            off: false,
            recovered: false,
            failure: None,
        }
    }

    /// Runs one step of the turn: compacts first when the request is over
    /// the threshold, sends it, and when the provider refuses it as too
    /// long before any reply, compacts and sends it once more. `session`
    /// reaches the writer, whose latest items are the request's. An
    /// interruption stops the turn, and so does a session that cannot
    /// record a compaction.
    pub(crate) fn step<'w>(
        &mut self,
        request: &Request<'_>,
        stream: &mut Stream<'_>,
        provider: &mut Provider,
        session: &dyn Fn() -> RefMut<'w, Writer>,
        hooks: &mut Hooks<'_>,
    ) -> Result<(), Stop> {
        self.check(request, stream, provider, session, hooks)?;
        let runtime = self.runtime;
        let sent = provider.step(runtime, &self.request(request), stream, hooks.retry);
        let Err(Stop::Provider) = sent else {
            return sent;
        };
        let Some(failure) = provider.too_long() else {
            return sent;
        };
        let why = provider.failure();
        if !self.overflowed(request, stream, provider, session, hooks)? {
            self.failure = why;
            return sent;
        }
        let status = match failure {
            axio_runtime::provider::Failure::Status { status, .. } => status,
            _ => 200,
        };
        (hooks.retry)(&Retry {
            reason: Reason::ContextLength,
            status: Some(status),
            sent: true,
            broken: false,
            attempt: 2,
            attempts: 2,
            delay: Duration::ZERO,
        });
        provider.step(runtime, &self.request(request), stream, hooks.retry)
    }

    /// Why an overflow the turn could not recover from ended it, when one
    /// did.
    pub(crate) fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// Compacts first when the request would carry more than the
    /// threshold.
    fn check<'w>(
        &mut self,
        request: &Request<'_>,
        stream: &Stream<'_>,
        provider: &mut Provider,
        session: &dyn Fn() -> RefMut<'w, Writer>,
        hooks: &mut Hooks<'_>,
    ) -> Result<(), Stop> {
        if let Some((conversation, synced)) = &mut self.compacted {
            sync(conversation, synced, request.items, session().turn_items());
        }
        let Some(threshold) = self.threshold.filter(|_| !self.off) else {
            return Ok(());
        };
        let tokens = self.measure.tokens(request.items);
        if tokens <= threshold {
            return Ok(());
        }
        self.compact_now(
            Trigger::Threshold,
            tokens,
            request,
            stream,
            provider,
            session,
            hooks,
        )
        .map(|_| ())
    }

    /// After the provider refused the request as too long: compacts, once
    /// in a turn, and says whether the request should go once more.
    fn overflowed<'w>(
        &mut self,
        request: &Request<'_>,
        stream: &Stream<'_>,
        provider: &mut Provider,
        session: &dyn Fn() -> RefMut<'w, Writer>,
        hooks: &mut Hooks<'_>,
    ) -> Result<bool, Stop> {
        if std::mem::replace(&mut self.recovered, true) {
            return Ok(false);
        }
        let tokens = self.measure.tokens(request.items);
        self.compact_now(
            Trigger::Overflow,
            tokens,
            request,
            stream,
            provider,
            session,
            hooks,
        )
    }

    /// Compacts the conversation, the turn's items included, and tells
    /// `hooks`. Returns whether it compacted.
    #[allow(clippy::too_many_arguments)]
    fn compact_now<'w>(
        &mut self,
        trigger: Trigger,
        tokens: u64,
        request: &Request<'_>,
        stream: &Stream<'_>,
        provider: &mut Provider,
        session: &dyn Fn() -> RefMut<'w, Writer>,
        hooks: &mut Hooks<'_>,
    ) -> Result<bool, Stop> {
        let earlier = self.compacted.take();
        let again = earlier.is_some();
        let (mut conversation, mut synced) = earlier.unwrap_or_else(|| {
            let mut conversation = self.history.clone();
            conversation.push(self.prompt, Entry::Prompt(request.prompt.to_owned()));
            (conversation, 0)
        });
        sync(
            &mut conversation,
            &mut synced,
            request.items,
            session().turn_items(),
        );
        if plan(&conversation, self.threshold).is_none() {
            if again {
                self.compacted = Some((conversation, synced));
            }
            return Ok(false);
        }
        (hooks.progress)(Progress::Started {
            step: request.step,
            tokens,
            threshold: self.threshold,
            trigger,
        });
        // The summary request stops when the turn does.
        let (summary, cancel) = axio_core::turn();
        let registration = stream.stop_token().register(move || cancel.request())?;
        let compaction = compact(
            &conversation,
            "",
            self.threshold,
            summary,
            provider,
            self.runtime,
            session,
            hooks.summary_retry,
        );
        drop(registration);
        let mut report = Report {
            step: request.step,
            trigger,
            threshold: self.threshold,
            before: tokens,
            after: None,
            result: Ok(0),
            used: compaction.used,
            elapsed: compaction.elapsed,
            unrecorded: compaction.unrecorded,
        };
        self.off = true;
        let compacted = match compaction.result {
            Ok(done) => {
                let measure = Measure::estimated(
                    request.instructions,
                    request.tools,
                    done.history.entries(),
                    "",
                    request.items.len(),
                );
                let after = measure.tokens(request.items);
                self.measure = measure;
                self.off = self.threshold.is_some_and(|threshold| after > threshold);
                self.compacted = Some((done.history, synced));
                report.after = Some(after);
                report.result = Ok(done.dropped);
                true
            }
            Err(why) => {
                // A compaction earlier in the turn still stands.
                if again {
                    self.compacted = Some((conversation, synced));
                }
                report.result = Err(why);
                false
            }
        };
        (hooks.progress)(Progress::Ended(&report));
        if report.unrecorded.is_some() {
            return Err(Stop::Output);
        }
        match compaction.outcome {
            Err(Stop::Cancelled) => Err(Stop::Cancelled),
            _ => Ok(compacted),
        }
    }

    /// The request to send: as Core made it, or from the conversation as
    /// compacted during the turn.
    fn request<'s>(&'s self, request: &Request<'s>) -> Request<'s> {
        match &self.compacted {
            Some((conversation, _)) => request.compacted(conversation.entries()),
            None => *request,
        }
    }

    /// Takes account of the reply to a request that carried the turn's
    /// `items`.
    pub(crate) fn replied(&mut self, items: &[Item], spent: Option<&Spent>) {
        let reported = spent
            .and_then(|spent| spent.usage)
            .map(|usage| usage.input.saturating_add(usage.output));
        self.measure.replied(items, reported);
    }

    /// The context use of a request that would carry the turn's `items`.
    pub(crate) fn tokens(&self, items: &[Item]) -> u64 {
        self.measure.tokens(items)
    }

    /// The context use of a request that would carry the turn's `items`,
    /// against `window`: the latest reply's count, or an estimate.
    pub(crate) fn context(&self, items: &[Item], window: Option<u64>) -> Context {
        Context {
            tokens: self.measure.tokens(items),
            window,
            estimated: !self.measure.reported(items),
        }
    }

    /// The conversation as compacted during the turn, and how many of the
    /// turn's items it has, or `None` when the turn did not compact.
    pub(crate) fn into_compacted(self) -> Option<(History, usize)> {
        self.compacted
    }
}

/// Appends the turn's items that `conversation` does not have yet, each
/// marked with its record's sequence number.
fn sync(conversation: &mut History, synced: &mut usize, items: &[Item], marks: &[u64]) {
    for (item, mark) in items.iter().zip(marks).skip(*synced) {
        conversation.push(*mark, Entry::Item(item.clone()));
        *synced += 1;
    }
}

impl Report {
    /// Whether the context stays over the threshold, so the turn compacts
    /// automatically no more.
    pub(crate) fn over(&self) -> bool {
        self.threshold
            .is_some_and(|threshold| self.after.is_none_or(|after| after > threshold))
    }

    /// The row's title, the text below it and whether it failed, as the
    /// interactive session shows it and `axio ask` writes it.
    pub(crate) fn row(&self) -> (String, String, bool) {
        let over = match self.threshold.filter(|_| self.over()) {
            Some(threshold) => format!(
                "The conversation is still over the threshold of {} tokens, so Axio will not \
                 compact it automatically again in this turn.",
                grouped(threshold)
            ),
            None => String::new(),
        };
        let stops = "The request is too long for the model, so the turn stops.";
        let unhelped = match self.trigger {
            Trigger::Threshold => over.clone(),
            Trigger::Overflow => stops.to_owned(),
        };
        let failed = "Did not compact the conversation".to_owned();
        if self.unrecorded.is_some() {
            return (failed, String::new(), true);
        }
        match &self.result {
            Ok(dropped) => {
                let after = self.after.unwrap_or(self.before);
                let title = done(
                    *dropped,
                    true,
                    (self.before, after),
                    self.elapsed,
                    self.used.as_ref(),
                );
                (title, over, false)
            }
            Err(Uncompacted::Nothing) => (
                "Not compacted: nothing older than the recent work could go.".into(),
                unhelped,
                false,
            ),
            Err(Uncompacted::Larger) => (
                "Not compacted: the summary would not be smaller than what it replaces.".into(),
                unhelped,
                false,
            ),
            Err(Uncompacted::Failed(reason)) => {
                let next = match self.trigger {
                    Trigger::Threshold => {
                        "The request goes ahead without compacting, and Axio will not compact \
                         automatically again in this turn."
                    }
                    Trigger::Overflow => stops,
                };
                (failed, format!("{reason} {next}"), true)
            }
            Err(Uncompacted::Stopped) => (failed, String::new(), true),
        }
    }
}

/// How much of the model's context window a request carries: the latest
/// reply's reported input and output, or an estimate, marked as one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Context {
    pub(crate) tokens: u64,
    /// The model's context window, or `None` when it is unknown.
    pub(crate) window: Option<u64>,
    pub(crate) estimated: bool,
}

impl Context {
    /// The whole percentage of the window used, rounded down, or `None`
    /// for an unknown window.
    pub(crate) fn percent(&self) -> Option<u64> {
        let window = self.window.filter(|window| *window > 0)?;
        Some((u128::from(self.tokens) * 100 / u128::from(window)) as u64)
    }

    /// As the usage line shows it, such as `context 529 of 2,000 tokens
    /// (26%)`, with `~` and `estimated` for an estimate.
    pub(crate) fn shown(&self) -> String {
        format!("context {}", self.amount())
    }

    /// The count and share of the window, saying what is unknown, such as
    /// `529 tokens (window unknown)`.
    pub(crate) fn amount(&self) -> String {
        let tokens = grouped(self.tokens);
        match (self.window, self.percent(), self.estimated) {
            (Some(window), Some(percent), false) => {
                format!("{tokens} of {} tokens ({percent}%)", grouped(window))
            }
            (Some(window), Some(percent), true) => format!(
                "~{tokens} of {} tokens ({percent}%, estimated)",
                grouped(window)
            ),
            (_, _, false) => format!("{tokens} tokens (window unknown)"),
            (_, _, true) => format!("~{tokens} tokens (estimated, window unknown)"),
        }
    }

    /// Only what is known, such as `context ~529 tokens`: `~` marks an
    /// estimate, and an unknown window is left out.
    pub(crate) fn brief(&self) -> String {
        let about = if self.estimated { "~" } else { "" };
        let tokens = grouped(self.tokens);
        match (self.window, self.percent()) {
            (Some(window), Some(percent)) => format!(
                "context {about}{tokens} of {} tokens ({percent}%)",
                grouped(window)
            ),
            _ => format!("context {about}{tokens} tokens"),
        }
    }
}
