use axio_core::StopToken;
use std::io::{self, Read, Write};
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

fn transfer(token: &StopToken, call: impl FnOnce() -> io::Result<usize>) -> io::Result<usize> {
    operation(|op| {
        let wake = op.clone();
        let _registration = token
            .register(move || wake.interrupt())
            .map_err(|_| io::Error::other("turn stopped"))?;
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

pub(crate) struct Output<'a>(pub &'a StopToken);

enum Destination<'a> {
    Output(&'a StopToken),
    Diagnostic(Instant),
}

impl Destination<'_> {
    fn admit(&self, call: impl FnOnce() -> io::Result<usize>) -> io::Result<usize> {
        match self {
            Self::Output(token) => transfer(token, || {
                #[cfg(test)]
                crate::interrupt::enter(crate::interrupt::Phase::Output);
                call()
            }),
            Self::Diagnostic(deadline) if Instant::now() < *deadline => call(),
            Self::Diagnostic(_) => Err(io::ErrorKind::TimedOut.into()),
        }
    }

    #[cfg(unix)]
    fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        self.admit(|| native::write(matches!(self, Self::Diagnostic(_)), bytes))
    }
}

impl Write for Output<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Destination::Output(self.0).write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(()) // Every successful write has already reached the OS.
    }
}

pub(crate) fn diagnostic(message: &str) {
    // The turn may already be terminal. Bound reporting independently of
    // Ctrl+C, including failure to register the handler in the first place.
    let deadline = Instant::now() + DIAGNOSTIC_LIMIT;
    let line = format!("{message}\n");
    thread::scope(|scope| {
        let _ = operation(|op| {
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
            #[cfg(test)]
            crate::interrupt::enter(crate::interrupt::Phase::Error);
            let mut bytes = line.as_bytes();
            while !bytes.is_empty() {
                match Destination::Diagnostic(deadline).write(bytes) {
                    Ok(0) => break,
                    Ok(n) => bytes = &bytes[n..],
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
