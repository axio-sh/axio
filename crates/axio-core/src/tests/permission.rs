use crate::permission::{Action, Decision, Rule, Rules, Syntax, Target};

fn rules(list: &[(Decision, &str)]) -> Rules {
    Rules::new(
        list.iter()
            .map(|&(decision, text)| Rule::parse(decision, text).unwrap())
            .collect(),
    )
}

fn inside(relative: &str) -> Target<'_> {
    Target {
        absolute: "/work/project/unused",
        relative: Some(relative),
    }
}

fn outside(absolute: &str) -> Target<'_> {
    Target {
        absolute,
        relative: None,
    }
}

fn posix(line: &str) -> Action<'_> {
    Action::Command {
        line,
        syntax: Syntax::Posix,
    }
}

fn decide(rules: &Rules, tool: &str, action: Action<'_>) -> Decision {
    rules.check(tool, action).decision
}

#[test]
fn deny_wins_over_ask_and_ask_over_allow_in_any_order() {
    use Decision::{Allow, Ask, Deny};
    let read = Action::Read(inside("src/main.rs"));
    let lists: [&[(Decision, &str)]; 4] = [
        &[(Allow, "read_file"), (Deny, "read_file:src/*")],
        &[(Deny, "read_file:src/*"), (Allow, "read_file")],
        &[(Ask, "read_file"), (Allow, "read_file:src/main.rs")],
        &[(Allow, "read_file:src/main.rs"), (Ask, "read_file:**")],
    ];
    let expected = [Deny, Deny, Ask, Ask];
    for (list, expected) in lists.iter().zip(expected) {
        assert_eq!(
            decide(&rules(list), "read_file", read),
            expected,
            "{list:?}"
        );
    }
    let all = rules(&[
        (Allow, "shell:cargo test *"),
        (Deny, "shell:cargo *"),
        (Ask, "shell:cargo test"),
    ]);
    let verdict = all.check("shell", posix("cargo test --all"));
    assert_eq!(verdict.decision, Deny);
    assert_eq!(verdict.reason, "the rule deny shell:cargo * forbids it");
}

#[test]
fn defaults_allow_reads_inside_the_workspace_and_ask_for_the_rest() {
    let none = Rules::default();
    let cases = [
        ("read_file", Action::Read(inside("a.txt")), Decision::Allow),
        (
            "read_file",
            Action::Read(outside("/etc/hosts")),
            Decision::Ask,
        ),
        ("edit_file", Action::Change(inside("a.txt")), Decision::Ask),
        (
            "write_file",
            Action::Change(outside("/tmp/x")),
            Decision::Ask,
        ),
        ("shell", posix("ls"), Decision::Ask),
        ("other", Action::Other, Decision::Ask),
    ];
    for (tool, action, expected) in cases {
        assert_eq!(decide(&none, tool, action), expected, "{tool}");
    }
    assert_eq!(
        none.check("read_file", Action::Read(outside("/etc/hosts")))
            .reason,
        "reading outside the workspace needs approval by default"
    );
    assert_eq!(
        none.check("edit_file", Action::Change(inside("a.txt")))
            .reason,
        "changing files needs approval by default"
    );
    assert_eq!(
        none.check("shell", posix("ls")).reason,
        "running commands needs approval by default"
    );
}

