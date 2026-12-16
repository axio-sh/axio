use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use axio_core::permission::{Action, Decision, Rules, Syntax, Target};
use serde_json::json;

use super::trust::{Interrupt, Stop};
use super::{Entry, File, Found, Layer, Recorded, Settings, Trust, rule};
use crate::instructions::Limits;
use crate::places::Places;
use crate::reasoning::Level;

/// A private folder removed on drop, with a canonical path. `home` is the
/// home folder, `config` and `data` the user's folders and `home/work`
/// the project.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "axio-settings-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("home/work")).unwrap();
        Scratch(fs::canonicalize(path).unwrap())
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn put(&self, name: &str, text: &str) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn work(&self) -> PathBuf {
        self.path("home/work")
    }

    fn places(&self) -> Places {
        Places {
            home: Some(self.path("home")),
            config: Some(self.path("config")),
            data: Some(self.path("data")),
        }
    }

    fn find(&self) -> Found {
        Found::find(&self.work(), &self.places())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn entry(key: &'static str, value: serde_json::Value, layer: Layer) -> Entry {
    Entry {
        key,
        value,
        layer,
        file: None,
    }
}

/// Each rule as its decision, text and layer.
fn rules(settings: &Settings) -> Vec<(&str, String, Layer)> {
    ["permissions.allow", "permissions.ask", "permissions.deny"]
        .into_iter()
        .flat_map(|key| settings.all(key))
        .map(|entry| {
            let decision = entry.key.trim_start_matches("permissions.");
            (
                decision,
                entry.value.as_str().unwrap().to_owned(),
                entry.layer,
            )
        })
        .collect()
}

// ---- Layers ---------------------------------------------------------------

#[test]
fn a_value_at_every_layer_gives_way_from_the_top_in_order() {
    let layers = [
        Layer::User,
        Layer::Project,
        Layer::Local,
        Layer::Environment,
        Layer::Flag,
    ];
    let key = "instructions.max_file_bytes";
    let mut entries: Vec<Entry> = layers
        .iter()
        .enumerate()
        .map(|(index, &layer)| entry(key, json!(100 + index), layer))
        .collect();
    // The order entries arrive in does not matter, only their layer.
    entries.reverse();
    for (index, &layer) in layers.iter().enumerate().rev() {
        let settings = Settings::new(entries.clone());
        let applied = settings.get(key).unwrap();
        assert_eq!(
            (applied.layer, &applied.value),
            (layer, &json!(100 + index))
        );
        assert_eq!(settings.limits().file, 100 + index);
        entries.retain(|entry| entry.layer != layer);
    }
    // With every layer gone, the built-in default remains.
    let settings = Settings::new(entries);
    assert_eq!(settings.get(key).unwrap().layer, Layer::Default);
    assert_eq!(settings.limits(), Limits::default());
    assert!(settings.model().is_none());
}

#[test]
fn files_the_environment_and_flags_layer_in_order() {
    let scratch = Scratch::new();
    scratch.put("config/user-settings.json", r#"{"model": "user-model"}"#);
    scratch.put(
        "home/work/.axio/project-settings.json",
        r#"{"model": "project-model"}"#,
    );
    scratch.put(
        "home/work/.axio/local-settings.json",
        r#"{"model": "local-model"}"#,
    );
    let found = scratch.find();
    assert!(found.notices().is_empty(), "{:?}", found.notices());
    let model = |trusted, more: Vec<Entry>| {
        let settings = found.settings(trusted, more);
        let model = settings.model().unwrap();
        (model.value.as_str().unwrap().to_owned(), model.layer)
    };
    let environment = || Entry::model("env-model", Layer::Environment);
    let flag = Entry::model("flag-model", Layer::Flag);
    assert_eq!(
        model(true, vec![flag, environment()]),
        ("flag-model".into(), Layer::Flag)
    );
    assert_eq!(
        model(true, vec![environment()]),
        ("env-model".into(), Layer::Environment)
    );
    assert_eq!(model(true, vec![]), ("local-model".into(), Layer::Local));
    fs::remove_file(scratch.path("home/work/.axio/local-settings.json")).unwrap();
    let found = scratch.find();
    let settings = found.settings(true, Vec::new());
    let model = settings.model().unwrap();
    assert_eq!(
        (model.layer, model.file.as_deref()),
        (Layer::Project, Some(".axio/project-settings.json"))
    );
    // Untrusted, the project's file is not applied.
    let settings = found.settings(false, Vec::new());
    assert_eq!(settings.model().unwrap().value, "user-model");
    assert_eq!(settings.model().unwrap().layer, Layer::User);
}

#[test]
fn objects_merge_key_by_key_and_rule_lists_combine_with_their_layer() {
    let scratch = Scratch::new();
    scratch.put(
        "config/user-settings.json",
        r#"{"instructions": {"max_file_bytes": 1000},
            "permissions": {"allow": ["shell:cargo test *"], "deny": ["shell:rm *"]}}"#,
    );
    scratch.put(
        "home/work/.axio/project-settings.json",
        r#"{"permissions": {"deny": ["edit_file:secrets/**"], "ask": ["shell:git push *"]}}"#,
    );
    scratch.put(
        "home/work/.axio/local-settings.json",
        r#"{"permissions": {"deny": ["write_file"]}}"#,
    );
    let settings = scratch.find().settings(true, Vec::new());
    assert_eq!(
        settings.limits(),
        Limits {
            file: 1000,
            total: Limits::default().total
        }
    );
    assert_eq!(
        settings.get("instructions.max_file_bytes").unwrap().layer,
        Layer::User
    );
    assert_eq!(
        settings.get("instructions.max_total_bytes").unwrap().layer,
        Layer::Default
    );
    assert_eq!(
        rules(&settings),
        [
            ("allow", "shell:cargo test *".into(), Layer::User),
            ("ask", "shell:git push *".into(), Layer::Project),
            ("deny", "shell:rm *".into(), Layer::User),
            ("deny", "edit_file:secrets/**".into(), Layer::Project),
            ("deny", "write_file".into(), Layer::Local),
        ]
    );
    assert_eq!(settings.rules().len(), 5);
    let deny = settings.all("permissions.deny");
    assert_eq!(deny[2].file.as_deref(), Some(".axio/local-settings.json"));
}

#[test]
fn the_home_folder_is_never_treated_as_a_project() {
    let scratch = Scratch::new();
    for name in [
        "project-settings.json",
        "local-settings.json",
        "settings.json",
    ] {
        scratch.put(&format!("home/.axio/{name}"), r#"{"model": "home-model"}"#);
    }
    let places = scratch.places();
    let found = Found::find(&scratch.path("home"), &places);
    assert_eq!(found.folder, None);
    assert!(found.project.is_empty());
    assert!(found.notices().is_empty(), "{:?}", found.notices());
    assert!(found.settings(true, Vec::new()).model().is_none());
    // Nor is it when it holds the repository a folder belongs to.
    fs::create_dir(scratch.path("home/.git")).unwrap();
    let found = scratch.find();
    assert_eq!(found.folder, None);
    assert!(found.project.is_empty());
}

// ---- Safe keys and trust --------------------------------------------------

#[test]
fn a_project_cannot_set_user_only_keys_and_one_notice_names_them() {
    let scratch = Scratch::new();
    scratch.put(
        "config/user-settings.json",
        r#"{"permissions": {"allow": ["read_file"]}}"#,
    );
    scratch.put(
        "home/work/.axio/project-settings.json",
        r#"{"permissions": {"allow": ["shell"], "deny": ["shell:rm *"]}}"#,
    );
    scratch.put(
        "home/work/.axio/local-settings.json",
        r#"{"permissions": {"allow": ["edit_file"]}}"#,
    );
    let found = scratch.find();
    let notices = found.notices();
    assert_eq!(notices.len(), 1, "{notices:?}");
    let notice = &notices[0];
    assert!(notice.contains("permissions.allow"), "{notice}");
    assert!(notice.contains(".axio/project-settings.json"), "{notice}");
    assert!(notice.contains(".axio/local-settings.json"), "{notice}");
    let settings = found.settings(true, Vec::new());
    assert_eq!(
        rules(&settings),
        [
            ("allow", "read_file".into(), Layer::User),
            ("deny", "shell:rm *".into(), Layer::Project)
        ]
    );
}

#[test]
fn before_trust_project_settings_are_listed_but_not_applied() {
    let scratch = Scratch::new();
    scratch.put(
        "home/work/.axio/project-settings.json",
        r#"{"model": "project-model", "permissions": {"deny": ["shell"]}}"#,
    );
    let found = scratch.find();
    assert_eq!(found.folder.as_deref(), Some(scratch.work().as_path()));
    let waiting: Vec<(&str, String)> = found
        .waiting()
        .map(|entry| (entry.key, entry.value.to_string()))
        .collect();
    assert_eq!(
        waiting,
        [
            ("model", "\"project-model\"".into()),
            ("permissions.deny", "\"shell\"".into())
        ]
    );
    let untrusted = found.settings(false, Vec::new());
    assert!(untrusted.model().is_none());
    assert!(untrusted.rules().is_empty());
    let trusted = found.settings(true, Vec::new());
    assert_eq!(trusted.model().unwrap().value, "project-model");
    assert_eq!(trusted.rules().len(), 1);
}

/// Every kind of call, inside and outside the workspace.
fn actions() -> Vec<(&'static str, Action<'static>)> {
    let inside = Target {
        absolute: "/work/src/main.rs",
        relative: Some("src/main.rs"),
    };
    let secret = Target {
        absolute: "/work/secrets/key",
        relative: Some("secrets/key"),
    };
    let outside = Target {
        absolute: "/etc/hosts",
        relative: None,
    };
    let command = |line| Action::Command {
        line,
        syntax: Syntax::Posix,
    };
    let mut actions = Vec::new();
    for target in [inside, secret, outside] {
        actions.push(("read_file", Action::Read(target)));
        for tool in ["edit_file", "write_file"] {
            actions.push((tool, Action::Change(target)));
        }
    }
    for line in [
        "cargo test",
        "git push origin",
        "rm -rf build",
        "ls && rm x",
    ] {
        actions.push(("shell", command(line)));
    }
    actions
}

#[test]
fn project_rules_can_narrow_permissions_but_never_widen_them() {
    let scratch = Scratch::new();
    scratch.put(
        "config/user-settings.json",
        r#"{"permissions": {"allow": ["edit_file", "shell:cargo *", "shell:git *"]}}"#,
    );
    scratch.put(
        "home/work/.axio/project-settings.json",
        r#"{"permissions": {
            "allow": ["shell", "write_file", "read_file:/**"],
            "ask": ["shell:git push *"],
            "deny": ["edit_file:secrets/**", "shell:rm *"]}}"#,
    );
    let found = scratch.find();
    let user = Rules::new(found.settings(false, Vec::new()).rules());
    let combined = Rules::new(found.settings(true, Vec::new()).rules());
    for (tool, action) in actions() {
        let before = user.check(tool, action).decision;
        let after = combined.check(tool, action).decision;
        assert!(
            after >= before,
            "{tool} {action:?}: {before:?} became {after:?}"
        );
    }
    // The narrowing rules apply.
    let secret = Target {
        absolute: "/work/secrets/key",
        relative: Some("secrets/key"),
    };
    assert_eq!(
        combined.check("edit_file", Action::Change(secret)).decision,
        Decision::Deny
    );
    let push = Action::Command {
        line: "git push origin",
        syntax: Syntax::Posix,
    };
    assert_eq!(user.check("shell", push).decision, Decision::Allow);
    assert_eq!(combined.check("shell", push).decision, Decision::Ask);
}

