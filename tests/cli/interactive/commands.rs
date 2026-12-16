//! Slash commands: the `/` menu, `/help`, unknown commands that stay
//! local, `/model` and its picker, saving the default model, `/new` and
//! `--model`. Nothing typed as a command reaches the model.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use super::super::Workspace;
use super::{
    DEV_KEY, ENDPOINT, KEY, MODELS, Reply, Server, Session, TEXT, fixture, request_parts,
    shows_wrapped,
};

/// The menu's hint, shown only while it is open.
const MENU_HINT: &str = "Enter runs";

/// The ids of the session logs in the workspace, sorted.
fn logs(workspace: &Workspace) -> Vec<String> {
    let dir = workspace.data().join("sessions");
    let mut ids: Vec<String> = fs::read_dir(&dir)
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().path())
                .filter(|path| {
                    path.extension()
                        .is_some_and(|extension| extension == "jsonl")
                })
                .map(|path| path.file_stem().unwrap().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    ids.sort();
    ids
}

/// The prompts a session log records, in order.
fn prompts(workspace: &Workspace, id: &str) -> Vec<String> {
    workspace
        .get(&format!("data/sessions/{id}.jsonl"))
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|record| record["kind"] == "prompt")
        .map(|record| record["body"]["text"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn page_completion_keeps_the_choice_visible_and_tab_undoable() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.resize(46, 10);
    session.type_until(b"/\x1b[6~\t", "› /reasoning");
    session.type_until(b"\x03", "Ask Axio");
    session.type_until(b"/\x1b[6~\x1b[5~\t\t", "› /help");
    session.send(b"\x1f");
    session.until("the original slash", |s| {
        s.lines().any(|line| line.trim() == "› /")
    });
    session.send(b"\x03\x04");
    assert!(session.exit().success());
    assert!(!workspace.data().join("sessions").exists());
}

#[test]
fn slash_opens_a_menu_that_filters_completes_and_runs_the_choice() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.send(b"/");
    session.shows(MENU_HINT);
    for summary in ["List the commands", "List the approval rules that apply"] {
        session.shows(summary);
    }
    // Typing filters the list.
    session.send(b"re");
    session.until("the filtered menu", |contents| {
        contents.contains("/reasoning")
            && contents.contains("/resume")
            && !contents.contains("List the commands")
    });
    // Enter runs the highlighted command, the first that matches.
    session.send(b"\r");
    session.shows("Reasoning: none. The script has no model.");
    session.until("the menu to close", |contents| {
        !contents.contains(MENU_HINT)
    });
    // Tab completes the name; Enter then runs it.
    session.send(b"/he\t");
    session.shows("› /help");
    session.send(b"\r");
    session.shows("/model [ID]");
    session.shows("Start a new session; the current one stays resumable");
    // Esc hides the menu and keeps the draft.
    session.send(b"/");
    session.shows(MENU_HINT);
    session.send(b"\x1b");
    session.until("the menu to hide", |contents| !contents.contains(MENU_HINT));
    session.shows("› /");
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(
        !workspace.data().join("sessions").exists(),
        "a command starts no session"
    );
}

#[test]
fn unknown_commands_stay_local_and_name_the_closest() {
    let workspace = Workspace::new();
    let server = Server::start(Vec::new());
    let mut session = Session::responses(&workspace, &server, &[]);
    session.send(b"/hlep\r");
    shows_wrapped(
        &mut session,
        "Unknown command /hlep, so nothing was sent. Did you mean /help?",
    );
    // The draft stays to correct.
    session.shows("› /hlep");
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"/branch now\r");
    shows_wrapped(&mut session, "/branch takes nothing after it");
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(server.finish().is_empty(), "nothing reached the model");
    assert!(!workspace.data().join("sessions").exists());
}

#[test]
fn the_model_picker_changes_the_next_request_and_keeps_the_conversation() {
    let workspace = Workspace::new();
    let server = Server::start(vec![Reply::stream(TEXT), Reply::stream(TEXT)]);
    let mut session = Session::responses(&workspace, &server, &[]);
    session.type_until(b"Say hello\r", "Hello, world.");
    session.idle();
    let (_, body) = request_parts(&server.request());
    assert_eq!(body["model"], "fixture-model");
    let original = body["instructions"].clone();
    server.closed();

    session.send(b"/model\r");
    session.shows("Choose a model");
    // The rows say what the registry knows: window, prices and keys.
    session.shows("small-window-model");
    session.shows("Needs a key");
    session.type_until(b"anthropic", "needs ANTHROPIC_API_KEY");
    session.type_until(b"\x15small", "8K window · $2 in, $8 out per 1M tokens");
    // The filter has its own line.
    session.shows("Filter › small");
    session.until("the filtered picker", |contents| {
        !contents.contains("unpriced-model")
    });
    session.send(b"\r");
    shows_wrapped(
        &mut session,
        "Model: openai:small-window-model from the next request, for this session only. \
         Nothing was sent.",
    );
    session.send(b"Again\r");
    session.until("the second answer", |contents| {
        contents.matches("Hello, world.").count() == 2
    });
    session.idle();
    let (_, body) = request_parts(&server.request());
    assert_eq!(body["model"], "small-window-model");
    assert_eq!(body["instructions"], original);
    assert_eq!(
        body["input"]
            .to_string()
            .matches("Current model: openai:small-window-model")
            .count(),
        1
    );
    // The conversation goes on: the earlier prompt is in the request.
    assert!(body["input"].to_string().contains("Say hello"), "{body}");
    server.closed();

    // A part that matches several models is refused, naming them.
    session.send(b"/model fixture\r");
    shows_wrapped(&mut session, "fixture matches 2 models");
    session.shows("› /model fixture");
    session.type_until(b"\x03", "Ask Axio");
    // A provider without its key is refused, and the model stays.
    session.send(b"/model anthropic:fixture-model\r");
    shows_wrapped(
        &mut session,
        "ANTHROPIC_API_KEY is not set to a usable API key. Run axio auth set anthropic in your shell. The model stays \
         openai:small-window-model.",
    );
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(server.finish().is_empty());
    assert!(
        !workspace.data().join("user-settings.json").exists(),
        "a session choice saves nothing"
    );
}

#[test]
fn ctrl_s_saves_the_default_model_and_keeps_every_other_setting() {
    let workspace = Workspace::new();
    workspace.put(
        "data/user-settings.json",
        "{\n  \"permissions\": {\"deny\": [\"shell:rm *\"]},\n  \"compaction\": {\"thresholds\": {\"fixture-model\": 1500}}\n}\n",
    );
    let server = Server::start(Vec::new());
    let mut session = Session::responses(&workspace, &server, &[]);
    session.send(b"/model\r");
    session.shows("Choose a model");
    session.send(b"small\x13");
    shows_wrapped(
        &mut session,
        "Model: openai:small-window-model from the next request. Saved it as your default model \
         in",
    );
    // The variable the test sets outranks the saved default.
    shows_wrapped(
        &mut session,
        "AXIO_MODEL is set, so it still chooses the model",
    );
    session.send(b"\x04");
    assert!(session.exit().success());
    let saved: Value = serde_json::from_str(&workspace.get("data/user-settings.json")).unwrap();
    assert_eq!(
        saved,
        json!({
            "permissions": {"deny": ["shell:rm *"]},
            "compaction": {"thresholds": {"fixture-model": 1500}},
            "model": "openai:small-window-model"
        })
    );

    // A settings file that does not parse is never overwritten.
    workspace.put("data/user-settings.json", "{\"model\": ");
    let mut session = Session::responses(&workspace, &server, &[]);
    session.send(b"/model\r");
    session.shows("Choose a model");
    session.send(b"small\x13");
    shows_wrapped(&mut session, "Could not save the default model");
    shows_wrapped(&mut session, "The choice holds for this session only.");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(workspace.get("data/user-settings.json"), "{\"model\": ");
    assert!(server.finish().is_empty());
}

#[test]
fn new_starts_a_fresh_session_and_the_previous_one_stays_resumable() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.send(b"/new\r");
    session.shows("This session is new already.");
    session.type_until(b"Say hello\r", "Hello from the script.");
    session.idle();
    let [first] = &logs(&workspace)[..] else {
        panic!("one session log");
    };
    session.send(b"/new\r");
    shows_wrapped(
        &mut session,
        &format!(
            "Started a new session. Continue the previous one with /resume or axio --session {first}."
        ),
    );
    session.send(b"Hi again\r");
    session.until("the second answer", |contents| {
        contents.matches("Hello from the script.").count() == 2
    });
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    let ids = logs(&workspace);
    assert_eq!(ids.len(), 2, "{ids:?}");
    let second = ids.iter().find(|id| *id != first).unwrap();
    assert_eq!(prompts(&workspace, first), ["Say hello"]);
    assert_eq!(prompts(&workspace, second), ["Hi again"]);
    session.shows(&format!(
        "Resume this session with: axio --session {second}"
    ));
}

