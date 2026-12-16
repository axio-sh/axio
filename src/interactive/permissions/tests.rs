use axio_core::permission::{Action, Decision, Rule, Rules, Syntax};
use axio_runtime::settings::{Entry, File, Layer, Settings};

use super::{Approved, listing, unapplied, waiting};
use crate::settings::Standing;

fn posix(line: &str) -> Action<'_> {
    Action::Command {
        line,
        syntax: Syntax::Posix,
    }
}

fn exact(text: &str) -> Rule {
    Rule::exact(Decision::Allow, "shell", text)
}

#[test]
fn approved_rules_are_exact_kept_once_and_never_beat_the_settings() {
    let approved = Approved::default();
    assert!(approved.rules().is_empty(), "a session starts with none");
    approved.add(&[exact("cargo test"), exact("tail -n 5")]);
    approved.add(&[exact("cargo test")]);
    // Anything but an exact allow rule is left out.
    approved.add(&[
        Rule::parse(Decision::Allow, "shell:cargo *").unwrap(),
        Rule::exact(Decision::Deny, "shell", "ls"),
    ]);
    assert_eq!(approved.rules(), [exact("cargo test"), exact("tail -n 5")]);

    let settings = Rules::new(vec![
        Rule::parse(Decision::Deny, "shell:tail *").unwrap(),
        Rule::parse(Decision::Ask, "shell:cargo test").unwrap(),
        Rule::parse(Decision::Allow, "shell:ls").unwrap(),
    ]);
    let rules = approved.with(&settings);
    let decide = |line| rules.check("shell", posix(line)).decision;
    assert_eq!(decide("tail -n 5"), Decision::Deny);
    assert_eq!(decide("cargo test"), Decision::Ask);
    assert_eq!(decide("ls"), Decision::Allow);

    let only = Approved::default();
    only.add(&[exact("cargo test")]);
    let rules = only.with(&Rules::default());
    let decide = |line| rules.check("shell", posix(line)).decision;
    assert_eq!(decide("cargo test"), Decision::Allow);
    assert_eq!(decide("cargo test --all"), Decision::Ask);
    assert_eq!(decide("cargo build"), Decision::Ask);
}

/// A project file with an allow rule, which only the user may set, and
/// a deny rule.
fn project() -> File {
    File::parse(
        r#"{"permissions": {"allow": ["shell"], "deny": ["edit_file:notes.txt"]}, "model": "m"}"#,
        ".axio/project-settings.json",
        Layer::Project,
    )
}

#[test]
fn unapplied_names_each_project_rule_left_out_and_why() {
    let files = [project()];
    assert_eq!(
        unapplied(&files, waiting(Standing::Declined)),
        [
            "Not applied from .axio/project-settings.json",
            "  permissions.allow · only your user settings may set it",
            "  deny edit_file:notes.txt · you chose not to trust this folder",
        ]
    );
    assert_eq!(
        unapplied(&files, waiting(Standing::Trusted)),
        [
            "Not applied from .axio/project-settings.json",
            "  permissions.allow · only your user settings may set it",
        ]
    );
    let model_only = File::parse(r#"{"model": "m"}"#, "x.json", Layer::Project);
    assert!(unapplied(&[model_only], waiting(Standing::Undecided)).is_empty());
}

#[test]
fn the_listing_names_each_rule_and_where_it_comes_from() {
    let user = |decision, text: &str| Entry {
        file: Some("~/.config/axio/user-settings.json".into()),
        ..Entry::rule(decision, text, Layer::User)
    };
    let settings = Settings::new([
        user(Decision::Allow, "shell:cargo test *"),
        user(Decision::Deny, "shell:rm *"),
        Entry {
            file: Some(".axio/project-settings.json".into()),
            ..Entry::rule(Decision::Ask, "shell:git push *", Layer::Project)
        },
        Entry::rule(Decision::Deny, "write_file", Layer::Flag),
    ]);
    let session = [exact("sh count.sh")];
    let files = [project()];
    let text = listing(&settings, &session, &unapplied(&files, None));
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        [
            "deny shell:rm * · user settings ~/.config/axio/user-settings.json",
            "deny write_file · flag",
            "ask shell:git push * · trusted project settings .axio/project-settings.json",
            "allow shell:cargo test * · user settings ~/.config/axio/user-settings.json",
            "allow shell:sh count.sh (exactly) · this session",
            "Not applied from .axio/project-settings.json",
            "  permissions.allow · only your user settings may set it",
            "Without a matching rule, reads inside the workspace run, as do task updates, saved output reads and polling or stopping background commands started here. Other calls ask.",
        ]
    );
    let empty = listing(&Settings::default(), &[], &[]);
    assert!(
        empty.starts_with("No rules apply.\nWithout a matching rule"),
        "{empty}"
    );
}
