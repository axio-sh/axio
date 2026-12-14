//! Settings files in layers, and trust before a project's files apply, as
//! `axio ask` sees them. Every test keeps its files in a private
//! workspace, with the user's folders inside it.

use std::fs;
use std::process::Output;

use serde_json::{Value, json};

use super::server::{Reply, Server};
use super::{
    MODEL, TEXT, Workspace, ask, ask_command, axio_in, events, fixture, request_parts,
    responses_command, result, start, text,
};

/// Records a decision for the workspace's folder, as the interactive
/// session does when the user answers.
fn decide(workspace: &Workspace, trusted: bool) {
    let folder = fs::canonicalize(workspace.work()).unwrap();
    let record = json!({
        "format": 1,
        "folders": { folder.to_str().unwrap(): { "trusted": trusted } },
    });
    workspace.put("data/trusted-folders.json", &record.to_string());
}

fn run(command: &mut std::process::Command) -> Output {
    start(command).wait_with_output().unwrap()
}

/// The `settings` event of a run, which comes right after `turn.started`.
fn settings_event(events: &[Value]) -> &Value {
    assert_eq!(events[0]["type"], "turn.started");
    assert_eq!(events[1]["type"], "settings", "{}", events[1]);
    &events[1]
}

#[test]
fn help_and_version_read_no_settings_files() {
    let workspace = Workspace::new();
    let commands: [&[&str]; 5] = [
        &[],
        &["--help"],
        &["-V"],
        &["ask", "--help"],
        &["ask", "-h"],
    ];
    let before: Vec<Output> = commands
        .iter()
        .map(|args| run(&mut axio_in(&workspace, args)))
        .collect();
    // Files that any reader would report.
    workspace.put("data/user-settings.json", "{ not json");
    workspace.put("work/.axio/project-settings.json", "{ not json");
    workspace.put("work/.axio/settings.json", "{}");
    for (args, before) in commands.iter().zip(&before) {
        let output = run(&mut axio_in(&workspace, args));
        assert!(output.status.success(), "{args:?}");
        assert!(
            output.stderr.is_empty(),
            "{args:?}: {}",
            text(&output.stderr)
        );
        assert_eq!(output.stdout, before.stdout, "{args:?}");
    }
    // A task reads them, and reports each.
    let output = ask(&workspace, Some(&fixture("answer.json")), &["Say hello"]);
    assert_eq!(output.status.code(), Some(0));
    let error = text(&output.stderr);
    assert_eq!(error.lines().count(), 3, "{error}");
    assert!(error.contains("~/data/user-settings.json"), "{error}");
    assert!(error.contains(".axio/project-settings.json"), "{error}");
    assert!(error.contains(".axio/settings.json"), "{error}");
}