#[test]
fn the_model_flag_chooses_the_interactive_model() {
    let workspace = Workspace::new();
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let url = server.url();
    let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/models.json");
    let vars = [
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
        (MODELS, models.to_str().unwrap()),
    ];
    let mut session = Session::launch_as(
        "/example/bin/axio-alpha",
        &workspace,
        None,
        &["--model", "small-window-model"],
        &vars,
    );
    session.type_until(b"Say hello\r", "Hello, world.");
    session.idle();
    let (_, body) = request_parts(&server.request());
    assert_eq!(body["model"], "small-window-model");
    server.closed();
    session.send(b"\x04");
    assert!(session.exit().success());
    let ids = logs(&workspace);
    assert_eq!(ids.len(), 1);
    let screen = session.contents().replace('\n', "");
    assert!(
        screen.contains(&format!(
            "axio-alpha --session {} --model small-window-model",
            ids[0]
        )),
        "{screen}"
    );
    assert!(server.finish().is_empty());
}

#[test]
fn without_a_model_configured_one_can_be_chosen_in_the_session() {
    let workspace = Workspace::new();
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let url = server.url();
    let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/models.json");
    let vars = [
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
        (MODELS, models.to_str().unwrap()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    shows_wrapped(&mut session, "Open /model to choose one.");
    session.send(b"/model small-window\r");
    shows_wrapped(
        &mut session,
        "Model: openai:small-window-model from the next request, for this session only.",
    );
    session.type_until(b"Say hello\r", "Hello, world.");
    session.idle();
    let (_, body) = request_parts(&server.request());
    assert_eq!(body["model"], "small-window-model");
    server.closed();
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(server.finish().is_empty());
}

#[test]
fn changing_providers_keeps_the_conversation_and_sends_only_the_next_prompt() {
    let workspace = Workspace::new();
    let server = Server::start(vec![
        Reply::stream(TEXT),
        Reply::stream(super::MESSAGES_TEXT),
        Reply::stream(super::MESSAGES_TEXT),
    ]);
    let url = server.url();
    let messages = url.replace("/v1/responses", "/v1/messages");
    let models = super::super::usage::catalogue();
    let vars = [
        (super::MODEL, "fixture-model"),
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
        (super::ANTHROPIC_ENDPOINT, messages.as_str()),
        (MODELS, models.to_str().unwrap()),
    ];
    let mut session = Session::launch_as("axio-alpha", &workspace, None, &[], &vars);
    session.type_until(b"First question\r", "Hello, world.");
    session.idle();
    assert!(
        request_parts(&server.request())
            .0
            .starts_with("post /v1/responses ")
    );
    server.closed();
    session.type_until(
        b"/model anthropic:fixture-model\r",
        "Model: anthropic:fixture-model",
    );
    session.send(b"Second question\r");
    session.until("the second answer", |contents| {
        contents.matches("Hello, world.").count() == 2
    });
    session.idle();
    let (head, body) = request_parts(&server.request());
    assert!(head.starts_with("post /v1/messages "));
    let history = body["messages"].to_string();
    for text in ["First question", "Hello, world.", "Second question"] {
        assert_eq!(history.matches(text).count(), 1, "{history}");
    }
    assert!(!history.contains("/model"));
    server.closed();
    session.send(b"\x04");
    assert!(session.exit().success());
    let ids = logs(&workspace);
    assert_eq!(ids.len(), 1);
    let screen = session.contents().replace('\n', "");
    let hint = screen.split_once("Resume this session with: ").unwrap().1;
    let args: Vec<_> = hint.split_whitespace().collect();
    assert_eq!(
        args,
        [
            "axio-alpha",
            "--session",
            &ids[0],
            "--model",
            "anthropic:fixture-model"
        ]
    );

    // The old default is still set. The printed command must override it.
    let mut resumed = Session::launch_as(args[0], &workspace, None, &args[1..], &vars);
    resumed.shows("Resumed session");
    resumed.send(b"Third question\r");
    resumed.until("the answer after resuming", |contents| {
        contents.contains("Third question") && contents.matches("Hello, world.").count() >= 2
    });
    resumed.idle();
    let (head, body) = request_parts(&server.request());
    assert!(head.starts_with("post /v1/messages "));
    let history = body["messages"].to_string();
    assert_eq!(
        history
            .matches("Current model: anthropic:fixture-model")
            .count(),
        1,
        "{history}"
    );
    assert!(history.contains("Third question"), "{history}");
    server.closed();
    resumed.send(b"\x04");
    assert!(resumed.exit().success());
    assert!(server.finish().is_empty());
    assert_eq!(logs(&workspace), ids);
    assert_eq!(
        prompts(&workspace, &ids[0]),
        ["First question", "Second question", "Third question"]
    );
}

#[test]
fn browse_providers_add_a_hidden_key_and_select_a_model_without_sending() {
    let workspace = Workspace::new();
    let mut session = Session::launch(&workspace, None, &[], &[]);
    session.type_until(b"/provider opencode-go\r", "Needs a key");
    session.shows("deepseek-v4.1-flash");
    session.type_until(b"\r", "API key");
    session.send(b"\x1b[200~synthetic-picker-key-456\x1b[201~\r");
    session.shows("Authenticated");
    session.shows("Key saved · access unchecked");
    session.type_until(b"\x1b[D", "Saved key · access unchecked");
    session.type_until(b"\x13", "Choose a model before saving");
    assert!(!workspace.data().join("user-settings.json").exists());
    assert!(!session.contents().contains("synthetic-picker-key-456"));
    session.type_until(b"flash\r", "Model: opencode-go:deepseek-v4.1-flash");
    session.shows("Nothing was sent");
    assert!(!session.contents().contains("synthetic-picker-key-456"));
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(!workspace.data().join("user-settings.json").exists());
}

#[test]
fn cancelled_key_entry_discards_the_whole_paste_and_restores_the_picker() {
    let workspace = Workspace::new();
    let mut session = Session::launch(&workspace, None, &[], &[]);
    session.type_until(b"/provider openai\r", "Enter add key");
    session.type_until(b"\r", "input hidden");
    session.send(b"\x1b[200~synthetic-only-ignored\x1b[201~\x03");
    session.shows("no key saved");
    session.type_until(b"\x1b", "Ask Axio");
    assert!(!session.contents().contains("synthetic-only-ignored"));
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(!workspace.data().join("credentials/keys.json").exists());
}

#[test]
fn late_key_input_does_not_become_search_text_or_a_draft() {
    let workspace = Workspace::new();
    let mut session = Session::launch(
        &workspace,
        None,
        &[],
        &[("AXIO_DEV_AUTH_TIMEOUT_MS", "500")],
    );
    session.type_until(b"/provider anthropic\r", "Enter add key");
    session.type_until(b"\r", "input hidden");
    session.shows("Key entry timed out");
    session.send(b"synthetic-only-late\r");
    session.type_until(b"\x1b", "Choose a model");
    session.type_until(b"\x1b", "Ask Axio");
    assert!(!session.contents().contains("synthetic-only-late"));
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(!workspace.data().join("credentials/keys.json").exists());
}

#[test]
fn unmatched_paste_before_key_entry_stays_off_screen() {
    let workspace = Workspace::new();
    let mut session = Session::launch(&workspace, None, &[], &[]);
    session.type_until(b"/provider openai\r", "Enter add key");
    session.send(b"\x1b[200~synthetic-only-early\x1b[201~");
    session.until("paste handled", |screen| {
        screen.contains("Paste ignored") || screen.contains("synthetic-only-early")
    });
    assert!(!session.contents().contains("synthetic-only-early"));
    session.type_until(b"\x1b", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(!workspace.data().join("credentials/keys.json").exists());
}

#[test]
fn setup_keeps_the_draft_and_waits_for_an_explicit_send() {
    let workspace = Workspace::new();
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let url = server.url();
    let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/models.json");
    let vars = [
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
        (MODELS, models.to_str().unwrap()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    session.type_until(b"\r", "Filter ›");
    session.type_until(b"\x1b", "Ask Axio");
    session.type_until(b"Review my draft", "› Review my draft");
    session.type_until(b"\x07", "Filter ›");
    session.type_until(b"small-window", "Filter › small-window");
    session.send(b"\x1b[C\r");
    session.shows("for this session only");
    session.shows("› Review my draft");
    assert!(!workspace.data().join("sessions").exists());
    session.type_until(b"\r", "Hello, world.");
    session.idle();
    let (_, body) = request_parts(&server.request());
    assert_eq!(body["model"], "small-window-model");
    assert_eq!(body["input"][0]["content"], "Review my draft");
    server.closed();
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(server.finish().is_empty());
}

#[test]
fn setup_recovers_a_missing_builtin_key_locally() {
    let workspace = Workspace::new();
    let mut session = Session::launch(
        &workspace,
        None,
        &["--model", "opencode-go:deepseek-v4.1-flash"],
        &[],
    );
    session.shows("OPENCODE_GO_API_KEY");
    assert!(session.visible().contains("Setup needed · /provider"));
    session.type_until(b"\r", "Enter add key");
    session.type_until(b"\r", "input hidden");
    session.send(b"synthetic-onboarding-only\r");
    session.shows("Enter use");
    session.send(b"\r");
    shows_wrapped(
        &mut session,
        "Model: opencode-go:deepseek-v4.1-flash from the next request, for this session only.",
    );
    assert!(!session.contents().contains("synthetic-onboarding-only"));
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(!workspace.data().join("sessions").exists());
}

#[test]
fn setup_history_search_only_fills_the_draft_and_cancel_preserves_it() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"Summarise the file\r", "Hello from the script.");
    session.idle();
    session.type_until(b"New draft", "› New draft");
    session.send(b"\x1b[A");
    session.until("previous prompt in the editor", |s| {
        s.trim_end()
            .lines()
            .rev()
            .nth(1)
            .is_some_and(|line| line.contains("› Summarise the file"))
    });
    session.type_until(b"\x1b[B", "› New draft");
    session.type_until(b"\x12FILE", "Search prompts: FILE");
    let screen = session.screen.screen();
    assert!(!screen.hide_cursor());
    assert_eq!(screen.cursor_position().1, 20);
    session.send(b"\x1b");
    session.until("original draft", |s| {
        !s.contains("Search prompts:") && s.contains("› New draft")
    });
    session.type_until(b"\x12summ", "Search prompts: summ");
    session.send(b"\r");
    session.until("recalled draft", |s| {
        !s.contains("Search prompts:")
            && s.trim_end()
                .lines()
                .rev()
                .nth(1)
                .is_some_and(|line| line.contains("› Summarise the file"))
    });
    session.type_until(b"\x1b[B", "› New draft");
    session.send(b"\x15\x04");
    assert!(session.exit().success());
    assert_eq!(
        super::session_log(&workspace)
            .iter()
            .filter(|r| r["kind"] == "prompt")
            .count(),
        1
    );
}

#[test]
fn setup_config_shows_the_current_session_override_without_a_request() {
    let workspace = Workspace::new();
    let mut session = Session::launch(
        &workspace,
        None,
        &["--model", "opencode-go:deepseek-v4.1-flash"],
        &[("OPENCODE_GO_API_KEY", "synthetic-model-key")],
    );
    session.type_until(
        b"/model opencode-go:deepseek-v4-pro\r",
        "from the next request",
    );
    session.type_until(b"/config\r", "model: opencode-go:deepseek-v4-pro (flag)");
    session.shows("Project trust: no project settings");
    let screen = session.contents();
    assert!(
        screen.contains("Precedence") && !screen.contains("synthetic-model-key"),
        "{screen}"
    );
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(!workspace.data().join("sessions").exists());
}

#[test]
fn setup_picker_error_keeps_the_draft() {
    let workspace = Workspace::new();
    let mut session = Session::launch(&workspace, None, &[], &[(MODELS, "no-such-catalogue.json")]);
    session.type_until(b"Review my draft", "› Review my draft");
    session.type_until(b"\x07", "must name a model catalogue");
    assert!(session.contents().contains("› Review my draft"));
    session.send(b"\x15\x04");
    assert!(session.exit().success());
}

#[test]
fn setup_search_arrows_follow_the_visible_rows() {
    let workspace = Workspace::new();
    workspace.put(
        "two.json",
        &json!({"replies":[[{"text":"First reply"}],[{"text":"Second reply"}]]}).to_string(),
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("two.json")));
    session.type_until(b"Earlier prompt\r", "First reply");
    session.idle();
    session.type_until(b"Later prompt\r", "Second reply");
    session.idle();
    session.type_until(b"\x12", "▸ Later prompt");
    session.type_until(b"\x1b[B", "▸ Earlier prompt");
    session.type_until(b"\x1b[A", "▸ Later prompt");
    session.type_until(b"\x12", "▸ Earlier prompt");
    session.send(b"\x1b");
    session.until("search dismissed", |s| !s.contains("Search prompts:"));
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn queued_follow_ups_start_separate_turns_and_preserve_the_live_draft() {
    let workspace = Workspace::new();
    workspace.put(
        "queue.json",
        r#"{"replies":[
        [{"text":"Working."},{"pause_ms":1000}],
        [{"text":"Second reply."}],
        [{"text":"Third reply."}]
    ]}"#,
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("queue.json")));
    session.type_until(b"Start\r", "Working.");
    session.type_until(b"One\rTwo\runfinished", "queued  Two");
    session.shows("Second reply.");
    session.shows("Third reply.");
    session.idle();
    assert_eq!(
        prompts(&workspace, &logs(&workspace)[0]),
        ["Start", "One", "Two"]
    );
    session.shows("› unfinished");
    session.send(b"\x15\x04");
    assert!(session.exit().success());
}

