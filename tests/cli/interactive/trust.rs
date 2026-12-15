//! The trust question for a folder's settings: what it lists, what each
//! answer applies and records, and that it is asked once per folder.

use std::fs;

use serde_json::Value;

use super::super::server::{Reply, Server};
use super::super::{DEV_KEY, ENDPOINT, KEY, TEXT, Workspace, request_parts};
use super::{AFTER_GUARD, PROPOSAL, Session, edit_script};

const QUESTION: &str = "Trust the settings in this folder?";

/// Settings that deny the script's edit, and an allow rule a project may
/// not set.
fn project_settings(workspace: &Workspace) {
    workspace.put(
        "work/.axio/project-settings.json",
        r#"{"permissions": {"allow": ["shell"], "deny": ["edit_file:notes.txt"]}}"#,
    );
}

/// The decision recorded for the workspace's folder, if any.
fn recorded(workspace: &Workspace) -> Option<bool> {
    let text = fs::read_to_string(workspace.data().join("trusted-folders.json")).ok()?;
    let record: Value = serde_json::from_str(&text).unwrap();
    let folder = fs::canonicalize(workspace.work()).unwrap();
    record["folders"][folder.to_str().unwrap()]["trusted"].as_bool()
}

/// The names in the workspace's folder, sorted.
fn names(workspace: &Workspace) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(workspace.work())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn trusting_a_folder_lists_what_would_apply_and_applies_only_what_narrows() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    project_settings(&workspace);
    let mut session = Session::start(&workspace, Some(&script));
    session.shows(QUESTION);
    let contents = session.contents();
    assert!(
        contents.contains(".axio/project-settings.json would set"),
        "{contents}"
    );
    assert!(
        contents.contains(r#"permissions.deny = "edit_file:notes.txt""#),
        "{contents}"
    );
    // The allow rule is not offered, and one notice says why.
    assert!(!contents.contains("permissions.allow ="), "{contents}");
    assert!(contents.contains("Ignored permissions.allow"), "{contents}");
    // The question says that trust also lets Git run, and how.
    assert!(
        contents
            .contains("\nTrusting also lets Axio run Git here, with fsmonitor and filters off.\n"),
        "{contents}"
    );
    assert_eq!(recorded(&workspace), None);

    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"y", "Trusted this folder.");
    // The deny rule applies: the edit is refused without asking.
    session.type_until(b"Finish the notes\r", "Refused: ");
    session.shows("Done.");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
    assert_eq!(recorded(&workspace), Some(true));
    // The decision is kept outside the repository, which gains nothing.
    assert_eq!(names(&workspace), [".axio", "notes.txt"]);

    // Asked once: the next session applies the settings without asking.
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Finish the notes\r", "Refused: ");
    session.shows("Done.");
    assert!(!session.contents().contains(QUESTION));
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
}

#[test]
fn declining_keeps_the_settings_off_and_is_not_asked_again() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    project_settings(&workspace);
    let mut session = Session::start(&workspace, Some(&script));
    session.shows(QUESTION);
    std::thread::sleep(AFTER_GUARD);
    // No is highlighted, so Enter declines.
    session.type_until(b"\r", "This folder's settings stay off.");
    // The deny rule does not apply: the edit asks as by default.
    session.type_until(b"Finish the notes\r", PROPOSAL);
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"n", "Done.");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(recorded(&workspace), Some(false));

    let mut session = Session::start(&workspace, Some(&script));
    // The notice wraps at the terminal's width.
    session.shows("Not applied: permissions.deny from .axio/project-settings.json");
    assert!(!session.contents().contains(QUESTION));
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn escape_leaves_the_question_for_the_next_session() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    project_settings(&workspace);
    let mut session = Session::start(&workspace, Some(&script));
    session.shows(QUESTION);
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"\x1b", "Axio asks again next time.");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(recorded(&workspace), None);
    assert!(!workspace.data().join("trusted-folders.json").exists());

    let mut session = Session::start(&workspace, Some(&script));
    session.shows(QUESTION);
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"\x1b", "Axio asks again next time.");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn a_trusted_folder_can_choose_the_model_the_session_lacked() {
    let workspace = Workspace::new();
    workspace.put(
        "work/.axio/project-settings.json",
        r#"{"model": "project-model"}"#,
    );
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let url = server.url();
    let vars = [(DEV_KEY, KEY), (ENDPOINT, url.as_str())];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    session.shows(QUESTION);
    assert!(!session.contents().contains("No model is configured"));
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"y", "Trusted this folder.");
    session.type_until(b"Say hello\r", "Hello, world.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    let (_, body) = request_parts(&server.request());
    server.closed();
    assert_eq!(body["model"], "project-model");
}

