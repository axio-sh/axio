//! `search_files` through `axio ask` with the scripted provider: it runs
//! without approval inside the workspace, skips what Git ignores and
//! binary files, starts no process, answers to the approval rules by the
//! folder or file it searches, never reads or names a file that a
//! `read_file` or `search_files` deny rule covers and never reads one
//! that a `read_file` ask rule guards.

use std::process::Output;

use serde_json::Value;

use super::{Workspace, ask_command, events, fixture, result, start, text};

/// A workspace that is its own repository, with ignored, hidden and
/// binary files and a folder that rules can single out.
fn workspace() -> Workspace {
    let workspace = Workspace::new();
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    workspace.put("work/.gitignore", "target/\n");
    for (name, contents) in [
        ("work/notes.txt", "x\n"),
        ("work/src/lib.rs", "pub fn parse() {}\n"),
        ("work/.hidden/tool.rs", "fn parse(args: &[String]) {}\n"),
        ("work/target/debug/gen.rs", "fn parse() {}\n"),
        ("work/image.bin", "fn parse(\0"),
        ("work/secret/keys.txt", "x = hunter2\n"),
        ("work/secret/nested/deep.txt", "x\n"),
    ] {
        workspace.put(name, contents);
    }
    workspace
}

/// Runs a fixture with no `PATH`, so the search cannot reach a program
/// even if it tried to start one.
fn run(workspace: &Workspace, script: &str, rules: &[&str]) -> Output {
    let mut args = rules.to_vec();
    args.extend(["--json", "Search the files"]);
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
fn ask_searches_file_contents_without_approval_or_a_process() {
    let workspace = workspace();
    let output = run(&workspace, "search.json", &[]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    let events = events(&output);
    assert!(result(&events)["refusals"].as_array().unwrap().is_empty());
    let found = answer(&events, "search-1");
    assert_eq!(found["status"], "done", "{found}");
    assert_eq!(
        found["output"],
        ".hidden/tool.rs\n1:fn parse(args: &[String]) {}\nsrc/lib.rs\n1:pub fn parse() {}\n\
         [2 lines in 2 files match fn parse(. 1 binary file was skipped.]"
    );
    let secret = answer(&events, "search-2");
    assert_eq!(secret["status"], "done", "{secret}");
    assert_eq!(
        secret["output"],
        "secret/keys.txt\n1:x = hunter2\nsecret/nested/deep.txt\n1:x\n[2 lines in 2 files \
         match ^x in secret.]"
    );
    // A folder outside the workspace fails before any rule is asked.
    let outside = answer(&events, "search-3");
    assert_eq!(outside["status"], "failed", "{outside}");
    assert_eq!(
        outside["output"],
        "invalid: .. is outside the working directory, and searches stay inside it"
    );
}

#[test]
fn rules_refuse_searches_by_the_folder_they_search() {
    let workspace = workspace();
    let output = run(
        &workspace,
        "search.json",
        &["--deny", "search_files:secret"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let events = events(&output);
    let refusals = result(&events)["refusals"].as_array().unwrap();
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    assert_eq!(refusals[0]["call_id"], "search-2");
    assert_eq!(
        refusals[0]["reason"],
        "the rule deny search_files:secret forbids it"
    );
    assert_eq!(answer(&events, "search-1")["status"], "done");
    assert_eq!(answer(&events, "search-2")["status"], "not_run");
}

#[test]
fn deny_rules_keep_the_files_they_cover_out_of_every_search() {
    let workspace = workspace();
    for rule in ["read_file:secret/**", "search_files:secret/**"] {
        let output = run(&workspace, "search-withheld.json", &["--deny", rule]);
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        let stdout = text(&output.stdout);
        for leak in ["hunter2", "deep.txt", "nested"] {
            assert!(
                !stdout.contains(leak),
                "{rule} let {leak} through: {stdout}"
            );
        }
        let events = events(&output);
        // The search tool's own rule refuses a search of a file it covers
        // before it runs; a read_file rule leaves the search to withhold
        // it.
        let refused: Vec<&Value> = result(&events)["refusals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|refusal| &refusal["call_id"])
            .collect();
        let own = rule.starts_with("search_files");
        assert_eq!(refused, if own { vec!["file"] } else { vec![] }, "{rule}");
        assert_eq!(
            answer(&events, "all")["output"],
            "notes.txt\n1:x\n[1 line in 1 file matches x. 1 folder withheld by deny rules was \
             not searched. 1 binary file was skipped.]",
            "{rule}"
        );
        for (call, path, withheld) in [
            ("inside", "secret", "1 folder"),
            ("file", "secret/keys.txt", "1 file"),
        ] {
            if own && call == "file" {
                assert_eq!(answer(&events, call)["status"], "not_run");
                continue;
            }
            let output = answer(&events, call)["output"].as_str().unwrap();
            assert!(
                output.starts_with(&format!(
                    "[No lines match x in {path}. {withheld} withheld by deny rules was not \
                     searched."
                )),
                "{rule}: {output}"
            );
        }
        assert_eq!(
            answer(&events, "count")["output"],
            "notes.txt:1\n[1 line in 1 file matches x. 1 folder withheld by deny rules was not \
             searched. 1 binary file was skipped.]",
            "{rule}"
        );
    }

    // A find_files rule governs find_files alone, so a search reads what
    // read_file could.
    let unruled = events(&run(&workspace, "search-withheld.json", &[]));
    let output = run(
        &workspace,
        "search-withheld.json",
        &["--deny", "find_files:secret/**"],
    );
    let events = events(&output);
    assert!(result(&events)["refusals"].as_array().unwrap().is_empty());
    for call in ["all", "inside", "file", "count"] {
        assert_eq!(
            answer(&events, call)["output"],
            answer(&unruled, call)["output"],
            "{call}"
        );
    }
    assert!(
        answer(&events, "all")["output"]
            .as_str()
            .unwrap()
            .contains("secret/keys.txt\n1:x = hunter2\n")
    );
}

#[test]
fn ask_rules_keep_the_lines_of_the_files_they_guard_unread() {
    let workspace = workspace();
    let output = run(
        &workspace,
        "search-withheld.json",
        &["--ask", "read_file:secret/**"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(!text(&output.stdout).contains("hunter2"));
    let events = events(&output);
    assert!(result(&events)["refusals"].as_array().unwrap().is_empty());
    assert_eq!(
        answer(&events, "all")["output"],
        "notes.txt\n1:x\n[1 line in 1 file matches x. 2 files were not searched, since reading \
         them needs approval; read them with read_file. 1 binary file was skipped.]"
    );
    let inside = answer(&events, "inside")["output"].as_str().unwrap();
    assert!(
        inside.starts_with(
            "[No lines match x in secret. 2 files were not searched, since reading them needs \
             approval"
        ),
        "{inside}"
    );
}