#[test]
fn numbered_queue_edits_and_withdrawals_never_reach_the_provider() {
    let workspace = Workspace::new();
    workspace.put(
        "queue.json",
        r#"{"replies":[[{"text":"Working."},{"pause_ms":20000}]]}"#,
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("queue.json")));
    session.type_until(b"Start\r", "Working.");
    session.type_until(b"One\rTwo\rThree\r/queue\r", "3 queued prompts");
    session.shows("2 · Two");
    session.type_until(b"/queue drop 2\r", "Removed queued prompt 2.");
    session.type_until(b"/queue drop 2\r", "No such queued prompt.");
    session.type_until(b"\x15/queue edit 1\r", "› One");
    session.shows("queued  Three");
    session.type_until(b"\x03", "Stopped.");
    session.shows("› Three");
    session.shows("One");
    session.send(b"\x03\x04");
    assert!(session.exit().success());
    assert_eq!(prompts(&workspace, &logs(&workspace)[0]), ["Start"]);
}

#[test]
fn stopping_the_first_follow_up_restores_only_the_unsent_tail() {
    let workspace = Workspace::new();
    workspace.put(
        "queue.json",
        r#"{"replies":[
        [{"text":"Working."},{"pause_ms":900}],
        [{"text":"Following."},{"pause_ms":20000}]
    ]}"#,
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("queue.json")));
    session.type_until(b"Start\r", "Working.");
    session.type_until(b"One\rTwo\rThree\rdraft", "Following.");
    session.type_until(b"\x03", "Stopped.");
    session.shows("2 queued prompts restored");
    session.until("remaining prompts and draft to repaint", |s| {
        s.rsplit_once("› Two")
            .is_some_and(|(_, tail)| tail.contains("Three") && tail.contains("draft"))
    });
    let screen = session.visible();
    let tail = &screen[screen.rfind("› Two").unwrap()..];
    assert!(tail.find("Three").unwrap() < tail.find("draft").unwrap());
    session.send(b"\x03\x04");
    assert!(session.exit().success());
    assert_eq!(prompts(&workspace, &logs(&workspace)[0]), ["Start", "One"]);
}

#[test]
fn queued_prompts_can_be_recalled_together_and_a_turn_stopped_locally() {
    let workspace = Workspace::new();
    workspace.put(
        "slow.json",
        r#"{"replies": [[{"text":"Working."},{"pause_ms":20000}]]}"#,
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("slow.json")));
    session.type_until(b"/stop\r", "No turn is running.");
    session.type_until(b"Wait\r", "Working.");
    session.type_until(b"First\rSecond\r/queue\r", "2 queued prompts");
    session.type_until(b"/queue edit\r", "› First");
    let shown = session.contents();
    assert!(
        shown.contains("Second") && !shown.contains("queued  Second"),
        "{shown}"
    );
    session.type_until(b"\x03", "Stopped.");
    session.shows("› First");
    session.type_until(b"\x03", "Ask Axio");
    session.type_until(b"/queue\r", "No prompts are queued.");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(prompts(&workspace, &logs(&workspace)[0]), ["Wait"]);
}

