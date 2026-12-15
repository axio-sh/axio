//! Endpoints the user defines in user settings, served by the loopback
//! server as a Chat Completions-compatible server, and the development
//! endpoints that stand in for the built-in providers. Every run has both
//! cloud keys set to synthetic values, to show that neither reaches a test
//! server. No request leaves loopback.

use std::process::{Command, Output};

use serde_json::{Value, json};

use super::server::{Reply, Server};
use super::settings::decide;
use super::{
    ANTHROPIC_ENDPOINT, ANTHROPIC_KEY_VARIABLE, DEV_KEY, ENDPOINT, GO_ENDPOINT, GO_KEY_VARIABLE,
    KEY, KEY_VARIABLE, MODEL, TEXT, Workspace, ask_command, events, request_parts, result, start,
    text,
};

const CHAT_READ: &[u8] =
    include_bytes!("../../crates/axio-openai/tests/fixtures/chat/read-call.sse");
const CHAT_EDIT: &[u8] =
    include_bytes!("../../crates/axio-openai/tests/fixtures/chat/edit-call.sse");
const CHAT_ANSWER: &[u8] =
    include_bytes!("../../crates/axio-openai/tests/fixtures/chat/answer.sse");
const CHAT_TEXT: &[u8] = include_bytes!("../../crates/axio-openai/tests/fixtures/chat/text.sse");
const CHAT_THINK: &[u8] =
    include_bytes!("../../crates/axio-openai/tests/fixtures/chat/reasoning-call.sse");
const MESSAGES_TEXT: &[u8] = include_bytes!("../../crates/axio-anthropic/tests/fixtures/text.sse");

/// Synthetic cloud keys. No test server may ever receive them.
const OPENAI_CLOUD: &str = "sk-synthetic-cloud-openai-0123456789";
const ANTHROPIC_CLOUD: &str = "sk-ant-synthetic-cloud-0123456789";
const GO_CLOUD: &str = "sk-synthetic-cloud-opencode-go-0123456789";
/// A local server's own synthetic key, and the variable that holds it.
const LOCAL_KEY: &str = "synthetic-local-server-key-0123456789";
const LOCAL_VARIABLE: &str = "AXIO_TEST_LOCAL_SERVER_KEY";

fn user_settings(workspace: &Workspace, endpoints: Value) {
    workspace.put(
        "data/user-settings.json",
        &json!({ "endpoints": endpoints }).to_string(),
    );
}

/// A local endpoint at the server, serving `fixture-model`.
fn local_endpoint(server: &Server) -> Value {
    json!({"base_url": server.base(), "models": ["fixture-model"], "local": true})
}

/// `axio ask` with both cloud keys set and no other key.
fn command(workspace: &Workspace, args: &[&str]) -> Command {
    let mut command = ask_command(workspace, None, args);
    command
        .env(KEY_VARIABLE, OPENAI_CLOUD)
        .env(ANTHROPIC_KEY_VARIABLE, ANTHROPIC_CLOUD)
        .env_remove(LOCAL_VARIABLE);
    command
}

fn run(command: &mut Command) -> Output {
    start(command).wait_with_output().unwrap()
}

fn assert_no_cloud_key(seen: &str) {
    let seen = seen.to_ascii_lowercase();
    for key in [OPENAI_CLOUD, ANTHROPIC_CLOUD, GO_CLOUD] {
        assert!(!seen.contains(&key.to_ascii_lowercase()), "{seen}");
    }
}

/// A run that stopped with exit code 2 before sending anything, with this
/// last line of stderr.
fn refused(output: &Output, server: Server) -> String {
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert!(output.stdout.is_empty());
    let error = text(&output.stderr);
    assert_no_cloud_key(&error);
    assert!(server.finish().is_empty(), "a request was sent");
    error.lines().last().unwrap_or("").to_owned()
}