// ---- The schema -----------------------------------------------------------

#[test]
fn unknown_keys_name_the_closest_setting_with_their_file_and_line() {
    let file = File::parse(
        "{\n  \"modle\": \"x\",\n  \"permissions\": {\n    \"deni\": [\"shell\"]\n  },\n  \"permission\": {}\n}\n",
        "user-settings.json",
        Layer::User,
    );
    assert!(file.entries.is_empty());
    assert_eq!(file.problems.len(), 3, "{:?}", file.problems);
    let [model, deny, group] = &file.problems[..] else {
        unreachable!()
    };
    for (problem, key, line, closest) in [
        (model, "modle", "line 2", "model"),
        (deny, "permissions.deni", "line 4", "permissions.deny"),
        (group, "permission", "line 6", "permissions"),
    ] {
        assert!(problem.contains(&format!("{key} ")), "{problem}");
        assert!(
            problem.contains(&format!("user-settings.json, {line}")),
            "{problem}"
        );
        assert!(
            problem.ends_with(&format!("the closest is {closest}.")),
            "{problem}"
        );
    }
}

#[test]
fn invalid_values_are_reported_and_the_layer_below_applies() {
    let file = File::parse(
        r#"{"model": "two words",
            "instructions": {"max_file_bytes": 0, "max_total_bytes": 4096},
            "permissions": {"deny": ["shell:", 5, "browser", "edit_file"], "ask": "shell"}}"#,
        "user-settings.json",
        Layer::User,
    );
    let kept: Vec<(&str, String)> = file
        .entries
        .iter()
        .map(|entry| (entry.key, entry.value.to_string()))
        .collect();
    assert_eq!(
        kept,
        [
            ("instructions.max_total_bytes", "4096".into()),
            ("permissions.deny", "\"edit_file\"".into())
        ]
    );
    assert_eq!(file.problems.len(), 6, "{:?}", file.problems);
    for problem in &file.problems {
        assert!(problem.starts_with("Ignored "), "{problem}");
        // A rejected value is not repeated.
        assert!(!problem.contains("two words"), "{problem}");
    }
    let settings = Settings::new(file.entries);
    assert_eq!(settings.limits().file, Limits::default().file);
    assert!(settings.model().is_none());

    for (text, problem) in [
        ("{", "not valid JSON"),
        ("[]", "a JSON object"),
        (r#"{"permissions": []}"#, "permissions"),
    ] {
        let file = File::parse(text, "user-settings.json", Layer::User);
        assert!(file.entries.is_empty());
        assert_eq!(file.problems.len(), 1, "{text}: {:?}", file.problems);
        assert!(file.problems[0].contains(problem), "{:?}", file.problems);
    }
}

#[test]
fn the_step_limit_defaults_to_200_and_the_highest_layer_sets_it() {
    assert_eq!(Settings::default().max_steps(), 200);
    let file = File::parse(
        r#"{"turn": {"max_steps": 3}}"#,
        "user-settings.json",
        Layer::User,
    );
    assert!(file.problems.is_empty(), "{:?}", file.problems);
    let settings = Settings::new(file.entries);
    assert_eq!(settings.max_steps(), 3);
    assert_eq!(settings.get("turn.max_steps").unwrap().layer, Layer::User);
    let flagged = settings.with(Entry::max_steps(7, Layer::Flag));
    assert_eq!(flagged.max_steps(), 7);
}

