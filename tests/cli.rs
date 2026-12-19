use std::fs;
use std::io::{Write, pipe};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

#[path = "cli/auth.rs"]
mod auth;
#[path = "cli/background.rs"]
mod background;
#[path = "cli/compaction.rs"]
mod compaction;
#[path = "cli/config.rs"]
mod config;
#[path = "cli/context_use.rs"]
mod context_use;
#[path = "cli/controls.rs"]
mod controls;
#[path = "cli/desktop.rs"]
mod desktop;
#[path = "cli/endpoints.rs"]
mod endpoints;
#[path = "cli/environment.rs"]
mod environment;
#[path = "cli/find.rs"]
mod find;
#[path = "cli/help.rs"]
mod help;
#[cfg(unix)]
#[path = "cli/interactive.rs"]
mod interactive;
#[path = "cli/outputs.rs"]
mod outputs;
#[path = "cli/overflow.rs"]
mod overflow;
#[path = "cli/reasoning.rs"]
mod reasoning;
#[path = "cli/resume.rs"]
mod resume;
#[path = "cli/retry.rs"]
mod retry;
#[path = "cli/scenario.rs"]
mod scenario;
#[path = "cli/search.rs"]
mod search;
#[path = "cli/sessions.rs"]
mod sessions;
#[path = "cli/settings.rs"]
mod settings;
#[path = "cli/setup.rs"]
mod setup;
#[path = "cli/usage.rs"]
mod usage;

/// A new child holds copies of this process's descriptors until it runs
/// its program. Tests start children while holding this lock, so a test
/// that closes a pipe's reader under it knows no other child kept a copy.
static SPAWN: Mutex<()> = Mutex::new(());

fn spawning() -> MutexGuard<'static, ()> {
    SPAWN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn start(command: &mut Command) -> Child {
    let _spawning = spawning();
    command.spawn().expect("start axio")
}

/// Runs `axio` with no terminal: stdin is empty and stdout a pipe.
fn axio(args: &[&str]) -> Output {
    let child = start(
        Command::new(env!("CARGO_BIN_EXE_axio"))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    );
    child.wait_with_output().expect("wait for axio")
}

#[test]
fn version_matches_the_package() {
    for flag in ["--version", "-V"] {
        let output = axio(&[flag]);
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap().trim(),
            concat!("axio ", env!("CARGO_PKG_VERSION"))
        );
    }
}

/// With a terminal on both stdin and stdout, no arguments opens a
/// session instead; the interactive tests cover that.
#[test]
fn no_arguments_without_a_terminal_and_help_show_the_same_usage() {
    let help = axio(&["--help"]);
    assert!(help.status.success());
    assert!(help.stderr.is_empty());
    let usage = String::from_utf8_lossy(&help.stdout);
    assert!(usage.contains("--version"));
    assert!(usage.contains("interactive session"));
    assert!(usage.contains("0 success, 1 failure, 2 usage or input error, 130 interrupted"));
    assert_eq!(axio(&[]), help);
    assert_eq!(axio(&["-h"]), help);
}

#[test]
fn unsupported_input_fails_without_echoing_it() {
    for args in [&["sample-prompt"][..], &["--version", "sample-prompt"]] {
        let output = axio(args);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("--help"));
        assert!(!error.contains("sample-prompt"));
    }
}

#[test]
fn demo_is_an_unsupported_command() {
    let unsupported = axio(&["sample-command"]);
    assert_eq!(unsupported.status.code(), Some(2));
    assert_eq!(axio(&["demo"]), unsupported);
    assert!(!text(&axio(&["--help"]).stdout).contains("demo"));
}

