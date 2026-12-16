//! Background commands in the interactive session: sending input waits
//! for approval like any command, polling runs without asking, and Esc
//! ends a poll's wait without ending the command.

use serde_json::{Value, json};

use super::super::Workspace;
use super::{AFTER_GUARD, Session, session_log};

fn call(id: &str, name: &str, arguments: Value) -> Value {
    json!({"tool_call": {"id": id, "name": name, "arguments": arguments}})
}

fn script(workspace: &Workspace, name: &str, replies: Value) -> std::path::PathBuf {
    workspace.put(name, &json!({ "replies": replies }).to_string());
    workspace.0.join(name)
}

/// Each call's result in the session log: its status and output.
fn result(records: &[Value], call_id: &str) -> (String, String) {
    let record = records
        .iter()
        .find(|record| {
            record["body"]["call_id"] == call_id && record["body"]["type"] == "tool_result"
        })
        .unwrap_or_else(|| panic!("no result for {call_id}"));
    let field = |name: &str| record["body"][name].as_str().unwrap().to_owned();
    (field("status"), field("output"))
}

#[test]
fn input_for_a_background_command_waits_for_approval() {
    let workspace = Workspace::new();
    workspace.put(
        "work/talk.sh",
        "echo ready\nread first\necho \"got $first\"\nread second\nexit 3\n",
    );
    let replies = script(
        &workspace,
        "talk.json",
        json!([
            [call("start", "shell", json!({"command": "sh talk.sh", "background": true}))],
            [call("feed", "process", json!({"handle": "bg-1", "action": "write", "input": "first answer\n"}))],
            [call("refused", "process", json!({"handle": "bg-1", "action": "write", "input": "second\n"}))],
            [call("poll", "process", json!({"handle": "bg-1", "action": "poll", "wait": 15}))],
            [call("stop", "process", json!({"handle": "bg-1", "action": "stop"}))],
            [{"text": "Talked.\n"}],
        ]),
    );
    let mut session = Session::start(&workspace, Some(&replies));
    session.type_until(b"Talk\r", "Run sh talk.sh in the background");
    std::thread::sleep(AFTER_GUARD);
    session.send(b"y");
    // The input is shown with its approval, and nothing reaches the
    // command until the user answers.
    session.shows("Send input to bg-1");
    session.shows("first answer");
    std::thread::sleep(AFTER_GUARD);
    session.send(b"y");
    // Both reviews have the same heading. Wait for the new input before
    // starting the guard interval, or the first review can match again.
    session.until("the second input review", |screen| {
        screen.contains("Send input to bg-1") && screen.lines().any(|line| line.trim() == "second")
    });
    std::thread::sleep(AFTER_GUARD);
    // Declined input is never sent; the poll and stop then run without
    // asking, and the turn ends.
    session.type_until(b"n", "Talked.");
    session.shows("Declined: send input to bg-1");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());

    let records = session_log(&workspace);
    assert_eq!(
        result(&records, "feed"),
        ("done".into(), "Sent 13 bytes to the input of bg-1.".into())
    );
    let (status, refused) = result(&records, "refused");
    assert_eq!(status, "not_run", "{refused}");
    let (status, polled) = result(&records, "poll");
    assert_eq!(status, "done", "{polled}");
    assert!(polled.contains("got first answer"), "{polled}");
    // The second read never got a line, so the command was still waiting.
    let (status, stopped) = result(&records, "stop");
    assert_eq!(status, "done", "{stopped}");
    assert!(stopped.starts_with("bg-1 was stopped after "), "{stopped}");
}

