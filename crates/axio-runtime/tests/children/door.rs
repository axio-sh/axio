//! Process door tests: every child and the tree it starts are gone after
//! each way a child can end.

use std::fs;
use std::io;
use std::thread;
use std::time::{Duration, Instant};

use axio_runtime::Cancel;
use axio_runtime::process::{self, Cleanup, End, Limits, Output, Spec, StartError};

use crate::common::{
    BUDGET, REAPED, Scratch, WATCHDOG, finish, gone_within, helper, runtime, script, tree,
};

fn text(output: &Output) -> String {
    String::from_utf8_lossy(output.head()).replace("\r\n", "\n")
}

#[test]
fn a_child_runs_in_its_directory_with_only_the_variables_given() {
    let scratch = Scratch::new();
    fs::write(scratch.path().join("marker.txt"), "inside").unwrap();
    let parent_only = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    assert!(std::env::var_os(parent_only).is_some());
    let runtime = runtime();
    let spec = script(
        scratch.path(),
        "cat marker.txt; echo; env",
        "type marker.txt& echo.& set",
    )
    .env("AXIO_TEST_GIVEN", "given");
    let outcome = runtime.run_process(spec, &Cancel::new()).unwrap();
    assert_eq!(outcome.end, End::Exited(0));
    assert_eq!(outcome.cleanup, Cleanup::Done);
    let text = text(&outcome.output);
    assert!(text.starts_with("inside\n"), "{text}");
    assert!(text.contains("\nAXIO_TEST_GIVEN=given\n"), "{text}");
    let leaked = format!("\n{parent_only}=").to_lowercase();
    assert!(!text.to_lowercase().contains(&leaked), "{text}");
    finish(runtime);
}

#[test]
fn exit_codes_are_reported() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let spec = script(
        scratch.path(),
        "echo out; echo err >&2; exit 3",
        "echo out& echo err 1>&2& exit /b 3",
    );
    let outcome = runtime.run_process(spec, &Cancel::new()).unwrap();
    assert_eq!(outcome.end, End::Exited(3));
    let text = text(&outcome.output);
    assert!(text.contains("out\n") && text.contains("err"), "{text}");
    finish(runtime);
}

#[test]
fn output_past_the_limits_keeps_its_start_and_its_end() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let spec = script(
        scratch.path(),
        "i=1; while [ $i -le 2000 ]; do echo line $i; i=$((i+1)); done",
        "for /L %i in (1,1,2000) do @echo line %i",
    )
    .limits(Limits {
        bytes: 1 << 20,
        lines: 20,
    });
    let outcome = runtime.run_process(spec, &Cancel::new()).unwrap();
    assert_eq!(outcome.end, End::Exited(0));
    let lines = |range: std::ops::RangeInclusive<u32>| -> String {
        range.map(|n| format!("line {n}\n")).collect()
    };
    let normal = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    assert_eq!(normal(outcome.output.head()), lines(1..=10));
    assert_eq!(normal(outcome.output.tail()), lines(1991..=2000));
    assert_eq!(outcome.output.omitted_lines(), 1980);
    finish(runtime);
}

#[test]
fn a_timeout_stops_the_whole_tree_and_says_so() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let (unix, windows) = tree();
    let timeout = Duration::from_secs(3);
    let spec = script(scratch.path(), &unix, &windows)
        .envs([scratch.env()])
        .timeout(timeout);
    let started = Instant::now();
    let outcome = runtime.run_process(spec, &Cancel::new()).unwrap();
    let returned = started.elapsed();
    let pids = scratch.sleepers(2);
    assert_eq!(outcome.end, End::TimedOut);
    assert_eq!(outcome.cleanup, Cleanup::Done);
    assert!(outcome.elapsed >= timeout, "{outcome:?}");
    assert!(returned < timeout + Duration::from_secs(2), "{returned:?}");
    // Grandchildren are reaped by the system once their parent is gone.
    gone_within(&pids, REAPED).expect("the tree outlived its timeout");
    finish(runtime);
}

#[test]
fn cancelling_returns_at_once_and_ends_the_whole_tree() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let (unix, windows) = tree();
    let cancel = Cancel::new();
    thread::scope(|scope| {
        let spec = script(scratch.path(), &unix, &windows).envs([scratch.env()]);
        let worker = scope.spawn(|| runtime.run_process(spec, &cancel));
        let pids = scratch.sleepers(2);
        let interrupted = Instant::now();
        cancel.cancel();
        let outcome = worker.join().unwrap().unwrap();
        assert!(
            interrupted.elapsed() < BUDGET,
            "{:?}",
            interrupted.elapsed()
        );
        assert_eq!(outcome.end, End::Cancelled);
        assert_eq!(outcome.cleanup, Cleanup::Pending);
        let gone = gone_within(&pids, Duration::from_secs(3))
            .expect("a process of the tree is alive 3 seconds later");
        assert!(gone < REAPED, "cooperating children took {gone:?}");
    });
    finish(runtime);
}

#[cfg(unix)]
#[test]
fn a_tree_that_ignores_the_request_to_stop_is_killed_after_the_grace() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let (unix, _) = tree();
    let grace = Duration::from_secs(1);
    let cancel = Cancel::new();
    thread::scope(|scope| {
        let spec = script(scratch.path(), &format!("trap '' TERM; {unix}"), "")
            .envs([scratch.env()])
            .grace(grace);
        let worker = scope.spawn(|| runtime.run_process(spec, &cancel));
        let pids = scratch.sleepers(2);
        let interrupted = Instant::now();
        cancel.cancel();
        assert_eq!(worker.join().unwrap().unwrap().end, End::Cancelled);
        assert!(interrupted.elapsed() < BUDGET);
        thread::sleep(grace / 2);
        assert!(
            pids.iter().all(|&pid| crate::common::alive(pid)),
            "killed before the grace"
        );
        gone_within(&pids, grace + Duration::from_secs(3)).expect("never killed");
        assert!(interrupted.elapsed() >= grace);
    });
    finish(runtime);
}

