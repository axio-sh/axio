use std::io;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::Instant;

mod context;
mod item;
pub mod permission;
pub mod script;
mod step;
pub mod summary;
mod tool;

pub use context::{Entry, History, Measure, Prompt};
pub use item::{Event, Item, ItemId, Kind, Reason, Status};
pub use step::{Batch, Call, Ended, Request, STEP_LIMIT};
pub use tool::{Effect, Tool};

/// Why a turn ended early. The first stop recorded wins.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    Cancelled,
    Input,
    Provider,
    Output,
    /// The turn sent as many requests as its step limit allows and the
    /// last reply still called tools.
    StepLimit,
    /// The host's tool executor failed, or returned without answering
    /// every call in its batch.
    Tool,
}

type Wake = dyn Fn() + Send + Sync;

#[derive(Default)]
struct Progress {
    result: Option<Result<(), Stop>>,
    wake: Option<Weak<Wake>>,
}

#[derive(Default)]
struct State {
    outcome: Mutex<Progress>,
    changed: Condvar,
    steering: Steering,
}

impl State {
    fn check(&self) -> Result<(), Stop> {
        self.outcome.lock().unwrap().result.unwrap_or(Ok(()))
    }

    /// Records a failure unless an earlier result won, returning the winner.
    fn fail(&self, stop: Stop) -> Stop {
        self.finish(Err(stop)).err().unwrap_or(stop)
    }

    fn finish(&self, result: Result<(), Stop>) -> Result<(), Stop> {
        let mut outcome = self.outcome.lock().unwrap();
        if let Some(first) = outcome.result {
            return first;
        }
        outcome.result = Some(result);
        let wake = outcome.wake.take();
        self.changed.notify_all();
        drop(outcome);
        if result == Err(Stop::Cancelled)
            && let Some(wake) = wake.and_then(|target| target.upgrade())
        {
            wake();
        }
        result
    }
}

pub struct Turn(Arc<State>);

/// A turn-local inbox. The host keeps drafts until their item starts,
/// so a turn that finishes without another request loses no user input.
#[derive(Clone, Default)]
pub struct Steering {
    pending: Arc<Mutex<std::collections::VecDeque<(u64, String)>>>,
}

impl Steering {
    /// The host assigns a unique id to each draft in this turn.
    pub fn push(&self, id: u64, text: String) {
        self.pending.lock().unwrap().push_back((id, text));
    }

    /// Returns false if the turn has already claimed this draft.
    pub fn withdraw(&self, id: u64) -> bool {
        let mut pending = self.pending.lock().unwrap();
        let Some(index) = pending.iter().position(|(key, _)| *key == id) else {
            return false;
        };
        pending.remove(index);
        true
    }
}

#[derive(Clone)]
pub struct Cancel(Weak<State>);

pub struct StopToken(Weak<State>);

/// Dropping this guard invalidates only its own weak registration. A wake
/// already in flight must be fenced by the owner of the blocking operation.
#[must_use]
pub struct Registration {
    _wake: Arc<Wake>,
}

impl StopToken {
    /// Replace the active wake, or reject admission if the turn has stopped.
    pub fn register(&self, wake: impl Fn() + Send + Sync + 'static) -> Result<Registration, Stop> {
        let state = self.0.upgrade().ok_or(Stop::Cancelled)?;
        let wake: Arc<Wake> = Arc::new(wake);
        let mut outcome = state.outcome.lock().unwrap();
        if let Some(result) = outcome.result {
            return Err(result.err().unwrap_or(Stop::Cancelled));
        }
        outcome.wake = Some(Arc::downgrade(&wake));
        Ok(Registration { _wake: wake })
    }
}

pub fn turn() -> (Turn, Cancel) {
    let state = Arc::new(State::default());
    let cancel = Cancel(Arc::downgrade(&state));
    (Turn(state), cancel)
}

impl Cancel {
    /// Record cancellation, then invoke any active wake outside the turn mutex.
    pub fn request(&self) {
        if let Some(state) = self.0.upgrade() {
            let _ = state.finish(Err(Stop::Cancelled));
        }
    }
}

