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

#[test]
fn explicit_user_writes_keep_other_settings_and_report_the_effective_value() {
    let workspace = workspace();
    let original = json(USER);
    let mut expected = original.clone();
    for (name, value) in [
        ("model", "lab:m"),
        ("reasoning", "medium"),
        ("turn.max_steps", "12"),
    ] {
        let (ok, out, error) = run(
            &workspace,
            &["config", "set", "--user", name, value, "--json"],
        );
        assert!(ok, "{error}");
        let found = json(&out);
        assert_eq!(found["layer"], "user");
        assert_eq!(found["key"], name);
        if name == "turn.max_steps" {
            assert_eq!(found["value"], 12);
            expected["turn"] = serde_json::json!({"max_steps":12});
        } else {
            assert_eq!(found["value"], value);
            expected[name] = value.into();
        }
        assert_eq!(json(&workspace.get("data/user-settings.json")), expected);
    }
    assert!(!workspace.data().join("trusted-folders.json").exists());
    decide(&workspace, true);
    let (ok, out, error) = run(&workspace, &["config", "set", "--user", "reasoning", "low"]);
    assert!(ok && out.contains("high (project"), "{out} {error}");
    assert_eq!(
        json(&workspace.get("data/user-settings.json"))["reasoning"],
        "low"
    );
    for name in ["turn.max_steps", "model", "reasoning"] {
        let (ok, out, error) = run(&workspace, &["config", "unset", "--user", name, "--json"]);
        assert!(ok, "{error}");
        assert_eq!(json(&out)["key"], name);
    }
    let mut kept = original;
    kept.as_object_mut().unwrap().remove("model");
    assert_eq!(json(&workspace.get("data/user-settings.json")), kept);
    assert_eq!(workspace.get("work/.axio/project-settings.json"), PROJECT);
}

#[test]
fn invalid_user_writes_never_echo_input_or_overwrite_a_damaged_section() {
    let workspace = workspace();
    for (key, value) in [
        ("model", "mistyped:private-value"),
        ("model", "openai:"),
        ("reasoning", "private-value"),
        ("permissions.allow", "private-value"),
        ("turn.max_steps", "0"),
        ("turn.max_steps", "1.5"),
        ("endpoints", "private-value"),
    ] {
        let (ok, out, err) = run(&workspace, &["config", "set", "--user", key, value]);
        assert!(
            !ok && out.is_empty() && !err.contains("private-value"),
            "{key}: {err}"
        );
        assert_eq!(workspace.get("data/user-settings.json"), USER);
    }
    for bad in [
        r#"{"turn":"private-value"}"#,
        r#"{"turn.max_steps":3,"turn":{"max_steps":4}}"#,
        "not json",
    ] {
        workspace.put("data/user-settings.json", bad);
        let (ok, out, err) = run(
            &workspace,
            &["config", "set", "--user", "turn.max_steps", "3"],
        );
        assert!(!ok && out.is_empty() && !err.contains("private-value"));
        assert_eq!(workspace.get("data/user-settings.json"), bad);
    }
}

#[test]
fn step_writes_respect_an_existing_dotted_key_and_other_turn_settings() {
    for (before, after) in [
        (r#"{"turn.max_steps":3}"#, r#"{"turn.max_steps":12}"#),
        (
            r#"{"turn":{"other":true}}"#,
            r#"{"turn":{"max_steps":12,"other":true}}"#,
        ),
    ] {
        let workspace = workspace();
        workspace.put("data/user-settings.json", before);
        let (ok, out, error) = run(
            &workspace,
            &["config", "set", "--user", "turn.max_steps", "12"],
        );
        assert!(ok && out.contains("12 (user"), "{out} {error}");
        assert_eq!(json(&workspace.get("data/user-settings.json")), json(after));
        let (ok, out, error) = run(&workspace, &["config", "unset", "--user", "turn.max_steps"]);
        assert!(ok && out.contains("200 (default)"), "{out} {error}");
        let file = json(&workspace.get("data/user-settings.json"));
        assert_eq!(file.get("turn.max_steps"), None);
        assert_eq!(file.get("turn"), json(before).get("turn"));
    }
}

#[test]
fn a_user_model_must_be_listed_by_a_configured_endpoint() {
    let workspace = workspace();
    let (ok, out, error) = run(
        &workspace,
        &["config", "set", "--user", "model", "lab:private-value"],
    );
    assert!(!ok && out.is_empty(), "unlisted model accepted");
    assert!(
        error.contains("listed") && !error.contains("private-value"),
        "{error}"
    );
    assert_eq!(workspace.get("data/user-settings.json"), USER);
}

#[test]
fn a_write_explains_which_scope_changed_even_when_another_value_applies() {
    let workspace = workspace();
    let output = axio_in(&workspace, &["config", "set", "--user", "model", "lab:m"])
        .env("AXIO_MODEL", "environment-model")
        .output()
        .unwrap();
    assert!(output.status.success());
    let out = text(&output.stdout);
    assert!(out.contains("Saved model in user settings."), "{out}");
    assert!(
        out.contains("model: environment-model (environment)"),
        "{out}"
    );
    assert_eq!(
        json(&workspace.get("data/user-settings.json"))["model"],
        "lab:m"
    );
}

#[test]
fn concurrent_user_edits_preserve_all_keys_and_leave_no_temporary_files() {
    let workspace = workspace();
    let edits = [
        ("model", "openai:new"),
        ("reasoning", "high"),
        ("turn.max_steps", "4"),
    ];
    let children = edits.map(|(key, value)| {
        super::start(&mut axio_in(
            &workspace,
            &["config", "set", "--user", key, value],
        ))
    });
    let results = children.map(|child| child.wait_with_output().unwrap());
    for output in results {
        assert!(output.status.success(), "{}", text(&output.stderr));
    }
    let mut expected = json(USER);
    expected["model"] = "openai:new".into();
    expected["reasoning"] = "high".into();
    expected["turn"] = serde_json::json!({"max_steps": 4});
    assert_eq!(json(&workspace.get("data/user-settings.json")), expected);
    assert!(std::fs::read_dir(workspace.data()).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp")
    }));
}
