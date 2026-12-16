//! `axio models` and `axio doctor`: what Axio can use and what stops it,
//! from local settings and the environment alone. No test starts a
//! server, so any request would fail; every key is synthetic and none may
//! appear in any output.

use std::path::Path;
use std::process::Output;

use serde_json::{Value, json};

use super::{
    ANTHROPIC_KEY_VARIABLE, KEY_VARIABLE, MODEL, MODELS, Workspace, axio_in, events, start, text,
};

const OPENAI_SECRET: &str = "sk-synthetic-doctor-openai-0123456789";
const ENDPOINT_SECRET: &str = "synthetic-doctor-endpoint-key-0123456789";
const ENDPOINT_VARIABLE: &str = "AXIO_TEST_DOCTOR_ENDPOINT_KEY";

fn catalogue() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/models.json"
    ))
}

/// Runs `axio ARGS` with the test catalogue, the variables `set` and no
/// key unless `set` names one.
fn run(workspace: &Workspace, args: &[&str], set: &[(&str, &str)]) -> Output {
    let mut command = axio_in(workspace, args);
    command
        .env(MODELS, catalogue())
        .env_remove("OPENCODE_GO_API_KEY")
        .env_remove(ENDPOINT_VARIABLE);
    command.envs(set.iter().copied());
    let output = start(&mut command).wait_with_output().unwrap();
    for secret in [OPENAI_SECRET, ENDPOINT_SECRET] {
        assert!(!text(&output.stdout).contains(secret));
        assert!(!text(&output.stderr).contains(secret));
    }
    output
}

fn endpoints(workspace: &Workspace, endpoints: Value) {
    workspace.put(
        "data/user-settings.json",
        &json!({ "endpoints": endpoints }).to_string(),
    );
}

fn remote_endpoint() -> Value {
    json!({
        "base_url": "https://models.example.com/v1",
        "models": ["far-1"],
        "key_variable": ENDPOINT_VARIABLE,
        "context_windows": {"far-1": 32000},
    })
}