#[test]
fn escape_ends_a_poll_wait_but_not_the_command() {
    let workspace = Workspace::new();
    workspace.put("work/serve.sh", "echo ready\nsleep 30\n");
    let replies = script(
        &workspace,
        "serve.json",
        json!([
            [call("start", "shell", json!({"command": "sh serve.sh", "background": true}))],
            [call("ready", "process", json!({"handle": "bg-1", "action": "poll", "wait": 15}))],
            [call("wait", "process", json!({"handle": "bg-1", "action": "poll", "wait": 60}))],
            [call("again", "process", json!({"handle": "bg-1", "action": "poll"}))],
            [call("stop", "process", json!({"handle": "bg-1", "action": "stop"}))],
            [{"text": "Carried on.\n"}],
        ]),
    );
    let mut session = Session::start(&workspace, Some(&replies));
    session.type_until(b"Serve\r", "Run sh serve.sh in the background");
    std::thread::sleep(AFTER_GUARD);
    session.send(b"y");
    // A wait returns with new output, so the second poll, with none left,
    // waits for the command.
    session.shows("Polled bg-1");
    session.shows("Polling bg-1");
    // The wait would outlast the test's watchdog; Esc ends it at once.
    session.send(b"\x1b");
    session.shows("Carried on.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());

    let records = session_log(&workspace);
    let (_, ready) = result(&records, "ready");
    assert!(ready.ends_with("\n\nready\n"), "{ready}");
    let (status, waited) = result(&records, "wait");
    assert_eq!(status, "done", "{waited}");
    assert!(
        waited.starts_with("bg-1 is running after ") && waited.ends_with(" No new output."),
        "{waited}"
    );
    // The command outlived the stopped wait until the model stopped it.
    let (status, again) = result(&records, "again");
    assert_eq!(status, "done", "{again}");
    assert!(again.starts_with("bg-1 is running after "), "{again}");
    let (status, stopped) = result(&records, "stop");
    assert_eq!(status, "done", "{stopped}");
    assert!(stopped.starts_with("bg-1 was stopped after "), "{stopped}");
}

#[test]
fn jobs_previews_output_without_consuming_it_and_stops_only_the_selected_handle() {
    let workspace = Workspace::new();
    workspace.put("work/first.sh", "echo first-ready\nread line\n");
    workspace.put("work/second.sh", "echo second-ready\nread line\n");
    let replies = script(
        &workspace,
        "jobs.json",
        json!([
            [call("one","shell",json!({"command":"sh first.sh","background":true}))],
            [call("two","shell",json!({"command":"sh second.sh","background":true}))],
            [{"text":"Both started."}],
            [call("check","process",json!({"action":"poll","handle":"bg-1"}))],
            [call("ended","process",json!({"action":"poll","handle":"bg-2"}))],
            [{"text":"Both checked."}]
        ]),
    );
    let mut session = Session::start(&workspace, Some(&replies));
    session.type_until(b"Start\r", "Run sh first.sh in the background");
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"y", "Run sh second.sh in the background");
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"y", "Both started.");
    session.idle();
    session.type_until(b"/jobs\r", "Background commands");
    session.shows("first-ready");
    session.type_until(b"\x1b[B", "second-ready");
    session.type_until(b"xy", "Stop bg-2?");
    session.shows("y stop");
    session.type_until(b"y", "bg-2 was stopped");
    session.type_until(b"q", "Ask Axio");
    session.type_until(b"Check\r", "Both checked.");
    session.idle();
    session.type_until(b"/new\r", "Started a new session.");
    session.type_until(b"/jobs\r", "No background commands.");
    session.send(b"\x04");
    assert!(session.exit().success());
    let records = session_log(&workspace);
    let first = result(&records, "check").1;
    assert!(
        first.contains("is running") && first.contains("first-ready"),
        "{first}"
    );
    let second = result(&records, "ended").1;
    assert!(
        second.contains("was stopped") && second.contains("second-ready"),
        "{second}"
    );
}

#[test]
fn jobs_can_interrupt_a_busy_poll_without_stopping_the_turn() {
    let workspace = Workspace::new();
    workspace.put("work/wait.sh", "read line\n");
    let replies = script(
        &workspace,
        "wait.json",
        json!([
            [call("start","shell",json!({"command":"sh wait.sh","background":true}))],
            [call("wait","process",json!({"action":"poll","handle":"bg-1","wait":60}))],
            [{"text":"Turn continued."}]
        ]),
    );
    let mut session = Session::start(&workspace, Some(&replies));
    session.type_until(b"Wait\r", "Run sh wait.sh in the background");
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"y", "Polling bg-1");
    session.type_until(b"/jobs\r", "Background commands");
    session.type_until(b"x", "y stop");
    session.type_until(b"y", "Turn continued.");
    session.shows("No background commands.");
    session.send(b"q\x04");
    assert!(session.exit().success());
    let records = session_log(&workspace);
    assert!(result(&records, "wait").1.contains("was stopped"));
    assert_eq!(records.iter().filter(|r| r["kind"] == "prompt").count(), 1);
}