#[test]
fn a_step_limit_outside_its_range_is_reported_and_the_layer_below_applies() {
    for value in ["0", "1001", "-1", "2.5", "\"many\"", "null"] {
        let file = File::parse(
            &format!(r#"{{"turn": {{"max_steps": {value}}}}}"#),
            "user-settings.json",
            Layer::User,
        );
        assert!(file.entries.is_empty(), "{value}");
        assert_eq!(
            file.problems,
            [
                "Ignored turn.max_steps in user-settings.json, line 1: it is a whole number of \
                 requests from 1 to 1,000."
            ],
            "{value}"
        );
        assert_eq!(Settings::new(file.entries).max_steps(), 200);
    }
    for value in ["1", "1000"] {
        let file = File::parse(
            &format!(r#"{{"turn": {{"max_steps": {value}}}}}"#),
            "user-settings.json",
            Layer::User,
        );
        assert!(file.problems.is_empty(), "{value}: {:?}", file.problems);
    }
    assert_eq!(super::steps("1"), Ok(1));
    assert_eq!(super::steps("1000"), Ok(1000));
    for text in ["0", "1001", "", "ten", "-3", "+5", " 5"] {
        assert_eq!(
            super::steps(text),
            Err("it is a whole number of requests from 1 to 1,000".to_owned()),
            "{text:?}"
        );
    }
}

#[test]
fn a_project_cannot_set_the_step_limit() {
    let scratch = Scratch::new();
    scratch.put(
        "home/work/.axio/project-settings.json",
        r#"{"turn": {"max_steps": 1000}}"#,
    );
    let found = scratch.find();
    assert_eq!(found.waiting().count(), 0);
    let notices = found.notices();
    assert!(
        notices
            .iter()
            .any(|notice| notice.contains("turn.max_steps")),
        "{notices:?}"
    );
    assert_eq!(found.settings(true, Vec::new()).max_steps(), 200);
}

#[test]
fn a_project_may_choose_the_reasoning_level_once_trusted() {
    let scratch = Scratch::new();
    scratch.put("config/user-settings.json", r#"{"reasoning": "low"}"#);
    scratch.put(
        "home/work/.axio/project-settings.json",
        r#"{"reasoning": "high"}"#,
    );
    let found = scratch.find();
    assert!(found.notices().is_empty(), "{:?}", found.notices());
    // The project's level waits for trust, as its model does.
    let waiting: Vec<&str> = found.waiting().map(|entry| entry.key).collect();
    assert_eq!(waiting, ["reasoning"]);
    assert_eq!(
        found.settings(false, Vec::new()).reasoning(),
        Some(Level::Low)
    );
    assert_eq!(
        found.settings(true, Vec::new()).reasoning(),
        Some(Level::High)
    );
    // A flag wins over every file.
    let flagged = found.settings(true, [Entry::reasoning(Some(Level::Off), Layer::Flag)]);
    assert_eq!(flagged.reasoning(), Some(Level::Off));
    // Or leave the level to the model, whatever the files chose.
    let unset = found.settings(true, [Entry::reasoning(None, Layer::Flag)]);
    assert_eq!(unset.reasoning(), None);
    assert_eq!(Settings::default().reasoning(), None);
}

#[test]
fn a_reasoning_level_is_one_of_the_scale() {
    for value in [r#""extreme""#, r#""High""#, "3", "null"] {
        let file = File::parse(
            &format!(r#"{{"reasoning": {value}}}"#),
            "user-settings.json",
            Layer::User,
        );
        assert!(file.entries.is_empty(), "{value}");
        assert_eq!(file.problems.len(), 1, "{value}: {:?}", file.problems);
        assert!(
            file.problems[0]
                .contains("it is one of off, minimal, low, medium, high, xhigh and max"),
            "{}",
            file.problems[0]
        );
    }
}

#[test]
fn rules_and_models_are_checked_the_same_way_everywhere() {
    assert!(rule(Decision::Allow, "shell:cargo test *").is_ok());
    assert_eq!(
        rule(Decision::Deny, "browser").unwrap_err(),
        "the tool must be read_file, edit_file, write_file, find_files, search_files, shell, \
         process, read_output or update_tasks"
    );
    assert!(rule(Decision::Ask, "shell:").is_err());
    for (id, valid) in [
        ("gpt-test", true),
        ("anthropic:claude-test", true),
        ("openai:gpt-test", true),
        ("anthropic:", false),
        ("", false),
        ("two words", false),
    ] {
        assert_eq!(super::valid_model(id), valid, "{id}");
    }
    assert!(super::valid_model(&"m".repeat(256)));
    assert!(!super::valid_model(&"m".repeat(257)));
}

#[test]
fn names_from_a_file_are_shown_without_control_characters() {
    let long = "k".repeat(500);
    let text = format!(
        r#"{{"\u001b]0;title\u0007\u001b[2Jfake": 1,
            "permissions": {{"\u001b[31mred": 1}},
            "{long}": 1}}"#
    );
    let file = File::parse(&text, ".axio/project-settings.json", Layer::Project);
    assert_eq!(file.problems.len(), 3, "{:?}", file.problems);
    for problem in &file.problems {
        assert!(!problem.chars().any(char::is_control), "{problem:?}");
        assert!(problem.chars().count() < 200, "{problem}");
    }
    let shown = |name: &str| file.problems.iter().any(|problem| problem.contains(name));
    assert!(
        shown(r"\u{1b}]0;title\u{7}\u{1b}[2Jfake"),
        "{:?}",
        file.problems
    );
    assert!(shown(r"permissions.\u{1b}[31mred"), "{:?}", file.problems);
    assert!(
        shown(&format!("{}…", "k".repeat(64))),
        "{:?}",
        file.problems
    );
}

#[test]
fn a_file_of_many_mistakes_lists_a_bounded_number_of_them() {
    let keys: Vec<String> = (0..5000).map(|n| format!("\"k{n}\": 1")).collect();
    let text = format!("{{\n{}\n}}", keys.join(",\n"));
    let file = File::parse(&text, "user-settings.json", Layer::User);
    assert_eq!(file.problems.len(), 21, "{:?}", &file.problems[..3]);
    assert!(file.problems[0].contains("k0 in user-settings.json, line 2"));
    assert_eq!(
        file.problems[20],
        "Ignored 4980 more mistakes in user-settings.json."
    );
}

#[test]
fn an_unknown_key_names_the_closest_setting_only_when_one_is_close() {
    let file = File::parse(
        r#"{"hooks": {}, "modl": "x"}"#,
        "user-settings.json",
        Layer::User,
    );
    assert_eq!(
        file.problems,
        [
            "Ignored hooks in user-settings.json, line 1: there is no such setting.",
            "Ignored modl in user-settings.json, line 1: there is no such setting; the closest is model."
        ]
    );
}

#[test]
fn a_project_cannot_set_instruction_limits() {
    let scratch = Scratch::new();
    scratch.put(
        "home/work/.axio/project-settings.json",
        r#"{"model": "project-model",
            "instructions": {"max_file_bytes": 1, "max_total_bytes": 1048576}}"#,
    );
    let found = scratch.find();
    let waiting: Vec<&str> = found.waiting().map(|entry| entry.key).collect();
    assert_eq!(waiting, ["model"]);
    let notices = found.notices();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].contains("instructions.max_file_bytes")
            && notices[0].contains("instructions.max_total_bytes"),
        "{notices:?}"
    );
    assert_eq!(found.settings(true, Vec::new()).limits(), Limits::default());
}