/// A private folder per test, removed on drop: `work` is the workspace
/// and `data` holds Axio's data, so nothing reaches real user folders.
struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Workspace {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let root = std::env::temp_dir().join(format!(
            "axio-cli-{}-{}-{nanos}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("work")).unwrap();
        Workspace(root)
    }

    fn work(&self) -> PathBuf {
        self.0.join("work")
    }

    fn data(&self) -> PathBuf {
        self.0.join("data")
    }

    /// Writes a file, private on Unix whatever the umask, since Axio
    /// refuses a data folder or trust record that others can write.
    fn put(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        let mut folders = fs::DirBuilder::new();
        folders.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            folders.mode(0o700);
        }
        folders.create(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        }
    }

    fn get(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap()
    }

    /// The variables that name the home folder and the platform's
    /// configuration and data folders, set inside the workspace's root, so
    /// no instruction, settings or trust file of a real user is ever read
    /// or written, even by a test that unsets `AXIO_DIR`.
    fn home(&self) -> [(&'static str, PathBuf); 6] {
        [
            ("HOME", self.0.clone()),
            ("USERPROFILE", self.0.clone()),
            ("XDG_CONFIG_HOME", self.0.join("config")),
            ("XDG_DATA_HOME", self.0.join("local")),
            ("APPDATA", self.0.join("config")),
            ("LOCALAPPDATA", self.0.join("local")),
        ]
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/ask")
        .join(name)
}

const SCRIPT: &str = "AXIO_DEV_SCRIPT";
const MODEL: &str = "AXIO_MODEL";
/// Development only: points the Responses provider at a test server,
/// which then receives the development key and never a cloud key.
const ENDPOINT: &str = "AXIO_DEV_OPENAI_ENDPOINT";
const KEY_VARIABLE: &str = "OPENAI_API_KEY";
/// The Messages provider's development endpoint.
const ANTHROPIC_ENDPOINT: &str = "AXIO_DEV_ANTHROPIC_ENDPOINT";
const ANTHROPIC_KEY_VARIABLE: &str = "ANTHROPIC_API_KEY";
/// The OpenCode Go provider's development endpoint.
const GO_ENDPOINT: &str = "AXIO_DEV_OPENCODE_GO_ENDPOINT";
const GO_KEY_VARIABLE: &str = "OPENCODE_GO_API_KEY";
/// The key a development endpoint receives.
const DEV_KEY: &str = "AXIO_DEV_KEY";
/// Development only: a model catalogue that replaces the bundled one.
const MODELS: &str = "AXIO_DEV_MODELS";

/// `axio ask` in the workspace with the scripted provider, if any.
fn ask_command(workspace: &Workspace, script: Option<&Path>, args: &[&str]) -> Command {
    let mut command = axio_in(workspace, &[]);
    command.arg("ask").args(args);
    if let Some(script) = script {
        command.env(SCRIPT, script);
    }
    command
}

/// `axio` in the workspace with no terminal and every variable that could
/// reach a real user's files or keys replaced or removed.
fn axio_in(workspace: &Workspace, args: &[&str]) -> Command {
    axio_as(Path::new(env!("CARGO_BIN_EXE_axio")), workspace, args)
}

fn axio_as(binary: &Path, workspace: &Workspace, args: &[&str]) -> Command {
    let mut command = Command::new(binary);
    command
        .args(args)
        .current_dir(workspace.work())
        .env("AXIO_DIR", workspace.data())
        .envs(workspace.home())
        // A developer's own key, model or endpoint must never reach a test.
        .env_remove(SCRIPT)
        .env_remove(MODEL)
        .env_remove(ENDPOINT)
        .env_remove(KEY_VARIABLE)
        .env_remove(ANTHROPIC_ENDPOINT)
        .env_remove(ANTHROPIC_KEY_VARIABLE)
        .env_remove(GO_ENDPOINT)
        .env_remove(GO_KEY_VARIABLE)
        // The file fixture is available only in debug builds.
        .env("AXIO_DEV_AUTH_FIXTURE", "1")
        .env_remove(DEV_KEY)
        .env_remove(MODELS)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn ask(workspace: &Workspace, script: Option<&Path>, args: &[&str]) -> Output {
    let child = start(&mut ask_command(workspace, script, args));
    child.wait_with_output().expect("wait for axio")
}

fn ask_with_input(workspace: &Workspace, script: &Path, args: &[&str], input: &[u8]) -> Output {
    let mut child = start(ask_command(workspace, Some(script), args).stdin(Stdio::piped()));
    let sent = child.stdin.take().unwrap().write_all(input);
    let output = child.wait_with_output().expect("wait for axio");
    sent.expect("send prompt");
    output
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// Every stdout line as JSON, checking that each one is an object.
fn events(output: &Output) -> Vec<Value> {
    let stdout = text(&output.stdout);
    assert!(stdout.ends_with('\n'), "{stdout}");
    stdout
        .lines()
        .map(|line| {
            let value: Value = serde_json::from_str(line).expect(line);
            assert!(value.is_object(), "{line}");
            value
        })
        .collect()
}

fn result(events: &[Value]) -> &Value {
    let last = events.last().expect("a result");
    assert_eq!(last["type"], "result", "{last}");
    last
}

#[test]
fn ask_without_a_model_prints_one_line_and_exits_2() {
    let workspace = Workspace::new();
    for args in [&["sample-prompt"][..], &["--json", "sample-prompt"], &[]] {
        let output = ask(&workspace, None, args);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let error = text(&output.stderr);
        assert_eq!(error.lines().count(), 1, "{error}");
        assert!(error.contains("model"), "{error}");
        assert!(!error.contains("sample-prompt"));
    }
    assert!(!workspace.data().exists());
}

#[test]
fn ask_answers_a_prompt_from_the_argument_or_stdin() {
    let workspace = Workspace::new();
    let script = fixture("answer.json");
    for output in [
        ask(&workspace, Some(&script), &["sample-prompt"]),
        ask(&workspace, Some(&script), &["--", "--sample-prompt"]),
        ask_with_input(&workspace, &script, &[], b"sample-prompt\r\nignored\n"),
    ] {
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(text(&output.stdout), "Hello from the script.\n");
        assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    }
}

#[test]
fn ask_prints_markdown_as_the_model_wrote_it() {
    let workspace = Workspace::new();
    let answer = "# Plan\n- **first** `step`\n| a | b |\n| - | - |\n";
    workspace.put(
        "markdown.json",
        &serde_json::json!({"replies": [[{"text": answer}]]}).to_string(),
    );
    let output = ask(
        &workspace,
        Some(&workspace.0.join("markdown.json")),
        &["sample-prompt"],
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(text(&output.stdout), answer);
}

#[test]
fn ask_refuses_unusable_prompts_without_echoing_them() {
    let workspace = Workspace::new();
    let script = fixture("answer.json");
    // Over the limit in UTF-8 bytes, within Windows' command-line limit.
    let long = "€".repeat(21_846);
    let outputs = [
        ask(&workspace, Some(&script), &[""]),
        ask(&workspace, Some(&script), &[" \t"]),
        ask(&workspace, Some(&script), &[&long]),
        ask(&workspace, Some(&script), &[]),
        ask_with_input(&workspace, &script, &[], "\u{2003}\r\n".as_bytes()),
    ];
    let not_utf8 = [
        ask_with_input(&workspace, &script, &[], b"sample-prompt\xe2\x82"),
        ask_with_input(&workspace, &script, &[], b"sample-prompt\xff\n"),
    ];
    for (output, utf8) in outputs
        .into_iter()
        .map(|output| (output, false))
        .chain(not_utf8.into_iter().map(|output| (output, true)))
    {
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let error = text(&output.stderr);
        assert_eq!(error.lines().count(), 1, "{error}");
        assert!(!error.contains("sample-prompt") && !error.contains("€€"));
        assert_eq!(error.contains("UTF-8"), utf8, "{error}");
    }
    assert!(!workspace.data().exists());
}

/// The prompt a run recorded in its session.
fn recorded_prompt(workspace: &Workspace, output: &Output) -> String {
    let events = events(output);
    let id = result(&events)["session"].as_str().unwrap().to_owned();
    let log = workspace.get(&format!("data/sessions/{id}.jsonl"));
    let prompt = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|record| record["kind"] == "prompt")
        .expect("a prompt record");
    prompt["body"]["text"].as_str().unwrap().to_owned()
}

#[test]
fn print_mode_accepts_an_argument_or_one_complete_piped_prompt() {
    let workspace = Workspace::new();
    let script = fixture("answer.json");
    for flag in ["-p", "--print"] {
        let output = axio_in(&workspace, &[flag, "--", "-sample"])
            .env(SCRIPT, &script)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        assert_eq!(text(&output.stdout), "Hello from the script.\n");
        let mut child = start(
            axio_in(&workspace, &[flag, "--json"])
                .env(SCRIPT, &script)
                .stdin(Stdio::piped()),
        );
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"one\ntwo\r\n")
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(recorded_prompt(&workspace, &output), "one\ntwo");
    }
}

#[test]
fn print_mode_rejects_invalid_input_after_a_valid_first_line() {
    let workspace = Workspace::new();
    for input in [
        b"one\n\xff".to_vec(),
        [b"one\n".to_vec(), vec![b'x'; 65533]].concat(),
    ] {
        let mut child = start(
            axio_in(&workspace, &["-p"])
                .env(SCRIPT, fixture("answer.json"))
                .stdin(Stdio::piped()),
        );
        let _ = child.stdin.take().unwrap().write_all(&input);
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(!text(&output.stderr).contains("Unsupported arguments"));
    }
}

#[test]
fn ask_takes_the_first_line_of_stdin_as_sent() {
    let workspace = Workspace::new();
    let script = fixture("answer.json");
    for (input, prompt) in [
        ("one two\r\nignored\n", "one two"),
        // At end of input, with no line break and with Unicode whitespace.
        ("é\u{2003}two", "é\u{2003}two"),
        ("  one  \ntwo", "  one  "),
    ] {
        let output = ask_with_input(&workspace, &script, &["--json"], input.as_bytes());
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
        assert_eq!(result(&events(&output))["text"], "Hello from the script.\n");
        assert_eq!(recorded_prompt(&workspace, &output), prompt);
    }
}

#[test]
fn ask_streams_one_message_across_a_pause() {
    let workspace = Workspace::new();
    workspace.put(
        "pause.json",
        r#"{"replies": [[{"text": "bytes=7"}, {"pause_ms": 50}, {"text": " words=2\n"}]]}"#,
    );
    let script = workspace.0.join("pause.json");
    let output = ask_with_input(&workspace, &script, &[], b"one two\n");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(text(&output.stdout), "bytes=7 words=2\n");
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));

    let output = ask_with_input(&workspace, &script, &["--json"], b"one two\n");
    let events = events(&output);
    let deltas: Vec<&Value> = events
        .iter()
        .filter(|event| event["type"] == "item.delta")
        .collect();
    assert_eq!(deltas.len(), 2);
    assert!(deltas[0]["id"].is_u64(), "{}", deltas[0]);
    assert_eq!(deltas[0]["id"], deltas[1]["id"]);
    assert_eq!(result(&events)["text"], "bytes=7 words=2\n");
}

#[test]
fn ask_rejects_unsupported_options_without_echoing_them() {
    let workspace = Workspace::new();
    let script = fixture("answer.json");
    for args in [
        &["--sample-prompt"][..],
        &["sample-prompt", "second"],
        &["--allow"],
        &["--allow", "sample-prompt"],
        &["--deny", "shell:"],
        &["--json=yes", "sample-prompt"],
    ] {
        let output = ask(&workspace, Some(&script), args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty());
        let error = text(&output.stderr);
        assert_eq!(error.lines().count(), 1, "{error}");
        assert!(!error.contains("sample-prompt"), "{error}");
    }
}

#[test]
fn ask_runs_a_task_that_its_rules_allow() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "a draft\n");
    let output = ask(
        &workspace,
        Some(&fixture("task.json")),
        &[
            "--allow",
            "edit_file",
            "--allow=shell:echo *",
            "Finish the notes",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(workspace.get("work/notes.txt"), "a final\n");
    assert_eq!(text(&output.stdout), "Reading notes.txt.\nDone.\n");
    // Each call is reported on stderr as the interactive session words it.
    let report = text(&output.stderr);
    let lines: Vec<&str> = report.lines().collect();
    assert_eq!(lines.len(), 4, "{report}");
    assert_eq!(
        lines[..3],
        [
            "Read notes.txt",
            "Edited notes.txt +1 −1",
            "Running echo checked"
        ]
    );
    assert!(
        lines[3].starts_with("Ran echo checked · done in "),
        "{report}"
    );
    assert!(lines[3].ends_with(" s"), "{report}");

    // The event stream is unchanged and stderr stays quiet.
    workspace.put("work/notes.txt", "a draft\n");
    let output = ask(
        &workspace,
        Some(&fixture("task.json")),
        &[
            "--json",
            "--allow",
            "edit_file",
            "--allow=shell:echo *",
            "Finish the notes",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
}

#[test]
fn ask_reports_a_failed_call_with_the_end_of_its_output() {
    let workspace = Workspace::new();
    workspace.put(
        "fail.json",
        r#"{"replies": [
            [{"tool_call": {"id": "read-1", "name": "read_file", "arguments": {"path": "missing.txt"}}}],
            [{"tool_call": {"id": "shell-1", "name": "shell", "arguments": {"command": "exit 3"}}}],
            [{"text": "Done.\n"}]
        ]}"#,
    );
    let output = ask(
        &workspace,
        Some(&workspace.0.join("fail.json")),
        &["--allow=shell:exit *", "Check"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "Done.\n");
    let report = text(&output.stderr);
    let lines: Vec<&str> = report.lines().collect();
    assert_eq!(lines.len(), 5, "{report}");
    assert_eq!(lines[0], "Could not read missing.txt", "{report}");
    assert!(lines[1].starts_with("  ") && lines[1].len() > 2, "{report}");
    assert_eq!(lines[2], "Running exit 3", "{report}");
    assert!(
        lines[3].starts_with("Ran exit 3 · failed after "),
        "{report}"
    );
    assert!(lines[4].starts_with("  Exit code 3 after "), "{report}");
}

#[test]
fn ask_refuses_actions_outside_the_rules_and_says_why() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "a draft\n");
    let output = ask(
        &workspace,
        Some(&fixture("task.json")),
        &["Finish the notes"],
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
    assert_eq!(text(&output.stdout), "Reading notes.txt.\nDone.\n");
    let error = text(&output.stderr);
    let lines: Vec<&str> = error.lines().collect();
    // The read runs and is reported; each refusal has its own line only.
    assert_eq!(lines.len(), 3, "{error}");
    assert_eq!(lines[0], "Read notes.txt", "{error}");
    assert!(
        lines[1].starts_with("Refused edit_file (edit-1): "),
        "{error}"
    );
    assert!(
        lines[1].contains("changing files needs approval"),
        "{error}"
    );
    assert!(lines[2].starts_with("Refused shell (shell-1): "), "{error}");
    assert!(lines[2].contains("cannot ask"), "{error}");

    let output = ask(
        &workspace,
        Some(&fixture("task.json")),
        &["--json", "Finish the notes"],
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
    let events = events(&output);
    let result = result(&events);
    let refusals = result["refusals"].as_array().unwrap();
    assert_eq!(refusals.len(), 2, "{result}");
    assert_eq!(refusals[0]["call_id"], "edit-1");
    assert_eq!(refusals[0]["tool"], "edit_file");
    assert_eq!(refusals[0]["decision"], "ask");
    assert!(refusals[0]["reason"].as_str().unwrap().contains("approval"));
    let refused = events
        .iter()
        .filter(|event| event["type"] == "tool.refused");
    assert_eq!(refused.count(), 2);
    // The model is told why, in the call's result.
    let answer = events
        .iter()
        .find(|event| {
            event["type"] == "item.completed"
                && event["item"]["call_id"] == "edit-1"
                && event["item"]["type"] == "tool_result"
        })
        .unwrap();
    assert_eq!(answer["item"]["status"], "not_run");
    assert_eq!(answer["item"]["reason"], "refused");
    assert!(
        answer["item"]["output"]
            .as_str()
            .unwrap()
            .contains("approval")
    );
}

#[test]
fn deny_rules_win_and_a_chain_needs_every_command_allowed() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "keep\n");
    for rules in [
        &["--allow", "shell:echo *"][..],
        &["--allow", "shell", "--deny", "shell:*rm *"],
    ] {
        let mut args = rules.to_vec();
        args.extend(["--json", "Check"]);
        let output = ask(&workspace, Some(&fixture("chain.json")), &args);
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(workspace.get("work/notes.txt"), "keep\n");
        let events = events(&output);
        let result = result(&events);
        let refusals = result["refusals"].as_array().unwrap();
        assert_eq!(refusals.len(), 1, "{result}");
        assert_eq!(refusals[0]["call_id"], "chained");
        let calls = result["tool_calls"].as_array().unwrap();
        assert_eq!(calls[1]["call_id"], "plain");
        assert_eq!(calls[1]["status"], "done");
    }
    let output = ask(
        &workspace,
        Some(&fixture("chain.json")),
        &[
            "--allow",
            "shell",
            "--deny",
            "shell:*rm *",
            "--json",
            "Check",
        ],
    );
    let events = events(&output);
    let reason = result(&events)["refusals"][0]["reason"].as_str().unwrap();
    assert_eq!(reason, "the rule deny shell:*rm * forbids it");
}

