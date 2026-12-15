//! `--help`: a short first screen of workflows, and help scoped to each
//! command, which together keep everything the long help said.

use super::{Workspace, axio, axio_in, start, text};

fn shown(args: &[&str]) -> String {
    let output = axio(args);
    assert_eq!(output.status.code(), Some(0), "{args:?}");
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    text(&output.stdout)
}

#[test]
fn the_first_screen_shows_workflows_and_where_to_look_next() {
    let help = shown(&["--help"]);
    assert!(help.lines().count() <= 60, "{help}");
    let first: Vec<&str> = help.lines().take(30).collect();
    let first = first.join("\n");
    for workflow in [
        "axio auth set",
        "axio doctor",
        "axio ask",
        "axio --continue",
        "axio sessions export --latest",
        "axio COMMAND --help",
    ] {
        assert!(first.contains(workflow), "{workflow} missing from\n{first}");
    }
}

#[test]
fn each_command_has_its_own_help() {
    let main = shown(&["--help"]);
    for (args, usage, detail) in [
        (
            &["ask", "--help"][..],
            "Usage: axio ask",
            "--reasoning LEVEL",
        ),
        (&["-p", "-h"], "Usage: axio ask", "A RULE names a tool"),
        (&["ask", "-h"], "Usage: axio ask", "--max-steps N"),
        (&["auth", "--help"], "Usage: axio auth", "up to 4096 bytes"),
        (&["models", "--help"], "Usage: axio models", "WORDs keep"),
        (
            &["doctor", "-h"],
            "Usage: axio doctor",
            "Exits 1 when a check fails",
        ),
        (
            &["sessions", "--help"],
            "Usage: axio sessions",
            "--search TEXT",
        ),
        (
            &["sessions", "export", "-h"],
            "Usage: axio sessions export",
            "--full",
        ),
    ] {
        let help = shown(args);
        assert_ne!(help, main, "{args:?}");
        assert!(help.starts_with(usage), "{args:?}: {help}");
        assert!(help.contains(detail), "{args:?}: {help}");
        assert!(help.contains("Example"), "{args:?}: {help}");
    }
    assert_eq!(shown(&["ask", "-h", "--json"]), shown(&["ask", "--help"]));
    assert_eq!(shown(&["-p", "--help"]), shown(&["ask", "--help"]));
}

/// Everything the single long help said is still in one of the helps.
#[test]
fn the_helps_together_keep_every_detail() {
    let all: String = [
        &["--help"][..],
        &["ask", "--help"],
        &["auth", "--help"],
        &["models", "--help"],
        &["doctor", "--help"],
        &["sessions", "--help"],
        &["sessions", "export", "--help"],
    ]
    .iter()
    .map(|args| shown(args))
    .collect();
    for detail in [
        "Ctrl+O opens the details",
        "/undo",
        "/branch",
        "/compact",
        "/reasoning",
        "/permissions",
        "Ctrl+S",
        "AGENTS.md",
        "%APPDATA%\\axio",
        ".axio/project-settings.json",
        "never allow rules or endpoints",
        "--new-session ID",
        "65536 bytes",
        "opencode-go:ID",
        "openai:ID for an ID with a colon",
        "OPENCODE_GO_API_KEY",
        "default for the model's own",
        "Deny wins",
        "read_output",
        "process and read_output rules take no pattern",
        "waits 5 minutes",
        "never the key itself",
        "Credentials are redacted",
        "an existing one is kept",
        "(default 50)",
        "partial, state and first",
        "130 interrupted",
    ] {
        assert!(all.contains(detail), "{detail} missing");
    }
}

#[test]
fn doctor_suggests_saving_a_missing_key() {
    let workspace = Workspace::new();
    let mut command = axio_in(&workspace, &["doctor"]);
    command.env("AXIO_MODEL", "openai:sample-model");
    let output = start(&mut command).wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    let report = text(&output.stdout);
    assert!(report.contains("OPENAI_API_KEY"), "{report}");
    assert!(report.contains("axio auth set openai"), "{report}");
}

