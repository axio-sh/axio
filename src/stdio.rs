use axio_core::StopToken;
use std::io::{self, Read};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as native;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as native;

const DIAGNOSTIC_LIMIT: Duration = Duration::from_millis(100);

struct Operation {
    target: native::Target,
    active: Mutex<bool>,
    done: Condvar,
}

impl Operation {
    fn wake(&self) {
        #[cfg(test)]
        if crate::interrupt::simulate_missed_wake() {
            return;
        }
        self.target.interrupt();
    }

    fn interrupt(&self) {
        let mut active = self.active.lock().unwrap();
        // A request can land between admission and syscall entry. Retry only
        // after cancellation, serialized with disarm, until this call returns.
        while *active {
            self.wake();
            active = self
                .done
                .wait_timeout(active, Duration::from_millis(1))
                .unwrap()
                .0;
        }
    }
}

struct Disarm<'a>(&'a Operation);

impl Drop for Disarm<'_> {
    fn drop(&mut self) {
        *self.0.active.lock().unwrap() = false;
        self.0.done.notify_all();
    }
}

fn operation<T>(call: impl FnOnce(&Arc<Operation>) -> io::Result<T>) -> io::Result<T> {
    let (target, _guard) = native::Target::current()?;
    let op = Arc::new(Operation {
        target,
        active: Mutex::new(true),
        done: Condvar::new(),
    });
    let _disarm = Disarm(&op);
    call(&op)
}

/// The error a transfer returns when the turn has already stopped, so
/// nothing was admitted.
#[derive(Debug)]
pub(crate) struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("turn stopped")
    }
}

impl std::error::Error for Stopped {}

pub(crate) fn stopped(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|inner| inner.is::<Stopped>())
}

fn transfer(token: &StopToken, call: impl FnOnce() -> io::Result<usize>) -> io::Result<usize> {
    operation(|op| {
        let wake = op.clone();
        let _registration = token
            .register(move || wake.interrupt())
            .map_err(|_| io::Error::other(Stopped))?;
        call()
    })
}

struct Input<'a> {
    token: &'a StopToken,
    #[cfg(windows)]
    console: windows::Reader,
    #[cfg(test)]
    received: usize,
}

pub(crate) fn input(token: &StopToken) -> impl io::BufRead + '_ {
    io::BufReader::new(Input {
        token,
        #[cfg(windows)]
        console: windows::Reader::default(),
        #[cfg(test)]
        received: 0,
    })
}

impl Read for Input<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        transfer(self.token, || {
            #[cfg(test)]
            crate::interrupt::enter(crate::interrupt::Phase::Input(self.received));
            #[cfg(windows)]
            let count = self.console.read(bytes)?;
            #[cfg(unix)]
            let count = native::read(bytes)?;
            #[cfg(test)]
            {
                self.received += count;
            }
            Ok(count)
        })
    }
}

enum Destination<'a> {
    Output(&'a StopToken),
    Diagnostic(Instant),
    /// Standard output after the turn, bounded like a diagnostic.
    Final(Instant),
}

impl Destination<'_> {
    fn admit(&self, call: impl FnOnce() -> io::Result<usize>) -> io::Result<usize> {
        match self {
            Self::Output(token) => transfer(token, || {
                #[cfg(test)]
                crate::interrupt::enter(crate::interrupt::Phase::Output);
                call()
            }),
            Self::Diagnostic(deadline) | Self::Final(deadline) if Instant::now() < *deadline => {
                call()
            }
            Self::Diagnostic(_) | Self::Final(_) => Err(io::ErrorKind::TimedOut.into()),
        }
    }

    #[cfg(unix)]
    fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        self.admit(|| native::write(matches!(self, Self::Diagnostic(_)), bytes))
    }
}

// A console error can follow an accepted UTF-16 prefix. Only expose the
// fragment's outcome. Native transfers are unbuffered, so this includes flush.
// Only the interruption fixtures write whole fragments this way.
#[cfg(test)]
pub(crate) fn output(token: &StopToken, text: &str) -> io::Result<()> {
    output_counted(token, text.as_bytes()).map_err(|(error, _)| error)
}

