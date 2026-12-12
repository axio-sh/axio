use super::{Cancel, Stop, turn};
use std::io;
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

const WATCHDOG: Duration = Duration::from_secs(5);

#[test]
fn pre_cancelled_turn_never_calls_the_provider() {
    let (turn, cancel) = turn();
    cancel.request();
    let result = turn.run("sample", |_, _| unreachable!(), |_| unreachable!());
    assert_eq!(result, Err(Stop::Cancelled));
}

#[test]
fn cancellation_before_wait_is_sticky_and_beats_either_provider_result() {
    for outcome in [Ok(()), Err(Stop::Provider)] {
        let (turn, cancel) = turn();
        let result = turn.run(
            "sample",
            |_, stream| {
                let second = cancel.clone();
                cancel.request();
                second.request();
                let deadline = Instant::now() + WATCHDOG;
                assert_eq!(stream.wait_until(Some(deadline)), Err(Stop::Cancelled));
                assert_eq!(stream.text("late"), Err(Stop::Cancelled));
                outcome
            },
            |_| unreachable!(),
        );
        assert_eq!(result, Err(Stop::Cancelled));
    }
}

#[test]
fn late_cancellation_cannot_replace_a_completed_result() {
    for outcome in [Ok(()), Err(Stop::Provider)] {
        let (turn, cancel) = turn();
        // A concurrent requester can retain the state just before completion.
        let state = cancel.0.upgrade().unwrap();
        let result = turn.run("sample", |_, _| outcome, |_| unreachable!());
        cancel.request();
        assert_eq!(result, outcome);
        assert_eq!(state.outcome.lock().unwrap().result, Some(outcome));
    }
}

#[test]
fn output_failure_survives_provider_retries_and_cancellation() {
    let (turn, cancel) = turn();
    let mut calls = 0;
    let result = turn.run(
        "sample",
        |_, stream| {
            assert_eq!(stream.text("first"), Err(Stop::Output));
            cancel.request();
            assert_eq!(stream.text("late"), Err(Stop::Output));
            Ok(())
        },
        |_| {
            calls += 1;
            Err(io::ErrorKind::BrokenPipe.into())
        },
    );
    assert_eq!(result, Err(Stop::Output));
    assert_eq!(calls, 1);
    assert!(cancel.0.upgrade().is_none());
}

#[test]
fn old_handles_release_their_state_and_cannot_affect_the_next_turn() {
    let mut handles = Vec::<Cancel>::new();
    for _ in 0..16 {
        let (turn, cancel) = turn();
        for old in &handles {
            old.request();
        }
        let mut output = String::new();
        let result = turn.run(
            "sample",
            |prompt, stream| {
                stream.text(prompt)?;
                stream.text("!")
            },
            |text| {
                output.push_str(text);
                Ok(())
            },
        );
        assert_eq!(result, Ok(()));
        assert_eq!(output, "sample!");
        assert!(cancel.0.upgrade().is_none());
        handles.push(cancel);
    }
}

#[test]
fn a_deadline_resumes_the_provider() {
    let (turn, _cancel) = turn();
    let result = turn.run(
        "sample",
        |_, stream| {
            let deadline = Instant::now() + Duration::from_millis(1);
            stream.wait_until(Some(deadline))?;
            assert!(Instant::now() >= deadline);
            Ok(())
        },
        |_| unreachable!(),
    );
    assert_eq!(result, Ok(()));
}

#[test]
fn cancellation_interrupts_a_provider_wait() {
    let (turn, cancel) = turn();
    let (entered, ready) = mpsc::channel();
    thread::scope(|scope| {
        let worker = scope.spawn(move || {
            turn.run(
                "sample",
                |_, stream| {
                    let deadline = Instant::now() + WATCHDOG;
                    entered.send(()).unwrap();
                    let result = stream.wait_until(Some(deadline));
                    assert!(Instant::now() < deadline);
                    assert_eq!(result, Err(Stop::Cancelled));
                    result
                },
                |_| unreachable!(),
            )
        });
        ready.recv_timeout(WATCHDOG).unwrap();
        cancel.request();
        assert_eq!(worker.join().unwrap(), Err(Stop::Cancelled));
    });
}