/// The ids of a run's refused calls and of the calls that ran.
#[cfg(unix)]
fn refused_and_done(output: &Output) -> (Vec<String>, Vec<String>) {
    let events = events(output);
    let result = result(&events);
    let ids = |list: &Value, status: Option<&str>| -> Vec<String> {
        list.as_array()
            .unwrap()
            .iter()
            .filter(|call| status.is_none_or(|status| call["status"] == status))
            .map(|call| call["call_id"].as_str().unwrap().to_owned())
            .collect()
    };
    (
        ids(&result["refusals"], None),
        ids(&result["tool_calls"], Some("done")),
    )
}

#[cfg(unix)]
#[test]
fn a_leading_cd_into_the_workspace_needs_no_rule_of_its_own() {
    let workspace = Workspace::new();
    fs::create_dir_all(workspace.work().join("sub")).unwrap();
    fs::create_dir_all(workspace.0.join("elsewhere/sub")).unwrap();
    std::os::unix::fs::symlink(workspace.0.join("elsewhere"), workspace.work().join("link"))
        .unwrap();
    let absolute = fs::canonicalize(workspace.work()).unwrap().join("sub");
    let calls = [
        ("relative", "cd sub && echo relative".to_owned()),
        (
            "absolute",
            format!("cd {} && echo absolute", absolute.display()),
        ),
        ("dot", "cd ./sub && echo dot".to_owned()),
        ("up", "cd .. && echo up".to_owned()),
        ("link", "cd link && echo link".to_owned()),
        ("missing", "cd missing && echo missing".to_owned()),
        ("judged", "cd sub && pwd".to_owned()),
    ];
    let replies: Vec<Value> = calls
        .iter()
        .map(|(id, command)| {
            serde_json::json!([{"tool_call": {
                "id": id, "name": "shell", "arguments": {"command": command}
            }}])
        })
        .chain([serde_json::json!([{"text": "Done.\n"}])])
        .collect();
    workspace.put(
        "cd.json",
        &serde_json::json!({ "replies": replies }).to_string(),
    );
    let script = workspace.0.join("cd.json");
    let args = ["--allow", "shell:echo *", "--json", "Go"];
    let output = ask(&workspace, Some(&script), &args);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let (refused, done) = refused_and_done(&output);
    assert_eq!(done, ["relative", "absolute", "dot"]);
    assert_eq!(refused, ["up", "link", "missing", "judged"]);

    // The shell looks for a relative folder in CDPATH first, so with it
    // set only a folder that starts with ./ goes without a rule.
    let mut command = ask_command(&workspace, Some(&script), &args);
    command.env("CDPATH", workspace.0.join("elsewhere"));
    let output = start(&mut command).wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let (refused, done) = refused_and_done(&output);
    assert_eq!(done, ["absolute", "dot"]);
    assert_eq!(refused, ["relative", "up", "link", "missing", "judged"]);
}

#[test]
fn reads_outside_ask_and_version_control_internals_stay_protected() {
    let workspace = Workspace::new();
    workspace.put("secret.txt", "secret\n");
    workspace.put("work/.git/config", "original\n");
    let output = ask(
        &workspace,
        Some(&fixture("reach.json")),
        &[
            "--allow",
            "read_file",
            "--allow",
            "write_file",
            "--json",
            "Look",
        ],
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(workspace.get("work/.git/config"), "original\n");
    let events = events(&output);
    let result = result(&events);
    assert_eq!(result["refusals"].as_array().unwrap().len(), 1);
    assert_eq!(result["refusals"][0]["call_id"], "outside");
    assert!(
        result["refusals"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("outside the workspace")
    );
    assert!(!text(&output.stdout).contains("secret\\n"));
    let calls = result["tool_calls"].as_array().unwrap();
    assert_eq!(calls[1]["call_id"], "internals");
    assert_eq!(calls[1]["status"], "failed");
}

#[test]
fn json_events_are_keyed_by_item_and_end_with_a_result() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "a draft\n");
    let output = ask(
        &workspace,
        Some(&fixture("task.json")),
        &[
            "--json",
            "--allow",
            "edit_file",
            "--allow",
            "shell:echo *",
            "Go",
        ],
    );
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    let events = events(&output);
    assert_eq!(events[0]["type"], "turn.started");
    assert_eq!(events[0]["version"], 1);
    assert_eq!(events[0]["experimental"], true);

    // Each item starts once, then has deltas, then completes once.
    let mut items: Vec<(u64, Vec<String>)> = Vec::new();
    for event in &events {
        let kind = event["type"].as_str().unwrap();
        if let Some(id) = event["id"].as_u64() {
            match items.iter_mut().find(|(known, _)| *known == id) {
                Some((_, seen)) => seen.push(kind.into()),
                None => items.push((id, vec![kind.into()])),
            }
        }
    }
    assert_eq!(items.len(), 9, "{items:?}");
    for (id, seen) in &items {
        assert_eq!(
            seen.first().map(String::as_str),
            Some("item.started"),
            "{id}"
        );
        assert_eq!(
            seen.last().map(String::as_str),
            Some("item.completed"),
            "{id}"
        );
        let middle = &seen[1..seen.len() - 1];
        assert!(
            middle.iter().all(|kind| kind == "item.delta"),
            "{id} {seen:?}"
        );
    }
    let steps = events
        .iter()
        .filter(|event| event["type"] == "step.started");
    assert_eq!(steps.count(), 4);

    let result = result(&events);
    assert_eq!(result["version"], 1);
    assert_eq!(result["outcome"], "completed");
    assert_eq!(result["stop"], Value::Null);
    assert_eq!(result["exit_code"], 0);
    assert_eq!(result["text"], "Done.\n");
    assert_eq!(result["steps"], 4);
    assert_eq!(result["provider"], "script");
    assert_eq!(result["model"], Value::Null);
    assert_eq!(result["usage"], Value::Null);
    assert!(result["session"].is_string());
    assert_eq!(result["refusals"], Value::Array(Vec::new()));
    let calls: Vec<(&str, &str, &str)> = result["tool_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| {
            (
                call["call_id"].as_str().unwrap(),
                call["name"].as_str().unwrap(),
                call["status"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        calls,
        [
            ("read-1", "read_file", "done"),
            ("edit-1", "edit_file", "done"),
            ("shell-1", "shell", "done"),
        ]
    );
    let ended = &events[events.len() - 2];
    assert_eq!(ended["type"], "turn.ended");
    assert_eq!(ended["outcome"], "completed");
}

#[test]
fn the_run_is_recorded_as_a_session_in_the_data_folder() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "a draft\n");
    let output = ask(
        &workspace,
        Some(&fixture("task.json")),
        &["--json", "Finish the notes"],
    );
    assert_eq!(output.status.code(), Some(0));
    let events = events(&output);
    let id = result(&events)["session"].as_str().unwrap().to_owned();
    let log = workspace.get(&format!("data/sessions/{id}.jsonl"));
    let records: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(records[0]["kind"], "session");
    assert_eq!(records[1]["kind"], "prompt");
    assert_eq!(records[1]["body"]["text"], "Finish the notes");
    let refused: Vec<&Value> = records
        .iter()
        .filter(|record| record["body"]["reason"] == "refused")
        .collect();
    assert_eq!(refused.len(), 2);
    assert_eq!(records.last().unwrap()["kind"], "commit");
}