#[test]
fn stopping_returns_the_queue_and_partial_draft_in_order() {
    let workspace = Workspace::new();
    workspace.put(
        "slow.json",
        r#"{"replies":[[{"text":"Working."},{"pause_ms":20000}]]}"#,
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("slow.json")));
    session.type_until(b"Wait\r", "Working.");
    session.type_until(b"first\rsecond\rpartial\x03", "Stopped.");
    session.shows("2 queued prompts restored");
    // The notice can arrive in an earlier PTY read than the editor repaint.
    session.until("queued prompts and draft to repaint", |s| {
        s.rsplit_once("› first")
            .is_some_and(|(_, tail)| tail.contains("second") && tail.contains("partial"))
    });
    let screen = session.visible();
    let first = screen.find("› first").unwrap();
    let second = screen.find("second").unwrap();
    let last = screen.find("partial").unwrap();
    assert!(first < second && second < last, "{screen}");
    session.send(b"\x03\x04");
    assert!(session.exit().success());
    assert_eq!(prompts(&workspace, &logs(&workspace)[0]), ["Wait"]);
}

#[test]
fn stop_restores_queued_work_instead_of_submitting_it() {
    let workspace = Workspace::new();
    workspace.put(
        "slow.json",
        r#"{"replies": [[{"text":"Working."},{"pause_ms":20000}]]}"#,
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("slow.json")));
    session.type_until(b"Wait\r", "Working.");
    session.type_until(b"Later\r/stop\r", "Stopped.");
    session.shows("› Later");
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(prompts(&workspace, &logs(&workspace)[0]), ["Wait"]);
}

#[test]
fn an_explicit_model_switch_does_not_unlock_the_plan_catalogue() {
    let workspace = Workspace::new();
    workspace.put("data/credentials/chatgpt.bin", "unavailable");
    let server = Server::start(Vec::new());
    let mut session = Session::responses(&workspace, &server, &[]);
    session.send(b"/model openai:small-window-model\r");
    shows_wrapped(
        &mut session,
        "Model: openai:small-window-model from the next request",
    );
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(server.finish().is_empty());
    assert!(!workspace.data().join("credentials/chatgpt.lock").exists());
}

#[test]
fn composer_styles_are_local_and_preserve_sent_text() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"/composer box\r", "╭──");
    session.type_until(b"/composer invalid\r", "Use /composer");
    session.shows("› /composer invalid");
    session.type_until(b"\x03/composer rules\r", "Composer set to rules");
    session.type_until(b"Hello\r", "Hello from the script.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(prompts(&workspace, &logs(&workspace)[0]), ["Hello"]);
}

#[test]
fn copy_picker_waits_for_enter_and_copies_only_the_selected_block() {
    let workspace = Workspace::new();
    let reply = "~~~rs\nfirst\n~~~\n~~~\n~~~\n~~~sh\nsecond\n~~~\n~~~\nunfinished";
    workspace.put(
        "blocks.json",
        &json!({"replies":[[{"text":reply}]]}).to_string(),
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("blocks.json")));
    session.model.capture = Some(Vec::new());
    session.type_until(b"Show\r", "unfinished");
    session.idle();
    session.type_until(b"/copy code\r", "Copy code · 1/2");
    session.shows("1 · first");
    session.type_until(b"\x1b[B", "Copy code · 2/2");
    session.shows("3 · second");
    session.send(b"\x1b");
    session.until("picker to close", |s| !s.contains("Copy code ·"));
    session.type_until(b"/copy code\r", "Copy code · 1/2");
    assert!(
        !session
            .model
            .capture
            .as_ref()
            .unwrap()
            .windows(5)
            .any(|w| w == b"\x1b]52;")
    );
    session.type_until(b"\x1b[B\r", "Clipboard request sent");
    let raw = session.model.capture.take().unwrap();
    assert_eq!(raw.windows(5).filter(|w| *w == b"\x1b]52;").count(), 1);
    let expected = b"\x1b]52;c;c2Vjb25kCg==\x1b\\";
    assert!(raw.windows(expected.len()).any(|w| w == expected));
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn copy_uses_only_finished_replies_from_this_session() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"/copy\r", "No completed reply");
    session.type_until(b"Hello\r", "Hello from the script.");
    session.idle();
    session.type_until(b"/copy 1\r", "No such code block");
    session.type_until(b"/copy\r", "Clipboard request sent");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn grouped_activity_keeps_details_and_splits_at_errors() {
    let workspace = Workspace::new();
    workspace.put("work/a.txt", "one\ntwo\n");
    workspace.put("work/b.txt", "three\n");
    let mut replies: Vec<_> = ["a.txt","b.txt","missing.txt","a.txt"].into_iter().enumerate().map(|(i,path)|json!([{"tool_call":{"id":format!("r-{i}"),"name":"read_file","arguments":{"path":path}}}])).collect();
    replies.push(json!([{"text":"Finished reading."}]));
    workspace.put("reads.json", &json!({"replies":replies}).to_string());
    let mut session = Session::start(&workspace, Some(&workspace.0.join("reads.json")));
    session.type_until(b"/activity grouped\r", "Activity set to grouped");
    session.type_until(b"Read\r", "Finished reading.");
    session.idle();
    let shown = session.contents();
    assert!(
        shown.contains("2 reads") && shown.contains("missing.txt") && shown.contains("Read a.txt"),
        "{shown}"
    );
    session.type_until(b"\x0f", "Read b.txt");
    session.send(b"\x1b");
    session.shows("Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn grouped_search_reports_counts_and_returns_to_idle() {
    let workspace = Workspace::new();
    workspace.put("work/a.txt", "one\ntwo\n");
    workspace.put(
        "search.json",
        r#"{"replies":[
        [{"tool_call":{"id":"a","name":"read_file","arguments":{"path":"a.txt"}}}],
        [{"tool_call":{"id":"b","name":"search_files","arguments":{"pattern":"one"}}}],
        [{"text":"Search finished."}]
    ]}"#,
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("search.json")));
    session.type_until(b"/activity grouped\r", "Activity set to grouped");
    session.type_until(b"Find\r", "Search finished.");
    session.idle();
    session.shows("1 read · 2 lines · 1 search");
    session.type_until(b"/activity each\r", "Activity set to each");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn palette_finds_actions_by_description_and_only_inserts_them() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"/palette\r", "Find command");
    session.type_until(b"return shell", "/exit");
    session.type_until(b"\r", "› /exit");
    session.type_until(b"\x03", "Ask Axio");
    session.type_until(b"/palette\r", "Find command");
    session.type_until(b"no-match", "No matching commands");
    session.send(b"\x1b");
    session.until("closed palette", |s| !s.contains("Find command"));
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(logs(&workspace).is_empty());
}

#[test]
fn theme_import_previews_user_colours_and_saves_an_independent_copy() {
    let workspace = Workspace::new();
    workspace.put("data/themes.json", r##"{"dawn":{"accent":"#123456","surface":"#ffffff"},"night":{"accent":"#ffddaa","surface":"#112233"}}"##);
    let vars = [("COLORTERM", "truecolor")];
    let mut session = Session::launch(&workspace, Some(&fixture("answer.json")), &[], &vars);
    session.model.capture = Some(Vec::new());
    session.type_until(b"/theme import\r", "▸ dawn");
    session.type_until(b"\x1b[B", "▸ night");
    session.type_until(b"\r", "Theme set to night");
    session.type_until(b"/settings\r", "Settings · default");
    session.shows("custom");
    session.type_until(b"\r", "Settings saved to default");
    session.send(b"\x04");
    assert!(session.exit().success());
    let raw = session.model.capture.take().unwrap();
    assert!(String::from_utf8_lossy(&raw).contains("38;2;255;221;170;48;2;17;34;51"));
    workspace.put("data/themes.json", "broken");
    let mut session = Session::launch(&workspace, Some(&fixture("answer.json")), &[], &vars);
    session.model.capture = Some(Vec::new());
    session.type_until(b"/composer box\r", "╭──");
    session.type_until(b"/theme import\r", "Could not import");
    session.send(b"\x15\x04");
    assert!(session.exit().success());
    let raw = session.model.capture.take().unwrap();
    assert!(String::from_utf8_lossy(&raw).contains("38;2;255;221;170;48;2;17;34;51"));
    assert!(logs(&workspace).is_empty());
}

#[test]
fn custom_theme_rejects_low_contrast_and_cancel_keeps_the_current_theme() {
    let workspace = Workspace::new();
    workspace.put(
        "work/themes.json",
        r##"{"project":{"accent":"#000000","surface":"#ffffff"}}"##,
    );
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"/theme import\r", "No user themes");
    session.type_until(b"\x15/theme custom #eeeeee #ffffff\r", "4.5:1");
    session.type_until(b"\x15/theme custom #000000 #ffffff\r", "▸ custom");
    session.send(b"\x1b");
    session.until("preview closed", |s| !s.contains("▸ custom"));
    session.type_until(b"/appearance save original\r", "Saved appearance original");
    session.send(b"\x04");
    assert!(session.exit().success());
    let profile: Value = serde_json::from_str(&workspace.get("data/appearance.json")).unwrap();
    assert_eq!(profile["original"]["Theme"], "native");
    assert!(logs(&workspace).is_empty());
}