#[test]
fn path_patterns_match_segments_and_only_absolute_ones_reach_outside() {
    use Decision::{Allow, Ask};
    let src = rules(&[(Allow, "edit_file:src/*.rs")]);
    assert_eq!(
        decide(&src, "edit_file", Action::Change(inside("src/a.rs"))),
        Allow
    );
    assert_eq!(
        decide(&src, "edit_file", Action::Change(inside("src/a/b.rs"))),
        Ask
    );
    assert_eq!(
        decide(&src, "edit_file", Action::Change(inside("a.rs"))),
        Ask
    );
    // A rule names one tool.
    assert_eq!(
        decide(&src, "write_file", Action::Change(inside("src/a.rs"))),
        Ask
    );

    let deep = rules(&[(Allow, "edit_file:src/**")]);
    for path in ["src/a.rs", "src/a/b/c.rs"] {
        assert_eq!(
            decide(&deep, "edit_file", Action::Change(inside(path))),
            Allow
        );
    }
    let any_depth = rules(&[(Allow, "edit_file:**/*.md")]);
    for path in ["README.md", "docs/a/b.md"] {
        assert_eq!(
            decide(&any_depth, "edit_file", Action::Change(inside(path))),
            Allow
        );
    }

    // Without a pattern, an allow rule covers only the workspace.
    let bare = rules(&[(Allow, "write_file"), (Allow, "read_file")]);
    assert_eq!(
        decide(&bare, "write_file", Action::Change(inside("x"))),
        Allow
    );
    assert_eq!(
        decide(&bare, "write_file", Action::Change(outside("/tmp/x"))),
        Ask
    );
    assert_eq!(
        decide(&bare, "read_file", Action::Read(outside("/etc/hosts"))),
        Ask
    );
    // A relative pattern never matches outside, whatever it says.
    let star = rules(&[(Allow, "read_file:**")]);
    assert_eq!(
        decide(&star, "read_file", Action::Read(outside("/etc/hosts"))),
        Ask
    );
    // An absolute pattern names places outside.
    let etc = rules(&[(Allow, "read_file:/etc/*")]);
    assert_eq!(
        decide(&etc, "read_file", Action::Read(outside("/etc/hosts"))),
        Allow
    );
    assert_eq!(
        decide(&etc, "read_file", Action::Read(outside("/etc/a/b"))),
        Ask
    );
    let drive = rules(&[(Allow, "read_file:C:/data/**")]);
    assert_eq!(
        decide(&drive, "read_file", Action::Read(outside("C:/data/a.txt"))),
        Allow
    );

    // Deny and ask rules without a pattern reach everywhere.
    let deny = rules(&[(Decision::Deny, "read_file")]);
    assert_eq!(
        decide(&deny, "read_file", Action::Read(outside("/etc/hosts"))),
        Decision::Deny
    );
    assert_eq!(
        decide(&deny, "read_file", Action::Read(inside("a"))),
        Decision::Deny
    );
}

#[test]
fn an_allow_rule_covers_a_chain_only_when_every_command_matches() {
    use Decision::{Allow, Ask};
    let cargo = rules(&[(Allow, "shell:cargo test *"), (Allow, "shell:git status")]);
    assert_eq!(decide(&cargo, "shell", posix("cargo test")), Allow);
    assert_eq!(decide(&cargo, "shell", posix("cargo  test   --all")), Allow);
    assert_eq!(
        decide(&cargo, "shell", posix("cargo test; git status")),
        Allow
    );
    for line in [
        "cargo test && rm -rf target",
        "cargo test || rm -rf target",
        "cargo test; rm -rf target",
        "cargo test | sh",
        "cargo test |& sh",
        "cargo test & rm -rf target",
        "cargo test\nrm -rf target",
        "git status --short",
        "FLAG=1 cargo test",
    ] {
        assert_eq!(decide(&cargo, "shell", posix(line)), Ask, "{line:?}");
    }
    let verdict = cargo.check("shell", posix("cargo test && rm -rf target"));
    assert_eq!(
        verdict.reason,
        "\"rm -rf target\" matches no allow rule, so it needs approval"
    );

    // Quoted separators are arguments, not chains.
    let commit = rules(&[(Allow, "shell:git commit *")]);
    for line in [
        "git commit -m \"a; rm -rf b\"",
        "git commit -m 'a && b | c'",
        "git commit -m a\\;b",
    ] {
        assert_eq!(decide(&commit, "shell", posix(line)), Allow, "{line:?}");
    }
}

#[test]
fn syntax_the_rules_cannot_check_is_never_allowed() {
    use Decision::{Allow, Ask, Deny};
    let any = rules(&[(Allow, "shell")]);
    assert_eq!(decide(&any, "shell", posix("rm -rf target")), Allow);
    assert_eq!(
        decide(&any, "shell", posix("cargo test 2>&1 | tail -n 5")),
        Allow
    );
    assert_eq!(
        decide(&any, "shell", posix("ls > /dev/null 2>/dev/null")),
        Allow
    );
    for line in [
        "echo $(rm x)",
        "echo `rm x`",
        "(rm x)",
        "{ rm x; }",
        "echo \"$(rm x)\"",
        "echo ${HOME}",
        "$CMD x",
        "echo hi > notes.txt",
        "echo hi >> notes.txt",
        "cat < secret",
        "cat <<EOF",
        "diff <(ls a) <(ls b)",
        "if true; then rm x; fi",
        "for f in *; do rm $f; done",
        "! true",
        "echo 'unterminated",
        "echo \"unterminated",
        "echo trailing\\",
        "",
        "  ",
    ] {
        assert_eq!(decide(&any, "shell", posix(line)), Ask, "{line:?}");
    }
    assert_eq!(
        any.check("shell", posix("echo $(rm x)")).reason,
        "the command uses a command substitution, which rules cannot check, so it needs approval"
    );
    // Deny rules still apply to a line that cannot be checked.
    let deny = rules(&[(Allow, "shell"), (Deny, "shell:*rm *")]);
    assert_eq!(decide(&deny, "shell", posix("echo $(rm x)")), Deny);
    assert_eq!(decide(&deny, "shell", posix("ls && rm x")), Deny);
    let deny_all = rules(&[(Deny, "shell")]);
    assert_eq!(decide(&deny_all, "shell", posix("echo $(ls)")), Deny);
}