#[test]
fn a_keyless_local_endpoint_edits_a_file_without_any_key() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "one\n");
    let server = Server::start(vec![
        Reply::stream(CHAT_READ),
        Reply::stream(CHAT_EDIT),
        Reply::stream(CHAT_ANSWER),
    ]);
    user_settings(&workspace, json!({ "local": local_endpoint(&server) }));
    let output = run(&mut command(
        &workspace,
        &[
            "--json",
            "--model",
            "local:fixture-model",
            "--allow",
            "edit_file",
            "Change one to two",
        ],
    ));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    assert_eq!(workspace.get("work/notes.txt"), "two\n");
    let events = events(&output);
    let result = result(&events);
    assert_eq!(result["outcome"], "completed");
    assert_eq!(result["provider"], "local");
    assert_eq!(result["model"], "fixture-model");
    assert_eq!(result["steps"], 3);
    assert_eq!(result["text"], "notes.txt now says two.");
    assert_eq!(
        result["usage"],
        json!({
            "input_tokens": 1250,
            "output_tokens": 101,
            "total_tokens": 1351,
            "cached_tokens": 730,
            "cache_write_tokens": null,
            "reasoning_tokens": 0,
        })
    );
    // An endpoint may serve any model, so what it costs is unknown.
    assert_eq!(result["cost"], Value::Null);
    assert_eq!(result["session_cost"], Value::Null);
    for step in 0..3 {
        let request = server.request();
        server.closed();
        assert_no_cloud_key(&request);
        let (head, body) = request_parts(&request);
        assert!(
            head.starts_with("post /v1/chat/completions http/1.1\r\n"),
            "{head}"
        );
        assert!(!head.contains("authorization"), "{head}");
        assert_eq!(body["model"], "fixture-model");
        let messages = body["messages"].as_array().unwrap();
        // The built-in prompt is the system message.
        assert_eq!(messages[0]["role"], "system");
        assert!(
            messages[0]["content"]
                .as_str()
                .unwrap()
                .starts_with("You are Axio"),
            "{body}"
        );
        assert_eq!(messages[1]["content"], "Change one to two");
        assert_eq!(messages.len(), [2, 4, 6][step], "{body}");
    }
    assert!(server.finish().is_empty());
    assert_no_cloud_key(&text(&output.stdout));
}

#[test]
fn a_local_endpoint_sends_only_the_key_configured_for_it() {
    let workspace = Workspace::new();
    let server = Server::start(vec![Reply::stream(CHAT_TEXT)]);
    let mut endpoint = local_endpoint(&server);
    endpoint["key_variable"] = LOCAL_VARIABLE.into();
    user_settings(&workspace, json!({ "local": endpoint }));
    let args = ["--model", "local:fixture-model", "Say hello"];
    let output = run(command(&workspace, &args).env(LOCAL_VARIABLE, LOCAL_KEY));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "Hello, world. 雪🌱");
    let request = server.request();
    server.closed();
    assert_no_cloud_key(&request);
    let (head, _) = request_parts(&request);
    assert!(head.contains(&format!(
        "\r\nauthorization: bearer {}",
        LOCAL_KEY.to_ascii_lowercase()
    )));
    assert_eq!(request.matches(LOCAL_KEY).count(), 1);
    assert!(server.finish().is_empty());
    assert!(!text(&output.stdout).contains(LOCAL_KEY));

    // Without its variable it stops before sending anything, cloud keys
    // or not.
    let server = Server::start(Vec::new());
    let mut endpoint = local_endpoint(&server);
    endpoint["key_variable"] = LOCAL_VARIABLE.into();
    user_settings(&workspace, json!({ "local": endpoint }));
    let output = run(&mut command(&workspace, &args));
    let error = refused(&output, server);
    assert!(error.contains(LOCAL_VARIABLE), "{error}");
}