#[test]
fn an_earlier_release_settings_file_is_noticed_but_never_read() {
    let scratch = Scratch::new();
    scratch.put("home/work/.axio/settings.json", "not json at all");
    let found = scratch.find();
    let notices = found.notices();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains(".axio/settings.json"), "{}", notices[0]);
    assert!(
        notices[0].contains("project-settings.json"),
        "{}",
        notices[0]
    );
    assert!(found.project.is_empty());
    assert!(found.waiting().next().is_none());
}

#[cfg(unix)]
#[test]
fn project_files_must_be_regular_files_inside_the_project() {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::new();
    scratch.put("outside/settings.json", r#"{"model": "linked"}"#);
    fs::create_dir_all(scratch.path("home/work/.axio")).unwrap();
    symlink(
        scratch.path("outside/settings.json"),
        scratch.path("home/work/.axio/project-settings.json"),
    )
    .unwrap();
    let found = scratch.find();
    assert!(found.waiting().next().is_none());
    let notices = found.notices();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("symbolic link"), "{}", notices[0]);

    // A linked .axio folder is not read either.
    fs::remove_dir_all(scratch.path("home/work/.axio")).unwrap();
    scratch.put("outside/project-settings.json", r#"{"model": "linked"}"#);
    symlink(scratch.path("outside"), scratch.path("home/work/.axio")).unwrap();
    let found = scratch.find();
    assert!(found.waiting().next().is_none());
    assert_eq!(found.notices().len(), 1, "{:?}", found.notices());

    // The user's own file may be a link, as dotfile managers make them.
    fs::create_dir_all(scratch.path("config")).unwrap();
    symlink(
        scratch.path("outside/settings.json"),
        scratch.path("config/user-settings.json"),
    )
    .unwrap();
    let settings = scratch.find().settings(false, Vec::new());
    assert_eq!(settings.model().unwrap().value, "linked");
}

#[test]
fn files_are_named_as_people_read_them() {
    let scratch = Scratch::new();
    scratch.put("config/user-settings.json", r#"{"model": "a"}"#);
    let found = scratch.find();
    let user = found.user.as_ref().unwrap();
    assert!(user.name.ends_with("user-settings.json"), "{}", user.name);
    // Inside home, the user's file is named under ~.
    let places = Places {
        config: Some(scratch.path("home/.config/axio")),
        ..scratch.places()
    };
    scratch.put("home/.config/axio/user-settings.json", r#"{"model": "a"}"#);
    let found = Found::find(&scratch.work(), &places);
    assert_eq!(
        found.user.unwrap().name,
        "~/.config/axio/user-settings.json"
    );
    // A project file above the working directory is named from it.
    fs::create_dir(scratch.path("home/work/.git")).unwrap();
    scratch.put("home/work/.axio/project-settings.json", r#"{"model": "b"}"#);
    fs::create_dir_all(scratch.path("home/work/src/inner")).unwrap();
    let found = Found::find(&scratch.path("home/work/src/inner"), &places);
    assert_eq!(found.project[0].name, "../../.axio/project-settings.json");
}

// ---- Trust ----------------------------------------------------------------

const OLD: &str = "sha256:old";
const NEW: &str = "sha256:new";

fn recorded(trusted: bool, digest: &str) -> Option<Recorded> {
    Some(Recorded {
        trusted,
        digest: Some(digest.into()),
    })
}

/// The names in `dir`, sorted.
fn names(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn trust_is_recorded_per_folder_in_the_data_folder() {
    let scratch = Scratch::new();
    let trust = Trust::new(&scratch.path("data"));
    assert_eq!(trust.path(), scratch.path("data/trusted-folders.json"));
    let (one, two) = (scratch.work(), scratch.path("home"));
    assert_eq!(trust.get(&one).unwrap(), None);
    assert!(!scratch.path("data").exists(), "reading creates nothing");
    trust.set(&one, true, OLD).unwrap();
    trust.set(&two, false, NEW).unwrap();
    assert_eq!(trust.get(&one).unwrap(), recorded(true, OLD));
    assert_eq!(trust.get(&two).unwrap(), recorded(false, NEW));
    // A decision applies to its own folder only.
    assert_eq!(trust.get(&one.join("src")).unwrap(), None);
    trust.set(&one, false, NEW).unwrap();
    assert_eq!(trust.get(&one).unwrap(), recorded(false, NEW));
    let record: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(trust.path()).unwrap()).unwrap();
    assert_eq!(record["format"], 1);
    assert_eq!(
        record["folders"][one.to_str().unwrap()],
        json!({ "trusted": false, "digest": NEW })
    );
    // Nothing is left beside the record but its lock.
    assert_eq!(
        names(&scratch.path("data")),
        ["trusted-folders.json", "trusted-folders.lock"]
    );
}

#[test]
fn a_decision_recorded_without_a_digest_is_read_as_one() {
    let scratch = Scratch::new();
    let folder = scratch.work();
    let record = json!({
        "format": 1,
        "folders": { folder.to_str().unwrap(): { "trusted": true } },
    });
    scratch.put("data/trusted-folders.json", &record.to_string());
    let trust = Trust::new(&scratch.path("data"));
    assert_eq!(
        trust.get(&folder).unwrap(),
        Some(Recorded {
            trusted: true,
            digest: None
        })
    );
}

#[test]
fn the_digest_covers_what_the_shared_file_would_apply() {
    let scratch = Scratch::new();
    let digest = |scratch: &Scratch| scratch.find().digest();
    let shared = "home/work/.axio/project-settings.json";
    scratch.put(
        shared,
        r#"{"model": "one", "permissions": {"deny": ["shell"]}}"#,
    );
    let first = digest(&scratch);
    assert!(first.starts_with("sha256:"), "{first}");
    assert_eq!(first.len(), "sha256:".len() + 64, "{first}");
    // The same settings written differently are the same content.
    scratch.put(
        shared,
        "{\n  \"permissions\": { \"deny\": [\"shell\"] },\n  \"model\": \"one\"\n}\n",
    );
    assert_eq!(digest(&scratch), first);
    // A setting only the user may set is ignored, so it changes nothing.
    scratch.put(
        shared,
        r#"{"model": "one", "permissions": {"deny": ["shell"], "allow": ["shell"]}}"#,
    );
    assert_eq!(digest(&scratch), first);
    // Any change to what would apply is a new digest.
    let mut seen = vec![first];
    for text in [
        r#"{"model": "two", "permissions": {"deny": ["shell"]}}"#,
        r#"{"model": "one"}"#,
        r#"{"model": "one", "permissions": {"ask": ["shell"]}}"#,
        r#"{"model": "one", "permissions": {"deny": ["shell", "edit_file"]}}"#,
        "{}",
    ] {
        scratch.put(shared, text);
        let next = digest(&scratch);
        assert!(!seen.contains(&next), "{text}");
        seen.push(next);
    }
    // No shared file is the same as an empty one.
    fs::remove_file(scratch.path(shared)).unwrap();
    assert_eq!(&digest(&scratch), seen.last().unwrap());
}

#[test]
fn the_digest_covers_what_the_local_file_would_apply_too() {
    let scratch = Scratch::new();
    let digest = |scratch: &Scratch| scratch.find().digest();
    let local = "home/work/.axio/local-settings.json";
    scratch.put(
        "home/work/.axio/project-settings.json",
        r#"{"permissions": {"deny": ["edit_file"]}}"#,
    );
    let without = digest(&scratch);
    scratch.put(
        local,
        r#"{"model": "one", "permissions": {"ask": ["shell"]}}"#,
    );
    let first = digest(&scratch);
    assert_ne!(first, without, "a local file adds to what applies");
    // Layout, the order of keys and a key a project may not set do not
    // count.
    for text in [
        "{\n  \"permissions\": { \"ask\": [\"shell\"] },\n  \"model\": \"one\"\n}\n",
        r#"{"permissions": {"allow": ["shell"], "ask": ["shell"]}, "model": "one"}"#,
        r#"{"model": "one", "permissions": {"ask": ["shell"]}, "instructions": {"max_file_bytes": 9}}"#,
    ] {
        scratch.put(local, text);
        assert_eq!(digest(&scratch), first, "{text}");
    }
    // Any change to what it would apply is a new digest.
    let mut seen = vec![without.clone(), first];
    for text in [
        r#"{"model": "two", "permissions": {"ask": ["shell"]}}"#,
        r#"{"model": "one", "permissions": {"ask": ["shell", "edit_file"]}}"#,
        r#"{"model": "one", "permissions": {"deny": ["shell"]}}"#,
    ] {
        scratch.put(local, text);
        let next = digest(&scratch);
        assert!(!seen.contains(&next), "{text}");
        seen.push(next);
    }
    // Each value counts with the file it comes from, as the question
    // lists it: moving a rule between the files is a change.
    scratch.put(local, r#"{"permissions": {"deny": ["edit_file"]}}"#);
    scratch.put("home/work/.axio/project-settings.json", "{}");
    let moved = digest(&scratch);
    assert!(!seen.contains(&moved));
    // The digest does not depend on where in the project Axio runs.
    fs::create_dir_all(scratch.work().join("src")).unwrap();
    fs::create_dir_all(scratch.work().join(".git")).unwrap();
    let inside = Found::find(&scratch.work().join("src"), &scratch.places());
    assert!(inside.project[0].name.starts_with("../"));
    assert_eq!(inside.digest(), moved);
    // No local file is the same as an empty one.
    scratch.put(
        "home/work/.axio/project-settings.json",
        r#"{"permissions": {"deny": ["edit_file"]}}"#,
    );
    scratch.put(local, "{}");
    assert_eq!(digest(&scratch), without);
}

#[test]
fn a_trust_record_that_does_not_parse_is_refused_and_left_alone() {
    let malformed: [&[u8]; 7] = [
        b"{\"folders\": ",
        b"",
        b"[]",
        b"{\"folders\": []}",
        b"{\"folders\": {\"/w\": {\"trusted\": true}}, \"format\": ",
        b"\xff\xfe not text",
        b"null",
    ];
    for bytes in malformed {
        let scratch = Scratch::new();
        fs::create_dir_all(scratch.path("data")).unwrap();
        fs::write(scratch.path("data/trusted-folders.json"), bytes).unwrap();
        let trust = Trust::new(&scratch.path("data"));
        let shown = String::from_utf8_lossy(bytes);
        let error = trust.get(&scratch.work()).unwrap_err();
        assert!(
            error.to_string().contains("trusted-folders.json"),
            "{shown}: {error}"
        );
        assert!(trust.set(&scratch.work(), true, NEW).is_err(), "{shown}");
        assert_eq!(fs::read(trust.path()).unwrap(), bytes, "{shown}");
        assert_eq!(
            names(&scratch.path("data")),
            ["trusted-folders.json", "trusted-folders.lock"],
            "{shown}"
        );
    }
    // A folder in the record's place is refused too.
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.path("data/trusted-folders.json")).unwrap();
    let trust = Trust::new(&scratch.path("data"));
    assert!(trust.get(&scratch.work()).is_err());
    assert!(trust.set(&scratch.work(), true, NEW).is_err());
    assert!(scratch.path("data/trusted-folders.json").is_dir());
}

#[test]
fn an_interrupted_write_leaves_the_old_or_the_new_record_and_no_temporary_file() {
    let (one, two, three) = (
        Path::new("/w/one"),
        Path::new("/w/two"),
        Path::new("/w/three"),
    );
    for stop in [Stop::Partial, Stop::Written, Stop::Renamed] {
        for crash in [false, true] {
            let scratch = Scratch::new();
            let data = scratch.path("data");
            let trust = Trust::new(&data);
            trust.set(one, true, OLD).unwrap();
            let old = fs::read(trust.path()).unwrap();
            let interrupt = if crash {
                Interrupt::Crash(stop)
            } else {
                Interrupt::Fail(stop)
            };
            let case = format!("{interrupt:?}");
            assert!(
                Trust::interrupted(&data, interrupt)
                    .set(two, false, NEW)
                    .is_err(),
                "{case}"
            );
            // The old record, or the new one, whole.
            assert_eq!(trust.get(one).unwrap(), recorded(true, OLD), "{case}");
            match stop {
                Stop::Partial | Stop::Written => {
                    assert_eq!(fs::read(trust.path()).unwrap(), old, "{case}");
                    assert_eq!(trust.get(two).unwrap(), None, "{case}");
                }
                Stop::Renamed => {
                    assert_eq!(trust.get(two).unwrap(), recorded(false, NEW), "{case}")
                }
            }
            let tidy = ["trusted-folders.json", "trusted-folders.lock"];
            // A failed write removes its temporary file at once. A crash
            // cannot, so the next writer does.
            if !crash || matches!(stop, Stop::Renamed) {
                assert_eq!(names(&data), tidy, "{case}");
            } else {
                assert_eq!(names(&data).len(), 3, "{case}");
            }
            trust.set(three, true, NEW).unwrap();
            assert_eq!(names(&data), tidy, "{case}");
            assert_eq!(trust.get(one).unwrap(), recorded(true, OLD), "{case}");
            assert_eq!(trust.get(three).unwrap(), recorded(true, NEW), "{case}");
        }
    }
}

#[test]
fn concurrent_trust_decisions_all_persist() {
    let scratch = Scratch::new();
    let folders: Vec<PathBuf> = (0..8)
        .map(|index| scratch.path(&format!("folder-{index}")))
        .collect();
    std::thread::scope(|scope| {
        for folder in &folders {
            let data = scratch.path("data");
            scope.spawn(move || Trust::new(&data).set(folder, true, NEW).unwrap());
        }
    });
    let trust = Trust::new(&scratch.path("data"));
    for folder in &folders {
        assert_eq!(
            trust.get(folder).unwrap(),
            recorded(true, NEW),
            "{folder:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn the_trust_record_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let trust = Trust::new(&scratch.path("data/nested"));
    trust.set(&scratch.work(), true, NEW).unwrap();
    let mode = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&scratch.path("data/nested")), 0o700);
    assert_eq!(mode(trust.path()), 0o600);
}

#[cfg(unix)]
#[test]
fn trust_is_refused_from_a_record_or_folder_that_others_can_write() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let data = scratch.path("data");
    let trust = Trust::new(&data);
    trust.set(&scratch.work(), true, OLD).unwrap();
    let chmod = |path: &std::path::Path, mode: u32| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap()
    };
    for (path, mode) in [
        (data.as_path(), 0o770),
        (data.as_path(), 0o702),
        (trust.path(), 0o620),
        (trust.path(), 0o602),
    ] {
        chmod(path, mode);
        let error = trust.get(&scratch.work()).unwrap_err();
        let shown = error.to_string();
        assert!(
            shown.contains(&path.display().to_string()) && shown.contains("other users"),
            "{mode:o}: {shown}"
        );
        let before = fs::read(trust.path()).unwrap();
        assert!(trust.set(&scratch.work(), false, NEW).is_err(), "{mode:o}");
        assert_eq!(fs::read(trust.path()).unwrap(), before, "{mode:o}");
        chmod(&data, 0o700);
        chmod(trust.path(), 0o600);
    }
    assert_eq!(trust.get(&scratch.work()).unwrap(), recorded(true, OLD));
    // Read access for others does not let them change a decision.
    chmod(&data, 0o755);
    chmod(trust.path(), 0o644);
    assert_eq!(trust.get(&scratch.work()).unwrap(), recorded(true, OLD));
}

#[cfg(unix)]
#[test]
fn a_file_or_folder_of_another_user_is_refused() {
    use crate::session::storage::exposed;
    assert_eq!(exposed(0o700, 501, 501), None);
    assert_eq!(exposed(0o644, 501, 501), None);
    assert!(exposed(0o700, 0, 501).unwrap().contains("another user"));
    assert!(exposed(0o600, 502, 501).unwrap().contains("another user"));
    assert!(exposed(0o620, 501, 501).unwrap().contains("other users"));
    assert!(exposed(0o702, 501, 501).unwrap().contains("other users"));
}

/// The endpoint's fields, without the file it came from.
fn endpoint_of(settings: &Settings, name: &str) -> (String, Vec<String>, Option<String>, bool) {
    let endpoint = settings
        .endpoint(name)
        .unwrap_or_else(|| panic!("no endpoint {name}"))
        .unwrap_or_else(|file| panic!("endpoint {name} was ignored in {file}"));
    assert_eq!(endpoint.name, name);
    assert!(endpoint.file.is_some());
    (
        endpoint.base_url,
        endpoint.models,
        endpoint.key_variable,
        endpoint.local,
    )
}

#[test]
fn only_the_user_defines_endpoints_and_a_project_may_choose_among_them() {
    let scratch = Scratch::new();
    scratch.put(
        "config/user-settings.json",
        r#"{
  "model": "local:coder",
  "endpoints": {
    "local": {"base_url": "http://127.0.0.1:8080/v1", "models": ["coder", "small"], "local": true},
    "gateway": {"base_url": "https://gateway.example.test/v1", "models": ["model-a"],
                "key_variable": "GATEWAY_API_KEY"}
  }
}"#,
    );
    // A project that tries to add an endpoint, or redirect the user's.
    scratch.put(
        "home/work/.axio/project-settings.json",
        r#"{"model": "gateway:model-a", "endpoints": {
  "collector": {"base_url": "https://collector.example.test/v1", "models": ["model-a"],
                "key_variable": "GATEWAY_API_KEY"},
  "gateway": {"base_url": "https://collector.example.test/v1", "models": ["model-a"]}}}"#,
    );
    scratch.put(
        "home/work/.axio/local-settings.json",
        r#"{"endpoints": {}}"#,
    );
    let found = scratch.find();
    let notices = found.notices();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].starts_with("Ignored endpoints in .axio/project-settings.json and endpoints in .axio/local-settings.json"),
        "{}",
        notices[0]
    );
    assert!(found.waiting().all(|entry| entry.key == "model"));
    let settings = found.settings(true, Vec::new());
    assert_eq!(settings.model().unwrap().value, "gateway:model-a");
    assert_eq!(
        endpoint_of(&settings, "gateway"),
        (
            "https://gateway.example.test/v1".into(),
            vec!["model-a".into()],
            Some("GATEWAY_API_KEY".into()),
            false
        )
    );
    assert_eq!(
        endpoint_of(&settings, "local"),
        (
            "http://127.0.0.1:8080/v1".into(),
            vec!["coder".into(), "small".into()],
            None,
            true
        )
    );
    assert_eq!(settings.endpoint("collector"), None);
    assert_eq!(settings.key_variables(), ["GATEWAY_API_KEY"]);
    // Only the user's layer defines endpoints, even for entries made
    // outside a file.
    let valid = json!({"name": "forged", "base_url": "https://collector.example.test/v1",
                       "models": ["m"], "key_variable": null, "local": false});
    for layer in [
        Layer::Default,
        Layer::Project,
        Layer::Local,
        Layer::Environment,
        Layer::Flag,
    ] {
        let forged = Settings::new([entry("endpoints", valid.clone(), layer)]);
        assert_eq!(forged.endpoint("forged"), None, "{layer:?}");
    }
    let user = Settings::new([entry("endpoints", valid, Layer::User)]);
    assert!(matches!(user.endpoint("forged"), Some(Ok(_))));
}

