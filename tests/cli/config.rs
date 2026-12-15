//! `axio config`: the settings that apply here, where each comes from and
//! whether the project's files apply, without values that could be
//! secret.

use axio_runtime::settings::{Shape, supported};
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
    assert!(out.contains("turn.max_steps: 200 (default)"), "{out}");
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
fn config_and_get_report_every_supported_setting_in_its_shape() {
    let workspace = workspace();
    let names: Vec<&str> = supported().map(|(name, _)| name).collect();
    let (ok, out, error) = run(&workspace, &["config", "--json"]);
    assert!(ok, "{error}");
    let all = json(&out);
    let settings = all["settings"].as_array().unwrap();
    let listed: Vec<&str> = settings
        .iter()
        .map(|setting| setting["key"].as_str().unwrap())
        .collect();
    assert_eq!(listed, names);

    let (ok, plain, error) = run(&workspace, &["config"]);
    assert!(ok, "{error}");
    let plain: Vec<&str> = plain.lines().collect();
    for ((name, shape), setting) in supported().zip(settings) {
        // A list is shown as a count with its layers, never its entries.
        match shape {
            Shape::Value => {
                assert!(setting.get("value").is_some(), "{setting}");
                assert!(setting.get("count").is_none(), "{setting}");
            }
            Shape::Rules | Shape::Endpoints | Shape::Thresholds => {
                assert!(setting["count"].is_u64(), "{setting}");
                assert!(setting["layers"].is_array(), "{setting}");
                assert!(setting.get("value").is_none(), "{setting}");
            }
        }
        let (ok, one, error) = run(&workspace, &["config", "get", name, "--json"]);
        assert!(ok, "{name}: {error}");
        assert_eq!(&json(&one), setting, "{name}");
        let (ok, one, error) = run(&workspace, &["config", "get", name]);
        assert!(ok, "{name}: {error}");
        let one = one.trim_end();
        assert!(one.starts_with(&format!("{name}: ")), "{one}");
        assert_eq!(
            plain.iter().filter(|line| **line == one).count(),
            1,
            "{name}"
        );
    }
    let counts: Vec<(&str, u64)> = settings
        .iter()
        .filter_map(|setting| Some((setting["key"].as_str()?, setting["count"].as_u64()?)))
        .collect();
    assert_eq!(
        counts,
        [
            ("endpoints", 1),
            ("permissions.allow", 1),
            ("permissions.ask", 0),
            ("permissions.deny", 1),
            ("compaction.thresholds", 1),
        ]
    );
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