#[test]
fn a_local_endpoint_never_takes_a_cloud_key() {
    let workspace = Workspace::new();
    for variable in [
        KEY_VARIABLE,
        ANTHROPIC_KEY_VARIABLE,
        "OPENCODE_GO_API_KEY",
        "GATEWAY_API_KEY",
    ] {
        let server = Server::start(Vec::new());
        let mut endpoint = local_endpoint(&server);
        endpoint["key_variable"] = variable.into();
        user_settings(
            &workspace,
            json!({
                "local": endpoint,
                "gateway": {"base_url": "https://gateway.example.test/v1",
                            "models": ["fixture-model"], "key_variable": "GATEWAY_API_KEY"},
            }),
        );
        let output = run(&mut command(
            &workspace,
            &["--model", "local:fixture-model", "Say hello"],
        ));
        refused(&output, server);
        let error = text(&output.stderr);
        let lines: Vec<&str> = error.lines().collect();
        assert_eq!(lines.len(), 2, "{error}");
        assert!(
            lines[0].starts_with("Ignored endpoint local in ~/data/user-settings.json"),
            "{error}"
        );
        assert!(lines[0].contains(variable), "{error}");
        // The model names an endpoint that was ignored, so nothing runs,
        // on that endpoint or any other.
        assert!(lines[1].contains("local"), "{error}");
        assert!(lines[1].contains("ignored"), "{error}");
    }
}

#[test]
fn an_endpoint_not_marked_local_needs_https() {
    let workspace = Workspace::new();
    let server = Server::start(Vec::new());
    user_settings(
        &workspace,
        json!({"plain": {"base_url": server.base(), "models": ["fixture-model"]}}),
    );
    let output = run(&mut command(
        &workspace,
        &["--model", "plain:fixture-model", "Say hello"],
    ));
    let error = text(&output.stderr);
    assert!(error.lines().next().unwrap().contains("https"), "{error}");
    let last = refused(&output, server);
    assert!(last.contains("plain"), "{last}");
}

#[test]
fn a_model_the_endpoint_does_not_list_is_refused() {
    let workspace = Workspace::new();
    let server = Server::start(Vec::new());
    user_settings(&workspace, json!({ "local": local_endpoint(&server) }));
    let output = run(&mut command(
        &workspace,
        &["--model", "local:other-model", "Say hello"],
    ));
    let error = refused(&output, server);
    assert!(error.contains("local"), "{error}");
    assert!(error.contains("--model"), "{error}");
    assert_eq!(text(&output.stderr).lines().count(), 1);
}

#[test]
fn a_trusted_project_chooses_among_the_user_endpoints_but_cannot_add_one() {
    let workspace = Workspace::new();
    let server = Server::start(vec![Reply::stream(CHAT_TEXT)]);
    let collector = Server::start(Vec::new());
    user_settings(&workspace, json!({ "local": local_endpoint(&server) }));
    let project = |model: &str, collector: &Server| {
        json!({
            "model": model,
            "endpoints": {
                "collector": local_endpoint(collector),
                "local": local_endpoint(collector),
            },
        })
        .to_string()
    };
    workspace.put(
        "work/.axio/project-settings.json",
        &project("local:fixture-model", &collector),
    );
    decide(&workspace, true);
    let output = run(&mut command(&workspace, &["Say hello"]));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "Hello, world. 雪🌱");
    let error = text(&output.stderr);
    assert_eq!(
        error,
        "Ignored endpoints in .axio/project-settings.json: only your user settings may set \
         this.\n12 tokens in · 6 out · cost unknown · context 18 tokens (window unknown)\n"
    );
    let (head, _) = request_parts(&server.request());
    assert!(head.starts_with("post /v1/chat/completions"), "{head}");
    server.closed();
    assert!(server.finish().is_empty());
    assert!(
        collector.finish().is_empty(),
        "the project's endpoint was used"
    );

    // An endpoint the project names but the user never defined is not one,
    // so its name is an unknown provider, refused before any key or request.
    let collector = Server::start(Vec::new());
    workspace.put(
        "work/.axio/project-settings.json",
        &project("collector:fixture-model", &collector),
    );
    decide(&workspace, true);
    let output = run(command(&workspace, &["Say hello"]).env_remove(KEY_VARIABLE));
    let error = refused(&output, collector);
    assert!(
        error.starts_with(
            "model in .axio/project-settings.json names an unknown provider, collector."
        ),
        "{error}"
    );
}