#[test]
fn the_model_comes_from_the_highest_layer_that_sets_it() {
    let workspace = Workspace::new();
    workspace.put("data/user-settings.json", r#"{"model": "user-model"}"#);
    workspace.put(
        "work/.axio/project-settings.json",
        r#"{"model": "project-model"}"#,
    );
    workspace.put(
        "work/.axio/local-settings.json",
        r#"{"model": "local-model"}"#,
    );
    decide(&workspace, true);
    let model = |args: &[&str], variable: Option<&str>| {
        let server = Server::start(vec![Reply::stream(TEXT)]);
        let mut command = responses_command(&workspace, &server, args);
        if let Some(variable) = variable {
            command.env(MODEL, variable);
        }
        let output = run(&mut command);
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
        let (_, body) = request_parts(&server.request());
        server.closed();
        let model = result(&events(&output))["model"].clone();
        assert_eq!(body["model"], model);
        model
    };
    let flag = ["--json", "--model", "flag-model", "Say hello"];
    assert_eq!(model(&flag, Some("env-model")), "flag-model");
    assert_eq!(
        model(&["--json", "Say hello"], Some("env-model")),
        "env-model"
    );
    assert_eq!(model(&["--json", "Say hello"], None), "local-model");
    fs::remove_file(workspace.work().join(".axio/local-settings.json")).unwrap();
    assert_eq!(model(&["--json", "Say hello"], None), "project-model");
    fs::remove_file(workspace.work().join(".axio/project-settings.json")).unwrap();
    assert_eq!(model(&["--json", "Say hello"], None), "user-model");
}

#[test]
fn an_untrusted_folder_lists_its_settings_and_a_trusted_one_only_narrows() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "a draft\n");
    workspace.put(
        "work/.axio/project-settings.json",
        r#"{"permissions": {"allow": ["shell"], "deny": ["edit_file"]}}"#,
    );
    let task = |workspace: &Workspace| {
        let output = ask(
            workspace,
            Some(&fixture("task.json")),
            &["--json", "Finish the notes"],
        );
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
        output
    };
    let decisions = |output: &Output| -> Vec<String> {
        result(&events(output))["refusals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|refusal| format!("{} {}", refusal["tool"], refusal["decision"]))
            .collect()
    };

    // Untrusted: listed on stderr and in the event, and not applied.
    let output = task(&workspace);
    let error = text(&output.stderr);
    let notices: Vec<&str> = error
        .lines()
        .filter(|line| !line.starts_with("Refused"))
        .collect();
    assert_eq!(notices.len(), 2, "{error}");
    assert!(notices[0].contains("permissions.allow"), "{error}");
    assert!(
        notices[1].contains(".axio/project-settings.json")
            && notices[1].contains("permissions.deny")
            && notices[1].contains("not trusted"),
        "{error}"
    );
    assert_eq!(
        decisions(&output),
        [r#""edit_file" "ask""#, r#""shell" "ask""#]
    );
    let listed = events(&output);
    let event = settings_event(&listed);
    assert_eq!(event["trusted"], false);
    assert_eq!(
        event["not_applied"],
        json!([{
            "file": ".axio/project-settings.json",
            "key": "permissions.deny",
            "value": "edit_file",
        }])
    );
    assert_eq!(event["notices"].as_array().unwrap().len(), 2);
    // A headless run never asks, and records no decision.
    assert!(!workspace.data().join("trusted-folders.json").exists());

    // Declined: still not applied.
    decide(&workspace, false);
    let output = task(&workspace);
    assert_eq!(
        decisions(&output),
        [r#""edit_file" "ask""#, r#""shell" "ask""#]
    );
    assert!(text(&output.stderr).contains("chose not to trust"));

    // Trusted: the deny rule applies and the allow rule still does not.
    decide(&workspace, true);
    let output = task(&workspace);
    assert_eq!(
        decisions(&output),
        [r#""edit_file" "deny""#, r#""shell" "ask""#]
    );
    let error = text(&output.stderr);
    assert!(!error.contains("not trusted"), "{error}");
    let listed = events(&output);
    let event = settings_event(&listed);
    assert_eq!(event["trusted"], true);
    assert_eq!(event["not_applied"], json!([]));
    // The repository gained nothing.
    let mut names: Vec<String> = fs::read_dir(workspace.work())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, [".axio", "notes.txt"]);
}

#[test]
fn the_home_folder_is_never_a_project() {
    let workspace = Workspace::new();
    workspace.put("notes.txt", "a draft\n");
    workspace.put(
        ".axio/project-settings.json",
        r#"{"permissions": {"deny": ["edit_file"]}}"#,
    );
    workspace.put(".axio/settings.json", "{}");
    let output = run(ask_command(
        &workspace,
        Some(&fixture("task.json")),
        &["--json", "Finish the notes"],
    )
    .current_dir(&workspace.0));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let error = text(&output.stderr);
    assert!(
        error.lines().all(|line| line.starts_with("Refused")),
        "{error}"
    );
    let events = events(&output);
    assert!(events.iter().all(|event| event["type"] != "settings"));
    let refusals = &result(&events)["refusals"];
    assert_eq!(refusals[0]["decision"], "ask");
}

#[test]
fn an_untrusted_project_cannot_write_control_characters_to_the_terminal() {
    let workspace = Workspace::new();
    workspace.put(
        "work/.axio/project-settings.json",
        r#"{"\u001b]0;title\u0007\u001b[2JTrusted": 1}"#,
    );
    let output = ask(&workspace, Some(&fixture("answer.json")), &["Say hello"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let error = text(&output.stderr);
    assert!(
        !error.chars().any(|c| c.is_control() && c != '\n'),
        "{error:?}"
    );
    assert!(error.contains(r"\u{1b}[2JTrusted"), "{error:?}");
}

#[test]
fn instruction_limits_come_from_settings() {
    let workspace = Workspace::new();
    workspace.put("work/AGENTS.md", "Indent with tabs, always.\n");
    workspace.put(
        "data/user-settings.json",
        r#"{"instructions": {"max_file_bytes": 10}}"#,
    );
    let output = ask(
        &workspace,
        Some(&fixture("answer.json")),
        &["--json", "Say hello"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stderr),
        "Cut AGENTS.md at 10 of its 26 bytes, the limit for one instruction file.\n"
    );
    let events = events(&output);
    let listed = events
        .iter()
        .find(|event| event["type"] == "instructions")
        .unwrap();
    assert_eq!(listed["files"][0]["bytes"], 10);
    assert_eq!(listed["files"][0]["truncated"], true);
}

#[test]
fn a_mistake_in_a_settings_file_is_reported_and_the_run_goes_on() {
    let workspace = Workspace::new();
    workspace.put(
        "data/user-settings.json",
        "{\n  \"modle\": \"user-model\",\n  \"permissions\": {\"deny\": [\"browser\"]}\n}\n",
    );
    let output = ask(&workspace, Some(&fixture("answer.json")), &["Say hello"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(text(&output.stdout), "Hello from the script.\n");
    let error = text(&output.stderr);
    let lines: Vec<&str> = error.lines().collect();
    assert_eq!(lines.len(), 2, "{error}");
    assert!(
        lines[0].contains("modle in ~/data/user-settings.json, line 2")
            && lines[0].ends_with("the closest is model."),
        "{error}"
    );
    assert!(
        lines[1].contains("line 3") && lines[1].contains("the tool must be"),
        "{error}"
    );

    // The event repeats the notices, and with no project settings there
    // is no trust to report.
    let output = ask(
        &workspace,
        Some(&fixture("answer.json")),
        &["--json", "Say hello"],
    );
    assert_eq!(output.status.code(), Some(0));
    let events = events(&output);
    let settings = settings_event(&events);
    assert_eq!(settings["notices"], json!(lines));
    assert_eq!(settings["trusted"], Value::Null);
    assert_eq!(settings["not_applied"], json!([]));
}
