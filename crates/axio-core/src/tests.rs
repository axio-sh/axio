use super::script::{self, Step};
use super::{Cancel, Event, Item, Stop, turn};
use std::io;
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

mod context;
mod permission;
mod steps;
mod tools;

pub(crate) const WATCHDOG: Duration = Duration::from_secs(5);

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
fn a_blocking_provider_registers_its_wake_through_the_stream() {
    let (turn, cancel) = turn();
    let (send, recv) = mpsc::channel();
    let result = turn.run(
        "sample",
        |_, stream| {
            let token = stream.stop_token();
            let _wake = token.register(move || send.send(()).unwrap())?;
            cancel.request();
            recv.recv_timeout(WATCHDOG).unwrap();
            assert!(token.register(|| unreachable!()).is_err());
            stream.check()
        },
        |_| unreachable!(),
    );
    assert_eq!(result, Err(Stop::Cancelled));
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

pub(crate) fn describe(event: Event<'_>) -> String {
    match event {
        Event::TurnStarted => "turn started".into(),
        Event::StepStarted { step } => format!("step {step}"),
        Event::ItemStarted { id, item } => format!("{} started {item:?}", id.get()),
        Event::ItemDelta { id, kind, delta } => format!("{} {kind:?} {delta:?}", id.get()),
        Event::ItemCompleted { id, item, stop } => {
            format!("{} completed {item:?} {stop:?}", id.get())
        }
        Event::ReplyDiscarded { ids } => {
            let ids: Vec<u32> = ids.iter().map(|id| id.get()).collect();
            format!("discarded {ids:?}")
        }
        Event::TurnEnded { outcome } => format!("turn ended {outcome:?}"),
    }
}

fn message(text: &str) -> Item {
    Item::Message { text: text.into() }
}

fn call(arguments: &str) -> Item {
    Item::ToolCall {
        call_id: "call-1".into(),
        name: "read_file".into(),
        arguments: arguments.into(),
    }
}

#[test]
fn items_start_before_deltas_and_complete_once_before_the_outcome() {
    let (turn, _cancel) = turn();
    let mut events = Vec::new();
    let result = turn.run_events(
        "sample",
        |_, stream| {
            stream.text("Let me ")?;
            stream.text("look.")?;
            let id = stream.start(Item::tool_call("call-1", "read_file"))?;
            stream.delta(id, "{\"path\":")?;
            stream.delta(id, "\"a.txt\"}")?;
            stream.complete(id)?;
            stream.text("Done.")
        },
        |event| {
            events.push(describe(event));
            Ok(())
        },
    );
    assert_eq!(result, Ok(()));
    let expected = [
        "turn started".to_string(),
        format!("1 started {:?}", message("")),
        "1 Message \"Let me \"".into(),
        "1 Message \"look.\"".into(),
        format!("2 started {:?}", call("")),
        "2 ToolCall \"{\\\"path\\\":\"".into(),
        "2 ToolCall \"\\\"a.txt\\\"}\"".into(),
        format!("2 completed {:?} None", call("{\"path\":\"a.txt\"}")),
        "1 Message \"Done.\"".into(),
        format!("1 completed {:?} None", message("Let me look.Done.")),
        "turn ended Ok(())".into(),
    ];
    assert_eq!(events, expected);
}

#[test]
fn a_turn_stopped_before_it_starts_reports_no_events() {
    let (turn, cancel) = turn();
    cancel.request();
    let result = turn.run_events("sample", |_, _| unreachable!(), |_| unreachable!());
    assert_eq!(result, Err(Stop::Cancelled));
}

#[test]
fn cancellation_completes_open_items_with_their_partial_content() {
    let (turn, cancel) = turn();
    let mut events = Vec::new();
    let result = turn.run_events(
        "sample",
        |_, stream| {
            stream.text("partial")?;
            let id = stream.start(Item::tool_call("call-1", "read_file"))?;
            stream.delta(id, "{")?;
            cancel.request();
            assert_eq!(stream.delta(id, "}"), Err(Stop::Cancelled));
            assert_eq!(stream.complete(id), Err(Stop::Cancelled));
            Ok(())
        },
        |event| {
            events.push(describe(event));
            Ok(())
        },
    );
    assert_eq!(result, Err(Stop::Cancelled));
    assert_eq!(
        events[events.len() - 3..],
        [
            format!("1 completed {:?} Some(Cancelled)", message("partial")),
            format!("2 completed {:?} Some(Cancelled)", call("{")),
            "turn ended Err(Cancelled)".to_string(),
        ]
    );
}

#[test]
fn output_failure_still_offers_each_completion_and_the_outcome_once() {
    let (turn, _cancel) = turn();
    let mut events = Vec::new();
    let result = turn.run_events(
        "sample",
        |_, stream| {
            assert_eq!(stream.text("lost"), Err(Stop::Output));
            assert_eq!(stream.text("late"), Err(Stop::Output));
            assert_eq!(stream.start(Item::reasoning()), Err(Stop::Output));
            Ok(())
        },
        |event| {
            let failed = matches!(event, Event::ItemDelta { .. });
            events.push(describe(event));
            if failed {
                Err(io::ErrorKind::BrokenPipe.into())
            } else {
                Ok(())
            }
        },
    );
    assert_eq!(result, Err(Stop::Output));
    assert_eq!(
        events,
        [
            "turn started".to_string(),
            format!("1 started {:?}", message("")),
            "1 Message \"lost\"".into(),
            format!("1 completed {:?} Some(Output)", message("")),
            "turn ended Err(Output)".into(),
        ]
    );
}

#[test]
fn misuse_of_item_ids_fails_the_turn_as_a_provider_error() {
    for misuse in 0..2 {
        let (turn, _cancel) = turn();
        let mut ended = Vec::new();
        let result = turn.run_events(
            "sample",
            |_, stream| {
                let id = stream.start(Item::reasoning())?;
                stream.complete(id)?;
                let late = if misuse == 0 {
                    stream.delta(id, "late")
                } else {
                    stream.complete(id)
                };
                assert_eq!(late, Err(Stop::Provider));
                Ok(())
            },
            |event| {
                if let Event::TurnEnded { outcome } = event {
                    ended.push(outcome);
                }
                Ok(())
            },
        );
        assert_eq!(result, Err(Stop::Provider));
        assert_eq!(ended, [Err(Stop::Provider)]);
    }
}

#[test]
fn the_text_adapter_receives_only_assistant_text() {
    let (turn, _cancel) = turn();
    let mut output = String::new();
    let steps = [
        Step::Reasoning("hidden".into()),
        Step::Text("shown".into()),
        Step::ToolCall {
            call_id: "call-1".into(),
            name: "read_file".into(),
            arguments: "{}".into(),
        },
        Step::Text(" again".into()),
    ];
    let result = turn.run(
        "sample",
        |_, stream| script::play(&steps, stream),
        |text| {
            output.push_str(text);
            Ok(())
        },
    );
    assert_eq!(result, Ok(()));
    assert_eq!(output, "shown again");
}

#[test]
fn a_script_returns_text_reasoning_and_tool_calls_as_separate_items() {
    let (turn, _cancel) = turn();
    let mut completed = Vec::new();
    let steps = [
        Step::Text("one ".into()),
        Step::Pause(Duration::ZERO),
        Step::Text("two".into()),
        Step::Reasoning("why".into()),
        Step::ToolCall {
            call_id: "call-1".into(),
            name: "read_file".into(),
            arguments: "{}".into(),
        },
        Step::Text("three".into()),
    ];
    let result = turn.run_events(
        "sample",
        |_, stream| script::play(&steps, stream),
        |event| {
            if let Event::ItemCompleted { id, item, stop } = event {
                completed.push((id.get(), item.clone(), stop));
            }
            Ok(())
        },
    );
    assert_eq!(result, Ok(()));
    assert_eq!(
        completed,
        [
            (1, message("one two"), None),
            (2, Item::Reasoning { text: "why".into() }, None),
            (3, call("{}"), None),
            (4, message("three"), None),
        ]
    );
}

#[test]
fn a_scripted_failure_keeps_the_partial_message() {
    let (turn, _cancel) = turn();
    let mut completed = Vec::new();
    let steps = [
        Step::Text("prefix".into()),
        Step::Fail,
        Step::Text("never".into()),
    ];
    let result = turn.run_events(
        "sample",
        |_, stream| script::play(&steps, stream),
        |event| {
            if let Event::ItemCompleted { item, stop, .. } = event {
                completed.push((item.clone(), stop));
            }
            Ok(())
        },
    );
    assert_eq!(result, Err(Stop::Provider));
    assert_eq!(completed, [(message("prefix"), Some(Stop::Provider))]);
}

#[test]
fn cancellation_interrupts_a_scripted_pause() {
    let (turn, cancel) = turn();
    let (entered, ready) = mpsc::channel();
    let steps = [Step::Text("first".into()), Step::Pause(WATCHDOG)];
    thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let start = Instant::now();
            let result = turn.run(
                "sample",
                |_, stream| script::play(&steps, stream),
                |_| entered.send(()).map_err(io::Error::other),
            );
            (result, start.elapsed())
        });
        ready.recv_timeout(WATCHDOG).unwrap();
        cancel.request();
        let (result, elapsed) = worker.join().unwrap();
        assert_eq!(result, Err(Stop::Cancelled));
        assert!(elapsed < WATCHDOG);
    });
}
