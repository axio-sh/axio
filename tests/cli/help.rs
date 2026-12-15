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