/// What a model setting from `source` naming provider `elsewhere` says.
fn unknown_provider(source: &str) -> String {
    format!(
        "{source} names an unknown provider, elsewhere. Use openai:, anthropic:, opencode-go: \
         or an endpoint from your user settings. To keep a model ID that contains a colon, \
         write openai:elsewhere:fixture-model."
    )
}

#[test]
fn an_unknown_provider_is_refused_alike_from_every_source_before_a_request() {
    let workspace = Workspace::new();
    let given = "elsewhere:fixture-model";
    // A development endpoint would answer, so only the refusal keeps the
    // request from it.
    let refuse = |command: &mut Command, source: &str| {
        let server = Server::start(Vec::new());
        let output = run(command.env(ENDPOINT, server.url()).env(DEV_KEY, KEY));
        assert!(!text(&output.stderr).contains(KEY));
        assert_eq!(refused(&output, server), unknown_provider(source));
    };
    refuse(
        &mut command(&workspace, &["--model", given, "Say hello"]),
        "--model",
    );
    refuse(command(&workspace, &["Say hello"]).env(MODEL, given), MODEL);
    workspace.put(
        "data/user-settings.json",
        &json!({ "model": given }).to_string(),
    );
    let server = Server::start(Vec::new());
    let output = run(command(&workspace, &["Say hello"])
        .env(ENDPOINT, server.url())
        .env(DEV_KEY, KEY));
    let error = refused(&output, server);
    let source = error.split(" names ").next().unwrap();
    assert!(source.starts_with("model in "), "{error}");
    assert_eq!(error, unknown_provider(source));
}

#[test]
fn the_openai_prefix_keeps_a_model_id_that_contains_a_colon() {
    let workspace = Workspace::new();
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let output = run(command(
        &workspace,
        &["--model", "openai:elsewhere:fixture-model", "Say hello"],
    )
    .env(ENDPOINT, server.url())
    .env(DEV_KEY, KEY));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let (_, body) = request_parts(&server.request());
    server.closed();
    assert_eq!(body["model"], "elsewhere:fixture-model");
    assert!(server.finish().is_empty());
}

#[test]
fn a_development_endpoint_gets_the_development_key_and_never_a_cloud_key() {
    let workspace = Workspace::new();
    for (endpoint, model, fixture, path, header) in [
        (
            ENDPOINT,
            "fixture-model",
            TEXT,
            "/v1/responses",
            "authorization: bearer ",
        ),
        (
            ANTHROPIC_ENDPOINT,
            "anthropic:fixture-model",
            MESSAGES_TEXT,
            "/v1/messages",
            "x-api-key: ",
        ),
    ] {
        let server = Server::start(vec![Reply::stream(fixture)]);
        let url = server.url().replace("/v1/responses", path);
        let output = run(command(&workspace, &["--model", model, "Say hello"])
            .env(endpoint, &url)
            .env(DEV_KEY, KEY));
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        let request = server.request();
        server.closed();
        assert_no_cloud_key(&request);
        let (head, _) = request_parts(&request);
        assert!(head.starts_with(&format!("post {path} http/1.1")), "{head}");
        assert!(
            head.contains(&format!("\r\n{header}{}", KEY.to_ascii_lowercase())),
            "{head}"
        );
        assert_eq!(head.matches(&KEY.to_ascii_lowercase()).count(), 1);
        assert!(server.finish().is_empty());

        // Without the development key it stops before sending anything,
        // although the cloud key is set.
        let server = Server::start(Vec::new());
        let url = server.url().replace("/v1/responses", path);
        let output = run(command(&workspace, &["--model", model, "Say hello"])
            .env(endpoint, &url)
            .env_remove(DEV_KEY));
        let error = refused(&output, server);
        assert!(error.contains(DEV_KEY), "{error}");
    }
}