#[test]
fn help_command_shows_the_help_of_a_command_or_subcommand() {
    assert_eq!(shown(&["help"]), shown(&["--help"]));
    for (topic, flag) in [
        (&["ask"][..], &["ask", "--help"][..]),
        (&["auth"], &["auth", "--help"]),
        (&["models"], &["models", "--help"]),
        (&["providers"], &["providers", "--help"]),
        (&["doctor"], &["doctor", "--help"]),
        (&["sessions"], &["sessions", "--help"]),
        (&["sessions", "export"], &["sessions", "export", "--help"]),
        (&["auth", "set"], &["auth", "set", "--help"]),
        (&["auth", "list"], &["auth", "list", "-h"]),
        (&["auth", "remove"], &["auth", "remove", "--help"]),
    ] {
        let args: Vec<&str> = std::iter::once("help")
            .chain(topic.iter().copied())
            .collect();
        let help = shown(&args);
        assert_eq!(help, shown(flag), "{topic:?}");
        assert!(help.starts_with("Usage: axio "), "{topic:?}: {help}");
        assert!(help.contains("Example"), "{topic:?}: {help}");
    }
    assert!(shown(&["auth", "set", "--help"]).contains("--stdin"));
    assert_eq!(
        shown(&["auth", "set", "openai", "--help"]),
        shown(&["help", "auth", "set"])
    );
    assert_eq!(
        shown(&["sessions", "--json", "-h"]),
        shown(&["sessions", "--help"])
    );
    assert!(shown(&["providers", "--help"]).contains("needs key"));
    let models = shown(&["models", "--help"]);
    assert!(
        models.contains("--provider NAME") && models.contains("--ready"),
        "{models}"
    );

    for args in [
        &["help", "sample-topic"][..],
        &["help", "sessions", "sample-topic"],
        &["help", "auth", "set", "sample-topic"],
    ] {
        let output = axio(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty());
        let error = text(&output.stderr);
        assert!(error.contains("axio help"), "{error}");
        assert!(!error.contains("sample"), "{error}");
    }
}

#[test]
fn the_first_screen_explains_session_controls_and_commands() {
    let help = shown(&["--help"]);
    for detail in [
        "axio help [COMMAND [SUBCOMMAND]]",
        "axio providers",
        "axio models --ready",
        "/model [ID]",
        "/provider [NAME]",
        "Enter",
        "Ctrl+S",
    ] {
        assert!(help.contains(detail), "{detail} missing from\n{help}");
    }
}

#[test]
fn unknown_options_name_the_command_help_without_echoing_them() {
    for (args, pointer) in [
        (&["sample-word"][..], "axio help"),
        (&["ask", "--sample-option", "x"], "axio ask --help"),
        (&["models", "--sample-option"], "axio models --help"),
        (&["providers", "--sample-option"], "axio providers --help"),
        (&["doctor", "--sample-option"], "axio doctor --help"),
        (&["sessions", "--sample-option"], "axio sessions --help"),
        (
            &["sessions", "export", "--sample-option"],
            "axio sessions export --help",
        ),
    ] {
        let output = axio(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        let error = text(&output.stderr);
        assert!(error.contains(pointer), "{args:?}: {error}");
        assert!(!error.contains("sample"), "{args:?}: {error}");
    }
}

#[test]
fn the_alpha_launcher_keeps_help_and_setup_on_that_channel() {
    let workspace = Workspace::new();
    let name = if cfg!(windows) {
        "AXIO-ALPHA.EXE"
    } else {
        "axio-alpha"
    };
    let binary = workspace.0.join(name);
    std::fs::copy(env!("CARGO_BIN_EXE_axio"), &binary).unwrap();
    let run = |args: &[&str]| {
        let mut command = super::axio_as(&binary, &workspace, args);
        command.env("AXIO_MODEL", "openai:sample-model");
        start(&mut command).wait_with_output().unwrap()
    };
    for args in [
        &["--help"][..],
        &["ask", "--help"],
        &["help", "auth", "set"],
        &["sessions", "export", "-h"],
        &["models", "-h"],
        &["config", "--help"],
    ] {
        let output = run(args);
        assert!(output.status.success());
        let help = text(&output.stdout);
        assert!(help.contains("Usage: axio-alpha "), "{args:?} {help}");
        assert!(!help.contains(" axio "), "{args:?} {help}");
        assert!(!help.contains(".axio-alpha/"));
    }
    assert!(text(&run(&["--version"]).stdout).starts_with("axio "));
    let old = workspace.0.join("old axio project");
    let original = super::resume::bound_log(&workspace, "alpha-1", &old);
    let mut resume = super::axio_as(
        &binary,
        &workspace,
        &["ask", "--session", "alpha-1", "hello"],
    );
    resume.env(super::SCRIPT, super::fixture("answer.json"));
    let refused = start(&mut resume).wait_with_output().unwrap();
    assert_eq!(refused.status.code(), Some(2));
    let error = text(&refused.stderr);
    assert!(error.contains("axio-alpha --session alpha-1"), "{error}");
    assert!(error.contains("old axio project"), "{error}");
    assert_eq!(workspace.get("data/sessions/alpha-1.jsonl"), original);
    let report = run(&["doctor", "--json"]);
    assert_eq!(report.status.code(), Some(1));
    assert!(text(&report.stdout).contains("axio-alpha auth set openai"));
    for (args, expected) in [
        (&["ask", "hello"][..], "axio-alpha auth set openai"),
        (&["models", "--provider", "unknown"], "axio-alpha providers"),
        (&["config", "bad"], "axio-alpha config --help"),
        (&["sessions", "--bad"], "axio-alpha sessions --help"),
        (&["--bad"], "axio-alpha --help"),
    ] {
        let output = run(args);
        assert!(!output.status.success());
        assert!(
            text(&output.stderr).contains(expected),
            "{args:?}: {}",
            text(&output.stderr)
        );
    }
}