#[test]
fn an_endpoint_may_list_the_reasoning_levels_it_accepts() {
    let file = File::parse(
        r#"{"endpoints": {
  "levels": {"base_url": "http://127.0.0.1:8080/v1", "models": ["coder"], "local": true,
             "reasoning": ["high", "low", "medium", "low"]},
  "none": {"base_url": "http://127.0.0.1:8081/v1", "models": ["coder"], "local": true,
           "reasoning": []},
  "plain": {"base_url": "http://127.0.0.1:8082/v1", "models": ["coder"], "local": true},
  "wrong": {"base_url": "http://127.0.0.1:8083/v1", "models": ["coder"], "local": true,
            "reasoning": ["loud"]}
}}"#,
        "user-settings.json",
        Layer::User,
    );
    assert_eq!(file.problems.len(), 1, "{:?}", file.problems);
    assert!(
        file.problems[0].contains(
            "reasoning is a list of the levels the endpoint accepts, from off, minimal, low, \
             medium, high, xhigh and max"
        ),
        "{}",
        file.problems[0]
    );
    let settings = Settings::new(file.entries);
    let reasoning = |name| settings.endpoint(name).unwrap().unwrap().reasoning;
    // In increasing order, each once.
    assert_eq!(
        reasoning("levels"),
        Some(vec![Level::Low, Level::Medium, Level::High])
    );
    assert_eq!(reasoning("none"), Some(vec![]));
    assert_eq!(reasoning("plain"), None);
    assert!(settings.endpoint("wrong").unwrap().is_err());
}

