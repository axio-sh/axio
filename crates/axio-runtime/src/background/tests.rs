//! Wording tests; the tests that start commands are in `tests/children`.

use std::time::Duration;

use super::{Processes, ended, label, started};
use crate::process::{Cleanup, End, Exit};

fn exit(end: End, cleanup: Cleanup) -> Result<Exit, String> {
    Ok(Exit {
        end,
        elapsed: Duration::from_millis(1250),
        cleanup,
    })
}

#[test]
fn each_end_is_worded_with_its_time() {
    let done = Cleanup::Done;
    assert_eq!(
        ended(&exit(End::Exited(2), done)),
        "exited with code 2 after 1.25 s."
    );
    assert_eq!(
        ended(&exit(End::Signal(9), done)),
        "was ended by signal 9 after 1.25 s."
    );
    assert_eq!(
        ended(&exit(End::Cancelled, done)),
        "was stopped after 1.25 s."
    );
    assert_eq!(
        ended(&exit(End::Cancelled, Cleanup::Missed("a reason"))),
        "was stopped after 1.25 s. Some processes it started may still be running: a reason."
    );
    assert_eq!(
        ended(&Err("lost".into())),
        "ended, but how is unknown: lost."
    );
}

#[test]
fn a_label_is_the_first_line_shortened() {
    assert_eq!(label("  npm run dev  "), "npm run dev");
    assert_eq!(label("make\nmake test"), "make…");
    let long = "x".repeat(100);
    assert_eq!(label(&long), format!("{}…", "x".repeat(80)));
}

#[test]
fn results_pass_unchanged_without_notes() {
    let processes = Processes::new();
    assert_eq!(processes.notices(), None);
    assert_eq!(processes.noted(Err("no".into())), Err("no".into()));
    assert!(processes.handles().is_empty());
}

#[test]
fn a_started_handle_is_read_only_from_a_start_result() {
    let processes = Processes::new();
    assert_eq!(processes.handles(), Vec::<String>::new());
    let text = |command: &str, handle: &str| {
        format!(
            "Started {command} in the background as {handle}{}",
            super::STARTED
        )
    };
    assert_eq!(started(&text("npm run dev", "bg-12")), Some(12));
    // A label may repeat the wording; the handle is the last one named.
    assert_eq!(
        started(&text("echo in the background as bg-9.", "bg-2")),
        Some(2)
    );
    assert_eq!(
        started(&format!(
            "{}\n\n[Background command bg-1 (x) exited.]",
            text("x", "bg-4")
        )),
        Some(4)
    );
    for other in [
        "in the background as bg-7.".to_owned(),
        text("x", "bg-"),
        text("x", "bg-+3"),
        text("x", "bg-99999999999999999999999"),
        format!("output\n{}", text("x", "bg-5")),
    ] {
        assert_eq!(started(&other), None, "{other}");
    }
}

#[test]
fn handles_follow_the_highest_an_earlier_run_gave() {
    let processes = Processes::new();
    processes.follow(5);
    processes.follow(2);
    assert_eq!(processes.0.lock().unwrap().last, 5);
    processes.follow(u64::MAX);
    assert!(
        processes
            .has_room()
            .unwrap_err()
            .contains("used every background handle number")
    );
}