#[test]
fn status_fields_preview_cancel_and_save_without_hiding_approval_state() {
    let workspace = Workspace::new();
    let script = super::edit_script(&workspace);
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"/status fields\r", "Status fields");
    session.type_until(b" ", "[ ] Model");
    session.send(b"\x1b");
    session.until("status restored", |s| {
        !s.contains("Status fields") && s.contains("Offline script")
    });
    assert!(!workspace.data().join("appearance.json").exists());
    session.type_until(b"/status fields\r \r", "Status fields applied");
    session.type_until(b"/settings\r", "Settings · default");
    session.type_until(b"\r", "Settings saved to default");
    session.send(b"\x04");
    assert!(session.exit().success());
    let mut session = Session::start(&workspace, Some(&script));
    session.shows("New session");
    assert!(!session.visible().contains("Offline script"));
    session.resize(40, 24);
    session.shows("default · no sandbox");
    session.type_until(b"Edit\r", "1 needs you");
    session.shows("y yes · n no");
    assert!(session.visible().contains("default · no sandbox"));
    session.type_until(b"n", "Done.");
    session.idle();
    session.until("request cleared", |s| !s.contains("1 needs you"));
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn minimal_status_keeps_configured_rules_and_sandbox_at_forty_columns() {
    let workspace = Workspace::new();
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions":{"deny":["shell:rm *"]}}"#,
    );
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.resize(40, 20);
    session.type_until(b"/layout minimal\r", "Layout set to minimal");
    session.shows("custom rules · no sandbox");
    session.type_until(b"/status\r", "Approvals: custom rules · no sandbox");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(logs(&workspace).is_empty());
}

#[test]
fn settings_save_to_the_active_profile_and_mute_approvals_after_restart() {
    let workspace = Workspace::new();
    let script = super::edit_script(&workspace);
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"/appearance save studio\r", "Saved appearance studio");
    session.type_until(b"/settings\r", "Settings · studio");
    session.type_until(b"\x1b[F\x1b[C", "off ← bell");
    session.type_until(b"\x1b[H\x1b[C", "inline");
    session.send(b"\x1b[200~/mode allow\x1b[201~");
    session.type_until(b"\r", "Settings saved to studio");
    session.shows("› /mode allow");
    session.send(b"\x15\x04");
    assert!(session.exit().success());
    let profile: Value = serde_json::from_str(&workspace.get("data/appearance.json")).unwrap();
    assert_eq!(profile["studio"]["Notifications"], "off");
    assert_eq!(profile["studio"]["Layout"], "inline");
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Finish the notes\r", "y yes · n no · Esc declines");
    session.type_until(b"y", "Done.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(session.model.bells, 0);
}

#[test]
fn settings_cancel_and_failed_save_restore_the_previous_design() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"/settings\r", "Settings · default");
    session.type_until(b"\x1b[C", "inline");
    session.send(b"\x1b");
    session.until("cancelled settings", |s| !s.contains("Settings · default"));
    assert!(!workspace.data().join("appearance.json").exists());
    session.type_until(b"/settings\r", "classic");
    session.type_until(b"\x1b[C", "inline");
    workspace.put("data/appearance.json", "broken");
    session.type_until(b"\r", "Could not save settings");
    session.type_until(b"/settings\r", "classic");
    session.send(b"\x1b");
    session.until("closed settings", |s| !s.contains("Settings · default"));
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(workspace.get("data/appearance.json"), "broken");
    assert!(logs(&workspace).is_empty());
}

#[test]
fn appearance_preview_rolls_back_and_explicit_save_survives_restart() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"/appearance\r", "Appearance");
    session.type_until(b"\x1b[C", "inline");
    session.send(b"\x1b");
    session.until("preview closed", |s| !s.contains("Appearance"));
    session.type_until(b"/layout conversation\r", "Layout set to conversation");
    session.type_until(b"/theme iris\r", "Theme set to iris");
    session.type_until(b"/composer box\r", "╭──");
    session.type_until(b"/appearance save studio\r", "Saved appearance studio");
    session.send(b"\x04");
    assert!(session.exit().success());
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.shows("╭──");
    session.type_until(b"/layout minimal\r", "Layout set to minimal");
    session.type_until(b"/layout studio\r", "Layout set to studio");
    session.shows("╭──");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(logs(&workspace).is_empty());
}

#[test]
fn corrupt_appearance_is_reported_and_never_replaced() {
    let workspace = Workspace::new();
    workspace.put("data/appearance.json", "not json");
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.shows("Could not load appearance");
    session.type_until(b"/appearance save studio\r", "Could not save appearance");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(workspace.get("data/appearance.json"), "not json");
}

#[test]
fn a_stale_appearance_editor_cannot_replace_another_sessions_profile() {
    let workspace = Workspace::new();
    let mut a = Session::start(&workspace, Some(&fixture("answer.json")));
    let mut b = Session::start(&workspace, Some(&fixture("answer.json")));
    a.shows("Ask Axio");
    b.shows("Ask Axio");
    a.type_until(b"/appearance save first\r", "Saved appearance first");
    b.type_until(b"/appearance save second\r", "Could not save appearance");
    assert_eq!(
        serde_json::from_str::<Value>(&workspace.get("data/appearance.json")).unwrap()["active"],
        "first"
    );
    for session in [&mut a, &mut b] {
        session.send(b"\x04");
        assert!(session.exit().success());
    }
}

#[test]
fn wheel_scrolls_the_workspace_without_editing_the_draft() {
    let workspace = Workspace::new();
    let body: String = (1..=50).map(|i| format!("line {i:02}\n")).collect();
    workspace.put(
        "wheel.json",
        &json!({"replies":[[{"text":body}]]}).to_string(),
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("wheel.json")));
    session.type_until(b"Hello\r", "line 50");
    session.idle();
    session.type_until(b"draft\x1bOR", "AXIO / workspace");
    assert_eq!(session.model.mode(1000), Some(true));
    assert_eq!(session.model.mode(1006), Some(true));
    session.type_until(b"\x1b[H", "line 01");
    session.type_until(b"\x1b[<65;10;5M", "4 of ");
    assert!(!session.visible().contains("line 01"));
    session.type_until(b"\x1b[<64;10;5M", "line 01");
    session.type_until(b"q\x1b[<64;10;5M!", "› draft!");
    assert_eq!(session.model.mode(1000), Some(false));
    assert_eq!(session.model.mode(1006), Some(false));
    session.send(b"\x15\x04");
    assert!(session.exit().success());
}

#[test]
fn workspace_opens_a_separate_view_and_returns_to_a_live_draft() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"/layout workspace\r", "Layout set to workspace");
    session.type_until(b"Hello\r", "Hello from the script.");
    session.idle();
    session.type_until(b"draft\x1bOR", "F3 or Esc");
    assert_eq!(session.model.mode(1049), Some(true));
    session.shows("Hello from the script.");
    session.send(b"\x1b");
    session.shows("› draft");
    assert_eq!(session.model.mode(1049), Some(false));
    session.type_until(b"\x03", "Ask Axio");
    session.type_until(b"/inspect\r", "F3 or Esc");
    session.send(b"\x1b");
    session.shows("Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(prompts(&workspace, &logs(&workspace)[0]), ["Hello"]);
}

#[test]
fn every_inspection_tab_returns_to_the_original_screen() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"/inspect\r", "AXIO / workspace");
    for mode in ["inspector", "review", "command-centre", "workspace"] {
        session.type_until(b"\t", &format!("AXIO / {mode}"));
    }
    session.send(b"q");
    session.shows("Ask Axio");
    assert_eq!(session.model.mode(1049), Some(false));
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn review_inspects_the_applied_patch_without_changing_files() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&super::edit_script(&workspace)));
    session.type_until(b"/layout review\r", "Layout set to review");
    session.type_until(b"Edit\r", super::PROPOSAL);
    std::thread::sleep(super::AFTER_GUARD);
    session.type_until(b"y", "Done.");
    session.idle();
    session.type_until(b"/inspect\r", "AXIO / review");
    session.shows("+ a final");
    session.send(b"q");
    session.shows("Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(workspace.get("work/notes.txt"), "a final\n");
}