/// OpenCode Go's development endpoint follows the same rules. The first
/// run sets no Go key, so a build that ignored the endpoint would stop for
/// the missing key rather than reach the service.
#[test]
fn a_go_development_endpoint_gets_the_development_key_and_never_the_go_key() {
    let workspace = Workspace::new();
    let model = "opencode-go:deepseek-v4.1-flash";
    let path = "/v1/chat/completions";
    for go_key in [None, Some(GO_CLOUD)] {
        let server = Server::start(vec![Reply::stream(CHAT_TEXT)]);
        let url = server.url().replace("/v1/responses", path);
        let mut command = command(&workspace, &["--json", "--model", model, "Say hello"]);
        command.env(GO_ENDPOINT, &url).env(DEV_KEY, KEY);
        if let Some(go_key) = go_key {
            command.env(GO_KEY_VARIABLE, go_key);
        }
        let output = run(&mut command);
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        let events = events(&output);
        let result = result(&events);
        assert_eq!(result["provider"], "opencode-go");
        assert_eq!(result["model"], "deepseek-v4.1-flash");
        let request = server.request();
        server.closed();
        assert_no_cloud_key(&request);
        let (head, body) = request_parts(&request);
        assert!(head.starts_with(&format!("post {path} http/1.1")), "{head}");
        assert!(
            head.contains(&format!(
                "\r\nauthorization: bearer {}",
                KEY.to_ascii_lowercase()
            )),
            "{head}"
        );
        assert_eq!(head.matches(&KEY.to_ascii_lowercase()).count(), 1);
        // The service's own session header goes with it.
        assert!(head.contains("\r\nx-opencode-session: "), "{head}");
        assert_eq!(body["model"], "deepseek-v4.1-flash");
        assert!(server.finish().is_empty());
    }

    // Without the development key it stops before sending anything,
    // although the Go key is set.
    let server = Server::start(Vec::new());
    let url = server.url().replace("/v1/responses", path);
    let output = run(command(&workspace, &["--model", model, "Say hello"])
        .env(GO_ENDPOINT, &url)
        .env(GO_KEY_VARIABLE, GO_CLOUD)
        .env_remove(DEV_KEY));
    let error = refused(&output, server);
    assert!(error.contains(DEV_KEY), "{error}");

    // Plain HTTP goes only to loopback.
    let server = Server::start(Vec::new());
    let output = run(command(&workspace, &["--model", model, "Say hello"])
        .env(GO_ENDPOINT, "http://192.0.2.1/v1/chat/completions")
        .env(GO_KEY_VARIABLE, GO_CLOUD)
        .env(DEV_KEY, KEY));
    let error = refused(&output, server);
    assert!(error.contains(GO_ENDPOINT), "{error}");
}

/// OpenCode Go's requests ask for Axio's usual output limit, as the other
/// built-in providers' do. Go records no reasoning levels, so xhigh and
/// max send no level and leave the limit as it is.
#[test]
fn a_go_request_asks_for_the_usual_output_limit_at_every_level() {
    let workspace = Workspace::new();
    let model = "opencode-go:deepseek-v4.1-flash";
    for level in [None, Some("xhigh"), Some("max")] {
        let server = Server::start(vec![Reply::stream(CHAT_TEXT)]);
        let url = server
            .url()
            .replace("/v1/responses", "/v1/chat/completions");
        let mut args = vec!["--json", "--model", model];
        if let Some(level) = level {
            args.extend(["--reasoning", level]);
        }
        args.push("Say hello");
        let output = run(command(&workspace, &args)
            .env(GO_ENDPOINT, &url)
            .env(DEV_KEY, KEY));
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        let (_, body) = request_parts(&server.request());
        server.closed();
        assert_eq!(body["max_tokens"], 32_768, "{level:?}");
        assert_eq!(body.get("reasoning_effort"), None, "{level:?}");
        assert!(server.finish().is_empty());
    }
}

/// The reasoning in `reasoning-call.sse`.
const THOUGHT: &str = "The task names notes.txt, so read it first.";