#[test]
fn a_trusted_folder_is_asked_about_again_when_its_shared_settings_change() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    project_settings(&workspace);
    let mut session = Session::start(&workspace, Some(&script));
    session.shows(QUESTION);
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"y", "Trusted this folder.");
    session.send(b"\x04");
    assert!(session.exit().success());

    // A pull changes the shared file: the question lists the new
    // settings and says why it asks again. Esc keeps them off.
    workspace.put(
        "work/.axio/project-settings.json",
        r#"{"permissions": {"deny": ["shell"]}}"#,
    );
    let mut session = Session::start(&workspace, Some(&script));
    session.shows(QUESTION);
    session.shows("changed since you last answered");
    let contents = session.contents();
    assert!(
        contents.contains(r#"permissions.deny = "shell""#),
        "{contents}"
    );
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"\x1b", "Axio asks again next time.");
    // The edit is not denied by the old settings: it asks as by default.
    session.type_until(b"Finish the notes\r", PROPOSAL);
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"n", "Done.");
    session.send(b"\x04");
    assert!(session.exit().success());

    // Asked again, and trusted for the new settings, it is not asked
    // after that.
    let mut session = Session::start(&workspace, Some(&script));
    session.shows(QUESTION);
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"y", "Trusted this folder.");
    session.send(b"\x04");
    assert!(session.exit().success());
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Finish the notes\r", PROPOSAL);
    assert!(!session.contents().contains(QUESTION));
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"n", "Done.");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(recorded(&workspace), Some(true));
}

#[test]
fn a_decision_recorded_without_its_settings_is_asked_about_once() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    project_settings(&workspace);
    let folder = fs::canonicalize(workspace.work()).unwrap();
    let record = serde_json::json!({
        "format": 1,
        "folders": { folder.to_str().unwrap(): { "trusted": true } },
    });
    workspace.put("data/trusted-folders.json", &record.to_string());
    let mut session = Session::start(&workspace, Some(&script));
    session.shows(QUESTION);
    session.shows("did not record which settings");
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"y", "Trusted this folder.");
    session.send(b"\x04");
    assert!(session.exit().success());

    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Finish the notes\r", "Refused: ");
    session.shows("Done.");
    assert!(!session.contents().contains(QUESTION));
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn an_unusable_trust_record_is_reported_and_not_asked_about() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    project_settings(&workspace);
    workspace.put("data/trusted-folders.json", "{\"folders\": ");
    let mut session = Session::start(&workspace, Some(&script));
    session.shows("Could not use the trust decisions");
    session.shows("Not applied: permissions.deny");
    assert!(!session.contents().contains(QUESTION));
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(workspace.get("data/trusted-folders.json"), "{\"folders\": ");
}

#[test]
fn a_trusted_folder_is_asked_about_again_when_only_its_local_overrides_change() {
    let workspace = Workspace::new();
    let script = edit_script(&workspace);
    project_settings(&workspace);
    workspace.put(
        "work/.axio/local-settings.json",
        r#"{"permissions": {"ask": ["shell"]}}"#,
    );
    let mut session = Session::start(&workspace, Some(&script));
    session.shows(QUESTION);
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"y", "Trusted this folder.");
    session.send(b"\x04");
    assert!(session.exit().success());

    workspace.put(
        "work/.axio/local-settings.json",
        r#"{"permissions": {"ask": ["shell"], "deny": ["shell"]}}"#,
    );
    let mut session = Session::start(&workspace, Some(&script));
    session.shows(QUESTION);
    session.shows("changed since you last answered");
    let contents = session.contents();
    assert!(
        contents.contains(".axio/local-settings.json would set"),
        "{contents}"
    );
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"\x1b", "Axio asks again next time.");
    session.send(b"\x04");
    assert!(session.exit().success());
}
