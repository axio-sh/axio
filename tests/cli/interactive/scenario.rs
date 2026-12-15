//! The first usable task in the interactive session: the same repository
//! and model replies as the headless fixture, with each diff approved by
//! a key, Ctrl+C while the tests run, and `axio --continue` to finish.

use std::fs;

use serde_json::json;

use super::super::resume::records;
use super::super::scenario::{
    CONTINUE, CONVERSATION, PROMPT, REPO, assert_no_command_left, assert_task_log, assert_unlocked,
    bodies, names, output, serve, shape, wait_gone, wait_held,
};
use super::super::{DEV_KEY, ENDPOINT, KEY, MODEL, Workspace};
use super::resume::exit_line;
use super::{AFTER_GUARD, Session};

/// What the model is told about the call that was running when the turn
/// stopped.
const STOPPED: &str = "The turn stopped while this call was running, so its outcome is \
                       unknown and it may have partly run.";

#[test]
fn a_bug_is_fixed_with_approvals_across_ctrl_c_and_continue() {
    let repo = &REPO;
    let workspace = Workspace::new();
    repo.create(&workspace);
    workspace.put("work/hold", "");
    // The user's rules let the search and the tests run; edits ask.
    let rules = json!({"permissions": {"allow": [repo.find_rule(), repo.test_rule()]}});
    workspace.put("data/user-settings.json", &rules.to_string());
    let replies = repo.replies();
    let code = workspace.work().join(repo.code);
    let (line, original, fixed) = repo.line;
    let once = repo.fixed_once();
    let fixed_once = once.lines().nth(line - 1).unwrap();

    let first = serve(&replies[..4]);
    let url = first.url();
    let vars = [
        (MODEL, "fixture-model"),
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    session.shows("Following the instructions in AGENTS.md");
    session.send(PROMPT.as_bytes());
    // The explanation comes before the exact diff, which waits for a key.
    let proposal = format!("Edit {} · +1 −1", repo.code);
    session.type_until(b"\r", &proposal);
    session.shows("so 1900 is common.");
    session.shows(&format!("{line} - {original}"));
    session.shows(&format!("{line} + {fixed_once}"));
    assert_eq!(fs::read_to_string(&code).unwrap(), repo.original);
    std::thread::sleep(AFTER_GUARD);
    session.send(b"y");

    // The tests run and are held; Ctrl+C stops the turn and the run.
    let held = wait_held(&workspace, || session.pump());
    session.shows(&format!("Running {}", repo.test));
    assert_eq!(fs::read_to_string(&code).unwrap(), once);
    session.type_until(b"\x03", "Stopped.");
    wait_gone(held.parse().unwrap());
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    let id = exit_line(&mut session);
    let before = bodies(&first, 4);
    assert!(first.finish().is_empty());
    fs::remove_file(workspace.work().join("hold")).unwrap();
    fs::remove_file(workspace.work().join("held")).unwrap();
    assert_eq!(workspace.get("work/runs.log").lines().count(), 1);

    // Continuing shows how the last turn ended and the run that may have
    // partly run, which is not run again.
    let second = serve(&replies[4..]);
    let url = second.url();
    let vars = [
        (MODEL, "fixture-model"),
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
    ];
    let mut resumed = Session::launch(&workspace, None, &["--continue"], &vars);
    resumed.shows("Resumed session");
    resumed.shows("The last turn was stopped.");
    resumed.shows(&format!(
        "May have partly run: run {}. It was not run again.",
        repo.test
    ));
    // The resumed session keeps what the model read and changed before,
    // so the correction asks at once, without reading the file again.
    resumed.send(CONTINUE.as_bytes());
    resumed.type_until(b"\r", &proposal);
    resumed.shows("FAILED 2000");
    resumed.shows(&format!("{line} - {fixed_once}"));
    resumed.shows(&format!("{line} + {fixed}"));
    assert_eq!(fs::read_to_string(&code).unwrap(), once);
    std::thread::sleep(AFTER_GUARD);
    resumed.type_until(b"y", "all four tests pass.");
    resumed.shows(&format!("+{fixed}"));
    resumed.idle();
    resumed.send(b"\x04");
    assert!(resumed.exit().success());
    assert_eq!(exit_line(&mut resumed), id);

    let after = bodies(&second, 4);
    assert!(second.finish().is_empty());
    let earlier = before[3]["input"].as_array().unwrap();
    assert_eq!(
        after[0]["input"].as_array().unwrap()[..earlier.len()],
        earlier[..]
    );
    assert_eq!(output(&after[0], "test-1"), STOPPED);
    assert!(output(&after[1], "test-2").contains("FAILED 2000: expected leap, got common"));
    let corrected = output(&after[2], "fix-2");
    assert_eq!(
        corrected,
        format!("Edited {}: +1 -1, first changed line {line}.", repo.code)
    );
    let passed = output(&after[3], "test-3");
    assert!(passed.contains("ok 2000 is leap") && !passed.contains("FAILED"));
    assert_eq!(shape(&after[3]), CONVERSATION);

    assert_eq!(fs::read_to_string(&code).unwrap(), repo.fixed());
    assert_eq!(workspace.get("work/runs.log").lines().count(), 3);
    assert_task_log(&records(&workspace, &id));
    assert_eq!(
        names(&workspace.work()),
        ["AGENTS.md", repo.code, "runs.log", repo.tests]
    );
    assert_eq!(
        names(&workspace.data().join("sessions")),
        [format!("{id}.jsonl"), format!("{id}.lock")]
    );
    assert_unlocked(&workspace, &id);
    assert_no_command_left(&workspace);
}