#[test]
fn a_killed_tree_is_gone_once_its_cleanup_is_done() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let (unix, windows) = tree();
    // On Unix the tree ignores the request to stop, so it is killed. A
    // killed process can close its output before it has ended.
    let spec = script(scratch.path(), &format!("trap '' TERM; {unix}"), &windows)
        .envs([scratch.env()])
        .grace(Duration::from_millis(100));
    let background = runtime.start_process(spec, None).unwrap();
    let pids = scratch.sleepers(2);
    background.stop();
    assert!(background.wait(WATCHDOG, false, &Cancel::new()));
    let exit = background.exit().unwrap().unwrap();
    assert_eq!(exit.cleanup, Cleanup::Done, "{exit:?}");
    assert!(
        gone_within(&pids, Duration::ZERO).is_some(),
        "the cleanup was done while a process of the tree remained"
    );
    finish(runtime);
}

#[test]
fn processes_left_in_the_background_end_with_the_command() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let sleeper = helper("sleeper");
    let waiter = helper("waiter");
    let spec = script(
        scratch.path(),
        &format!("{sleeper} & {waiter}"),
        &format!("start /b \"\" {sleeper} & {waiter}"),
    )
    .envs([scratch.env()]);
    let outcome = runtime.run_process(spec, &Cancel::new()).unwrap();
    assert_eq!(outcome.end, End::Exited(0), "{outcome:?}");
    assert_eq!(outcome.cleanup, Cleanup::Done);
    let pids = scratch.sleepers(1);
    gone_within(&pids, REAPED).expect("a background process outlived its command");
    finish(runtime);
}

#[test]
fn shutdown_ends_what_a_cancelled_call_left_running() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let (unix, windows) = tree();
    let cancel = Cancel::new();
    let pids = thread::scope(|scope| {
        // The grace is far longer than shutdown waits, and on Unix the tree
        // ignores the request to stop, so only shutdown can end it in time.
        let spec = script(scratch.path(), &format!("trap '' TERM; {unix}"), &windows)
            .envs([scratch.env()])
            .grace(Duration::from_secs(60));
        let worker = scope.spawn(|| runtime.run_process(spec, &cancel));
        let pids = scratch.sleepers(2);
        cancel.cancel();
        assert_eq!(worker.join().unwrap().unwrap().cleanup, Cleanup::Pending);
        pids
    });
    let closing = Instant::now();
    finish(runtime);
    assert!(
        closing.elapsed() < Duration::from_secs(2),
        "{:?}",
        closing.elapsed()
    );
    gone_within(&pids, REAPED).expect("a process outlived shutdown");
}

#[test]
fn a_missing_directory_or_program_is_refused() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let missing = scratch.path().join("missing");
    let spec = script(&missing, "exit 0", "exit /b 0");
    match runtime.run_process(spec, &Cancel::new()) {
        Err(StartError::Os(error)) => assert_eq!(error.kind(), io::ErrorKind::NotFound),
        other => panic!("{other:?}"),
    }
    let spec = Spec::new(scratch.path().join("no-such-program"), scratch.path());
    match runtime.run_process(spec, &Cancel::new()) {
        Err(StartError::Os(error)) => assert_eq!(error.kind(), io::ErrorKind::NotFound),
        other => panic!("{other:?}"),
    }
    finish(runtime);
}

#[test]
fn a_cancelled_caller_starts_nothing() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let cancel = Cancel::new();
    cancel.cancel();
    let spec = script(
        scratch.path(),
        "echo started > started",
        "echo started> started",
    );
    let outcome = runtime.run_process(spec, &cancel).unwrap();
    assert_eq!(outcome.end, End::Cancelled);
    assert_eq!(outcome.cleanup, Cleanup::Done);
    finish(runtime);
    assert!(!scratch.path().join("started").exists());
}

#[test]
fn a_watched_child_shows_its_latest_output_while_it_runs() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let ticker = helper("ticker");
    let spec = script(scratch.path(), &ticker, &ticker).envs([scratch.env()]);
    let every = Duration::from_millis(250);
    let mut seen: Vec<(Duration, u64, String)> = Vec::new();
    let outcome = runtime
        .watch_process(spec, &Cancel::new(), every, &mut |progress| {
            let recent = String::from_utf8_lossy(progress.recent).replace("\r\n", "\n");
            seen.push((progress.elapsed, progress.written, recent));
        })
        .unwrap();
    assert_eq!(outcome.end, End::Exited(0));
    // Output shows while the child still runs, not only once it ends.
    assert!(
        seen.iter()
            .any(|(_, _, recent)| recent.contains("tick 1\n") && !recent.contains("tick 10")),
        "{seen:?}"
    );
    // Each report has something new and comes at least an interval after
    // the one before, however fast the child writes.
    for pair in seen.windows(2) {
        assert!(pair[0].1 < pair[1].1, "{seen:?}");
        assert!(pair[1].0 - pair[0].0 >= every, "{seen:?}");
    }
    let most = (outcome.elapsed.as_millis() / every.as_millis()) as usize + 1;
    assert!(seen.len() <= most, "{} reports: {seen:?}", seen.len());
    assert!(
        seen.iter()
            .all(|(_, _, recent)| recent.len() <= process::RECENT)
    );
    // The result is the whole output, as without a watcher.
    let text = text(&outcome.output);
    assert!(
        text.contains("tick 1\n") && text.contains("tick 10\n"),
        "{text}"
    );
    finish(runtime);
}