/// Like [`output`], but a failure also says how many leading bytes were
/// accepted, so a caller can finish the fragment later instead of
/// repeating it.
pub(crate) fn output_counted(token: &StopToken, bytes: &[u8]) -> Result<(), (io::Error, usize)> {
    let output = Destination::Output(token);
    let mut accepted = 0;
    send_all(bytes, |pending| {
        let n = output.write(pending)?;
        accepted += n;
        Ok(n)
    })
    .map_err(|error| (error, accepted))
}

pub(super) fn send_all<T>(
    mut pending: &[T],
    mut send: impl FnMut(&[T]) -> io::Result<usize>,
) -> io::Result<()> {
    while !pending.is_empty() {
        match send(pending) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => pending = pending.get(n..).ok_or(io::ErrorKind::InvalidData)?,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Writes one line to stderr. A diagnostic can quote a model's call or
/// command, so it loses escape sequences and controls whether or not
/// stderr is a terminal: it is a message for people, and a log that keeps
/// one would replay it when shown.
pub(crate) fn diagnostic(message: &str) {
    let mut line = axio_term::sanitize(message);
    line.push('\n');
    let _ = bounded(Destination::Diagnostic, &line, DIAGNOSTIC_LIMIT);
}

/// Writes to standard output after the turn has ended, when the turn's
/// stop token admits nothing more, within `limit`.
pub(crate) fn finish(bytes: &[u8], limit: Duration) -> io::Result<()> {
    bounded(Destination::Final, bytes, limit)
}

fn bounded(
    destination: fn(Instant) -> Destination<'static>,
    line: &(impl AsRef<[u8]> + ?Sized),
    limit: Duration,
) -> io::Result<()> {
    // The turn may already be terminal. Bound reporting independently of
    // Ctrl+C, including failure to register the handler in the first place.
    let deadline = Instant::now() + limit;
    let line = line.as_ref();
    thread::scope(|scope| {
        operation(|op| {
            let timer = op.clone();
            thread::Builder::new().spawn_scoped(scope, move || {
                let active = timer.active.lock().unwrap();
                let remaining = deadline.saturating_duration_since(Instant::now());
                let (active, _) = timer
                    .done
                    .wait_timeout_while(active, remaining, |active| *active)
                    .unwrap();
                if *active {
                    drop(active);
                    timer.interrupt();
                }
            })?;
            let output = destination(deadline);
            #[cfg(test)]
            if matches!(output, Destination::Diagnostic(_)) {
                crate::interrupt::enter(crate::interrupt::Phase::Error);
            }
            send_all(line, |bytes| output.write(bytes))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_retry_keeps_the_unwritten_suffix() {
        let mut calls = 0;
        send_all(b"abc", |bytes| {
            calls += 1;
            match calls {
                1 => Ok(1),
                2 => {
                    assert_eq!(bytes, b"bc");
                    Err(io::ErrorKind::Interrupted.into())
                }
                3 => {
                    assert_eq!(bytes, b"bc");
                    Ok(2)
                }
                _ => panic!("retried a complete fragment"),
            }
        })
        .unwrap();
        assert_eq!(calls, 3);
    }

    #[test]
    fn delayed_wake_cannot_target_the_next_operation() {
        let old = operation(|op| Ok(op.clone())).unwrap();
        operation(|current| {
            assert!(!*old.active.lock().unwrap());
            thread::scope(|scope| {
                scope.spawn(|| old.interrupt()).join().unwrap();
            });
            assert!(*current.active.lock().unwrap());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn partial_progress_is_kept_without_admitting_a_second_write() {
        let (turn, cancel) = axio_core::turn();
        let token = turn.stop_token();
        let mut accepted = Vec::new();
        let result = turn.run(
            "input",
            |_, stream| stream.text("abc"),
            |text| {
                let n = transfer(&token, || {
                    accepted.push(text.as_bytes()[0]);
                    Ok(1)
                })?;
                cancel.request();
                transfer(&token, || {
                    accepted.extend_from_slice(&text.as_bytes()[n..]);
                    Ok(text.len() - n)
                })?;
                Ok(())
            },
        );
        assert_eq!(result, Err(axio_core::Stop::Cancelled));
        assert_eq!(accepted, b"a");
    }
}