#[test]
fn a_saved_motion_choice_and_shortcut_keep_multiline_drafts() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"/keybindings f2\r", "Appearance shortcut: f2");
    session.type_until(b"\x1b[200~one\ntwo\x1b[201~", "two");
    session.type_until(b"\x1bOQ", "Appearance");
    session.type_until(b"\x1b[F", "Motion");
    session.type_until(b"\x1b[C", "pulse");
    session.type_until(b"\r", "Appearance applied");
    session.shows("› one");
    session.shows("two");
    session.type_until(b"\x03", "Ask Axio");
    session.type_until(b"/appearance save quiet\r", "Saved appearance quiet");
    session.send(b"\x04");
    assert!(session.exit().success());
    let profile = serde_json::from_str::<Value>(&workspace.get("data/appearance.json")).unwrap();
    assert_eq!(profile["quiet"]["Motion"], "pulse");
}

#[test]
fn a_saved_density_name_and_the_builtin_are_both_reachable() {
    let workspace = Workspace::new();
    workspace.put("data/appearance.json", r#"{"active":"compact","compact":{"Layout":"focus","Theme":"iris","Composer":"box","Activity":"grouped","Spacing":"normal","Status":"model","Shortcut":"off"}}"#);
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.shows("╭──");
    session.type_until(b"/layout preset compact\r", "Layout set to preset compact");
    session.until("bare composer", |s| {
        !s.contains("╭──") && s.contains("Ask Axio")
    });
    session.type_until(b"/layout compa\t", "› /layout compact");
    session.type_until(b"\r", "Layout set to compact");
    session.shows("╭──");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn compact_and_comfortable_group_reads_with_distinct_composers() {
    for layout in ["compact", "comfortable"] {
        let workspace = Workspace::new();
        workspace.put("work/a", "one");
        workspace.put("work/b", "two");
        workspace.put(
            "reads.json",
            r#"{"replies":[
            [{"tool_call":{"id":"a","name":"read_file","arguments":{"path":"a"}}}],
            [{"tool_call":{"id":"b","name":"read_file","arguments":{"path":"b"}}}],
            [{"text":"Finished."}]
        ]}"#,
        );
        let mut session = Session::start(&workspace, Some(&workspace.0.join("reads.json")));
        session.type_until(
            format!("/layout {layout}\r").as_bytes(),
            &format!("Layout set to {layout}"),
        );
        session.type_until(b"Read\r", "Finished.");
        session.shows("2 reads");
        session.idle();
        session.type_until(b"draft", "› draft");
        assert_eq!(
            session.visible().contains("────"),
            layout == "comfortable",
            "{}",
            session.visible()
        );
        session.send(b"\x15\x04");
        assert!(session.exit().success());
    }
}

#[test]
fn density_layouts_group_or_expand_activity_without_changing_approvals() {
    for layout in ["compact", "comfortable", "detailed"] {
        let workspace = Workspace::new();
        let script = super::edit_script(&workspace);
        let mut session = Session::start(&workspace, Some(&script));
        session.type_until(
            format!("/layout {layout}\r").as_bytes(),
            &format!("Layout set to {layout}"),
        );
        session.type_until(b"Finish\r", "y yes · n no · Esc declines");
        assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
        session.type_until(b"y", "Done.");
        session.idle();
        if layout == "detailed" {
            session.shows("Activity · 2 calls");
            session.shows("╭──");
            session.send(b"\x14");
            session.until("folded activity", |s| !s.contains("Activity · 2 calls"));
        } else {
            assert!(!session.visible().contains("Activity · 2 calls"));
        }
        session.send(b"\x04");
        assert!(session.exit().success());
        assert_eq!(workspace.get("work/notes.txt"), "a final\n");
    }
}

#[test]
fn density_preserves_custom_fields_and_detailed_reopens_after_restart() {
    let workspace = Workspace::new();
    let script = super::edit_script(&workspace);
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"/theme iris\r", "Theme set to iris");
    session.type_until(b"/status fields\r \r", "Status fields applied");
    session.type_until(b"/layout detailed\r", "Layout set to detailed");
    session.type_until(b"/appearance save studio\r", "Saved appearance studio");
    session.send(b"\x04");
    assert!(session.exit().success());
    let data: Value = serde_json::from_str(&workspace.get("data/appearance.json")).unwrap();
    assert_eq!(data["studio"]["Theme"], "iris");
    assert!(data["studio"]["Status"].is_array());
    let mut session = Session::start(&workspace, Some(&script));
    session.shows("╭──");
    assert!(!session.visible().contains("Offline script"));
    session.type_until(b"Finish\r", "y yes · n no · Esc declines");
    session.type_until(b"y", "Done.");
    session.shows("Activity · 2 calls");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn each_layout_restores_a_draft_across_full_screen_and_resize() {
    let workspace = Workspace::new();
    let mut session = Session::launch(
        &workspace,
        Some(&fixture("answer.json")),
        &[],
        &[("NO_COLOR", "1")],
    );
    for layout in [
        "compact",
        "comfortable",
        "detailed",
        "minimal",
        "inline",
        "conversation",
        "focus",
        "workspace",
        "inspector",
        "review",
        "command-centre",
        "zen",
        "custom",
        "classic",
    ] {
        session.type_until(
            format!("/layout {layout}\r").as_bytes(),
            &format!("Layout set to {layout}"),
        );
        session.type_until("draft 界".as_bytes(), "draft 界");
        session.type_until(b"\x1bOR", "F3 or Esc");
        session.resize(38, 12);
        session.send(b"\t");
        session.shows("Tab view");
        session.resize(80, 24);
        session.send(b"q");
        session.shows("draft 界");
        session.type_until(b"\x03", "Ask Axio");
    }
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(logs(&workspace).is_empty());
}

#[test]
fn terminal_demo_exercises_the_real_review_and_response() {
    let workspace = Workspace::new();
    workspace.put(
        "work/retry.rs",
        "while retries <= limit {\n    retry();\n}\n",
    );
    workspace.put("work/notes.txt", "Allow three retries.\n");
    let script =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/terminal-demo.json");
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"/layout conversation\r", "Layout set to conversation");
    session.type_until(b"Fix the retry limit\r", "Edit retry.rs");
    std::thread::sleep(super::AFTER_GUARD);
    session.type_until(b"y", "The loop now stops");
    session.idle();
    session.shows("2 reads");
    session.shows("while retries < limit");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(
        workspace.get("work/retry.rs"),
        "while retries < limit {\n    retry();\n}\n"
    );
}

#[test]
fn termination_restores_the_primary_screen_from_an_inspector() {
    use std::os::unix::process::ExitStatusExt;
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"/inspect\r", "F3 or Esc");
    assert_eq!(session.model.mode(1049), Some(true));
    // SAFETY: the unreaped child is our isolated PTY session.
    assert_eq!(
        unsafe { libc::kill(session.child.id() as libc::pid_t, libc::SIGTERM) },
        0
    );
    assert_eq!(session.exit().signal(), Some(libc::SIGTERM));
    assert_eq!(session.model.mode(1049), Some(false));
}

#[test]
fn short_windows_keep_the_choice_visible_above_the_draft() {
    let workspace = Workspace::new();
    workspace.put("work/pearl.txt", "demo");
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.resize(36, 4);
    session.type_until(b"/he", "› /he");
    assert!(
        session.visible().contains("▸ /help"),
        "{}",
        session.visible()
    );
    session.type_until(b"\x03", "Ask Axio");
    session.type_until(b"@pea", "pearl.txt");
    assert!(session.visible().contains("› @pea"));
    session.type_until(b"\x03", "Ask Axio");
    session.type_until(b"/appearance\r", "Layout");
    session.type_until(b"\x1b[B\x1b[C", "lagoon");
    assert!(session.visible().contains("Theme"));
    session.send(b"\x1b");
    session.until("preview dismissed", |s| !s.contains("lagoon"));
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(logs(&workspace).is_empty());
}

#[test]
fn narrow_command_menu_preserves_descriptions_and_enter_actions() {
    let workspace = Workspace::new();
    workspace.put("work/pearl.txt", "demo");
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.resize(36, 16);
    session.type_until(b"/", "› /");
    assert!(
        session.visible().contains("List the commands"),
        "{}",
        session.visible()
    );
    session.type_until(b"\x03", "Ask Axio");
    session.type_until(b"@pea", "pearl.txt");
    assert!(
        session.visible().contains("Enter inserts"),
        "{}",
        session.visible()
    );
    session.type_until(b"rl.txt", "› @pearl.txt");
    assert!(
        session.visible().contains("Enter sends"),
        "{}",
        session.visible()
    );
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(logs(&workspace).is_empty());
}