#[test]
fn models_lists_the_catalogue_and_endpoints_with_their_keys() {
    let workspace = Workspace::new();
    endpoints(&workspace, json!({"far": remote_endpoint()}));
    let output = run(
        &workspace,
        &["models"],
        &[(KEY_VARIABLE, OPENAI_SECRET), (MODEL, "fixture-model")],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    let stdout = text(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 5, "{stdout}");
    // The default comes first, then the models whose keys are set.
    assert!(lines[0].starts_with("openai:fixture-model "), "{stdout}");
    assert!(lines[0].contains("default"));
    assert!(lines[0].contains("2K window"));
    assert!(!lines[0].contains("needs"));
    assert!(
        lines[1].starts_with("openai:small-window-model "),
        "{stdout}"
    );
    assert!(lines[2].starts_with("openai:unpriced-model"), "{stdout}");
    assert!(lines[3].starts_with("far:far-1 "), "{stdout}");
    assert!(lines[3].contains(&format!("needs {ENDPOINT_VARIABLE}")));
    assert!(!lines[3].contains("axio auth"));
    assert!(lines[3].contains("32K window"));
    assert!(lines[4].starts_with("anthropic:fixture-model "), "{stdout}");
    assert!(lines[4].contains("needs ANTHROPIC_API_KEY or axio auth set anthropic"));
    assert!(!lines[4].contains("default"));
}

#[test]
fn models_lists_a_default_outside_the_catalogue() {
    let workspace = Workspace::new();
    let output = run(
        &workspace,
        &["models"],
        &[(MODEL, "opencode-go:unlisted-go-model")],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let stdout = text(&output.stdout);
    let first = stdout.lines().next().unwrap();
    assert!(
        first.starts_with("opencode-go:unlisted-go-model "),
        "{stdout}"
    );
    assert!(
        first.contains("default · needs OPENCODE_GO_API_KEY or axio auth set opencode-go"),
        "{stdout}"
    );
    assert!(first.ends_with("unlisted"), "{stdout}");
    let json = run(
        &workspace,
        &["models", "--json", "unlisted-go"],
        &[(MODEL, "opencode-go:unlisted-go-model")],
    );
    let listed = events(&json);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["default"], true);
    assert_eq!(listed[0]["credentials"], "missing");
    assert_eq!(listed[0]["key_variable"], "OPENCODE_GO_API_KEY");
    assert_eq!(listed[0]["context_window"], Value::Null);
}

#[test]
fn models_filters_and_writes_one_json_object_per_model() {
    let workspace = Workspace::new();
    endpoints(&workspace, json!({"far": remote_endpoint()}));
    let filtered = run(&workspace, &["models", "OpenAI", "window"], &[]);
    assert_eq!(filtered.status.code(), Some(0));
    assert_eq!(
        text(&filtered.stdout)
            .lines()
            .map(|line| line.split_whitespace().next().unwrap())
            .collect::<Vec<_>>(),
        ["openai:small-window-model"]
    );

    let output = run(
        &workspace,
        &["models", "--json", "far"],
        &[(ENDPOINT_VARIABLE, ENDPOINT_SECRET)],
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        events(&output),
        [json!({
            "spec": "far:far-1",
            "provider": "far",
            "id": "far-1",
            "aliases": [],
            "context_window": 32000,
            "prices": null,
            "reasoning": null,
            "key_variable": ENDPOINT_VARIABLE,
            "credentials": "set",
            "default": false,
        })]
    );

    let all = run(&workspace, &["models", "--json"], &[]);
    let all = events(&all);
    assert_eq!(all.len(), 5);
    let fixture = &all[1];
    assert_eq!(fixture["spec"], "openai:fixture-model");
    assert_eq!(fixture["credentials"], "missing");
    assert_eq!(fixture["key_variable"], KEY_VARIABLE);
    assert_eq!(fixture["prices"], json!({"input": 2.0, "output": 8.0}));

    let none = run(&workspace, &["models", "no-such-model"], &[]);
    assert_eq!(none.status.code(), Some(1));
    assert!(none.stdout.is_empty());
    assert!(text(&none.stderr).contains("No model matches"));
}

#[test]
fn models_and_doctor_refuse_unknown_options_without_echoing_them() {
    let workspace = Workspace::new();
    for args in [
        &["models", "--sample-option"][..],
        &["doctor", "sample-word"],
    ] {
        let output = run(&workspace, args, &[]);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let error = text(&output.stderr);
        assert!(error.contains("--help"), "{error}");
        assert!(!error.contains("sample"), "{error}");
    }
    let help = run(&workspace, &["--help"], &[]);
    let topic = run(&workspace, &["models", "--help"], &[]);
    assert!(topic.status.success() && topic.stderr.is_empty());
    assert!(text(&topic.stdout).starts_with("Usage: axio models"));
    let topic = run(&workspace, &["doctor", "-h"], &[]);
    assert!(topic.status.success() && topic.stderr.is_empty());
    assert!(text(&topic.stdout).starts_with("Usage: axio doctor"));
    assert!(text(&help.stdout).contains("axio models"));
    assert!(text(&help.stdout).contains("axio doctor"));
}

fn findings(output: &Output) -> Vec<Value> {
    let found = events(output);
    for finding in &found {
        let status = finding["status"].as_str().unwrap();
        assert!(
            ["pass", "warning", "failure"].contains(&status),
            "{finding}"
        );
        assert!(finding["check"].is_string());
        assert!(finding["message"].is_string());
        // Every finding that is not a pass says how to fix it.
        assert_eq!(finding["fix"].is_string(), status != "pass", "{finding}");
    }
    found
}

fn finding<'a>(found: &'a [Value], check: &str) -> &'a Value {
    found
        .iter()
        .find(|finding| finding["check"] == check)
        .unwrap_or_else(|| panic!("no {check} finding in {found:?}"))
}

