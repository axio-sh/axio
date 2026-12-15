//! `axio config`: the settings that apply here, where each comes from and
//! whether the project's files apply, without values that could be
//! secret.

use serde_json::Value;

use super::settings::decide;
use super::{Workspace, axio_in, text};

const USER: &str = r#"{
  "model": "openai/user-model",
  "permissions": { "allow": ["read_file"], "deny": ["shell:rm *"] },
  "endpoints": { "lab": { "base_url": "https://secret.example/v1", "models": ["m"], "key_variable": "LAB_SECRET_KEY" } },
  "compaction": { "thresholds": { "openai/user-model": 5000 } }
}"#;
const PROJECT: &str = r#"{ "model": "openai/project-model", "reasoning": "high" }"#;

fn workspace() -> Workspace {
    let workspace = Workspace::new();
    workspace.put("data/user-settings.json", USER);
    workspace.put("work/.axio/project-settings.json", PROJECT);
    workspace
}

fn run(workspace: &Workspace, args: &[&str]) -> (bool, String, String) {
    let output = axio_in(workspace, args).output().unwrap();
    (
        output.status.success(),
        text(&output.stdout),
        text(&output.stderr),
    )
}

fn json(out: &str) -> Value {
    serde_json::from_str(out.trim()).unwrap()
}

#[test]
fn config_lists_each_setting_with_its_origin_and_the_project_trust() {
    let workspace = workspace();
    let (ok, out, error) = run(&workspace, &["config"]);
    assert!(ok, "{error}");
    assert!(
        out.contains(
            "Precedence, highest first: flag, environment, local, project, user, default."
        ),
        "{out}"
    );
    assert!(
        out.contains("model: openai/user-model (user, ~/data/user-settings.json)"),
        "{out}"
    );
    assert!(out.contains("reasoning: not set"), "{out}");
    assert!(out.contains("Project trust: not trusted yet"), "{out}");
    assert!(
        out.contains("Not applied: model, reasoning from .axio/project-settings.json"),
        "{out}"
    );
    assert!(out.contains("permissions.allow: 1 rule (user)"), "{out}");
    assert!(out.contains("endpoints: 1 defined (user)"), "{out}");
    assert!(
        out.contains("instructions.max_file_bytes: ") && out.contains("(default)"),
        "{out}"
    );
    for secret in ["secret.example", "LAB_SECRET_KEY", "lab", "shell:rm"] {
        assert!(!out.contains(secret), "{secret} in {out}");
    }

    // Trusting the folder applies its values, and flags and the
    // environment sit above every file.
    decide(&workspace, true);
    let (ok, out, error) = run(&workspace, &["config"]);
    assert!(ok, "{error}");
    assert!(out.contains("Project trust: trusted"), "{out}");
    assert!(
        out.contains("model: openai/project-model (project, .axio/project-settings.json)"),
        "{out}"
    );
    let output = axio_in(&workspace, &["config", "get", "model"])
        .env("AXIO_MODEL", "openai/env-model")
        .output()
        .unwrap();
    assert_eq!(
        text(&output.stdout),
        "model: openai/env-model (environment)\n"
    );
}

#[test]
fn config_json_and_get_report_the_same_settings() {
    let workspace = workspace();
    let (ok, out, error) = run(&workspace, &["config", "--json"]);
    assert!(ok, "{error}");
    let all = json(&out);
    assert_eq!(all["trust"], "not trusted yet");
    assert_eq!(all["precedence"][0], "flag");
    let model = all["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setting| setting["key"] == "model")
        .unwrap()
        .clone();
    assert_eq!(model["value"], "openai/user-model");
    assert_eq!(model["layer"], "user");
    assert_eq!(model["file"], "~/data/user-settings.json");
    for secret in ["secret.example", "LAB_SECRET_KEY", "shell:rm"] {
        assert!(!out.contains(secret), "{secret} in {out}");
    }

    let (ok, out, _) = run(&workspace, &["config", "get", "model", "--json"]);
    assert!(ok);
    assert_eq!(json(&out), model);
    let (ok, out, _) = run(&workspace, &["config", "get", "permissions.deny", "--json"]);
    assert!(ok);
    let deny = json(&out);
    assert_eq!(deny["count"], 1);
    assert_eq!(deny["layers"][0], "user");
    assert!(deny.get("value").is_none(), "{deny}");
}

#[test]
fn config_refuses_unknown_settings_and_arguments_without_echoing_them() {
    let workspace = workspace();
    let (ok, out, error) = run(&workspace, &["config", "get", "modle"]);
    assert!(!ok);
    assert!(out.is_empty());
    assert!(error.contains("Did you mean model?"), "{error}");
    assert!(!error.contains("modle"), "{error}");
    let (ok, _, error) = run(&workspace, &["config", "set", "model", "x"]);
    assert!(!ok);
    assert!(error.contains("axio config --help"), "{error}");
    let (ok, out, _) = run(&workspace, &["config", "--help"]);
    assert!(ok);
    assert!(out.starts_with("Usage: axio config"), "{out}");
    // Nothing is written: no trust record appears.
    assert!(!workspace.0.join("data/trusted-folders.json").exists());
}
