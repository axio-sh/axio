use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;

use axio_runtime::Cancel;

use super::{Launched, Running};

#[test]
fn escape_while_a_command_is_prepared_stops_it_before_it_starts() {
    let running = Running::default();
    let marker = &AtomicBool::new(false);
    let running = &running;
    let (announced, shown) = mpsc::channel();
    let (preparing, held) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let (launched, cancelled) = thread::scope(|scope| {
        let command = scope.spawn(move || {
            let cancel = Cancel::new();
            let launched = running.launch(
                &cancel,
                || announced.send(()).unwrap(),
                |preparation| {
                    preparing.send(()).unwrap();
                    released.recv().unwrap();
                    preparation.is_cancelled()
                },
                || {
                    marker.store(true, Ordering::SeqCst);
                    Ok(String::new())
                },
            );
            (launched, cancel.is_cancelled())
        });
        shown.recv().unwrap();
        held.recv().unwrap();
        running.stop();
        release.send(()).unwrap();
        command.join().unwrap()
    });
    let Launched {
        prepared,
        result,
        by_user,
    } = launched;
    assert!(!marker.load(Ordering::SeqCst), "the command started");
    assert!(prepared, "preparation did not see the stop");
    assert!(cancelled);
    assert!(result.is_none());
    assert!(by_user);
}

#[test]
fn a_command_stopped_by_the_turn_before_launch_never_starts() {
    let running = Running::default();
    let cancel = Cancel::new();
    cancel.cancel();
    let mut marker = false;
    let Launched {
        prepared,
        result,
        by_user,
    } = running.launch(
        &cancel,
        || {},
        Cancel::is_cancelled,
        || {
            marker = true;
            Ok(String::new())
        },
    );
    assert!(!marker);
    assert!(prepared);
    assert!(result.is_none());
    assert!(!by_user);
}

#[test]
fn escape_while_a_command_runs_stops_it_and_says_the_user_did() {
    let running = Running::default();
    let cancel = Cancel::new();
    let Launched {
        result, by_user, ..
    } = running.launch(
        &cancel,
        || {},
        |_| (),
        || {
            running.stop();
            Err(format!("cancelled: {}", cancel.is_cancelled()))
        },
    );
    assert_eq!(result, Some(Err("cancelled: true".into())));
    assert!(by_user);
    running.stop();
    assert!(!running.end(), "a stop after the command ended stuck");
}

#[test]
fn read_only_calls_do_not_trigger_a_workspace_walk() {
    for name in ["read_file", "find_files", "search_files", "read_output"] {
        assert!(
            !super::may_change_files(&super::Call::new("1", name, "{}")),
            "{name}"
        );
    }
    for name in ["write_file", "edit_file", "shell", "process"] {
        assert!(
            super::may_change_files(&super::Call::new("1", name, "{}")),
            "{name}"
        );
    }
}

#[test]
fn earlier_undo_refuses_later_file_or_command_overlap_and_incomplete_scans() {
    use super::{FileEdit, TurnChanges, earlier_change, files};
    let root = std::path::Path::new(".");
    let edit = FileEdit {
        path: "a.txt".into(),
        before: None,
        after: files::digest(b"new"),
    };
    let first = TurnChanges {
        turn: 1,
        files: vec![edit.clone()],
        command_paths: vec![],
        command_incomplete: false,
    };
    let mut changes = [first.clone(), TurnChanges { turn: 2, ..first }];
    assert!(earlier_change(&changes, 2, root).is_err());
    changes[1].files.clear();
    changes[1].command_paths.push("a.txt".into());
    assert!(earlier_change(&changes, 2, root).is_err());
    changes[1].command_paths[0] = "b.txt".into();
    assert_eq!(earlier_change(&changes, 2, root).unwrap().turn, 1);
    changes[1].command_incomplete = true;
    assert!(earlier_change(&changes, 2, root).is_err());
    assert!(earlier_change(&changes, 3, root).is_err());
    assert!(earlier_change(&changes, 0, root).is_err());
}
