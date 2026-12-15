//! Saved command output with `axio ask`: a cut result names a handle, and
//! `read_output` reads the whole output back by range or search, in the
//! same run and after the session is continued.

use std::fs;
use std::process::Output;

use serde_json::{Value, json};

use super::{Workspace, ask, events, result, text};

/// A command that prints `line 1` to `line 3000`, and the rule that
/// allows it.
fn counter(workspace: &Workspace) -> (&'static str, &'static str) {
    if cfg!(windows) {
        workspace.put(
            "work/count.cmd",
            "@for /L %%i in (1,1,3000) do @echo line %%i\r\n",
        );
        ("count.cmd", "shell:count.cmd")
    } else {
        workspace.put(
            "work/count.sh",
            "i=1; while [ $i -le 3000 ]; do echo line $i; i=$((i+1)); done\n",
        );
        ("sh count.sh", "shell:sh count.sh")
    }
}

fn script(workspace: &Workspace, name: &str, replies: Value) -> std::path::PathBuf {
    workspace.put(name, &json!({ "replies": replies }).to_string());
    workspace.0.join(name)
}

fn call(id: &str, name: &str, arguments: Value) -> Value {
    json!({"tool_call": {"id": id, "name": name, "arguments": arguments}})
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
fn cut_output_is_read_back_by_range_and_search_and_after_a_resume() {
    let workspace = Workspace::new();
    let (command, rule) = counter(&workspace);
    let first = script(
        &workspace,
        "first.json",
        json!([
            [call("count", "shell", json!({"command": command}))],
            [
                call("range", "read_output", json!({"handle": "out-1", "offset": 1500, "limit": 2})),
                call("search", "read_output", json!({"handle": "out-1", "pattern": "^line 2999$"})),
            ],
            [{"text": "Done.\n"}],
        ]),
    );
    let output = ask(
        &workspace,
        Some(&first),
        &["--json", "--allow", rule, "Count"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let id = result(&events(&output))["session"]
        .as_str()
        .unwrap()
        .to_owned();
    let results = tool_results(&output);
    assert_eq!(results.len(), 3, "{results:?}");
    let (_, status, counted) = &results[0];
    assert_eq!(status, "done");
    assert!(
        counted.contains("The whole output is saved as out-1: read it with read_output"),
        "{counted}"
    );
    assert!(!counted.contains("line 1500\n"), "{counted}");
    // Read-only calls run without a rule, as reads inside the workspace do.
    assert_eq!(
        results[1],
        (
            "range".into(),
            "done".into(),
            "  1500\tline 1500\n  1501\tline 1501\n\
             [Lines 1500-1501 of 3000 in out-1. 1499 more lines: read again with offset 1502.]"
                .into()
        )
    );
    assert_eq!(
        results[2].2,
        "2999:line 2999\n[1 matching line from line 1 to the end of out-1.]"
    );
    let saved = workspace
        .0
        .join(format!("data/sessions/{id}.outputs/out-1"));
    let bytes = fs::read(&saved).unwrap();
    assert!(
        String::from_utf8(bytes)
            .unwrap()
            .replace("\r\n", "\n")
            .ends_with("line 3000\n")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode(&saved) & 0o777, 0o600);
        assert_eq!(mode(saved.parent().unwrap()) & 0o777, 0o700);
    }

    // A continued session reads what an earlier run saved, and only that.
    let second = script(
        &workspace,
        "second.json",
        json!([
            [
                call("again", "read_output", json!({"handle": "out-1", "offset": 3000})),
                call("missing", "read_output", json!({"handle": "out-2"})),
                call("outside", "read_output", json!({"handle": "../../secret"})),
            ],
            [{"text": "Done.\n"}],
        ]),
    );
    let output = ask(
        &workspace,
        Some(&second),
        &["--json", "--continue", "Again"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(result(&events(&output))["session"], id.as_str());
    let results = tool_results(&output);
    assert_eq!(
        results[0].2,
        "  3000\tline 3000\n[Lines 3000-3000 of 3000 in out-1, the end of the output.]"
    );
    assert_eq!(
        results[1],
        (
            "missing".into(),
            "failed".into(),
            "missing: no output is saved as out-2 in this session".into()
        )
    );
    assert_eq!(results[2].1, "failed");
    assert!(results[2].2.starts_with("invalid: "), "{results:?}");

    // Neither a denial nor a request for approval may disclose output headlessly.
    for flag in ["--ask", "--deny"] {
        let output = ask(
            &workspace,
            Some(&second),
            &["--json", "--continue", flag, "read_output", "Again"],
        );
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        let events = events(&output);
        let refusals = &result(&events)["refusals"];
        assert_eq!(refusals.as_array().unwrap().len(), 3, "{refusals}");
    }
}

#[test]
fn saved_regression_patterned_rules_stop_before_running_a_prompt() {
    let workspace = Workspace::new();
    for flag in ["--deny", "--ask"] {
        let output = ask(&workspace, None, &[flag, "read_output:*", "hello"]);
        assert_eq!(output.status.code(), Some(2));
        assert!(
            text(&output.stderr).contains("does not take a pattern"),
            "{}",
            text(&output.stderr)
        );
    }
}

#[test]
fn saved_regression_settings_never_drop_a_patterned_restriction() {
    for kind in ["deny", "ask"] {
        let workspace = Workspace::new();
        workspace.put(
            "data/user-settings.json",
            &json!({"permissions":{(kind):["read_output:*"]}}).to_string(),
        );
        let reply = script(
            &workspace,
            "read.json",
            json!([
                [call("read", "read_output", json!({"handle":"out-1"}))],
                [{"text":"Done."}]
            ]),
        );
        let output = ask(&workspace, Some(&reply), &["--json", "Read"]);
        assert!(
            text(&output.stderr).contains("read_output"),
            "{}",
            text(&output.stderr)
        );
        assert_eq!(
            result(&events(&output))["refusals"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
}
