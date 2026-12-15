//! Background commands with `axio ask`: `shell` starts one by handle, and
//! `process` polls its new output, writes to its input and stops it,
//! under the same rules as any command.

use std::process::Output;

use serde_json::{Value, json};

use super::{Workspace, ask, events, result, text};

/// A script that says it is ready, then answers two lines of input and
/// exits with 3, and the rule that allows it.
fn talker(workspace: &Workspace) -> (&'static str, &'static str) {
    if cfg!(windows) {
        workspace.put(
            "work/talk.cmd",
            "@echo off\r\necho ready\r\nset /p first=\r\nif errorlevel 1 exit /b 3\r\necho got %first%\r\n\
             set /p second=\r\nif errorlevel 1 exit /b 3\r\necho then %second%\r\nexit /b 3\r\n",
        );
        ("talk.cmd", "shell:talk.cmd")
    } else {
        workspace.put(
            "work/talk.sh",
            "echo ready\nread first || exit 3\necho \"got $first\"\nread second || exit 3\n\
             echo \"then $second\"\nexit 3\n",
        );
        ("sh talk.sh", "shell:sh talk.sh")
    }
}

fn script(workspace: &Workspace, name: &str, replies: Value) -> std::path::PathBuf {
    workspace.put(name, &json!({ "replies": replies }).to_string());
    workspace.0.join(name)
}

fn call(id: &str, name: &str, arguments: Value) -> Value {
    json!({"tool_call": {"id": id, "name": name, "arguments": arguments}})
}

fn line(text: &str) -> String {
    if cfg!(windows) {
        format!("{text}\r\n")
    } else {
        format!("{text}\n")
    }
}

/// Each tool result of a `--json` run: its call id, status and output.
fn tool_results(output: &Output) -> Vec<(String, String, String)> {
    events(output)
        .iter()
        .filter(|event| event["type"] == "item.completed")
        .map(|event| &event["item"])
        .filter(|item| item["type"] == "tool_result")
        .map(|item| {
            let field = |name: &str| item[name].as_str().unwrap().replace("\r\n", "\n");
            (field("call_id"), field("status"), field("output"))
        })
        .collect()
}