impl Turn {
    pub fn steering(&self) -> Steering {
        self.0.steering.clone()
    }

    pub fn stop_token(&self) -> StopToken {
        StopToken(Arc::downgrade(&self.0))
    }

    /// Reject input before provider entry, preserving any earlier interruption.
    pub fn reject(self) -> Stop {
        self.0.finish(Err(Stop::Input)).unwrap_err()
    }

    /// Runs the provider and text sink on this thread. The sink receives
    /// only assistant message deltas. The first terminal result wins.
    pub fn run(
        self,
        prompt: &str,
        provider: impl FnOnce(&str, &mut Stream<'_>) -> Result<(), Stop>,
        mut emit: impl FnMut(&str) -> io::Result<()>,
    ) -> Result<(), Stop> {
        self.run_events(prompt, provider, |event| match event {
            Event::ItemDelta {
                kind: Kind::Message,
                delta,
                ..
            } => emit(delta),
            _ => Ok(()),
        })
    }

    /// Runs the provider on this thread and reports every event to the sink.
    /// The first terminal result wins. A turn stopped before it starts
    /// reports no events. Otherwise, once the outcome is recorded, each item
    /// still open is completed with that stop and `TurnEnded` follows. These
    /// last events are offered once, even after a sink failure, and their
    /// errors are ignored because the outcome is already decided.
    pub fn run_events(
        self,
        prompt: &str,
        provider: impl FnOnce(&str, &mut Stream<'_>) -> Result<(), Stop>,
        mut emit: impl FnMut(Event<'_>) -> io::Result<()>,
    ) -> Result<(), Stop> {
        self.0.check()?;
        let mut stream = Stream::new(&self.0, &mut emit, 1, false);
        let mut result = stream.offer(Event::TurnStarted);
        if result.is_ok() {
            result = provider(prompt, &mut stream);
        }
        // Success requires every open item to be delivered as completed.
        while result.is_ok()
            && let Some(&(id, _)) = stream.open.first()
        {
            result = stream.complete(id);
        }
        let outcome = self.0.finish(result);
        for (id, item) in std::mem::take(&mut stream.open) {
            let stop = outcome.err();
            let _ = (stream.emit)(Event::ItemCompleted {
                id,
                item: &item,
                stop,
            });
        }
        let _ = (stream.emit)(Event::TurnEnded { outcome });
        outcome
    }
}

/// The provider's handle to its turn. Items must be started before their
/// deltas and completed at most once; misuse fails the turn as a provider
/// error. The provider bounds each item's size, because Core keeps the
/// content of open items to report it on completion.
pub struct Stream<'a> {
    state: &'a Arc<State>,
    emit: &'a mut dyn FnMut(Event<'_>) -> io::Result<()>,
    open: Vec<(ItemId, Item)>,
    /// Completed items, kept only for the transcript of a turn with tools,
    /// so a plain turn holds nothing once an item completes.
    done: Option<Vec<(ItemId, Item)>>,
    next: u32,
    /// The first id of the reply in progress: ids from here to `next`
    /// belong to it.
    first: u32,
    message: Option<ItemId>,
}

impl<'a> Stream<'a> {
    fn new(
        state: &'a Arc<State>,
        emit: &'a mut dyn FnMut(Event<'_>) -> io::Result<()>,
        next: u32,
        keep: bool,
    ) -> Self {
        Stream {
            state,
            emit,
            open: Vec::new(),
            done: keep.then(Vec::new),
            next,
            first: next,
            message: None,
        }
    }

    /// Observe a stop between input chunks without emitting text or replacing a wake.
    pub fn check(&self) -> Result<(), Stop> {
        self.state.check()
    }

    /// Lets a provider that blocks on I/O register a wake for cancellation.
    /// The sink may register its own wake while it writes, which replaces
    /// the provider's, so register again before each blocking call.
    pub fn stop_token(&self) -> StopToken {
        StopToken(Arc::downgrade(self.state))
    }