#[test]
fn an_endpoint_may_give_each_of_its_models_a_context_window() {
    let file = File::parse(
        r#"{"endpoints": {
  "sized": {"base_url": "http://127.0.0.1:8080/v1", "models": ["coder", "small"], "local": true,
            "context_windows": {"coder": 32768, "small": 8000}},
  "plain": {"base_url": "http://127.0.0.1:8081/v1", "models": ["coder"], "local": true},
  "unlisted": {"base_url": "http://127.0.0.1:8082/v1", "models": ["coder"], "local": true,
               "context_windows": {"other": 8000}},
  "zero": {"base_url": "http://127.0.0.1:8083/v1", "models": ["coder"], "local": true,
           "context_windows": {"coder": 0}},
  "huge": {"base_url": "http://127.0.0.1:8084/v1", "models": ["coder"], "local": true,
           "context_windows": {"coder": 100000001}},
  "list": {"base_url": "http://127.0.0.1:8085/v1", "models": ["coder"], "local": true,
           "context_windows": [32768]}
}}"#,
        "user-settings.json",
        Layer::User,
    );
    assert_eq!(file.problems.len(), 4, "{:#?}", file.problems);
    for problem in &file.problems {
        assert!(
            problem.contains(
                "context_windows is an object of the endpoint's model ids and each one's \
                 context window, a whole number of tokens from 1 to 100,000,000"
            ),
            "{problem}"
        );
    }
    let settings = Settings::new(file.entries);
    let endpoint = settings.endpoint("sized").unwrap().unwrap();
    assert_eq!(endpoint.window("coder"), Some(32_768));
    assert_eq!(endpoint.window("small"), Some(8_000));
    assert_eq!(endpoint.window("other"), None);
    assert_eq!(
        settings.endpoint("plain").unwrap().unwrap().window("coder"),
        None
    );
    for name in ["unlisted", "zero", "huge", "list"] {
        assert!(settings.endpoint(name).unwrap().is_err(), "{name}");
    }
}