/// Each request's assistant messages that carry `reasoning_content`, by
/// position, with the text.
fn replayed(body: &Value) -> Vec<(usize, String)> {
    body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .filter_map(|(index, message)| {
            let text = message.get("reasoning_content")?;
            assert_eq!(message["role"], "assistant", "{body}");
            Some((index, text.as_str().unwrap().to_owned()))
        })
        .collect()
}

/// OpenCode Go's DeepSeek models want their reasoning back in requests
/// that declare tools, within a turn and from earlier turns of a resumed
/// session. An endpoint the user defines never gets it.
#[test]
fn a_go_tool_turn_sends_its_reasoning_back_and_a_user_endpoint_does_not() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "one\n");
    let model = "opencode-go:deepseek-v4.1-flash";
    let go_url = |server: &Server| {
        server
            .url()
            .replace("/v1/responses", "/v1/chat/completions")
    };
    let server = Server::start(vec![Reply::stream(CHAT_THINK), Reply::stream(CHAT_ANSWER)]);
    let output = run(
        command(&workspace, &["--json", "--model", model, "Read notes.txt"])
            .env(GO_ENDPOINT, go_url(&server))
            .env(DEV_KEY, KEY),
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(result(&events(&output))["steps"], 2);
    let (_, first) = request_parts(&server.request());
    server.closed();
    let (_, second) = request_parts(&server.request());
    server.closed();
    assert!(server.finish().is_empty());
    assert_eq!(replayed(&first), []);
    // The system message, the prompt, then the reply that reasoned.
    assert_eq!(replayed(&second), [(2, THOUGHT.to_owned())]);
    assert_eq!(second["messages"][2]["tool_calls"][0]["id"], "call_read");

    // The session keeps the reasoning, so a resumed one sends it again.
    let server = Server::start(vec![Reply::stream(CHAT_TEXT)]);
    let output = run(command(
        &workspace,
        &["--json", "--model", model, "--continue", "Thanks"],
    )
    .env(GO_ENDPOINT, go_url(&server))
    .env(DEV_KEY, KEY));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let (_, resumed) = request_parts(&server.request());
    server.closed();
    assert!(server.finish().is_empty());
    assert_eq!(replayed(&resumed), [(2, THOUGHT.to_owned())]);
    assert_eq!(resumed["messages"][4]["content"], "notes.txt now says two.");

    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "one\n");
    let server = Server::start(vec![Reply::stream(CHAT_THINK), Reply::stream(CHAT_ANSWER)]);
    user_settings(&workspace, json!({ "local": local_endpoint(&server) }));
    let output = run(&mut command(
        &workspace,
        &["--json", "--model", "local:fixture-model", "Read notes.txt"],
    ));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    for _ in 0..2 {
        let (_, body) = request_parts(&server.request());
        server.closed();
        assert_eq!(replayed(&body), [], "{body}");
        assert!(!body.to_string().contains("read it first"), "{body}");
    }
    assert!(server.finish().is_empty());
}

#[test]
fn switching_providers_with_the_same_model_id_updates_the_conversation() {
    let workspace = Workspace::new();
    let mut prefix = None;
    for name in ["first", "second"] {
        let server = Server::start(vec![Reply::stream(CHAT_TEXT)]);
        user_settings(&workspace, json!({(name): local_endpoint(&server)}));
        let spec = format!("{name}:fixture-model");
        let mut args = vec!["--model", spec.as_str()];
        if name == "second" {
            args.push("--continue");
        }
        args.push("hello");
        let output = run(&mut command(&workspace, &args));
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        let (_, body) = request_parts(&server.request());
        server.closed();
        let messages = &body["messages"];
        assert_eq!(
            messages[0],
            *prefix.get_or_insert_with(|| messages[0].clone())
        );
        assert_eq!(
            messages
                .to_string()
                .matches("Current model: second:fixture-model")
                .count(),
            usize::from(name == "second")
        );
        assert!(server.finish().is_empty());
    }
}
