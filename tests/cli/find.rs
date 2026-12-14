//! `find_files` through `axio ask` with the scripted provider: it runs
//! without approval inside the workspace, skips what Git ignores, starts
//! no process and answers to the approval rules by the folder it searches.

use std::process::Output;

use serde_json::Value;

use super::{Workspace, ask_command, events, fixture, result, start, text};

/// A workspace that is its own repository, with ignored and hidden files
/// and a folder that rules can single out.
fn workspace() -> Workspace {
    let workspace = Workspace::new();
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    workspace.put("work/.gitignore", "target/\n");
    for name in [
        "work/src/main.rs",
        "work/src/lib.rs",
        "work/.hidden/tool.rs",
        "work/target/debug/build.rs",
        "work/secret/keys.txt",
    ] {
        workspace.put(name, "x\n");
    }
    workspace
}

/// Runs the find fixture with no `PATH`, so the search cannot reach a
/// program even if it tried to start one.
fn find(workspace: &Workspace, rules: &[&str]) -> Output {
    let mut args = rules.to_vec();
    args.extend(["--json", "Find the Rust files"]);
    let mut command = ask_command(workspace, Some(&fixture("find.json")), &args);
    command.env("PATH", "");
    start(&mut command)
        .wait_with_output()
        .expect("wait for axio")
}

/// The result item of a call, from the event stream.
fn answer<'e>(events: &'e [Value], call_id: &str) -> &'e Value {
    &events
        .iter()
        .find(|event| {
            event["type"] == "item.completed"
                && event["item"]["type"] == "tool_result"
                && event["item"]["call_id"] == call_id
        })
        .unwrap_or_else(|| panic!("no result for {call_id}"))["item"]
}

#[test]
fn ask_finds_files_without_approval_or_a_process_and_skips_ignored_ones() {
    let workspace = workspace();
    let output = find(&workspace, &[]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    let events = events(&output);
    assert!(result(&events)["refusals"].as_array().unwrap().is_empty());
    let found = answer(&events, "find-1");
    assert_eq!(found["status"], "done", "{found}");
    assert_eq!(
        found["output"],
        ".hidden/tool.rs\nsrc/lib.rs\nsrc/main.rs\n[3 files match **/*.rs.]"
    );
    let secret = answer(&events, "find-2");
    assert_eq!(secret["status"], "done", "{secret}");
    assert_eq!(
        secret["output"],
        "secret/keys.txt\n[1 file matches * in secret.]"
    );
    // A folder outside the workspace fails before any rule is asked.
    let outside = answer(&events, "find-3");
    assert_eq!(outside["status"], "failed", "{outside}");
    assert_eq!(
        outside["output"],
        "invalid: .. is outside the working directory, and searches stay inside it"
    );
}

#[test]
fn rules_refuse_searches_by_the_folder_they_search() {
    let workspace = workspace();
    let output = find(&workspace, &["--deny", "find_files:secret"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let events = events(&output);
    let refusals = result(&events)["refusals"].as_array().unwrap();
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    assert_eq!(refusals[0]["call_id"], "find-2");
    assert_eq!(
        refusals[0]["reason"],
        "the rule deny find_files:secret forbids it"
    );
    assert_eq!(answer(&events, "find-1")["status"], "done");
    assert_eq!(answer(&events, "find-2")["status"], "not_run");

    let output = find(&workspace, &["--deny", "find_files"]);
    let all = super::events(&output);
    let refused: Vec<&Value> = result(&all)["refusals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|refusal| &refusal["call_id"])
        .collect();
    assert_eq!(refused, ["find-1", "find-2"]);
    assert_eq!(answer(&all, "find-3")["status"], "failed");
}
