use super::{COMMANDS, Name, Parsed, help, menu, parse, unknown};

fn command(text: &str) -> Option<(Name, &str)> {
    match parse(text) {
        Parsed::Command(spec, rest) => Some((spec.name, rest)),
        _ => None,
    }
}

#[test]
fn a_draft_is_a_command_only_when_its_first_word_names_one() {
    assert_eq!(command("/help"), Some((Name::Help, "")));
    assert_eq!(
        command("  /compact keep the plan \n"),
        Some((Name::Compact, "keep the plan"))
    );
    assert_eq!(
        command("/model\topenai:gpt"),
        Some((Name::Model, "openai:gpt"))
    );
    assert_eq!(command("/reasoning high"), Some((Name::Reasoning, "high")));
    // Every registered command parses as itself.
    for spec in &COMMANDS {
        assert_eq!(command(spec.word), Some((spec.name, "")), "{}", spec.word);
    }
    for prompt in [
        "hello /help",
        "/usr/bin/env is missing",
        "/tmp/x: what is it?",
        "",
        "   ",
        "help",
    ] {
        assert_eq!(parse(prompt), Parsed::Prompt, "{prompt:?}");
    }
}

#[test]
fn an_unknown_command_names_the_closest_known_one() {
    let unknown_word = |text| match parse(text) {
        Parsed::Unknown { word, closest } => (word, closest),
        other => panic!("{text}: {other:?}"),
    };
    assert_eq!(unknown_word("/hlep"), ("/hlep", Some("/help")));
    assert_eq!(unknown_word("/modle gpt"), ("/modle", Some("/model")));
    assert_eq!(unknown_word("/perm"), ("/perm", Some("/permissions")));
    assert_eq!(unknown_word("/Help"), ("/Help", Some("/help")));
    assert_eq!(unknown_word("/xyzzy"), ("/xyzzy", None));
    assert_eq!(unknown_word("/"), ("/", None));
    assert_eq!(
        unknown("/hlep", Some("/help")),
        "Unknown command /hlep, so nothing was sent. Did you mean /help? /help lists the commands."
    );
    assert_eq!(
        unknown("/xyzzy", None),
        "Unknown command /xyzzy, so nothing was sent. /help lists the commands."
    );
}

#[test]
fn the_menu_filters_by_the_start_of_a_name_then_any_part() {
    let words =
        |draft| menu(draft).map(|specs| specs.iter().map(|spec| spec.word).collect::<Vec<_>>());
    assert_eq!(
        words("/"),
        Some(COMMANDS.iter().map(|spec| spec.word).collect())
    );
    assert_eq!(words("/re"), Some(vec!["/reasoning", "/resume"]));
    assert_eq!(words("/RE"), Some(vec!["/reasoning", "/resume"]));
    assert_eq!(
        words("/m"),
        Some(vec![
            "/model",
            "/compact",
            "/resume",
            "/permissions",
            "/composer",
            "/theme"
        ])
    );
    assert_eq!(words("/help"), Some(vec!["/help"]));
    assert_eq!(words("/zz"), Some(vec![]));
    for not_typing in ["", "x", "/help ", "/a\nb", "/usr/bin", " /help"] {
        assert_eq!(words(not_typing), None, "{not_typing:?}");
    }
}

#[test]
fn help_lists_every_command_with_its_arguments_and_summary() {
    let text = help();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), COMMANDS.len());
    for (line, spec) in lines.iter().zip(&COMMANDS) {
        assert!(line.starts_with(spec.word), "{line}");
        assert!(line.contains(spec.args), "{line}");
        assert!(line.ends_with(spec.summary), "{line}");
    }
    assert!(text.contains("/model [ID]"), "{text}");
}

#[test]
fn the_usage_and_the_documentation_name_every_command() {
    let documented = include_str!("../../../docs/commands.txt");
    assert_eq!(documented, format!("{}\n", help()));
    for spec in &COMMANDS {
        assert!(crate::HELP.contains(spec.word), "usage lacks {}", spec.word);
    }
}

#[test]
fn narrow_help_keeps_each_word_whole_and_preserves_every_summary() {
    for cols in [32, 48, 62, 80] {
        let lines = super::help_within(cols);
        assert!(
            lines.lines().all(|line| axio_term::width(line) <= cols),
            "{lines}"
        );
        assert!(lines.split_whitespace().eq(help().split_whitespace()));
    }
}
