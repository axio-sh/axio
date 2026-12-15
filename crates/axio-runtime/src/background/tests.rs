//! Wording tests; the tests that start commands are in `tests/children`.

use std::time::Duration;

use super::{Processes, ended, label};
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
