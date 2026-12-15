//! `find_files` through `axio ask` with the scripted provider: it runs
//! without approval inside the workspace, skips what Git ignores, starts
//! no process, answers to the approval rules by the folder it searches
//! and never names a path that a `read_file` or `find_files` deny rule
//! covers.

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
        "work/notes.txt",
        "work/src/main.rs",
        "work/src/lib.rs",
        "work/.hidden/tool.rs",
        "work/target/debug/build.rs",
        "work/secret/keys.txt",
        "work/secret/nested/deep.txt",
    ] {
        workspace.put(name, "x\n");
    }
    workspace
}

/// Runs the find fixture with no `PATH`, so the search cannot reach a
/// program even if it tried to start one.
fn find(workspace: &Workspace, rules: &[&str]) -> Output {
    run(workspace, "find.json", rules)
}

fn run(workspace: &Workspace, script: &str, rules: &[&str]) -> Output {
    let mut args = rules.to_vec();
    args.extend(["--json", "Find the files"]);
    let mut command = ask_command(workspace, Some(&fixture(script)), &args);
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

#[test]
fn deny_rules_keep_the_paths_they_cover_out_of_every_search() {
    let workspace = workspace();
    for rule in ["read_file:secret/**", "find_files:secret/**"] {
        let output = run(&workspace, "withheld.json", &["--deny", rule]);
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        let stdout = text(&output.stdout);
        for name in ["keys.txt", "deep.txt", "nested"] {
            assert!(
                !stdout.contains(name),
                "{rule} let {name} through: {stdout}"
            );
        }
        let events = events(&output);
        assert!(result(&events)["refusals"].as_array().unwrap().is_empty());
        assert_eq!(
            answer(&events, "all")["output"],
            ".gitignore\n.hidden/tool.rs\nnotes.txt\nsrc/lib.rs\nsrc/main.rs\n\
             [5 files match **. 1 folder withheld by deny rules.]",
            "{rule}"
        );
        let inside = answer(&events, "inside")["output"].as_str().unwrap();
        assert!(
            inside.starts_with("[No files match ** in secret. 1 folder withheld by deny rules."),
            "{rule}: {inside}"
        );
        assert_eq!(
            answer(&events, "count")["output"],
            "1 file matches **/*.txt. 1 folder withheld by deny rules.",
            "{rule}"
        );
    }

    // Listing a name is not reading the file, so an ask rule hides
    // nothing, and a search_files rule governs search_files alone.
    for rules in [
        ["--ask", "read_file:secret/**"],
        ["--deny", "search_files:secret/**"],
    ] {
        let output = run(&workspace, "withheld.json", &rules);
        let events = events(&output);
        assert!(result(&events)["refusals"].as_array().unwrap().is_empty());
        assert_eq!(
            answer(&events, "count")["output"],
            "3 files match **/*.txt.",
            "{rules:?}"
        );
        let all = answer(&events, "all")["output"].as_str().unwrap();
        assert!(
            all.contains("secret/keys.txt\nsecret/nested/deep.txt\n"),
            "{rules:?}: {all}"
        );
    }
}