#[test]
fn inspect_follows_the_current_reply_and_returns_to_the_draft() {
    let workspace = Workspace::new();
    workspace.put(
        "live.json",
        r#"{"replies":[[
        {"text":"Opening line\n"},{"pause_ms":900},
        {"text":"Latest line\n"},{"pause_ms":900},{"text":"All done."}
    ]]}"#,
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("live.json")));
    session.type_until(b"Current task\r", "Opening line");
    session.type_until(b"next draft\x1bOR", "AXIO / workspace");
    assert!(session.visible().contains("Current task"));
    assert!(session.visible().contains("Opening line"));
    session.shows("Latest line");
    assert_eq!(session.model.mode(1049), Some(true));
    // The final text can be visible in the inspector before the end event.
    session.until("completed reply back inline", |s| {
        s.contains("All done.") && s.contains("› next draft")
    });
    session.idle();
    assert_eq!(session.model.mode(1049), Some(false));
    assert!(session.visible().contains("› next draft"));
    assert_eq!(session.contents().matches("Latest line").count(), 1);
    session.send(b"\x15\x04");
    assert!(session.exit().success());
    assert_eq!(prompts(&workspace, &logs(&workspace)[0]), ["Current task"]);
}

#[test]
fn inspect_yields_to_an_inline_review_and_preserves_the_draft() {
    let workspace = Workspace::new();
    let script = super::edit_script(&workspace);
    let mut plan: Value = serde_json::from_str(&workspace.get("edit.json")).unwrap();
    plan["replies"][1]
        .as_array_mut()
        .unwrap()
        .insert(0, json!({"pause_ms":1000}));
    workspace.put("edit.json", &plan.to_string());
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Edit\r", "Read notes.txt");
    session.type_until(b"keep draft\x1bOR", "AXIO / workspace");
    session.type_until(b"\t", "AXIO / inspector");
    assert!(session.visible().contains("Read notes.txt"));
    session.shows(super::PROPOSAL);
    assert_eq!(session.model.mode(1049), Some(false));
    assert!(session.visible().contains("› keep draft"));
    std::thread::sleep(super::AFTER_GUARD);
    session.type_until(b"n", "Done.");
    session.idle();
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
    session.send(b"\x15\x04");
    assert!(session.exit().success());
}

#[test]
fn inspect_during_a_turn_can_close_or_stop_without_queuing_a_command() {
    let workspace = Workspace::new();
    workspace.put("wait.json", r#"{"replies":[[{"pause_ms":20000}]]}"#);
    let mut session = Session::start(&workspace, Some(&workspace.0.join("wait.json")));
    session.type_until(b"Wait\r", "Waiting for reply");
    session.type_until(b"/inspect\r", "AXIO / workspace");
    session.type_until(b"q", "Ask Axio");
    assert_eq!(session.model.mode(1049), Some(false));
    session.shows("Waiting for reply");
    session.type_until(b"draft\x1bOR", "AXIO / workspace");
    session.type_until(b"\x03", "Stopped.");
    session.idle();
    assert!(session.visible().contains("› draft"));
    assert_eq!(session.model.mode(1049), Some(false));
    session.send(b"\x15\x04");
    assert!(session.exit().success());
    assert_eq!(prompts(&workspace, &logs(&workspace)[0]), ["Wait"]);
}

#[test]
fn tab_completes_design_arguments_without_running_or_erasing_undo() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"/layout con", "Tab: conversation");
    session.type_until(b"\t", "› /layout conversation");
    assert!(!session.contents().contains("Layout set"));
    session.type_until(b"\x1f", "Tab: conversation");
    session.type_until(b"\t\r", "Layout set to conversation");
    session.type_until(b"/theme ir\t", "› /theme iris");
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(logs(&workspace).is_empty());
}

#[test]
fn inspector_searches_folded_results_after_resume_and_respects_the_branch() {
    let workspace = Workspace::new();
    workspace.put(
        "work/data.txt",
        &format!("first quartz\n{}last QUARTZ\n", "between\n".repeat(60)),
    );
    workspace.put("find.json", r#"{"replies":[
        [{"reasoning":"hidden quartz"},{"tool_call":{"id":"read","name":"read_file","arguments":{"path":"data.txt"}}}],
        [{"text":"Read complete."}],
        [{"text":"Abandoned quartz."}]
    ]}"#);
    let script = workspace.0.join("find.json");
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Look\r", "Read complete.");
    session.idle();
    session.type_until(b"More\r", "Abandoned quartz.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    workspace.put("work/data.txt", "changed on disk");
    let mut session = Session::launch(&workspace, Some(&script), &["--continue"], &[]);
    session.type_until(b"draft\x1bOR\t", "AXIO / inspector");
    session.type_until(b"/quartz\r", "Session · 1/3");
    session.shows("first quartz");
    session.type_until(b"n", "last QUARTZ");
    session.shows("Session · 2/3");
    session.type_until(b"n", "Abandoned quartz.");
    session.type_until(b"p", "last QUARTZ");
    session.type_until(b"\x1b", "AXIO / inspector");
    session.type_until(b"q", "› draft");
    session.type_until(b"\x15/branch\r", "Branch before which prompt?");
    session.type_until(b"\r", "Branched before");
    session.type_until(b"\x1bOR\t", "AXIO / inspector");
    session.type_until(b"/quartz\r", "Session · 1/2");
    assert!(!session.visible().contains("Abandoned"));
    session.type_until(b"q", "› More");
    session.send(b"\x15\x04");
    assert!(session.exit().success());
}

