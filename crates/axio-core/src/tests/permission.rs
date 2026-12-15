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
fn saved_output_is_read_by_default_and_rules_without_a_pattern_decide_it() {
    let none = Rules::default();
    let verdict = none.check("read_output", Action::SavedOutput);
    assert_eq!(verdict.decision, Decision::Allow);
    assert_eq!(
        verdict.reason,
        "reading output this session saved is allowed by default"
    );
    let denied = rules(&[(Decision::Deny, "read_output")]);
    assert_eq!(
        decide(&denied, "read_output", Action::SavedOutput),
        Decision::Deny
    );
    let asked = rules(&[
        (Decision::Ask, "read_output"),
        (Decision::Allow, "read_output:x"),
    ]);
    assert_eq!(
        decide(&asked, "read_output", Action::SavedOutput),
        Decision::Ask
    );
}

#[test]
fn own_processes_are_polled_by_default_and_rules_without_a_pattern_decide_it() {
    let none = Rules::default();
    let verdict = none.check("process", Action::OwnProcess);
    assert_eq!(verdict.decision, Decision::Allow);
    assert_eq!(
        verdict.reason,
        "polling or stopping a command this session started is allowed by default"
    );
    assert_eq!(decide(&none, "process", Action::Other), Decision::Ask);
    let denied = rules(&[(Decision::Deny, "process")]);
    assert_eq!(
        decide(&denied, "process", Action::OwnProcess),
        Decision::Deny
    );
    let asked = rules(&[(Decision::Ask, "process"), (Decision::Allow, "process:x")]);
    assert_eq!(decide(&asked, "process", Action::OwnProcess), Decision::Ask);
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

/// A host's answer for the folders of the tests below: `sub` and `my dir`
/// inside the workspace, written relative or absolute, and nothing else.
fn in_workspace(dir: &str) -> bool {
    ["sub", "my dir", "/work/project/sub"].contains(&dir)
}

#[test]
fn duplicating_a_descriptor_is_not_a_redirection_to_a_file() {
    use Decision::{Allow, Ask};
    let cargo = rules(&[(Allow, "shell:cargo test *"), (Allow, "shell:echo *")]);
    for line in [
        "cargo test 2>&1",
        "cargo test 1>&2",
        "echo done >&2",
        "cargo test 2>& 1",
        "cargo test 2>&1 >/dev/null",
        "cargo test 2>&-",
    ] {
        assert_eq!(decide(&cargo, "shell", posix(line)), Allow, "{line:?}");
    }
    for line in [
        "cargo test > out.txt",
        "cargo test >> out.txt",
        "cargo test &> out.txt",
        "cargo test &>> out.txt",
        "cargo test 2> errors.txt",
        "cargo test >| out.txt",
        "cargo test >&out.txt",
        "cargo test 2>&1 > out.txt",
    ] {
        assert_eq!(decide(&cargo, "shell", posix(line)), Ask, "{line:?}");
        assert_eq!(
            cargo.check("shell", posix(line)).reason,
            "the command uses a redirection to a file, which rules cannot check, so it needs \
             approval",
            "{line:?}"
        );
    }
}

#[test]
fn a_leading_cd_into_the_workspace_needs_no_approval() {
    use Decision::{Allow, Ask, Deny};
    let cargo = rules(&[(Allow, "shell:cargo test *")]);
    let check = |rules: &Rules, line| {
        rules
            .check_with("shell", posix(line), &in_workspace)
            .decision
    };
    for line in [
        "cd sub && cargo test",
        "cd /work/project/sub && cargo test --all",
        "cd 'my dir' && cargo test",
        "cd sub 2>/dev/null && cargo test",
    ] {
        assert_eq!(check(&cargo, line), Allow, "{line:?}");
    }
    // The command after it is judged as usual.
    let verdict = cargo.check_with("shell", posix("cd sub && rm -rf target"), &in_workspace);
    assert_eq!(verdict.decision, Ask);
    assert_eq!(
        verdict.reason,
        "\"rm -rf target\" matches no allow rule, so it needs approval"
    );
    for line in [
        // Outside the workspace, as the host resolved it.
        "cd elsewhere && cargo test",
        "cd .. && cargo test",
        // Expansions, options and other folders the host never sees.
        "cd $HOME && cargo test",
        "cd \"$DIR\" && cargo test",
        "cd ~ && cargo test",
        "cd ~/sub && cargo test",
        "cd s* && cargo test",
        "cd -P sub && cargo test",
        "cd - && cargo test",
        "cd && cargo test",
        "cd sub other && cargo test",
        // Only a leading cd joined by && counts.
        "cd sub; cargo test",
        "cd sub || cargo test",
        "cd sub | cargo test",
        "cd sub",
        "cargo test && cd sub && cargo test",
    ] {
        assert_eq!(check(&cargo, line), Ask, "{line:?}");
    }
    // Without the host's answer, cd asks as before.
    assert_eq!(decide(&cargo, "shell", posix("cd sub && cargo test")), Ask);
    // Rules still judge the cd itself.
    let deny = rules(&[(Allow, "shell:cargo test *"), (Deny, "shell:cd *")]);
    assert_eq!(check(&deny, "cd sub && cargo test"), Deny);
    let ask = rules(&[(Allow, "shell:cargo test *"), (Ask, "shell:cd sub")]);
    assert_eq!(check(&ask, "cd sub && cargo test"), Ask);
    // The host is asked only about a plain folder, unquoted.
    let asked = std::cell::RefCell::new(Vec::new());
    let record = |dir: &str| {
        asked.borrow_mut().push(dir.to_owned());
        in_workspace(dir)
    };
    for line in [
        "cd 'my dir' && cargo test",
        "cd $HOME && cargo test",
        "cd sub/.. && cargo test",
        "cd ../project/sub && cargo test",
        "cd sub; cargo test",
        "cargo test",
    ] {
        cargo.check_with("shell", posix(line), &record);
    }
    assert_eq!(*asked.borrow(), ["my dir"]);
}

/// Pinned as they are until the owner decides: a pipe into a filter needs
/// the filter allowed too, and a variable set before a command, which
/// could set `LD_PRELOAD` or `PATH`, makes the command match no rule
/// written for it.
#[test]
fn pipes_into_filters_and_variable_prefixes_await_a_decision() {
    use Decision::{Allow, Ask};
    let cargo = rules(&[(Allow, "shell:cargo test *")]);
    for line in [
        "cargo test | tail -n 5",
        "cargo test 2>&1 | head",
        "FOO=1 cargo test",
        "LD_PRELOAD=/tmp/x.so cargo test",
        "PATH=. cargo test",
    ] {
        assert_eq!(decide(&cargo, "shell", posix(line)), Ask, "{line:?}");
    }
    let filters = rules(&[(Allow, "shell:cargo test *"), (Allow, "shell:tail *")]);
    assert_eq!(
        decide(&filters, "shell", posix("cargo test | tail -n 5")),
        Allow
    );
}

#[test]
fn an_exact_rule_matches_only_the_command_as_written() {
    use Decision::{Allow, Ask, Deny};
    let exact = Rules::new(vec![Rule::exact(Allow, "shell", "cargo test")]);
    for line in ["cargo test", "cargo  test", "cargo test 2>&1"] {
        assert_eq!(decide(&exact, "shell", posix(line)), Allow, "{line:?}");
    }
    assert_eq!(
        exact
            .check_with("shell", posix("cd sub && cargo test"), &in_workspace)
            .decision,
        Allow
    );
    for line in [
        "cargo test --all",
        "cargo testx",
        "cargo",
        "cargo test; rm x",
        "cargo test | sh",
    ] {
        assert_eq!(decide(&exact, "shell", posix(line)), Ask, "{line:?}");
    }
    // Pattern characters are literal.
    let star = Rules::new(vec![Rule::exact(Allow, "shell", "ls *.rs")]);
    assert_eq!(decide(&star, "shell", posix("ls *.rs")), Allow);
    for line in ["ls a.rs", "ls a b.rs", "ls"] {
        assert_eq!(decide(&star, "shell", posix(line)), Ask, "{line:?}");
    }
    // A deny or ask rule still wins.
    let mut list = exact.rules().to_vec();
    list.push(Rule::parse(Deny, "shell:cargo *").unwrap());
    assert_eq!(
        decide(&Rules::new(list), "shell", posix("cargo test")),
        Deny
    );
    let mut list = exact.rules().to_vec();
    list.push(Rule::parse(Ask, "shell:cargo test").unwrap());
    assert_eq!(decide(&Rules::new(list), "shell", posix("cargo test")), Ask);
    // It names one tool, and shows that it is exact.
    assert_eq!(
        decide(&exact, "other", Action::Other),
        Ask,
        "an exact rule never matches by name alone"
    );
    let rule = Rule::exact(Allow, "shell", "ls *.rs");
    assert_eq!(rule.pattern(), Some("ls *.rs"));
    assert!(rule.is_exact());
    assert!(!Rule::parse(Allow, "shell:ls *.rs").unwrap().is_exact());
    assert_eq!(rule.to_string(), "allow shell:ls *.rs (exactly)");
}

#[test]
fn exact_rules_cover_each_command_that_no_rule_decides() {
    use Decision::{Allow, Ask, Deny};
    let texts = |rules: &Rules, line| {
        rules
            .exact_rules("shell", posix(line), &in_workspace)
            .map(|found| {
                found
                    .iter()
                    .map(|rule| {
                        assert!(rule.is_exact());
                        assert_eq!(rule.decision(), Allow);
                        assert_eq!(rule.tool(), "shell");
                        rule.pattern().unwrap().to_owned()
                    })
                    .collect::<Vec<_>>()
            })
    };
    let none = Rules::default();
    assert_eq!(
        texts(&none, "cargo test 2>&1 | tail -n 5"),
        Some(vec!["cargo test".to_owned(), "tail -n 5".to_owned()])
    );
    assert_eq!(
        texts(&none, "cargo  test; cargo test"),
        Some(vec!["cargo test".to_owned()])
    );
    assert_eq!(
        texts(&none, "cd sub && cargo test"),
        Some(vec!["cargo test".to_owned()])
    );
    assert_eq!(
        texts(&none, "cd elsewhere && cargo test"),
        Some(vec!["cd elsewhere".to_owned(), "cargo test".to_owned()])
    );
    let tail = rules(&[(Allow, "shell:tail *")]);
    assert_eq!(
        texts(&tail, "cargo test | tail -n 5"),
        Some(vec!["cargo test".to_owned()])
    );
    // Nothing to add when the rules already allow it.
    assert_eq!(texts(&tail, "tail -n 5"), None);
    // None could help: the line cannot be checked, or a rule asks or denies.
    for line in ["echo $(date)", "cargo test > out.txt", "", "(ls)"] {
        assert_eq!(texts(&none, line), None, "{line:?}");
    }
    let ask = rules(&[(Ask, "shell:git push *")]);
    assert_eq!(texts(&ask, "git status && git push"), None);
    let deny = rules(&[(Deny, "shell:rm *")]);
    assert_eq!(texts(&deny, "ls && rm x"), None);
    // Only commands get exact rules.
    assert_eq!(
        none.exact_rules(
            "edit_file",
            Action::Change(super::permission::Target {
                absolute: "/work/project/a.txt",
                relative: Some("a.txt"),
            }),
            &in_workspace
        ),
        None
    );
    // Added to the rules, they allow the line and nothing more.
    for line in ["cargo test 2>&1 | tail -n 5", "cd sub && cargo test"] {
        let mut list = none.rules().to_vec();
        list.extend(
            none.exact_rules("shell", posix(line), &in_workspace)
                .unwrap(),
        );
        let widened = Rules::new(list);
        assert_eq!(
            widened
                .check_with("shell", posix(line), &in_workspace)
                .decision,
            Allow,
            "{line:?}"
        );
        assert_eq!(
            widened
                .check_with("shell", posix("cargo test --all"), &in_workspace)
                .decision,
            Ask
        );
    }
}