/// A script whose every reply reads a file again, so a turn ends only at
/// its step limit.
fn looping(workspace: &Workspace, replies: usize) -> PathBuf {
    workspace.put("work/notes.txt", "a draft\n");
    let call = r#"[{"tool_call": {"id": "again", "name": "read_file", "arguments": {"path": "notes.txt"}}}]"#;
    let replies = vec![call; replies].join(",");
    workspace.put("loop.json", &format!(r#"{{"replies": [{replies}]}}"#));
    workspace.0.join("loop.json")
}

#[test]
fn reaching_the_step_limit_is_reported_and_fails() {
    let workspace = Workspace::new();
    let script = looping(&workspace, 5);
    let output = ask(
        &workspace,
        Some(&script),
        &["--json", "--max-steps", "3", "Loop"],
    );
    assert_eq!(output.status.code(), Some(1));
    let events = events(&output);
    let result = result(&events);
    assert_eq!(result["outcome"], "failed");
    assert_eq!(result["stop"], "step_limit");
    assert_eq!(result["steps"], 3);
    assert_eq!(result["max_steps"], 3);
    assert_eq!(result["exit_code"], 1);
    let message = "Reached the step limit of 3 requests; the last reply still called tools.";
    assert_eq!(result["error"], message);
    assert!(
        text(&output.stderr).contains(message),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn a_turn_allows_200_requests_by_default() {
    let workspace = Workspace::new();
    let output = ask(
        &workspace,
        Some(&fixture("answer.json")),
        &["--json", "Say hello"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(result(&events(&output))["max_steps"], 200);
}

#[test]
fn the_step_limit_comes_from_settings_and_the_flag_overrides_it() {
    let workspace = Workspace::new();
    let script = looping(&workspace, 6);
    workspace.put("data/user-settings.json", r#"{"turn": {"max_steps": 4}}"#);
    let output = ask(&workspace, Some(&script), &["--json", "Loop"]);
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    let found = events(&output);
    assert_eq!(result(&found)["steps"], 4);
    assert_eq!(result(&found)["max_steps"], 4);
    assert!(text(&output.stderr).contains("step limit of 4 requests"));

    let output = ask(
        &workspace,
        Some(&script),
        &["--json", "--max-steps=2", "Loop"],
    );
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    let found = events(&output);
    assert_eq!(result(&found)["steps"], 2);
    assert_eq!(result(&found)["max_steps"], 2);
    assert!(text(&output.stderr).contains("step limit of 2 requests"));
}

#[test]
fn an_invalid_step_limit_is_refused() {
    let workspace = Workspace::new();
    for value in ["0", "1001", "ten", "-1", ""] {
        let flag = format!("--max-steps={value}");
        let output = ask(
            &workspace,
            Some(&fixture("answer.json")),
            &[&flag, "Say hello"],
        );
        assert_eq!(output.status.code(), Some(2), "{value:?}");
        assert_eq!(
            text(&output.stderr),
            "Invalid --max-steps: it is a whole number of requests from 1 to 1,000.\n",
            "{value:?}"
        );
        assert!(output.stdout.is_empty());
    }
    let output = ask(&workspace, Some(&fixture("answer.json")), &["--max-steps"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        text(&output.stderr),
        "--max-steps needs a number of requests, such as 100.\n"
    );
    workspace.put("data/user-settings.json", r#"{"turn": {"max_steps": 0}}"#);
    let output = ask(&workspace, Some(&fixture("answer.json")), &["Say hello"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(
        text(&output.stderr).contains("Ignored turn.max_steps in "),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn invalid_settings_from_the_environment_exit_2_and_name_the_variable() {
    let workspace = Workspace::new();
    workspace.put("broken.json", "{\"replies\": [[{\"unknown\": 1}]]}");
    for (script, variable) in [
        (workspace.0.join("missing.json"), SCRIPT),
        (workspace.0.join("broken.json"), SCRIPT),
    ] {
        let output = ask(&workspace, Some(&script), &["sample-prompt"]);
        assert_eq!(output.status.code(), Some(2));
        assert!(text(&output.stderr).contains(variable));
    }
    let output = start(
        ask_command(
            &workspace,
            Some(&fixture("answer.json")),
            &["sample-prompt"],
        )
        .env("AXIO_DIR", "relative/data"),
    )
    .wait_with_output()
    .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let error = text(&output.stderr);
    assert!(
        error.contains("AXIO_DIR") && error.contains("absolute"),
        "{error}"
    );
    assert!(!workspace.work().join("relative").exists());
}

#[test]
fn ask_stops_quietly_on_a_closed_pipe() {
    let workspace = Workspace::new();
    let script = fixture("answer.json");
    for (args, input) in [
        (&["sample-prompt"][..], None),
        (&["--json", "sample-prompt"], None),
        (&[], Some(b"sample-prompt\n")),
    ] {
        let writer = {
            let _spawning = spawning();
            let (reader, writer) = pipe().unwrap();
            drop(reader);
            writer
        };
        let mut command = ask_command(&workspace, Some(&script), args);
        command.stdout(writer);
        if input.is_some() {
            command.stdin(Stdio::piped());
        }
        let mut child = start(&mut command);
        let sent = input.map(|input| child.stdin.take().unwrap().write_all(input));
        let output = child.wait_with_output().unwrap();
        if let Some(sent) = sent {
            sent.expect("send prompt");
        }
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    }
}

/// Interrupts a run left behind by a failed assertion, so Axio stops the
/// commands it started, and reaps it.
#[cfg(unix)]
struct Interrupt(Option<Child>);

#[cfg(unix)]
impl Interrupt {
    fn signal(&self) {
        let child = self.0.as_ref().unwrap();
        let pid = libc::pid_t::try_from(child.id()).unwrap();
        assert!(pid > 0);
        // The unreaped child owns this positive PID.
        assert_eq!(unsafe { libc::kill(pid, libc::SIGINT) }, 0);
    }
}

#[cfg(unix)]
impl Drop for Interrupt {
    fn drop(&mut self) {
        if self.0.is_some() {
            self.signal();
            let _ = self.0.take().unwrap().wait();
        }
    }
}

#[cfg(unix)]
#[test]
fn interrupting_a_command_stops_its_process_tree_and_still_reports() {
    interrupted_command(false);
}

#[cfg(unix)]
#[test]
fn strict_preserves_the_interrupt_exit_code_and_tool_status() {
    interrupted_command(true);
}

#[cfg(unix)]
fn interrupted_command(strict: bool) {
    use std::io::{BufRead, BufReader};
    use std::time::{Duration, Instant};

    let workspace = Workspace::new();
    workspace.put(
        "work/tree.sh",
        "sleep 30 &\necho $! > child.tmp\nmv child.tmp child.pid\nwait\n",
    );
    let mut args = vec!["--json", "--allow", "shell:sh tree.sh", "Wait"];
    if strict {
        args.insert(0, "--strict");
    }
    let mut child = Interrupt(Some(start(&mut ask_command(
        &workspace,
        Some(&fixture("interrupt.json")),
        &args,
    ))));
    let pid_file = workspace.work().join("child.pid");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !pid_file.exists() {
        assert!(Instant::now() < deadline, "the command did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    let sleeper: libc::pid_t = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    child.signal();
    let output = child.0.take().unwrap().wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(130));
    assert_eq!(text(&output.stderr), "Interrupted.\n");
    let lines: Vec<String> = BufReader::new(&output.stdout[..])
        .lines()
        .map(Result::unwrap)
        .collect();
    let events: Vec<Value> = lines
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let result = result(&events);
    assert_eq!(result["outcome"], "interrupted");
    assert_eq!(result["stop"], "cancelled");
    assert_eq!(result["exit_code"], 130);
    assert_eq!(result["turn_outcome"], "interrupted");
    assert_eq!(result["strict"], strict);
    assert_eq!(result["tool_calls"][0]["status"], "interrupted");
    let deadline = Instant::now() + Duration::from_secs(5);
    while unsafe { libc::kill(sleeper, 0) } == 0 {
        assert!(Instant::now() < deadline, "the command's child survived");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Kills a run and the command group it left, unless the test saw the
/// group end.
#[cfg(unix)]
struct Killed {
    axio: Child,
    group: Option<libc::pid_t>,
}

#[cfg(unix)]
impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.axio.kill();
        let _ = self.axio.wait();
        if let Some(group) = self.group {
            // SAFETY: killpg only sends a signal to the group this test made.
            unsafe { libc::killpg(group, libc::SIGKILL) };
        }
    }
}

/// Killed outright, `axio` cannot stop its command, so the watcher it
/// started does.
#[cfg(unix)]
#[test]
fn killing_ask_ends_the_command_tree_it_started() {
    use std::time::{Duration, Instant};

    let workspace = Workspace::new();
    workspace.put(
        "work/tree.sh",
        "sleep 30 &\necho $! > child.tmp\nmv child.tmp child.pid\nsleep 30\n",
    );
    let mut run = Killed {
        axio: start(&mut ask_command(
            &workspace,
            Some(&fixture("interrupt.json")),
            &["--json", "--allow", "shell:sh tree.sh", "Wait"],
        )),
        group: None,
    };
    let pid_file = workspace.work().join("child.pid");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !pid_file.exists() {
        assert!(Instant::now() < deadline, "the command did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    let sleeper: libc::pid_t = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // SAFETY: getpgid only reads the group of the command's child.
    let group = unsafe { libc::getpgid(sleeper) };
    assert!(group > 0);
    run.group = Some(group);
    run.axio.kill().unwrap();
    let killed = Instant::now();
    run.axio.wait().unwrap();
    // A group that ignored the request to stop would end only after the
    // 3-second grace. Signal 0 checks without sending, until the group is
    // empty.
    // SAFETY: killpg with signal 0 sends nothing.
    while unsafe { libc::killpg(group, 0) } == 0
        || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    {
        assert!(
            killed.elapsed() < Duration::from_secs(3),
            "the command's group outlived axio"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    run.group = None;
    eprintln!(
        "the group ended {:?} after axio was killed",
        killed.elapsed()
    );
}

#[cfg(unix)]
#[test]
fn ask_never_reads_a_terminal() {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::time::{Duration, Instant};

    let (mut controller, mut terminal) = (-1, -1);
    let opened = unsafe {
        libc::openpty(
            &mut controller,
            &mut terminal,
            std::ptr::null_mut(),
            // Linux takes these as const pointers and macOS as mutable ones.
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(opened, 0);
    // openpty returned two new descriptors that nothing else owns.
    let controller = unsafe { OwnedFd::from_raw_fd(controller) };
    let terminal = unsafe { OwnedFd::from_raw_fd(terminal) };
    let workspace = Workspace::new();
    let mut command = ask_command(&workspace, Some(&fixture("answer.json")), &[]);
    let mut child = start(command.stdin(terminal));
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("axio ask waited for the terminal");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    drop(controller);
    assert_eq!(status.code(), Some(2));
    let output = child.wait_with_output().unwrap();
    assert!(output.stdout.is_empty());
    assert!(text(&output.stderr).contains("prompt"));
    assert!(!workspace.data().exists());
}

/// The runtime's loopback server, which replays one recorded reply per
/// connection. These tests use only part of it.
#[allow(dead_code)]
#[path = "../crates/axio-runtime/src/provider/tests/server.rs"]
pub(crate) mod server;

use server::{Reply, Server};

const READ: &[u8] = include_bytes!("../crates/axio-openai/tests/fixtures/read-call.sse");
const EDIT: &[u8] = include_bytes!("../crates/axio-openai/tests/fixtures/edit-call.sse");
const ANSWER: &[u8] = include_bytes!("../crates/axio-openai/tests/fixtures/answer.sse");
const TEXT: &[u8] = include_bytes!("../crates/axio-openai/tests/fixtures/text.sse");

/// A synthetic key. Tests check it reaches only the authorization header.
pub(crate) const KEY: &str = "sk-synthetic-cli-test-0123456789";

/// `axio ask` against the loopback server as the development endpoint,
/// with a synthetic development key. A synthetic OpenAI key is set too, to
/// show that it never reaches the server. The model comes from `--model`
/// or the variable, as each test chooses.
fn responses_command(workspace: &Workspace, server: &Server, args: &[&str]) -> Command {
    let mut command = ask_command(workspace, None, args);
    command
        .env(DEV_KEY, KEY)
        .env(KEY_VARIABLE, OTHER_KEY)
        .env(ENDPOINT, server.url());
    command
}

fn ask_responses(workspace: &Workspace, server: &Server, args: &[&str]) -> Output {
    start(&mut responses_command(workspace, server, args))
        .wait_with_output()
        .expect("wait for axio")
}

/// The request's head, lower-cased, and its JSON body.
fn request_parts(request: &str) -> (String, Value) {
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    (
        head.to_ascii_lowercase(),
        serde_json::from_str(body).unwrap(),
    )
}

/// Nothing the run wrote, to its output or its data folder, holds the key.
fn assert_no_key(workspace: &Workspace, output: &Output) {
    assert!(!text(&output.stdout).contains(KEY));
    assert!(!text(&output.stderr).contains(KEY));
    if let Ok(sessions) = fs::read_dir(workspace.data().join("sessions")) {
        for entry in sessions {
            let log = fs::read(entry.unwrap().path()).unwrap();
            assert!(!String::from_utf8_lossy(&log).contains(KEY));
        }
    }
}

#[test]
fn ask_edits_a_file_through_the_responses_provider_under_its_rules() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "one\n");
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(EDIT),
        Reply::stream(ANSWER),
    ]);
    let output = ask_responses(
        &workspace,
        &server,
        &[
            "--model",
            "fixture-model",
            "--allow",
            "edit_file",
            "Change one to two",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(workspace.get("work/notes.txt"), "two\n");
    assert_eq!(
        text(&output.stdout),
        "Editing notes.txt.\nnotes.txt now says two."
    );
    // The bundled catalogue has no price for the fixture's model.
    assert_eq!(
        text(&output.stderr),
        "Read notes.txt\nEdited notes.txt +1 −1\n\
         1,250 tokens in (730 cached) · 101 out · cost unknown · context 529 tokens (window \
         unknown)\n"
    );
    for step in 0..3 {
        let (head, body) = request_parts(&server.request());
        server.closed();
        assert!(
            head.starts_with("post /v1/responses http/1.1\r\n"),
            "{head}"
        );
        assert_eq!(head.matches(&KEY.to_ascii_lowercase()).count(), 1);
        assert!(head.contains(&format!(
            "\r\nauthorization: bearer {}",
            KEY.to_ascii_lowercase()
        )));
        assert!(!head.contains(&OTHER_KEY.to_ascii_lowercase()));
        assert_eq!(body["model"], "fixture-model");
        assert_eq!(body["input"][0]["content"], "Change one to two", "{body}");
        // Each request carries what the turn has done so far.
        let input = body["input"].as_array().unwrap();
        assert_eq!(input.len(), [1, 4, 8][step], "{body}");
    }
    assert!(server.finish().is_empty());
    assert_no_key(&workspace, &output);

    // Without the rule, the same edit is refused and the file is kept.
    workspace.put("work/notes.txt", "one\n");
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(EDIT),
        Reply::stream(ANSWER),
    ]);
    let output = ask_responses(
        &workspace,
        &server,
        &["--model", "fixture-model", "Change one to two"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(workspace.get("work/notes.txt"), "one\n");
    let error = text(&output.stderr);
    let lines: Vec<&str> = error.lines().collect();
    assert_eq!(lines.len(), 3, "{error}");
    assert_eq!(lines[0], "Read notes.txt", "{error}");
    assert!(
        lines[1].starts_with("Refused edit_file (call_edit): "),
        "{error}"
    );
    assert!(
        lines[2].ends_with(" · cost unknown · context 529 tokens (window unknown)"),
        "{error}"
    );
}

#[test]
fn the_json_result_names_the_model_and_sums_its_usage() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "one\n");
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(EDIT),
        Reply::stream(ANSWER),
    ]);
    // The flag wins over the variable.
    let output = start(
        responses_command(
            &workspace,
            &server,
            &[
                "--json",
                "--model=fixture-model",
                "--allow",
                "edit_file",
                "Go",
            ],
        )
        .env(MODEL, "other-model"),
    )
    .wait_with_output()
    .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let completed = events(&output);
    let result = result(&completed);
    assert_eq!(result["outcome"], "completed");
    assert_eq!(result["provider"], "openai");
    assert_eq!(result["model"], "fixture-model");
    assert_eq!(result["steps"], 3);
    assert_eq!(result["text"], "notes.txt now says two.");
    assert_eq!(
        result["usage"],
        serde_json::json!({
            "input_tokens": 1250,
            "output_tokens": 101,
            "total_tokens": 1351,
            "cached_tokens": 730,
            "cache_write_tokens": null,
            "reasoning_tokens": 38,
        })
    );
    for _ in 0..3 {
        let (_, body) = request_parts(&server.request());
        assert_eq!(body["model"], "fixture-model");
        server.closed();
    }
    assert_no_key(&workspace, &output);

    // The variable chooses the model when no flag does.
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let output = start(
        responses_command(&workspace, &server, &["--json", "Say hello"])
            .env(MODEL, "fixture-model"),
    )
    .wait_with_output()
    .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let answered = events(&output);
    let answer = &answered[answered.len() - 1];
    assert_eq!(answer["type"], "result");
    assert_eq!(answer["model"], "fixture-model");
    assert_eq!(answer["text"], "Hello, world. 雪🌱");
    assert_eq!(answer["usage"]["total_tokens"], 18);
    let (_, body) = request_parts(&server.request());
    assert_eq!(body["model"], "fixture-model");
}

#[test]
fn the_session_log_records_the_provider_turn() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "one\n");
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(EDIT),
        Reply::stream(ANSWER),
    ]);
    let output = ask_responses(
        &workspace,
        &server,
        &[
            "--json",
            "--model",
            "fixture-model",
            "--allow",
            "edit_file",
            "Change one to two",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let events = events(&output);
    let id = result(&events)["session"].as_str().unwrap().to_owned();
    let log = workspace.get(&format!("data/sessions/{id}.jsonl"));
    let records: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(records[1]["kind"], "prompt");
    assert_eq!(records[1]["body"]["text"], "Change one to two");
    let items: Vec<String> = records
        .iter()
        .filter(|record| record["kind"] == "item")
        .map(|record| {
            let body = &record["body"];
            match body["type"].as_str().unwrap() {
                "tool_call" => format!("tool_call {}", body["name"].as_str().unwrap()),
                "tool_result" => format!("tool_result {}", body["status"].as_str().unwrap()),
                kind => kind.to_owned(),
            }
        })
        .collect();
    assert_eq!(
        items,
        [
            "reasoning",
            "tool_call read_file",
            "tool_result done",
            "reasoning",
            "message",
            "tool_call edit_file",
            "tool_result done",
            "message",
        ],
        "{log}"
    );
    assert_eq!(records.last().unwrap()["kind"], "commit");
    assert!(!log.contains(KEY));
    // Requests of one session share a cache key: its id.
    for _ in 0..3 {
        let (_, body) = request_parts(&server.request());
        assert_eq!(body["prompt_cache_key"], id.as_str());
        server.closed();
    }
}

#[test]
fn instruction_files_reach_the_model_and_are_listed() {
    let workspace = Workspace::new();
    workspace.put("data/AGENTS.md", "Answer briefly.\n");
    workspace.put("work/AGENTS.md", "Indent with tabs.\n");
    workspace.put("AGENTS.md", &"x".repeat(40 * 1024));
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let output = ask_responses(
        &workspace,
        &server,
        &["--json", "--model", "fixture-model", "Say hello"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    // The file at the top of the walk, the home folder here, is over its
    // limit, and the user is told.
    let error = text(&output.stderr);
    assert_eq!(error.lines().count(), 1, "{error}");
    assert!(error.contains("../AGENTS.md"), "{error}");
    assert!(error.contains("32,768"), "{error}");

    let (_, body) = request_parts(&server.request());
    server.closed();
    let instructions = body["instructions"].as_str().unwrap();
    assert!(instructions.starts_with("You are Axio"), "{instructions}");
    let personal = instructions.find("Answer briefly.").unwrap();
    let home = instructions.find("xxxx").unwrap();
    let project = instructions.find("Indent with tabs.").unwrap();
    assert!(personal < home && home < project, "{instructions}");
    assert!(
        instructions.contains("Axio cut this file"),
        "{instructions}"
    );
    assert_eq!(body["input"][0]["content"], "Say hello");

    let events = events(&output);
    assert_eq!(events[0]["type"], "turn.started");
    assert_eq!(events[1]["type"], "instructions");
    let names: Vec<&str> = events[1]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["~/data/AGENTS.md", "../AGENTS.md", "AGENTS.md"]);
    assert_eq!(events[1]["files"][1]["truncated"], true);
    assert_eq!(events[1]["files"][1]["bytes"], 32 * 1024);

    let id = result(&events)["session"].as_str().unwrap().to_owned();
    let log = workspace.get(&format!("data/sessions/{id}.jsonl"));
    let record: Value = serde_json::from_str(log.lines().nth(1).unwrap()).unwrap();
    assert_eq!(record["kind"], "instructions");
    let states: Vec<(&str, &str)> = record["body"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| {
            (
                file["source"].as_str().unwrap(),
                file["state"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        states,
        [
            ("personal", "loaded"),
            ("project", "truncated"),
            ("project", "loaded")
        ]
    );
}

#[cfg(unix)]
#[test]
fn an_instruction_file_linking_outside_its_folder_is_not_loaded() {
    let workspace = Workspace::new();
    workspace.put("secret.md", "Never shown to the model.");
    std::os::unix::fs::symlink("../secret.md", workspace.work().join("AGENTS.md")).unwrap();
    let output = ask(&workspace, Some(&fixture("answer.json")), &["Say hello"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "Hello from the script.\n");
    let error = text(&output.stderr);
    assert_eq!(
        error,
        "Skipped AGENTS.md: it links outside its folder, which an instruction file may not.\n"
    );
}

#[test]
fn ask_without_an_api_key_exits_2_before_reading_anything() {
    let workspace = Workspace::new();
    let server = Server::start(Vec::new());
    for args in [
        &["--model", "fixture-model", "sample-prompt"][..],
        &["--json", "--model", "fixture-model", "sample-prompt"],
        &["--model", "fixture-model"],
    ] {
        // Without the development endpoint the key comes from the
        // provider's variable; with it, only from the development one.
        for removed in [KEY_VARIABLE, DEV_KEY] {
            let mut command = responses_command(&workspace, &server, args);
            if removed == KEY_VARIABLE {
                command.env_remove(ENDPOINT);
            }
            let output = start(command.env_remove(removed))
                .wait_with_output()
                .unwrap();
            assert_eq!(output.status.code(), Some(2));
            assert!(output.stdout.is_empty());
            let error = text(&output.stderr);
            assert_eq!(error.lines().count(), 1, "{error}");
            assert!(error.contains(removed), "{error}");
            assert!(!error.contains("sample-prompt"));
        }
    }
    // A key that cannot be a header value is refused without echoing it.
    let output = start(
        responses_command(&workspace, &server, &["--model", "fixture-model", "Hi"])
            .env_remove(ENDPOINT)
            .env(KEY_VARIABLE, "sk-synthetic with space"),
    )
    .wait_with_output()
    .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let error = text(&output.stderr);
    assert!(
        error.contains(KEY_VARIABLE) && !error.contains("synthetic"),
        "{error}"
    );
    assert!(!workspace.data().exists());
    // No request was sent.
    assert!(server.finish().is_empty());
}

#[test]
fn invalid_provider_settings_exit_2_and_name_the_setting() {
    let workspace = Workspace::new();
    let server = Server::start(Vec::new());
    for (args, model, endpoint, named) in [
        (&["--model", "", "Hi"][..], None, None, "--model"),
        (&["--model", "two words", "Hi"], None, None, "--model"),
        (&["Hi"], Some(""), None, MODEL),
        (&["Hi"], Some("bad\u{7f}model"), None, MODEL),
        (
            &["--model", "fixture-model", "Hi"],
            None,
            Some("http://192.0.2.1/v1/responses"),
            ENDPOINT,
        ),
        (
            &["--model", "fixture-model", "Hi"],
            None,
            Some("not a url"),
            ENDPOINT,
        ),
    ] {
        let mut command = responses_command(&workspace, &server, args);
        if let Some(model) = model {
            command.env(MODEL, model);
        }
        if let Some(endpoint) = endpoint {
            command.env(ENDPOINT, endpoint);
        }
        let output = start(&mut command).wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty());
        let error = text(&output.stderr);
        assert_eq!(error.lines().count(), 1, "{error}");
        assert!(error.contains(named), "{error}");
        assert!(
            !error.contains("two words") && !error.contains("192.0.2.1"),
            "{error}"
        );
    }
    let output = ask(&workspace, None, &["--model"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stderr).contains("--model"));
    assert!(!workspace.data().exists());
    assert!(server.finish().is_empty());
}

#[test]
fn provider_errors_are_reported_in_one_line_with_exit_code_1() {
    let body = |kind: &str, code: &str| {
        format!(r#"{{"error":{{"message":"synthetic {KEY}","type":"{kind}","code":"{code}"}}}}"#)
    };
    let cases = [
        (
            Reply::status(
                401,
                "application/json",
                &body("invalid_request_error", "invalid_api_key"),
            ),
            ["401", DEV_KEY],
        ),
        // A rate limit or an overload is sent again; a used-up quota is not.
        (
            Reply::status(
                429,
                "application/json",
                &body("insufficient_quota", "insufficient_quota"),
            ),
            ["429", "quota"],
        ),
        // Server errors are sent again, unless they blame the request or
        // the server cannot do it at all.
        (
            Reply::status(
                500,
                "application/json",
                &body("invalid_request_error", "unsupported_value"),
            ),
            ["500", "rejected"],
        ),
        (
            Reply::status(
                501,
                "application/json",
                &body("server_error", "server_error"),
            ),
            ["501", "server"],
        ),
    ];
    for (reply, expected) in cases {
        let workspace = Workspace::new();
        let server = Server::start(vec![reply]);
        let output = ask_responses(
            &workspace,
            &server,
            &["--model", "fixture-model", "sample-prompt"],
        );
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let error = text(&output.stderr);
        assert_eq!(error.lines().count(), 1, "{error}");
        for word in expected {
            assert!(error.contains(word), "{error}");
        }
        assert!(
            !error.contains("synthetic") && !error.contains("sample-prompt"),
            "{error}"
        );
        assert_no_key(&workspace, &output);
        let (head, _) = request_parts(&server.request());
        assert!(head.contains(&KEY.to_ascii_lowercase()));
    }

    let workspace = Workspace::new();
    let server = Server::start(vec![Reply::status(
        429,
        "application/json",
        &body("insufficient_quota", "insufficient_quota"),
    )]);
    let output = ask_responses(
        &workspace,
        &server,
        &["--json", "--model", "fixture-model", "sample-prompt"],
    );
    assert_eq!(output.status.code(), Some(1));
    let events = events(&output);
    let result = result(&events);
    assert_eq!(result["outcome"], "failed");
    assert_eq!(result["stop"], "provider");
    assert_eq!(result["exit_code"], 1);
    assert_eq!(result["model"], "fixture-model");
    assert_eq!(result["usage"], Value::Null);
    let message = result["error"].as_str().unwrap();
    assert!(message.contains("429"), "{message}");
    assert_eq!(text(&output.stderr), format!("{message}\n"));
    assert_no_key(&workspace, &output);
}

#[cfg(unix)]
#[test]
fn interrupting_a_streaming_reply_exits_130_with_a_result() {
    use std::io::{BufRead, BufReader, Read};

    // Stall after the first text delta, until the client goes away.
    let second = TEXT
        .windows(6)
        .position(|window| window == b", wor\"")
        .unwrap();
    let stall = TEXT[..second]
        .windows(6)
        .rposition(|window| window == b"event:")
        .unwrap();
    let workspace = Workspace::new();
    let server = Server::start(vec![Reply::stream(TEXT).stall_after(stall)]);
    let mut child = Interrupt(Some(start(&mut responses_command(
        &workspace,
        &server,
        &["--json", "--model", "fixture-model", "Say hello"],
    ))));
    server.request();
    match server.next() {
        server::Event::Prefix => {}
        event => panic!("expected the stalled prefix, got {event:?}"),
    }
    // Interrupt once the first delta is out. If it never comes, the
    // server's bound closes the connection and the run ends.
    let mut stdout = BufReader::new(child.0.as_mut().unwrap().stdout.take().unwrap());
    let mut lines = String::new();
    while !lines.contains("\"item.delta\"") {
        let read = stdout.read_line(&mut lines).unwrap();
        assert!(read > 0, "the run ended before the first delta: {lines}");
    }
    child.signal();
    stdout.read_to_string(&mut lines).unwrap();
    let output = child.0.take().unwrap().wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(130));
    assert_eq!(text(&output.stderr), "Interrupted.\n");
    let events: Vec<Value> = lines
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let result = result(&events);
    assert_eq!(result["outcome"], "interrupted");
    assert_eq!(result["stop"], "cancelled");
    assert_eq!(result["exit_code"], 130);
    assert_eq!(result["model"], "fixture-model");
    assert_eq!(result["text"], "Hello");
    // The connection is closed rather than read to its end.
    server.closed();
    assert_no_key(&workspace, &output);
}

const MESSAGES_READ: &[u8] =
    include_bytes!("../crates/axio-anthropic/tests/fixtures/read-call.sse");
const MESSAGES_EDIT: &[u8] =
    include_bytes!("../crates/axio-anthropic/tests/fixtures/edit-call.sse");
const MESSAGES_ANSWER: &[u8] = include_bytes!("../crates/axio-anthropic/tests/fixtures/answer.sse");

/// `axio ask` against the loopback server as the Messages development
/// endpoint, with a synthetic development key. Both cloud keys are set
/// too, to show they stay unused.
fn messages_command(workspace: &Workspace, server: &Server, args: &[&str]) -> Command {
    let mut command = ask_command(workspace, None, args);
    command
        .env(DEV_KEY, KEY)
        .env(ANTHROPIC_KEY_VARIABLE, OTHER_KEY)
        .env(KEY_VARIABLE, OTHER_KEY)
        .env(
            ANTHROPIC_ENDPOINT,
            server.url().replace("/v1/responses", "/v1/messages"),
        );
    command
}

/// A second synthetic key, for the provider a run does not use.
const OTHER_KEY: &str = "sk-synthetic-unused-0123456789";

#[test]
fn an_anthropic_model_edits_a_file_through_the_messages_provider() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "one\n");
    let server = Server::start(vec![
        Reply::stream(MESSAGES_READ),
        Reply::stream(MESSAGES_EDIT),
        Reply::stream(MESSAGES_ANSWER),
    ]);
    let output = start(&mut messages_command(
        &workspace,
        &server,
        &[
            "--json",
            "--model",
            "anthropic:fixture-model",
            "--allow",
            "edit_file",
            "Change one to two",
        ],
    ))
    .wait_with_output()
    .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(workspace.get("work/notes.txt"), "two\n");
    let events = events(&output);
    let result = result(&events);
    assert_eq!(result["outcome"], "completed");
    assert_eq!(result["provider"], "anthropic");
    assert_eq!(result["model"], "fixture-model");
    assert_eq!(result["steps"], 3);
    assert_eq!(result["text"], "notes.txt now says two.");
    // Input counts cache reads and writes; reads are cached tokens.
    assert_eq!(
        result["usage"],
        serde_json::json!({
            "input_tokens": 1250,
            "output_tokens": 101,
            "total_tokens": 1351,
            "cached_tokens": 730,
            "cache_write_tokens": 490,
            "reasoning_tokens": null,
        })
    );
    for step in 0..3 {
        let (head, body) = request_parts(&server.request());
        server.closed();
        assert!(head.starts_with("post /v1/messages http/1.1\r\n"), "{head}");
        assert!(head.contains(&format!("\r\nx-api-key: {}", KEY.to_ascii_lowercase())));
        assert_eq!(head.matches(&KEY.to_ascii_lowercase()).count(), 1);
        assert!(!head.contains(&OTHER_KEY.to_ascii_lowercase()));
        assert!(!head.contains("authorization"));
        assert_eq!(body["model"], "fixture-model");
        // The built-in prompt is the system prompt and ends the cached
        // prefix.
        let system = &body["system"][0];
        assert!(
            system["text"].as_str().unwrap().starts_with("You are Axio"),
            "{body}"
        );
        assert_eq!(system["cache_control"]["type"], "ephemeral");
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages[0]["content"][0]["text"], "Change one to two");
        assert_eq!(messages.len(), [1, 3, 5][step], "{body}");
    }
    assert!(server.finish().is_empty());
    assert_no_key(&workspace, &output);
    for output in [&output.stdout, &output.stderr] {
        assert!(!text(output).contains(OTHER_KEY));
    }

    // The variable can name the provider too, and the session log keeps
    // the thinking as reasoning without its signature.
    workspace.put("work/notes.txt", "one\n");
    let server = Server::start(vec![
        Reply::stream(MESSAGES_READ),
        Reply::stream(MESSAGES_EDIT),
        Reply::stream(MESSAGES_ANSWER),
    ]);
    let output = start(
        messages_command(&workspace, &server, &["--allow", "edit_file", "Go"])
            .env(MODEL, "anthropic:fixture-model"),
    )
    .wait_with_output()
    .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stdout),
        "Editing notes.txt.\nnotes.txt now says two."
    );
    let (_, body) = request_parts(&server.request());
    assert_eq!(body["model"], "fixture-model");
    for entry in fs::read_dir(workspace.data().join("sessions")).unwrap() {
        let log = fs::read_to_string(entry.unwrap().path()).unwrap();
        assert!(!log.contains("synthetic-signature"), "{log}");
    }
}

#[test]
fn an_anthropic_model_needs_its_own_key_and_valid_settings() {
    let workspace = Workspace::new();
    let server = Server::start(Vec::new());
    // Arguments, extra variables and the setting the error names.
    type Case<'a> = (&'a [&'a str], &'a [(&'a str, &'a str)], &'a str);
    let cases: [Case<'_>; 6] = [
        // An OpenAI key does not stand in for the Anthropic one.
        (
            &["--model", "anthropic:fixture-model", "sample-prompt"],
            &[],
            ANTHROPIC_KEY_VARIABLE,
        ),
        (
            &["sample-prompt"],
            &[(MODEL, "anthropic:fixture-model")],
            ANTHROPIC_KEY_VARIABLE,
        ),
        (
            &["--model", "anthropic:", "sample-prompt"],
            &[(ANTHROPIC_KEY_VARIABLE, KEY)],
            "--model",
        ),
        (
            &["sample-prompt"],
            &[
                (MODEL, "anthropic:two words"),
                (ANTHROPIC_KEY_VARIABLE, KEY),
            ],
            MODEL,
        ),
        (
            &["--model", "anthropic:fixture-model", "sample-prompt"],
            &[
                (ANTHROPIC_KEY_VARIABLE, KEY),
                (ANTHROPIC_ENDPOINT, "http://192.0.2.1/v1/messages"),
            ],
            ANTHROPIC_ENDPOINT,
        ),
        (
            &["--model", "anthropic:fixture-model", "sample-prompt"],
            &[(ANTHROPIC_KEY_VARIABLE, "sk-ant-synthetic with space")],
            ANTHROPIC_KEY_VARIABLE,
        ),
    ];
    for (args, env, named) in cases {
        let mut command = ask_command(&workspace, None, args);
        command.env(KEY_VARIABLE, OTHER_KEY);
        for (name, value) in env {
            command.env(name, value);
        }
        let output = start(&mut command).wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?} {env:?}");
        assert!(output.stdout.is_empty());
        let error = text(&output.stderr);
        assert_eq!(error.lines().count(), 1, "{error}");
        assert!(error.contains(named), "{error}");
        for hidden in ["sample-prompt", "two words", "192.0.2.1", "synthetic"] {
            assert!(!error.contains(hidden), "{error}");
        }
    }
    assert!(!workspace.data().exists());
    assert!(server.finish().is_empty());

    // `openai:` names the Responses provider explicitly.
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let output = ask_responses(
        &workspace,
        &server,
        &["--model", "openai:fixture-model", "Hi"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let (head, body) = request_parts(&server.request());
    assert!(head.starts_with("post /v1/responses"), "{head}");
    assert_eq!(body["model"], "fixture-model");
}

#[test]
fn anthropic_errors_are_reported_in_one_line_with_exit_code_1() {
    let body = |kind: &str| {
        format!(r#"{{"type":"error","error":{{"type":"{kind}","message":"synthetic {KEY}"}}}}"#)
    };
    for (status, kind, expected) in [
        (401, "authentication_error", ["401", DEV_KEY]),
        // A rate limit, an overload or a server error is sent again; these
        // are not.
        (402, "billing_error", ["402", "quota"]),
        (500, "invalid_request_error", ["500", "rejected"]),
    ] {
        let workspace = Workspace::new();
        let server = Server::start(vec![Reply::status(status, "application/json", &body(kind))]);
        let output = start(&mut messages_command(
            &workspace,
            &server,
            &["--model", "anthropic:fixture-model", "sample-prompt"],
        ))
        .wait_with_output()
        .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let error = text(&output.stderr);
        assert_eq!(error.lines().count(), 1, "{error}");
        for word in expected {
            assert!(error.contains(word), "{error}");
        }
        assert!(
            !error.contains("synthetic") && !error.contains("sample-prompt"),
            "{error}"
        );
        assert_no_key(&workspace, &output);
        server.request();
    }
}

#[test]
fn strict_refusals_keep_the_answer_and_distinguish_the_turn_from_the_exit() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "a draft\n");
    let script = fixture("task.json");
    for command in ["ask", "-p", "--print"] {
        let mut cmd = axio_in(&workspace, &[command, "--strict", "--json", "Finish"]);
        cmd.env(SCRIPT, &script);
        let output = start(&mut cmd).wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        let rows = events(&output);
        let last = result(&rows);
        assert_eq!(last["strict"], true);
        assert_eq!(last["exit_code"], 1);
        assert_eq!(last["outcome"], "failed");
        assert_eq!(last["turn_outcome"], "completed");
        assert_eq!(last["cleanup"], "complete");
        assert!(last["stop"].is_null());
        assert_eq!(last["text"], "Done.\n");
        assert_eq!(last["refusals"].as_array().unwrap().len(), 2);
        assert!(last["error"].as_str().unwrap().contains("2 of 3"));
        assert_eq!(workspace.get("work/notes.txt"), "a draft\n");
    }
    let plain = ask(&workspace, Some(&script), &["--strict", "Finish"]);
    assert_eq!(plain.status.code(), Some(1));
    assert_eq!(text(&plain.stdout), "Reading notes.txt.\nDone.\n");
    assert!(text(&plain.stderr).contains("2 of 3"));
}

#[test]
fn strict_keeps_failed_attempts_even_after_a_successful_retry() {
    let workspace = Workspace::new();
    workspace.put("retry.json",r#"{"replies":[
      [{"tool_call":{"id":"one","name":"read_file","arguments":{"path":"new.txt"}}}],
      [{"tool_call":{"id":"two","name":"write_file","arguments":{"path":"new.txt","content":"created"}}}],
      [{"tool_call":{"id":"three","name":"read_file","arguments":{"path":"new.txt"}}}],
      [{"text":"Recovered."}]]}"#);
    for strict in [false, true] {
        let mut args = vec!["--json", "--allow", "write_file"];
        if strict {
            args.push("--strict");
        }
        args.push("Retry");
        let output = ask(&workspace, Some(&workspace.0.join("retry.json")), &args);
        assert_eq!(output.status.code(), Some(i32::from(strict)));
        let rows = events(&output);
        let last = result(&rows);
        assert_eq!(last["strict"], strict);
        assert_eq!(last["turn_outcome"], "completed");
        assert_eq!(last["outcome"], if strict { "failed" } else { "completed" });
        assert_eq!(last["tool_calls"][0]["status"], "failed");
        assert_eq!(last["tool_calls"][2]["status"], "done");
        assert_eq!(workspace.get("work/new.txt"), "created");
        std::fs::remove_file(workspace.work().join("new.txt")).unwrap();
    }
}

#[test]
fn strict_clean_run_succeeds_and_unsupported_forms_are_usage_errors() {
    let workspace = Workspace::new();
    let script = fixture("answer.json");
    let output = ask(&workspace, Some(&script), &["--strict", "--json", "Hello"]);
    assert_eq!(output.status.code(), Some(0));
    let rows = events(&output);
    assert_eq!(result(&rows)["cleanup"], "complete");
    assert_eq!(result(&rows)["outcome"], "completed");
    assert_eq!(
        ask(&workspace, Some(&script), &["--strict=yes", "Hello"])
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn strict_keeps_completed_edits_when_a_later_command_is_refused() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "a draft\n");
    let output = ask(
        &workspace,
        Some(&fixture("task.json")),
        &["--strict", "--json", "--allow", "edit_file", "Finish"],
    );
    assert_eq!(output.status.code(), Some(1));
    let rows = events(&output);
    let last = result(&rows);
    assert_eq!(last["turn_outcome"], "completed");
    assert_eq!(last["outcome"], "failed");
    assert_eq!(last["tool_calls"][1]["status"], "done");
    assert_eq!(last["tool_calls"][2]["status"], "not_run");
    assert_eq!(last["tool_calls"][2]["reason"], "refused");
    assert_eq!(workspace.get("work/notes.txt"), "a final\n");

    let id = last["session"].as_str().unwrap();
    let before = resume::records(&workspace, id);
    assert_eq!(before.last().unwrap()["kind"], "commit");
    let next = ask(
        &workspace,
        Some(&fixture("answer.json")),
        &["--strict", "--json", "--continue", "Continue"],
    );
    assert_eq!(next.status.code(), Some(0));
    assert_eq!(result(&events(&next))["session"], id);
    let after = resume::records(&workspace, id);
    assert!(after.starts_with(&before));
    assert_eq!(after[before.len()]["kind"], "prompt");
}