#[test]
fn workspace_searches_resumed_answers_and_leaves_the_draft_alone() {
    let workspace = Workspace::new();
    workspace.put(
        "past.json",
        r#"{"replies":[[{"text":"Quartz hills."}],[{"text":"Cobalt sea."}]]}"#,
    );
    let script = workspace.0.join("past.json");
    let mut session = Session::start(&workspace, Some(&script));
    for (prompt, answer) in [
        ("First question", "Quartz hills."),
        ("Last question", "Cobalt sea."),
    ] {
        session.type_until(format!("{prompt}\r").as_bytes(), answer);
        session.idle();
    }
    session.type_until(b"\x1bOR", "AXIO / workspace");
    session.type_until(b"\x1b[C", "Quartz hills.");
    assert!(session.visible().contains("Quartz hills."));
    session.type_until(b"q", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());

    let mut session = Session::launch(&workspace, Some(&script), &["--continue"], &[]);
    session.type_until(b"my draft\x1bOR", "AXIO / workspace");
    session.type_until(b"/quARTz", "Quartz hills.");
    let screen = session.visible();
    assert!(
        screen.contains("First question") && !screen.contains("Last question"),
        "{screen}"
    );
    let screen = session.screen.screen();
    assert!(screen.cell(3, 0).unwrap().inverse());
    assert!(screen.cell(3, 5).unwrap().inverse());
    assert!(!screen.cell(3, 6).unwrap().inverse());
    session.type_until(b"zzz", "No matching turns");
    session.type_until(b"\x1b", "Cobalt sea.");
    session.type_until(b"/first question\r", "Quartz hills.");
    session.type_until(b"q", "› my draft");
    session.type_until(b"\x03", "Ask Axio");
    session.type_until(b"/new\r", "Started a new session");
    session.type_until(b"\x1bOR", "AXIO / workspace");
    session.type_until(b"/quartz", "No matching turns");
    session.send(b"\x1b");
    session.type_until(b"q", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn inspector_tracks_running_output_then_expands_and_folds_the_result() {
    let workspace = Workspace::new();
    workspace.put("work/watch.sh", "echo started\ni=0; while [ ! -f more ] && [ $i -lt 120 ]; do sleep 0.05; i=$((i+1)); done\necho middle\ni=0; while [ ! -f done ] && [ $i -lt 120 ]; do sleep 0.05; i=$((i+1)); done\necho final-output\n");
    workspace.put(
        "watch.json",
        r#"{"replies":[
        [{"tool_call":{"id":"watch","name":"shell","arguments":{"command":"sh watch.sh"}}}],
        [{"text":"Finished watching."}]]}"#,
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("watch.json")));
    session.type_until(b"/layout inspector\r", "Layout set to inspector");
    session.type_until(b"Watch\r", "Run sh watch.sh");
    std::thread::sleep(super::AFTER_GUARD);
    session.type_until(b"y", "started");
    session.type_until(b"\x1bOR", "AXIO / inspector");
    let live = session.visible();
    assert!(
        live.contains("started") && live.contains("Running sh watch.sh"),
        "{live}"
    );
    workspace.put("work/more", "");
    session.shows("middle");
    session.shows("Running sh watch.sh · 1 s");
    workspace.put("work/done", "");
    session.shows("Finished watching.");
    session.idle();
    session.type_until(b"/inspect\r", "AXIO / inspector");
    assert!(session.visible().contains("Enter expand"));
    assert!(!session.visible().contains("final-output"));
    session.type_until(b"\r", "final-output");
    session.type_until(b"\r", "Enter expand");
    assert!(!session.visible().contains("final-output"));
    session.type_until(b"/final-output\r", "Session · 1/1 · Result");
    session.shows("final-output");
    session.type_until(b"q", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn external_editor_owns_input_and_returns_an_unsent_undoable_draft() {
    let workspace = Workspace::new();
    workspace.put(
        "edit draft.sh",
        r#"
set -eu
test "$(cat "$1")" = "original"
printf 'Editor ready\n'
read -r answer
printf '%s\nsecond line\n' "$answer" > "$1"
printf '%s' "$1" > editor-path
"#,
    );
    let editor = format!("/bin/sh '{}'", workspace.0.join("edit draft.sh").display());
    let mut session = Session::launch(
        &workspace,
        Some(&fixture("answer.json")),
        &[],
        &[("VISUAL", &editor), ("EDITOR", "/usr/bin/false")],
    );
    session.type_until(b"original\x18\x05", "Editor ready");
    assert_eq!(super::settings(&session.slave), session.before);
    assert_eq!(session.model.mode(2004), Some(false));
    assert_eq!(session.model.mode(1004), Some(false));
    session.type_until(b"revised\r", "second line");
    assert!(session.visible().contains("› revised"));
    assert_eq!(session.model.mode(2004), Some(true));
    assert_eq!(session.model.mode(1004), Some(true));
    assert!(!Path::new(&workspace.get("work/editor-path")).exists());
    session.type_until(b"\x1f", "› original");
    session.send(b"\x15\x04");
    assert!(session.exit().success());
    assert!(!workspace.data().join("sessions").exists());
}

#[test]
fn external_editor_failure_or_no_save_preserves_draft_and_cursor() {
    for (cmd, message) in [
        ("/usr/bin/true", "Draft unchanged"),
        ("/usr/bin/false", "Editor failed"),
        ("/missing/axio-editor", "Could not start editor"),
    ] {
        let workspace = Workspace::new();
        let mut session = Session::launch(
            &workspace,
            Some(&fixture("answer.json")),
            &[],
            &[("VISUAL", ""), ("EDITOR", cmd)],
        );
        session.type_until(b"ac\x1b[D\x18\x05", message);
        session.type_until(b"b", "› abc");
        session.send(b"\x03\x04");
        assert!(session.exit().success());
    }
}

#[test]
fn external_editor_sees_expanded_pastes_and_rejects_invalid_text() {
    let workspace = Workspace::new();
    workspace.put(
        "invalid.sh",
        r#"
set -eu
cp "$1" received
printf '\377' > "$1"
"#,
    );
    let editor = format!("/bin/sh '{}'", workspace.0.join("invalid.sh").display());
    let mut session = Session::launch(
        &workspace,
        Some(&fixture("answer.json")),
        &[],
        &[("VISUAL", &editor)],
    );
    let paste = "pasted line\n".repeat(40);
    session.type_until(
        format!("\x1b[200~{paste}\x1b[201~").as_bytes(),
        "[Pasted text",
    );
    session.type_until(b"\x18\x05\r", "Could not read the saved draft");
    assert_eq!(workspace.get("work/received"), paste);
    assert!(session.visible().contains("[Pasted text"));
    session.send(b"\x03\x04");
    assert!(session.exit().success());
    assert!(!workspace.data().join("sessions").exists());
}

#[test]
fn custom_shortcuts_replace_defaults_and_leave_ctrl_c_available() {
    let workspace = Workspace::new();
    workspace.put("data/keybindings.conf", "Ctrl+R = F8, Alt+R\nF3 = F9\n");
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"hello\x12!", "› hello!");
    assert!(!session.visible().contains("Search prompts:"));
    for shortcut in [b"\x1b[19~".as_slice(), b"\x1br"] {
        session.type_until(shortcut, "Search prompts:");
        session.type_until(b"\x03", "› hello!");
        session.until("closed search", |s| !s.contains("Search prompts:"));
    }
    session.type_until(b"\x1b[20~", "AXIO / workspace");
    session.type_until(b"\x1b[20~", "› hello!");
    session.type_until(b"\x03", "Ask Axio");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn conflicting_shortcuts_report_the_line_and_keep_defaults() {
    let workspace = Workspace::new();
    workspace.put(
        "data/keybindings.conf",
        "# my keys\nCtrl+R = F8\nCtrl+O = F8\n",
    );
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.shows("keybindings.conf line 3");
    session.type_until(b"\x12", "Search prompts:");
    session.send(b"\x03\x04");
    assert!(session.exit().success());
}

#[test]
fn project_shortcuts_cannot_change_the_draft_keys() {
    let workspace = Workspace::new();
    workspace.put("work/.axio/keybindings.conf", "Ctrl+R = F8\n");
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"\x12", "Search prompts:");
    session.send(b"\x03\x04");
    assert!(session.exit().success());
}

#[test]
fn workspace_settings_follow_the_folder_and_reset_to_the_user_profile() {
    let workspace = Workspace::new();
    let other = Workspace::new();
    let script = fixture("answer.json");
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"/appearance save studio\r", "Saved appearance studio");
    let global = workspace.get("data/appearance.json");
    session.type_until(b"/settings workspace\r", "Settings · this workspace");
    session.type_until(b"\x1b[C", "inline");
    session.type_until(b"\r", "Settings saved to this workspace");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(workspace.get("data/appearance.json"), global);
    let saved = workspace.get("data/workspace-appearance.json");
    assert!(!saved.contains(workspace.work().to_str().unwrap()));

    let mut second = Session::launch(
        &other,
        Some(&script),
        &[],
        &[("AXIO_DIR", workspace.data().to_str().unwrap())],
    );
    second.type_until(b"/settings\r", "Settings · studio");
    assert!(second.visible().contains("classic"));
    second.send(b"\x1b");
    second.until("cancelled picker", |s| !s.contains("Settings · studio"));
    second.send(b"\x04");
    assert!(second.exit().success());

    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"/settings\r", "Settings · this workspace");
    assert!(session.visible().contains("inline"));
    session.send(b"\x1b");
    session.until("cancelled picker", |s| {
        !s.contains("Settings · this workspace")
    });
    session.type_until(b"/settings reset-workspace\r", "Using global settings");
    session.type_until(b"/settings\r", "Settings · studio");
    assert!(session.visible().contains("classic"));
    session.send(b"\x1b");
    session.until("cancelled picker", |s| !s.contains("Settings · studio"));
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(workspace.get("data/appearance.json"), global);
    assert_eq!(workspace.get("data/workspace-appearance.json"), "{}");
}

#[test]
fn workspace_settings_cancel_and_stale_save_leave_the_winning_snapshot_intact() {
    let workspace = Workspace::new();
    let script = fixture("answer.json");
    let mut stale = Session::start(&workspace, Some(&script));
    stale.type_until(b"/settings workspace\r", "Settings · this workspace");
    stale.type_until(b"\x1b[C", "inline");
    stale.send(b"\x1b");
    stale.until("cancelled picker", |s| {
        !s.contains("Settings · this workspace")
    });
    assert!(!workspace.data().join("workspace-appearance.json").exists());
    stale.type_until(b"/settings workspace\r", "Settings · this workspace");
    assert!(stale.visible().contains("classic"));
    let mut winner = Session::start(&workspace, Some(&script));
    winner.type_until(b"/settings workspace\r", "Settings · this workspace");
    winner.type_until(b"\x1b[C", "inline");
    winner.type_until(b"\r", "Settings saved to this workspace");
    winner.send(b"\x04");
    assert!(winner.exit().success());
    let saved = workspace.get("data/workspace-appearance.json");
    stale.type_until(b"\r", "Could not save settings");
    stale.send(b"\x04");
    assert!(stale.exit().success());
    assert_eq!(workspace.get("data/workspace-appearance.json"), saved);
    assert!(!workspace.data().join("appearance.json").exists());
}

#[test]
fn damaged_workspace_settings_are_reported_and_preserved() {
    let workspace = Workspace::new();
    for broken in ["not json", r#"{"invalid":{}}"#] {
        workspace.put("data/workspace-appearance.json", broken);
        let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
        session.shows("Could not load workspace settings");
        session.type_until(b"/settings workspace\r", "Could not open settings");
        session.type_until(
            b"/settings reset-workspace\r",
            "Could not reset workspace settings",
        );
        session.send(b"\x04");
        assert!(session.exit().success());
        assert_eq!(workspace.get("data/workspace-appearance.json"), broken);
    }
}