#[test]
fn blocked_output_holds_up_the_provider_but_allows_cancellation() {
    let (turn, cancel) = turn();
    let (entered, blocked) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let (advanced, progress) = mpsc::channel();
    thread::scope(|scope| {
        let worker = scope.spawn(move || {
            turn.run(
                "sample",
                |_, stream| {
                    let result = stream.text("first");
                    advanced.send(()).unwrap();
                    assert_eq!(result, Err(Stop::Cancelled));
                    result
                },
                |_| {
                    entered.send(()).unwrap();
                    gate.recv_timeout(WATCHDOG).unwrap();
                    Ok(())
                },
            )
        });
        blocked.recv_timeout(WATCHDOG).unwrap();
        assert_eq!(progress.try_recv(), Err(TryRecvError::Empty));
        cancel.request();
        release.send(()).unwrap();
        assert_eq!(worker.join().unwrap(), Err(Stop::Cancelled));
        assert!(cancel.0.upgrade().is_none());
    });
}

#[test]
fn cancellation_wakes_an_already_parked_waiter() {
    let (turn, cancel) = turn();
    thread::scope(|scope| {
        // The requester cannot record cancellation until the wait releases this lock.
        let state = &turn.0;
        let outcome = state.outcome.lock().unwrap();
        scope.spawn(move || cancel.request());
        let start = Instant::now();
        let (outcome, _) = state
            .changed
            .wait_timeout_while(outcome, WATCHDOG, |value| value.result.is_none())
            .unwrap();
        // The predicate can become false even if only the watchdog woke us.
        assert!(start.elapsed() < WATCHDOG);
        assert_eq!(outcome.result, Some(Err(Stop::Cancelled)));
    });
}

#[test]
fn rejection_and_interruption_preserve_the_first_result() {
    for first in [Stop::Cancelled, Stop::Input] {
        let (turn, cancel) = turn();
        let state = cancel.0.upgrade().unwrap();
        if first == Stop::Cancelled {
            cancel.request();
        }
        assert_eq!(turn.reject(), first);
        cancel.request();
        assert_eq!(state.check(), Err(first));
    }
}

#[test]
fn only_the_live_registration_wakes_once_outside_the_mutex() {
    let (turn, cancel) = turn();
    let token = turn.stop_token();
    let stale = token.register(|| panic!("stale wake")).unwrap();
    let (send, recv) = mpsc::channel();
    let repeated = cancel.clone();
    let _active = token
        .register(move || {
            repeated.request();
            send.send(()).unwrap();
        })
        .unwrap();
    drop(stale);
    cancel.request();
    cancel.request();
    recv.recv_timeout(WATCHDOG).unwrap();
    assert_eq!(recv.try_recv(), Err(TryRecvError::Empty));
    assert!(token.register(|| unreachable!()).is_err());
    drop(turn);
    assert!(cancel.0.upgrade().is_none());
    assert!(token.register(|| unreachable!()).is_err());
}

#[test]
fn unwind_drops_the_registration_and_releases_its_resources() {
    let (turn, cancel) = turn();
    let token = turn.stop_token();
    let (send, recv) = mpsc::channel::<()>();
    let panic = std::panic::catch_unwind(move || {
        let _guard = token.register(move || send.send(()).unwrap()).unwrap();
        panic!("abort operation");
    });
    assert!(panic.is_err());
    cancel.request();
    assert_eq!(recv.try_recv(), Err(TryRecvError::Disconnected));
    assert_eq!(turn.reject(), Stop::Cancelled);
}

#[test]
fn simultaneous_completion_and_cancellation_agree_on_one_result() {
    for outcome in [Ok(()), Err(Stop::Provider)] {
        let (turn, cancel) = turn();
        let state = cancel.0.upgrade().unwrap();
        let barrier = std::sync::Barrier::new(2);
        let result = thread::scope(|scope| {
            scope.spawn(|| {
                barrier.wait();
                cancel.request();
                cancel.request();
            });
            turn.run(
                "sample",
                |_, _| {
                    barrier.wait();
                    outcome
                },
                |_| unreachable!(),
            )
        });
        assert!(result == outcome || result == Err(Stop::Cancelled));
        assert_eq!(state.outcome.lock().unwrap().result, Some(result));
    }
}