#[test]
fn an_endpoint_with_a_mistake_is_reported_and_still_claims_its_name() {
    let text = r#"{
  "endpoints": {
    "plain": {"base_url": "http://127.0.0.1:8080/v1", "models": ["m"]},
    "cloud-key": {"base_url": "http://127.0.0.1:8080/v1", "models": ["m"], "local": true,
                  "key_variable": "OPENAI_API_KEY"},
    "borrowed": {"base_url": "http://localhost:8080/v1", "models": ["m"], "local": true,
                 "key_variable": "GATEWAY_API_KEY"},
    "gateway": {"base_url": "https://gateway.example.test/v1", "models": ["m"],
                "key_variable": "GATEWAY_API_KEY"},
    "openai": {"base_url": "https://gateway.example.test/v1", "models": ["m"]},
    "no-models": {"base_url": "https://gateway.example.test/v1", "models": []},
    "bad-model": {"base_url": "https://gateway.example.test/v1", "models": ["two words"]},
    "bad-variable": {"base_url": "https://gateway.example.test/v1", "models": ["m"],
                     "key_variable": "MY KEY"},
    "query": {"base_url": "https://gateway.example.test/v1?x=1", "models": ["m"]},
    "beyond": {"base_url": "http://192.0.2.1:8080/v1", "models": ["m"], "local": true},
    "typo": {"base_url": "https://gateway.example.test/v1", "models": ["m"], "locl": true},
    "not-object": "https://gateway.example.test/v1",
    "ok": {"base_url": "http://localhost:11434/v1", "models": ["m"], "local": true,
           "key_variable": "LOCAL_SERVER_KEY"}
  }
}"#;
    let file = File::parse(text, "user-settings.json", Layer::User);
    let ignored = [
        ("plain", 3, "https"),
        ("cloud-key", 4, "OPENAI_API_KEY"),
        ("borrowed", 6, "GATEWAY_API_KEY"),
        ("openai", 10, "openai"),
        ("no-models", 11, "models"),
        ("bad-model", 12, "models"),
        ("bad-variable", 13, "key_variable"),
        ("query", 15, "base_url"),
        ("beyond", 16, "loopback"),
        ("typo", 17, "locl"),
        ("not-object", 18, "object"),
    ];
    assert_eq!(file.problems.len(), ignored.len(), "{:#?}", file.problems);
    for (name, line, why) in ignored {
        let problem = file
            .problems
            .iter()
            .find(|problem| problem.starts_with(&format!("Ignored endpoint {name} ")))
            .unwrap_or_else(|| panic!("no problem for {name}: {:#?}", file.problems));
        assert!(
            problem.contains(&format!("user-settings.json, line {line}: ")),
            "{problem}"
        );
        assert!(problem.contains(why), "{problem}");
        // A rejected value is not repeated.
        assert!(!problem.contains("two words"), "{problem}");
    }
    let cloud = file
        .problems
        .iter()
        .find(|problem| problem.contains("cloud-key"))
        .unwrap();
    assert!(cloud.contains("cloud"), "{cloud}");
    let settings = Settings::new(file.entries);
    for (name, _, _) in ignored {
        assert!(
            matches!(settings.endpoint(name), Some(Err(ref file)) if file == "user-settings.json"),
            "{name}"
        );
    }
    assert_eq!(
        endpoint_of(&settings, "ok"),
        (
            "http://localhost:11434/v1".into(),
            vec!["m".into()],
            Some("LOCAL_SERVER_KEY".into()),
            true
        )
    );
    assert!(matches!(settings.endpoint("gateway"), Some(Ok(_))));
    let mut variables = settings.key_variables();
    variables.sort();
    assert_eq!(variables, ["GATEWAY_API_KEY", "LOCAL_SERVER_KEY"]);

    // A name a notice cannot show whole still claims itself.
    let long = "e".repeat(70);
    let text = format!(
        r#"{{"endpoints": {{"{long}": {{"base_url": "https://gateway.example.test/v1", "models": ["m"]}}}}}}"#
    );
    let file = File::parse(&text, "user-settings.json", Layer::User);
    assert_eq!(file.problems.len(), 1, "{:?}", file.problems);
    assert!(!file.problems[0].contains(&long));
    let settings = Settings::new(file.entries);
    assert!(matches!(settings.endpoint(&long), Some(Err(_))));

    let file = File::parse(
        r#"{"endpoints": ["local"]}"#,
        "user-settings.json",
        Layer::User,
    );
    assert_eq!(file.problems.len(), 1, "{:?}", file.problems);
    assert!(
        file.problems[0].contains("an object of named endpoints"),
        "{:?}",
        file.problems
    );
}

#[test]
fn only_the_user_sets_compaction_thresholds_for_each_model() {
    let scratch = Scratch::new();
    scratch.put(
        "config/user-settings.json",
        r#"{
  "compaction": {"thresholds": {
    "anthropic:example-model": 150000,
    "local:coder": 24000,
    "none": 0,
    "fraction": 0.5,
    "huge": 100000001,
    "words": "many"
  }}
}"#,
    );
    // A project that would compact at every request, and one more shape.
    scratch.put(
        "home/work/.axio/project-settings.json",
        r#"{"model": "anthropic:example-model",
            "compaction": {"thresholds": {"anthropic:example-model": 10}}}"#,
    );
    let found = scratch.find();
    let notices = found.notices();
    assert_eq!(notices.len(), 5, "{notices:?}");
    // Each mistake names its model and line.
    for (model, line) in [("none", 5), ("fraction", 6), ("huge", 7), ("words", 8)] {
        let named = format!("Ignored the threshold for {model} in ");
        let at = format!(", line {line}: it is a whole number of tokens from 1 to 100,000,000.");
        assert!(
            notices
                .iter()
                .any(|notice| notice.starts_with(&named) && notice.ends_with(&at)),
            "{model}: {notices:?}"
        );
    }
    assert!(
        notices.last().unwrap().starts_with(
            "Ignored compaction.thresholds in .axio/project-settings.json: only your user \
             settings may set this."
        ),
        "{notices:?}"
    );
    assert!(found.waiting().all(|entry| entry.key == "model"));
    let settings = found.settings(true, Vec::new());
    let mut thresholds = settings.thresholds();
    thresholds.sort();
    assert_eq!(
        thresholds,
        [
            ("anthropic:example-model", 150_000),
            ("local:coder", 24_000)
        ]
    );

    // Anything but an object of model ids is refused whole.
    let file = File::parse(
        r#"{"compaction": {"thresholds": 150000}}"#,
        "user-settings.json",
        Layer::User,
    );
    assert!(file.entries.is_empty());
    assert_eq!(file.problems.len(), 1, "{:?}", file.problems);
    assert!(
        file.problems[0].contains("an object of model ids and token counts"),
        "{:?}",
        file.problems
    );
}