#[test]
fn the_windows_command_interpreter_allows_only_plain_command_lines() {
    use Decision::{Allow, Ask};
    let any = rules(&[(Allow, "shell:dir *")]);
    let cmd = |line| Action::Command {
        line,
        syntax: Syntax::Cmd,
    };
    assert_eq!(decide(&any, "shell", cmd("dir /b")), Allow);
    for line in [
        "dir 'a & del x'",
        "dir && del x",
        "dir | more",
        "dir > out.txt",
        "dir %PATH%",
        "dir ^& del x",
        "dir \"a b\"",
        "dir (x)",
        "dir !x!",
        "dir\r\ndel x",
    ] {
        assert_eq!(decide(&any, "shell", cmd(line)), Ask, "{line:?}");
    }
}

#[test]
fn rules_parse_a_tool_and_an_optional_pattern() {
    let rule = Rule::parse(Decision::Allow, "shell:cargo test *").unwrap();
    assert_eq!(rule.tool(), "shell");
    assert_eq!(rule.to_string(), "allow shell:cargo test *");
    let rule = Rule::parse(Decision::Deny, "read_file:C:/data/*").unwrap();
    assert_eq!(rule.tool(), "read_file");
    assert_eq!(rule.to_string(), "deny read_file:C:/data/*");
    assert_eq!(
        Rule::parse(Decision::Ask, "edit_file").unwrap().to_string(),
        "ask edit_file"
    );
    for bad in ["", ":x", "shell:", " shell"] {
        assert!(Rule::parse(Decision::Allow, bad).is_err(), "{bad:?}");
    }
}

#[test]
fn rules_for_other_tools_match_by_name_alone() {
    let named = rules(&[(Decision::Allow, "fetch"), (Decision::Allow, "search:x")]);
    assert_eq!(decide(&named, "fetch", Action::Other), Decision::Allow);
    assert_eq!(decide(&named, "search", Action::Other), Decision::Ask);
}

#[test]
fn deny_rules_say_which_paths_and_whole_folders_they_withhold() {
    use Decision::{Allow, Ask, Deny};
    let list = rules(&[
        (Deny, "read_file:secret/**"),
        (Deny, "read_file:**/.env"),
        (Deny, "read_file:*/private/**"),
        (Deny, "read_file:/etc/**"),
        (Ask, "read_file:drafts/**"),
        (Allow, "read_file"),
        (Deny, "edit_file:src/**"),
    ]);
    assert!(list.denies("read_file", inside("secret/a.txt")));
    assert!(list.denies("read_file", inside("app/.env")));
    assert!(list.denies("read_file", outside("/etc/hosts")));
    // Only deny rules for the tool withhold anything.
    assert!(!list.denies("read_file", inside("drafts/a.txt")));
    assert!(!list.denies("read_file", inside("src/main.rs")));
    assert!(!list.denies("read_file", inside("secret")));

    for (folder, whole) in [
        (inside("secret"), true),
        (inside("secret/nested"), true),
        (inside("app/private"), true),
        (outside("/etc"), true),
        (outside("/etc/ssl"), true),
        (inside("secrets"), false),
        // `**/.env` covers some paths in every folder, not all of them.
        (inside("app"), false),
        (inside(""), false),
        // Ask rules withhold nothing.
        (inside("drafts"), false),
    ] {
        assert_eq!(list.denies_below("read_file", folder), whole, "{folder:?}");
    }
    assert!(!list.denies_below("read_file", inside("src")));
    // A deny rule without a pattern, and `**`, cover the workspace itself.
    for rule in ["read_file", "read_file:**", "read_file:**/**"] {
        assert!(
            rules(&[(Deny, rule)]).denies_below("read_file", inside("")),
            "{rule}"
        );
    }
}
