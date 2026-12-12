use std::io;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::Instant;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    Cancelled,
    Provider,
    Output,
}

#[derive(Default)]
struct State {
    outcome: Mutex<Option<Result<(), Stop>>>,
    changed: Condvar,
}

impl State {
    fn check(&self) -> Result<(), Stop> {
        self.outcome.lock().unwrap().unwrap_or(Ok(()))
    }

    fn finish(&self, result: Result<(), Stop>) -> Result<(), Stop> {
        let mut outcome = self.outcome.lock().unwrap();
        if let Some(first) = *outcome {
            return first;
        }
        *outcome = Some(result);
        self.changed.notify_all();
        result
    }
}

pub struct Turn(Arc<State>);

#[derive(Clone)]
pub struct Cancel(Weak<State>);

pub fn turn() -> (Turn, Cancel) {
    let state = Arc::new(State::default());
    let cancel = Cancel(Arc::downgrade(&state));
    (Turn(state), cancel)
}

impl Cancel {
    /// Requests cancellation without waiting for an in-flight write to return.
    pub fn request(&self) {
        if let Some(state) = self.0.upgrade() {
            let _ = state.finish(Err(Stop::Cancelled));
        }
    }
}

impl Turn {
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
            if let Some(result) = *outcome {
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