#[test]
fn doctor_without_a_model_fails_and_says_how_to_choose_one() {
    let workspace = Workspace::new();
    let output = run(&workspace, &["doctor"], &[]);
    assert_eq!(output.status.code(), Some(1));
    let stdout = text(&output.stdout);
    assert!(
        stdout.contains("failure  No model is configured."),
        "{stdout}"
    );
    assert!(stdout.contains("axio models"), "{stdout}");
    assert!(stdout.contains("pass     The model catalogue from AXIO_DEV_MODELS lists 4 models"));

    let json = run(&workspace, &["doctor", "--json"], &[]);
    assert_eq!(json.status.code(), Some(1));
    let found = findings(&json);
    assert_eq!(finding(&found, "model")["status"], "failure");
    assert_eq!(finding(&found, "catalogue")["status"], "pass");
    assert_eq!(finding(&found, "settings")["status"], "pass");
}

#[test]
fn doctor_checks_the_default_model_key_without_printing_it() {
    let workspace = Workspace::new();
    let missing = run(
        &workspace,
        &["doctor", "--json"],
        &[(MODEL, "fixture-model")],
    );
    assert_eq!(missing.status.code(), Some(1));
    let found = findings(&missing);
    let model = finding(&found, "model");
    assert_eq!(model["status"], "failure");
    assert!(model["message"].as_str().unwrap().contains(KEY_VARIABLE));
    assert!(model["fix"].as_str().unwrap().contains(KEY_VARIABLE));

    let ready = run(
        &workspace,
        &["doctor", "--json"],
        &[(MODEL, "fixture-model"), (KEY_VARIABLE, OPENAI_SECRET)],
    );
    assert_eq!(ready.status.code(), Some(0), "{}", text(&ready.stdout));
    let found = findings(&ready);
    assert!(found.iter().all(|finding| finding["status"] == "pass"));
    assert!(
        finding(&found, "model")["message"]
            .as_str()
            .unwrap()
            .contains("openai:fixture-model")
    );

    assert!(
        finding(&found, "model")["message"]
            .as_str()
            .unwrap()
            .contains("Provider access was not checked.")
    );

    // A model the catalogue lacks can run, but its window and prices are
    // unknown.
    let unknown = run(
        &workspace,
        &["doctor", "--json"],
        &[
            (MODEL, "anthropic:unlisted-model"),
            (ANTHROPIC_KEY_VARIABLE, OPENAI_SECRET),
        ],
    );
    assert_eq!(unknown.status.code(), Some(0));
    let found = findings(&unknown);
    assert!(found.iter().any(|finding| {
        finding["check"] == "model"
            && finding["status"] == "warning"
            && finding["message"]
                .as_str()
                .unwrap()
                .contains("not in the model catalogue")
    }));
}

#[test]
fn doctor_reports_endpoint_and_settings_problems_with_fixes() {
    let workspace = Workspace::new();
    let mut unset = remote_endpoint();
    unset["key_variable"] = json!("AXIO_TEST_DOCTOR_UNSET_KEY");
    let mut unusable = remote_endpoint();
    unusable["base_url"] = json!("http://models.example.com/v1");
    endpoints(
        &workspace,
        json!({"far": remote_endpoint(), "near": unset, "plain": unusable}),
    );
    workspace.put(
        "work/.axio/project-settings.json",
        r#"{"model": "far:far-1"}"#,
    );
    let output = run(
        &workspace,
        &["doctor", "--json"],
        &[(MODEL, "far:far-2"), (ENDPOINT_VARIABLE, ENDPOINT_SECRET)],
    );
    assert_eq!(output.status.code(), Some(1));
    let found = findings(&output);
    let model = finding(&found, "model");
    assert_eq!(model["status"], "failure");
    assert!(model["message"].as_str().unwrap().contains("does not list"));
    let endpoint: Vec<&Value> = found
        .iter()
        .filter(|finding| finding["check"] == "endpoint")
        .collect();
    assert_eq!(endpoint.len(), 2, "{found:?}");
    assert_eq!(endpoint[0]["status"], "pass");
    assert_eq!(endpoint[1]["status"], "warning");
    assert!(endpoint[1]["message"].as_str().unwrap().contains("near"));
    assert!(
        endpoint[1]["fix"]
            .as_str()
            .unwrap()
            .contains("AXIO_TEST_DOCTOR_UNSET_KEY")
    );
    let settings = finding(&found, "settings");
    assert_eq!(settings["status"], "warning");
    assert!(settings["message"].as_str().unwrap().contains("plain"));
    // The base URL could carry credentials, so it is never repeated.
    assert!(!text(&output.stdout).contains("models.example.com"));
    assert_eq!(finding(&found, "trust")["status"], "warning");

    workspace.put("data/user-settings.json", "{not json");
    let broken = run(&workspace, &["doctor", "--json"], &[]);
    let found = findings(&broken);
    assert_eq!(finding(&found, "settings")["status"], "warning");
    assert!(found.iter().all(|finding| finding["check"] != "endpoint"));
}