    /// Offers one event and records an output failure if the sink rejects it.
    fn offer(&mut self, event: Event<'_>) -> Result<(), Stop> {
        if (self.emit)(event).is_err() {
            return Err(self.state.fail(Stop::Output));
        }
        self.state.check()
    }

    fn open_index(&self, id: ItemId) -> Result<usize, Stop> {
        self.open
            .iter()
            .position(|(open, _)| *open == id)
            .ok_or_else(|| self.state.fail(Stop::Provider))
    }

    /// Starts an item. Its current content, usually empty, is reported as
    /// the starting state.
    pub fn start(&mut self, item: Item) -> Result<ItemId, Stop> {
        self.state.check()?;
        if matches!(item, Item::Steer { .. }) {
            return Err(self.state.fail(Stop::Provider));
        }
        let id = ItemId(self.next);
        self.next = self
            .next
            .checked_add(1)
            .ok_or_else(|| self.state.fail(Stop::Provider))?;
        self.open.push((id, item));
        let (_, item) = self.open.last().unwrap();
        if (self.emit)(Event::ItemStarted { id, item }).is_err() {
            return Err(self.state.fail(Stop::Output));
        }
        self.state.check().map(|()| id)
    }

    /// Waits for the sink to consume this entire delta before returning.
    pub fn delta(&mut self, id: ItemId, delta: &str) -> Result<(), Stop> {
        self.state.check()?;
        let index = self.open_index(id)?;
        let kind = self.open[index].1.kind();
        if (self.emit)(Event::ItemDelta { id, kind, delta }).is_err() {
            return Err(self.state.fail(Stop::Output));
        }
        // Keep accepted text even if a stop arrived while it was written.
        self.open[index].1.content_mut().push_str(delta);
        self.state.check()
    }

    /// Reports the item's final content. Later use of its id is misuse.
    pub fn complete(&mut self, id: ItemId) -> Result<(), Stop> {
        self.state.check()?;
        let index = self.open_index(id)?;
        let (id, item) = self.open.remove(index);
        if self.message == Some(id) {
            self.message = None;
        }
        let result = self.offer(Event::ItemCompleted {
            id,
            item: &item,
            stop: None,
        });
        if let Some(done) = &mut self.done {
            done.push((id, item));
        }
        result
    }

    /// Appends to the open assistant message, starting one if none is open.
    /// Waits for the sink to consume this entire chunk before returning.
    pub fn text(&mut self, text: &str) -> Result<(), Stop> {
        let id = match self.message {
            Some(id) => id,
            None => {
                let id = self.start(Item::message())?;
                *self.message.insert(id)
            }
        };
        self.delta(id, text)
    }

    /// Abandons the reply in progress, so the provider can send its
    /// request again: every item it started, open or completed, is
    /// dropped, and the sink gets one [`Event::ReplyDiscarded`] naming
    /// them. Nothing is reported when it started none. Only a reply that
    /// has not ended can be discarded; tools run after it ends.
    pub fn discard(&mut self) -> Result<(), Stop> {
        self.state.check()?;
        let ids: Vec<ItemId> = (self.first..self.next).map(ItemId).collect();
        self.first = self.next;
        self.open.clear();
        if let Some(done) = &mut self.done {
            done.clear();
        }
        self.message = None;
        if ids.is_empty() {
            return Ok(());
        }
        self.offer(Event::ReplyDiscarded { ids: &ids })
    }

    /// Waits for a deadline or a terminal result. None sets no deadline.
    pub fn wait_until(&self, deadline: Option<Instant>) -> Result<(), Stop> {
        let state = self.state;
        let mut outcome = state.outcome.lock().unwrap();
        loop {
            if let Some(result) = outcome.result {
                return result;
            }
            outcome = if let Some(deadline) = deadline {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Ok(());
                }
                state.changed.wait_timeout(outcome, remaining).unwrap().0
            } else {
                state.changed.wait(outcome).unwrap()
            };
        }
    }
}

#[cfg(test)]
mod tests;