#[test]
fn a_background_command_is_polled_fed_and_stopped_by_handle() {
    let workspace = Workspace::new();
    let (command, rule) = talker(&workspace);
    let replies = script(
        &workspace,
        "talk.json",
        json!([
            [call("start", "shell", json!({"command": command, "background": true}))],
            [call("ready", "process", json!({"handle": "bg-1", "action": "poll", "wait": 20}))],
            [call("feed", "process", json!({"handle": "bg-1", "action": "write", "input": line("one")}))],
            [call("answer", "process", json!({"handle": "bg-1", "action": "poll", "wait": 20}))],
            [call("stop", "process", json!({"handle": "bg-1", "action": "stop"}))],
            [call("gone", "process", json!({"handle": "bg-1", "action": "poll"}))],
            [{"text": "Done.\n"}],
        ]),
    );
    let output = ask(
        &workspace,
        Some(&replies),
        &["--json", "--allow", rule, "--allow", "process", "Talk"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let results = tool_results(&output);
    assert_eq!(results.len(), 6, "{results:?}");
    let (_, status, started) = &results[0];
    assert_eq!(status, "done", "{started}");
    assert!(
        started.starts_with(&format!("Started {command} in the background as bg-1.")),
        "{started}"
    );

    let (_, status, ready) = &results[1];
    assert_eq!(status, "done", "{ready}");
    assert!(ready.starts_with("bg-1 is running after "), "{ready}");
    assert!(ready.ends_with("\n\nready\n"), "{ready}");

    assert_eq!(
        results[2],
        (
            "feed".into(),
            "done".into(),
            format!("Sent {} bytes to the input of bg-1.", line("one").len())
        )
    );

    // Only output that arrived since the last poll comes back.
    let (_, status, answered) = &results[3];
    assert_eq!(status, "done", "{answered}");
    assert!(answered.ends_with("\n\ngot one\n"), "{answered}");
    assert!(!answered.contains("ready"), "{answered}");

    let (_, status, stopped) = &results[4];
    assert_eq!(status, "done", "{stopped}");
    assert!(
        stopped.starts_with("bg-1 was stopped after ") && stopped.ends_with(" No new output."),
        "{stopped}"
    );

    // A stopped command's handle is released.
    let (_, status, gone) = &results[5];
    assert_eq!(status, "failed");
    assert!(
        gone.starts_with("No background command is open as bg-1."),
        "{gone}"
    );
}

#[test]
fn writing_input_needs_approval_but_polling_and_stopping_do_not() {
    let workspace = Workspace::new();
    let (command, rule) = talker(&workspace);
    let replies = script(
        &workspace,
        "talk.json",
        json!([
            [call("start", "shell", json!({"command": command, "background": true}))],
            [call("feed", "process", json!({"handle": "bg-1", "action": "write", "input": line("one")}))],
            [call("poll", "process", json!({"handle": "bg-1", "action": "poll", "wait": 20}))],
            [call("stop", "process", json!({"handle": "bg-1", "action": "stop"}))],
            [{"text": "Done.\n"}],
        ]),
    );
    let output = ask(
        &workspace,
        Some(&replies),
        &["--json", "--allow", rule, "Talk"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let events = events(&output);
    let refusals = result(&events)["refusals"].as_array().unwrap();
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    assert_eq!(refusals[0]["call_id"], "feed");
    let results = tool_results(&output);
    let statuses: Vec<&str> = results
        .iter()
        .map(|(_, status, _)| status.as_str())
        .collect();
    assert_eq!(statuses, ["done", "not_run", "done", "done"], "{results:?}");
    assert!(results[2].2.ends_with("\n\nready\n"), "{results:?}");

    // A command line the rules do not allow never starts, in the background
    // or not.
    let output = ask(&workspace, Some(&replies), &["--json", "Talk"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let results = tool_results(&output);
    assert_eq!(results[0].1, "not_run", "{results:?}");
    assert!(
        results[1..]
            .iter()
            .filter(|(id, ..)| id != "feed")
            .all(|(_, status, output)| status == "failed"
                && output.starts_with("No background command is open as bg-1.")),
        "{results:?}"
    );
}

#[test]
fn a_continued_session_numbers_its_handles_after_earlier_runs() {
    let workspace = Workspace::new();
    let (command, rule) = talker(&workspace);
    let start = || {
        call(
            "start",
            "shell",
            json!({"command": command, "background": true}),
        )
    };
    let first = script(
        &workspace,
        "first.json",
        json!([[start()], [{"text": "Started.\n"}]]),
    );
    let output = ask(
        &workspace,
        Some(&first),
        &["--json", "--allow", rule, "Start"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let results = tool_results(&output);
    assert!(
        results[0].2.contains(" in the background as bg-1."),
        "{results:?}"
    );

    // The first run's command ended with it, and a handle its log names
    // never comes back for another command.
    let second = script(
        &workspace,
        "second.json",
        json!([
            [call("old", "process", json!({"handle": "bg-1", "action": "poll"}))],
            [start()],
            [call("stop", "process", json!({"handle": "bg-2", "action": "stop"}))],
            [{"text": "Done.\n"}],
        ]),
    );
    let output = ask(
        &workspace,
        Some(&second),
        &["--json", "--continue", "--allow", rule, "Again"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let results = tool_results(&output);
    assert_eq!(results.len(), 3, "{results:?}");
    assert_eq!(results[0].1, "failed", "{results:?}");
    assert!(
        results[0]
            .2
            .starts_with("No background command is open as bg-1."),
        "{results:?}"
    );
    assert!(
        results[1]
            .2
            .starts_with(&format!("Started {command} in the background as bg-2.")),
        "{results:?}"
    );
    assert!(
        results[2].2.starts_with("bg-2 was stopped after "),
        "{results:?}"
    );
}
