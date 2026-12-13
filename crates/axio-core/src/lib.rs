use std::io;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::Instant;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    Cancelled,
    Input,
    Provider,
    Output,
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
}

impl State {
    fn check(&self) -> Result<(), Stop> {
        self.outcome.lock().unwrap().result.unwrap_or(Ok(()))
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
    pub fn stop_token(&self) -> StopToken {
        StopToken(Arc::downgrade(&self.0))
    }

    /// Reject input before provider entry, preserving any earlier interruption.
    pub fn reject(self) -> Stop {
        self.0.finish(Err(Stop::Input)).unwrap_err()
    }

    /// Runs the provider and sink on this thread. The first terminal result wins.
    pub fn run(
        self,
        prompt: &str,
        provider: impl FnOnce(&str, &mut Stream<'_>) -> Result<(), Stop>,
        mut emit: impl FnMut(&str) -> io::Result<()>,
    ) -> Result<(), Stop> {
        self.0.check()?;
        let mut stream = Stream {
            state: &self.0,
            emit: &mut emit,
        };
        let result = provider(prompt, &mut stream);
        self.0.finish(result)
    }
}

pub struct Stream<'a> {
    state: &'a State,
    emit: &'a mut dyn FnMut(&str) -> io::Result<()>,
}

impl Stream<'_> {
    /// Observe a stop between input chunks without emitting text or replacing a wake.
    pub fn check(&self) -> Result<(), Stop> {
        self.state.check()
    }

    /// Waits for the sink to consume this entire chunk before returning.
    pub fn text(&mut self, text: &str) -> Result<(), Stop> {
        self.state.check()?;
        if (self.emit)(text).is_err() {
            return self.state.finish(Err(Stop::Output));
        }
        self.state.check()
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
