//! Saved command output in the interactive session: a cut result names a
//! handle, and reading it back runs without asking.

use std::fs;

use super::super::Workspace;
use super::{AFTER_GUARD, Session, session_log};

#[test]
fn a_cut_command_result_is_read_back_without_asking() {
    let workspace = Workspace::new();
    workspace.put(
        "work/count.sh",
        "i=1; while [ $i -le 3000 ]; do echo line $i; i=$((i+1)); done\n",
    );
    workspace.put(
        "count.json",
        r#"{"replies": [
            [{"tool_call": {"id": "count", "name": "shell", "arguments": {"command": "sh count.sh"}}}],
            [{"tool_call": {"id": "read", "name": "read_output", "arguments": {"handle": "out-1", "offset": 1500, "limit": 1}}}],
            [{"text": "Read it.\n"}]
        ]}"#,
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("count.json")));
    session.type_until(b"Count\r", "Run sh count.sh");
    std::thread::sleep(AFTER_GUARD);
    session.send(b"y");
    // The turn ends with no second approval: the read did not ask.
    session.shows("Read it.");
    session.shows("Read saved output out-1");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());

    let records = session_log(&workspace);
    let output = |call_id: &str| {
        let result = records
            .iter()
            .find(|record| {
                record["body"]["call_id"] == call_id && record["body"]["type"] == "tool_result"
            })
            .expect("a result");
        assert_eq!(result["body"]["status"], "done", "{result}");
        result["body"]["output"].as_str().unwrap().to_owned()
    };
    assert!(
        output("count").contains("The whole output is saved as out-1"),
        "{}",
        output("count")
    );
    assert!(
        output("read").starts_with("  1500\tline 1500\n"),
        "{}",
        output("read")
    );
    let id = records[0]["body"]["id"].as_str().unwrap();
    let saved = workspace
        .data()
        .join(format!("sessions/{id}.outputs/out-1"));
    assert!(fs::read_to_string(saved).unwrap().ends_with("line 3000\n"));
}

#[test]
fn saved_regression_an_ask_rule_requires_approval_before_opening_output() {
    let workspace = Workspace::new();
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions":{"ask":["read_output"]}}"#,
    );
    workspace.put("saved.json",r#"{"replies":[[{"tool_call":{"id":"read","name":"read_output","arguments":{"handle":"out-1"}}}],[{"text":"Finished.\n"}]]}"#);
    let mut session = Session::start(&workspace, Some(&workspace.0.join("saved.json")));
    session.type_until(b"Read\r", "Read saved output out-1");
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"n", "Finished.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(session_log(&workspace).iter().any(|r| {
        r["body"]["call_id"] == "read"
            && r["body"]["status"] == "not_run"
            && r["body"]["output"]
                .as_str()
                .is_some_and(|s| s.starts_with("Declined"))
    }));
}