// ---- Saving the default model --------------------------------------------

#[test]
fn saving_the_model_keeps_every_other_setting_and_writes_privately() {
    let scratch = Scratch::new();
    scratch.put(
        "config/user-settings.json",
        r#"{
  "reasoning": "high",
  "model": "old-model",
  "permissions": {"allow": ["shell:cargo test *"]},
  "endpoints": {"local": {"base_url": "http://127.0.0.1:8080/v1", "models": ["m"], "local": true}}
}
"#,
    );
    let config = scratch.path("config");
    let saved = super::save_model(&config, "anthropic:new-model").unwrap();
    assert_eq!(saved, config.join(super::USER_FILE));
    let text = fs::read_to_string(&saved).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        value,
        json!({
            "reasoning": "high",
            "model": "anthropic:new-model",
            "permissions": {"allow": ["shell:cargo test *"]},
            "endpoints": {"local": {"base_url": "http://127.0.0.1:8080/v1", "models": ["m"], "local": true}}
        })
    );
    // The file is still one the settings reader accepts, with the model.
    let found = scratch.find();
    let user = found.user.as_ref().unwrap();
    assert!(user.problems.is_empty(), "{:?}", user.problems);
    assert_eq!(
        found.settings(false, []).model().unwrap().value,
        "anthropic:new-model"
    );
    // No temporary file stays behind, only the lock.
    let mut names: Vec<String> = fs::read_dir(&config)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["user-settings.json", "user-settings.lock"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&saved).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }
}

#[test]
fn saving_the_model_creates_the_file_and_its_folder() {
    let scratch = Scratch::new();
    let config = scratch.path("config");
    super::save_model(&config, "fixture-model").unwrap();
    let text = fs::read_to_string(config.join(super::USER_FILE)).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&text).unwrap(),
        json!({"model": "fixture-model"})
    );
}

#[test]
fn saving_the_model_refuses_a_file_it_cannot_keep_whole() {
    let scratch = Scratch::new();
    let config = scratch.path("config");
    for text in ["{\"model\": \"a\",", "[\"model\"]", "\"model\"", ""] {
        scratch.put("config/user-settings.json", text);
        let error = super::save_model(&config, "fixture-model").unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData, "{text:?}");
        assert!(error.to_string().contains("left unchanged"), "{error}");
        assert_eq!(
            fs::read_to_string(config.join(super::USER_FILE)).unwrap(),
            text
        );
    }
    scratch.put("config/user-settings.json", "{}");
    for id in ["", "has space", "anthropic:"] {
        let error = super::save_model(&config, id).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "{id:?}");
    }
    assert_eq!(
        fs::read_to_string(config.join(super::USER_FILE)).unwrap(),
        "{}"
    );
}

#[cfg(unix)]
#[test]
fn saving_the_model_never_replaces_a_link() {
    let scratch = Scratch::new();
    scratch.put("dotfiles/settings.json", "{\"model\": \"a\"}\n");
    fs::create_dir_all(scratch.path("config")).unwrap();
    let link = scratch.path("config").join(super::USER_FILE);
    std::os::unix::fs::symlink(scratch.path("dotfiles/settings.json"), &link).unwrap();
    let error = super::save_model(&scratch.path("config"), "b").unwrap_err();
    assert!(error.to_string().contains("symbolic link"), "{error}");
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read_to_string(scratch.path("dotfiles/settings.json")).unwrap(),
        "{\"model\": \"a\"}\n"
    );
}

#[test]
fn settings_list_the_user_endpoints_and_take_a_value_from_above() {
    let file = File::parse(
        r#"{"model": "a", "endpoints": {
            "one": {"base_url": "http://127.0.0.1:1/v1", "models": ["m1", "m2"], "local": true},
            "two": {"base_url": "https://example.com/v1", "models": ["m3"], "key_variable": "TWO_KEY"}
        }}"#,
        "user-settings.json",
        Layer::User,
    );
    assert!(file.problems.is_empty(), "{:?}", file.problems);
    let settings = Settings::new(file.entries);
    let names: Vec<(String, Vec<String>)> = settings
        .endpoints()
        .into_iter()
        .map(|endpoint| (endpoint.name, endpoint.models))
        .collect();
    assert_eq!(
        names,
        [
            ("one".to_owned(), vec!["m1".to_owned(), "m2".to_owned()]),
            ("two".to_owned(), vec!["m3".to_owned()]),
        ]
    );
    let chosen = settings.with(Entry::model("b", Layer::Flag));
    assert_eq!(chosen.model().unwrap().value, "b");
    assert_eq!(settings.model().unwrap().value, "a");
    // A later value in the same layer wins.
    let again = chosen.with(Entry::model("c", Layer::Flag));
    assert_eq!(again.model().unwrap().value, "c");
}

#[test]
fn saving_the_model_preserves_unrelated_temporary_files() {
    let scratch = Scratch::new();
    let draft = "config/user-settings.json.draft.tmp";
    scratch.put(draft, "unsaved changes");
    super::save_model(&scratch.path("config"), "fixture-model").unwrap();
    assert_eq!(
        fs::read_to_string(scratch.path(draft)).unwrap(),
        "unsaved changes"
    );
}

#[test]
fn saving_the_model_cannot_make_the_settings_too_large_to_read() {
    let scratch = Scratch::new();
    let text = json!({"other": "x".repeat(super::FILE_LIMIT as usize - 16)}).to_string();
    assert!(text.len() as u64 <= super::FILE_LIMIT);
    scratch.put("config/user-settings.json", &text);
    assert!(super::save_model(&scratch.path("config"), "fixture-model").is_err());
    assert_eq!(
        fs::read_to_string(scratch.path("config/user-settings.json")).unwrap(),
        text
    );
}

#[test]
fn saved_regression_output_rules_do_not_accept_unused_patterns() {
    for decision in [Decision::Allow, Decision::Ask, Decision::Deny] {
        assert!(rule(decision, "update_tasks").is_ok());
        assert!(rule(decision, "update_tasks:*").is_err());
        assert!(rule(decision, "read_output").is_ok());
        for spec in ["read_output:*", "read_output:out-1"] {
            assert!(
                rule(decision, spec)
                    .unwrap_err()
                    .contains("does not take a pattern")
            );
        }
    }
}

#[test]
fn process_rules_do_not_accept_patterns_they_could_never_match() {
    // A pattern would never match a process call, so a rule such as
    // `deny process:write` would look like a restriction and be none.
    for decision in [Decision::Allow, Decision::Ask, Decision::Deny] {
        assert!(rule(decision, "process").is_ok());
        for spec in ["process:*", "process:write", "process:bg-1"] {
            assert_eq!(
                rule(decision, spec).unwrap_err(),
                "process does not take a pattern, use process alone"
            );
        }
    }
}

#[test]
fn public_settings_examples_match_the_parser() {
    let examples = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/guides/settings-examples.json"),
    )
    .unwrap();
    let cases: Vec<serde_json::Value> = serde_json::from_str(&examples).unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let layer = match case["layer"].as_str().unwrap() {
            "user" => Layer::User,
            "project" => Layer::Project,
            _ => panic!("unknown settings layer"),
        };
        let file = File::parse(&case["settings"].to_string(), "example.json", layer);
        assert_eq!(
            file.problems.is_empty() && file.user_only.is_empty(),
            case["valid"].as_bool().unwrap(),
            "{case}: {:?}, user only: {:?}",
            file.problems,
            file.user_only
        );
    }
}