#[test]
fn doctor_and_models_refuse_an_unknown_provider_without_a_lookup() {
    let workspace = Workspace::new();
    let set = [
        (MODEL, "elsewhere:fixture-model"),
        (KEY_VARIABLE, OPENAI_SECRET),
    ];
    let expected = "AXIO_MODEL names an unknown provider, elsewhere. Use openai:, anthropic:, \
                    opencode-go: or an endpoint from your user settings. To keep a model ID \
                    that contains a colon, write openai:elsewhere:fixture-model.";
    let doctor = run(&workspace, &["doctor", "--json"], &set);
    assert_eq!(doctor.status.code(), Some(1), "{}", text(&doctor.stdout));
    let found = findings(&doctor);
    let models: Vec<&Value> = found
        .iter()
        .filter(|finding| finding["check"] == "model")
        .collect();
    assert_eq!(models.len(), 1, "{found:?}");
    assert_eq!(models[0]["status"], "failure");
    assert_eq!(models[0]["message"], expected);

    let listed = run(&workspace, &["models"], &set);
    assert_eq!(listed.status.code(), Some(0), "{}", text(&listed.stderr));
    assert_eq!(text(&listed.stderr), format!("{expected}\n"));
    let stdout = text(&listed.stdout);
    assert!(!stdout.contains("elsewhere"), "{stdout}");
    assert!(!stdout.contains("default"), "{stdout}");
}

#[test]
fn doctor_reads_settings_without_writing_anything() {
    let workspace = Workspace::new();
    workspace.put(
        "work/.axio/project-settings.json",
        r#"{"model": "fixture-model"}"#,
    );
    let output = run(&workspace, &["doctor"], &[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(!workspace.data().exists());
}

#[test]
fn go_uses_its_own_key_and_reports_only_the_source() {
    let workspace = Workspace::new();
    let model = "opencode-go:kimi-k3";
    let missing = run(
        &workspace,
        &["doctor", "--json"],
        &[(MODEL, model), (KEY_VARIABLE, OPENAI_SECRET)],
    );
    assert_eq!(missing.status.code(), Some(1));
    assert!(text(&missing.stdout).contains("OPENCODE_GO_API_KEY"));
    let ready = run(
        &workspace,
        &["doctor", "--json"],
        &[(MODEL, model), ("OPENCODE_GO_API_KEY", ENDPOINT_SECRET)],
    );
    assert_eq!(ready.status.code(), Some(0), "{}", text(&ready.stdout));
    assert!(text(&ready.stdout).contains("OPENCODE_GO_API_KEY"));
}

#[cfg(debug_assertions)]
#[test]
fn saved_keys_apply_only_to_the_matching_official_provider() {
    use std::io::Write;
    use std::process::Stdio;
    let workspace = Workspace::new();
    let mut child = start(
        axio_in(&workspace, &["auth", "set", "opencode-go", "--stdin"])
            .env("AXIO_DEV_AUTH_FIXTURE", "1")
            .stdin(Stdio::piped()),
    );
    child
        .stdin
        .take()
        .unwrap()
        .write_all(ENDPOINT_SECRET.as_bytes())
        .unwrap();
    let saved = child.wait_with_output().unwrap();
    assert!(saved.status.success());
    let model = "opencode-go:kimi-k3";
    let fixture = ("AXIO_DEV_AUTH_FIXTURE", "1");
    let stored = run(
        &workspace,
        &["doctor", "--json"],
        &[fixture, (MODEL, model)],
    );
    assert!(stored.status.success());
    assert!(text(&stored.stdout).contains("saved"));
    assert!(text(&stored.stdout).contains("Provider access was not checked."));
    let overridden = run(
        &workspace,
        &["doctor", "--json"],
        &[
            fixture,
            (MODEL, model),
            ("OPENCODE_GO_API_KEY", OPENAI_SECRET),
        ],
    );
    assert!(overridden.status.success());
    assert!(text(&overridden.stdout).contains("OPENCODE_GO_API_KEY"));
    let other = run(
        &workspace,
        &["doctor", "--json"],
        &[fixture, (MODEL, "openai:fixture-model")],
    );
    assert_eq!(other.status.code(), Some(1));
    let dev = run(
        &workspace,
        &["doctor", "--json"],
        &[
            fixture,
            (MODEL, "openai:fixture-model"),
            ("AXIO_DEV_OPENAI_ENDPOINT", "http://127.0.0.1:1234"),
        ],
    );
    assert!(text(&dev.stdout).contains("AXIO_DEV_KEY"));
}

#[test]
fn providers_show_availability_model_count_and_default_without_secrets() {
    let workspace = Workspace::new();
    endpoints(
        &workspace,
        json!({
            "far": remote_endpoint(),
            "near": {"base_url": "http://127.0.0.1:9/v1", "models": ["near-1", "near-2"], "local": true},
            "open": {"base_url": "https://open.example.com/v1", "models": ["open-1"]},
        }),
    );
    let set = [(KEY_VARIABLE, OPENAI_SECRET), (MODEL, "fixture-model")];
    let output = run(&workspace, &["providers"], &set);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    let stdout = text(&output.stdout);
    let names: Vec<&str> = stdout
        .lines()
        .map(|line| line.split_whitespace().next().unwrap())
        .collect();
    assert_eq!(
        names,
        ["openai", "anthropic", "opencode-go", "far", "near", "open"],
        "{stdout}"
    );
    let line = |name: &str| {
        stdout
            .lines()
            .find(|line| line.split_whitespace().next() == Some(name))
            .unwrap()
            .to_owned()
    };
    assert!(line("openai").contains("authenticated"), "{stdout}");
    assert!(line("openai").contains("access unchecked"), "{stdout}");
    assert!(!line("near").contains("unchecked"));
    assert!(!line("open").contains("unchecked"));
    assert!(line("openai").contains("3 models"), "{stdout}");
    assert!(
        line("openai").contains("default openai:fixture-model"),
        "{stdout}"
    );
    assert!(line("anthropic").contains("needs key"), "{stdout}");
    assert!(
        line("anthropic").contains("axio auth set anthropic"),
        "{stdout}"
    );
    assert!(line("anthropic").contains("1 model"), "{stdout}");
    assert!(!line("anthropic").contains("default"), "{stdout}");
    assert!(line("opencode-go").contains("no models listed"), "{stdout}");
    assert!(line("far").contains(&format!("needs key ({ENDPOINT_VARIABLE})")));
    assert!(line("near").contains("local"), "{stdout}");
    assert!(line("open").contains("no key"), "{stdout}");

    let json = events(&run(&workspace, &["providers", "--json"], &set));
    assert_eq!(json.len(), 6);
    assert_eq!(
        json[0],
        json!({
            "provider": "openai",
            "kind": "built-in",
            "availability": "authenticated",
            "key_variable": KEY_VARIABLE,
            "models": 3,
            "default": "openai:fixture-model",
        })
    );
    assert_eq!(json[1]["availability"], "needs key");
    assert_eq!(json[1]["default"], Value::Null);
    assert_eq!(json[3]["kind"], "endpoint");
    assert_eq!(json[3]["availability"], "needs key");
    assert_eq!(json[4]["availability"], "local");
    assert_eq!(json[4]["models"], 2);
    assert_eq!(json[5]["availability"], "no key");
    assert_eq!(json[5]["key_variable"], Value::Null);

    let filled = run(
        &workspace,
        &["providers"],
        &[(ENDPOINT_VARIABLE, ENDPOINT_SECRET)],
    );
    assert!(
        text(&filled.stdout)
            .lines()
            .any(|line| line.starts_with("far ") && line.contains("authenticated"))
    );
}

#[test]
fn models_narrow_to_a_provider_and_to_ready_models() {
    let workspace = Workspace::new();
    endpoints(&workspace, json!({"far": remote_endpoint()}));
    let specs = |output: &Output| -> Vec<String> {
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        text(&output.stdout)
            .lines()
            .map(|line| line.split_whitespace().next().unwrap().to_owned())
            .collect()
    };
    let set = [(KEY_VARIABLE, OPENAI_SECRET)];
    let anthropic = run(&workspace, &["models", "--provider", "anthropic"], &set);
    assert_eq!(specs(&anthropic), ["anthropic:fixture-model"]);
    let inline = run(&workspace, &["models", "--provider=anthropic"], &set);
    assert_eq!(inline.stdout, anthropic.stdout);

    let ready = run(&workspace, &["models", "--ready"], &set);
    assert_eq!(
        specs(&ready),
        [
            "openai:fixture-model",
            "openai:small-window-model",
            "openai:unpriced-model"
        ]
    );
    let combined = run(
        &workspace,
        &[
            "models",
            "window",
            "--ready",
            "--provider",
            "openai",
            "--json",
        ],
        &set,
    );
    let listed = events(&combined);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["spec"], "openai:small-window-model");

    let none = run(
        &workspace,
        &["models", "--ready", "--provider", "far"],
        &set,
    );
    assert_eq!(none.status.code(), Some(1));
    assert!(none.stdout.is_empty());
    assert!(
        text(&none.stderr).contains("axio providers"),
        "{}",
        text(&none.stderr)
    );

    for args in [
        &["models", "--provider", "sample-provider"][..],
        &["models", "--provider=sample-provider"],
        &["models", "--provider"],
        &["models", "--provider", "openai", "--provider", "far"],
        &["models", "--ready=yes-sample"],
        &["providers", "sample-word"],
    ] {
        let output = run(&workspace, args, &set);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        let error = text(&output.stderr);
        assert!(
            error.contains("axio providers") || error.contains("--help"),
            "{args:?}: {error}"
        );
        assert!(!error.contains("sample"), "{args:?}: {error}");
    }
}

#[test]
fn local_endpoint_requires_its_configured_key() {
    let workspace = Workspace::new();
    endpoints(
        &workspace,
        json!({"lab":{"base_url":"http://127.0.0.1:9/v1","local":true,"models":["m"],"key_variable":"AXIO_TEST_LAB_KEY"}}),
    );
    let output = run(&workspace, &["providers"], &[]);
    let report = text(&output.stdout);
    assert!(
        report
            .lines()
            .any(|line| line.starts_with("lab ") && line.contains("needs key (AXIO_TEST_LAB_KEY)")),
        "{report}"
    );
    let ready = run(&workspace, &["models", "--provider", "lab", "--ready"], &[]);
    assert_eq!(ready.status.code(), Some(1));
}

#[test]
fn search_accepts_a_literal_help_flag() {
    let workspace = Workspace::new();
    let output = run(&workspace, &["sessions", "--search", "-h", "--json"], &[]);
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
}

#[test]
fn a_custom_endpoint_called_chatgpt_never_reports_plan_access_or_readiness() {
    let workspace = Workspace::new();
    endpoints(&workspace, json!({"chatgpt": remote_endpoint()}));
    let set = [(ENDPOINT_VARIABLE, ENDPOINT_SECRET)];
    let ready = run(&workspace, &["models", "--ready", "--json"], &set);
    assert!(!text(&ready.stdout).contains("chatgpt:far-1"));
    let listing = run(&workspace, &["providers"], &set);
    let output = text(&listing.stdout);
    let row = output
        .lines()
        .find(|line| line.starts_with("chatgpt"))
        .unwrap();
    assert!(
        row.contains("rename") && !row.contains("authenticated"),
        "{row}"
    );
    let models = run(&workspace, &["models", "--provider", "chatgpt"], &set);
    assert!(text(&models.stdout).contains("rename"));
}
