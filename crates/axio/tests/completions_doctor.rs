use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

#[allow(dead_code)]
#[path = "../src/cli.rs"]
mod cli;

fn contains_word(script: &str, word: &str) -> bool {
    script
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
        .any(|part| part == word)
}

#[test]
fn every_shells_completion_names_every_subcommand_from_the_table() {
    for shell in cli::Shell::ALL {
        let script = cli::completion(shell).unwrap();
        for command in cli::COMMANDS {
            if command.name == "agent" {
                assert!(
                    !contains_word(&script, "agent"),
                    "{shell:?} offers the hidden agent command"
                );
                continue;
            }
            if command.name == "gui" && !cfg!(feature = "gui") {
                assert!(
                    !contains_word(&script, "gui"),
                    "{shell:?} offers gui in a build without that feature"
                );
                continue;
            }
            assert!(
                contains_word(&script, command.name),
                "{shell:?} completion does not name {}",
                command.name
            );
        }
    }
}

struct Home {
    root: PathBuf,
}

impl Home {
    fn new(name: &str) -> Home {
        let root = std::env::temp_dir().join(format!(
            "axio-completions-doctor-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::create_dir_all(root.join("work")).unwrap();
        Home { root }
    }

    fn agent(&self) -> PathBuf {
        self.root.join("home/.axio/agent")
    }

    fn doctor(&self, args: &[&str]) -> Output {
        self.run(&["doctor"], args, &[])
    }

    fn run(&self, command_args: &[&str], args: &[&str], extra: &[(&str, &str)]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_axio"));
        command
            .args(command_args)
            .args(args)
            .current_dir(self.root.join("work"))
            .env_clear()
            .env("HOME", self.root.join("home"))
            .env("USERPROFILE", self.root.join("home"))
            .env("TERM", "xterm-256color")
            .env("NO_COLOR", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (name, value) in extra {
            command.env(name, value);
        }
        if let Some(path) = std::env::var_os("PATH") {
            command.env("PATH", path);
        }
        for name in ["SystemRoot", "WINDIR"] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        finish(&mut command)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn check_path<'a>(json: &'a Value, name: &str) -> &'a Path {
    json["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["name"] == name)
        .and_then(|check| check["path"].as_str())
        .map(Path::new)
        .unwrap_or_else(|| panic!("no {name} check with a path: {json:#}"))
}

#[test]
fn doctor_json_reports_a_broken_settings_file_and_its_path() {
    let home = Home::new("broken-settings");
    std::fs::create_dir_all(home.agent()).unwrap();
    let settings = home.agent().join("settings.json");
    std::fs::write(&settings, "{").unwrap();

    let run = home.doctor(&["--json"]);
    assert!(!run.status.success(), "doctor ignored broken settings");
    assert!(
        run.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let json: Value = serde_json::from_slice(&run.stdout).unwrap();
    let settings_check = json["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["name"] == "settings")
        .unwrap();
    assert_eq!(settings_check["status"], "fail", "{json:#}");
    assert_eq!(check_path(&json, "settings"), settings);
}

#[test]
fn doctor_never_prints_a_key_from_auth_json() {
    let home = Home::new("secret");
    std::fs::create_dir_all(home.agent()).unwrap();
    let secret = "axio-test-key-that-must-never-be-printed";
    std::fs::write(
        home.agent().join("auth.json"),
        format!(r#"{{"anthropic":{{"apiKey":"{secret}"}}}}"#),
    )
    .unwrap();

    for args in [&["--json"][..], &[][..]] {
        let run = home.doctor(args);
        let all = [run.stdout.as_slice(), run.stderr.as_slice()].concat();
        let all = String::from_utf8_lossy(&all);
        assert!(!all.contains(secret), "doctor printed the key: {all}");
        assert!(
            all.contains("anthropic"),
            "doctor omitted the provider: {all}"
        );
    }
}

fn text(output: &Output) -> String {
    let mut all = output.stdout.clone();
    all.extend_from_slice(&output.stderr);
    String::from_utf8_lossy(&all).into_owned()
}

/// Waits for `command` and kills it if it is still running after a few
/// seconds, so a command that reads stdin cannot hang the suite.
fn finish(command: &mut Command) -> Output {
    let mut child = command.spawn().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let out = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let err = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        buf
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > Duration::from_secs(5) {
            let _ = child.kill();
            let _ = child.wait();
            drop(out.join());
            drop(err.join());
            panic!("command did not exit within 5s");
        }
        std::thread::park_timeout(Duration::from_millis(20));
    };
    Output {
        status,
        stdout: out.join().unwrap(),
        stderr: err.join().unwrap(),
    }
}

#[test]
fn hooks_in_settings_are_not_an_unknown_key() {
    let home = Home::new("hooks");
    std::fs::create_dir_all(home.agent()).unwrap();
    std::fs::write(
        home.agent().join("settings.json"),
        r#"{"hooks":{},"notARealSetting":true}"#,
    )
    .unwrap();
    let run = home.doctor(&["--json"]);
    let json: Value = serde_json::from_slice(&run.stdout).unwrap();
    let settings = json["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["name"] == "settings")
        .unwrap();
    let message = settings["message"].as_str().unwrap();
    assert!(message.contains("notARealSetting"), "{message}");
    assert!(!message.contains("hooks"), "{message}");
}

#[test]
fn doctor_checks_the_plugin_server_that_would_start_and_skips_an_untrusted_project() {
    let home = Home::new("mcp");
    let plugin = home.agent().join("plugins/demo");
    std::fs::create_dir_all(plugin.join("bin")).unwrap();
    std::fs::write(plugin.join("bin/server"), b"#!/bin/sh\n").unwrap();
    std::fs::write(
        plugin.join(".mcp.json"),
        r#"{"mcpServers":{"local":{"command":"${CLAUDE_PLUGIN_ROOT}/bin/server"}}}"#,
    )
    .unwrap();
    let work = home.root.join("work");
    std::fs::create_dir_all(work.join(".git")).unwrap();
    std::fs::write(
        work.join(".mcp.json"),
        r#"{"mcpServers":{"untrusted-project":{"command":"missing-command-xyz"}}}"#,
    )
    .unwrap();

    let run = home.doctor(&["--json"]);
    let all = text(&run);
    assert!(
        !all.contains("untrusted-project"),
        "checked a server the untrusted project would not start:\n{all}"
    );
    let json: Value = serde_json::from_slice(&run.stdout).expect(&all);
    let local = json["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["name"] == "mcp.local")
        .unwrap_or_else(|| panic!("no mcp.local check:\n{all}"));
    assert_eq!(local["status"], "ok", "{local}");
    assert!(run.status.success(), "{all}");
}

#[test]
fn doctor_online_is_rejected_until_it_exists() {
    let home = Home::new("online");
    let run = home.doctor(&["--online"]);
    let all = text(&run);
    assert!(!run.status.success(), "{all}");
    assert!(all.contains("not yet"), "{all}");
}

#[test]
fn doctor_skips_the_terminal_probe_when_ssh_tty_is_set() {
    let home = Home::new("ssh");
    let run = home.run(&["doctor"], &["--json"], &[("SSH_TTY", "/dev/pts/1")]);
    let json: Value = serde_json::from_slice(&run.stdout).unwrap_or_else(|_| {
        panic!("{}", text(&run));
    });
    let terminal = json["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["name"] == "terminal")
        .unwrap();
    let message = terminal["message"].as_str().unwrap();
    assert!(
        message.contains("SSH_TTY"),
        "probe was not skipped: {message}"
    );
}

#[test]
fn completions_offer_global_flags_after_a_valued_flag() {
    let script = cli::completion(cli::Shell::Bash).unwrap();
    let reply = bash_completions(&script, &["axio", "-m", "x", "--ef"]);
    if let Some(reply) = reply {
        assert!(
            reply.split_whitespace().any(|word| word == "--effort"),
            "axio -m x --ef did not complete --effort: {reply}"
        );
    }
    let reply = bash_completions(&script, &["axio", "-p", "--mo"]);
    if let Some(reply) = reply {
        assert!(
            reply.split_whitespace().any(|word| word == "--model"),
            "axio -p --mo did not complete --model: {reply}"
        );
    }
    let zsh = cli::completion(cli::Shell::Zsh).unwrap();
    assert!(
        !zsh.contains("words[2]"),
        "zsh still treats the second word as the subcommand"
    );
    let powershell = cli::completion(cli::Shell::Powershell).unwrap();
    assert!(
        powershell.contains("IsNullOrEmpty($wordToComplete)"),
        "powershell drops an empty word being completed"
    );
    assert!(
        !powershell.contains("$words[1]"),
        "powershell still treats the first argument as the subcommand"
    );
}

#[test]
fn completion_scripts_are_valid_shell_syntax() {
    for (shell, script) in [
        ("bash", cli::completion(cli::Shell::Bash).unwrap()),
        ("zsh", cli::completion(cli::Shell::Zsh).unwrap()),
        ("fish", cli::completion(cli::Shell::Fish).unwrap()),
    ] {
        if Command::new(shell)
            .arg("-c")
            .arg("exit 0")
            .output()
            .is_err()
        {
            continue;
        }
        let path = std::env::temp_dir().join(format!(
            "axio-completion-{shell}-{}.check",
            std::process::id()
        ));
        std::fs::write(&path, &script).unwrap();
        let run = Command::new(shell).arg("-n").arg(&path).output().unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(
            run.status.success(),
            "{shell} -n failed: {}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
}

#[test]
fn bash_completion_falls_back_to_files_and_fish_completes_export_output_paths() {
    let bash = cli::completion(cli::Shell::Bash).unwrap();
    assert!(
        bash.contains("complete -o default"),
        "bash completion does not fall back to file names"
    );
    let fish = cli::completion(cli::Shell::Fish).unwrap();
    let output = fish
        .lines()
        .find(|line| line.contains("from export") && line.contains(" -l output"))
        .expect("export --output completion");
    assert!(
        output.contains(" -r") && output.contains(" -F"),
        "export --output does not complete files: {output}"
    );
}

#[test]
fn each_command_flag_is_accepted_by_its_parser() {
    let home = Home::new("flags");
    for command in cli::COMMANDS {
        if command.name == "work" {
            for flag in command.flags {
                let with_value = vec![(*flag).to_string(), "1".into(), "task".into()];
                let bare = vec![(*flag).to_string(), "task".into()];
                let unknown = |args: &Vec<String>| {
                    axio_core::work::parse(args)
                        .err()
                        .is_some_and(|error| error.contains("unknown option"))
                };
                assert!(
                    !unknown(&with_value) || !unknown(&bare),
                    "axio work does not accept {flag}"
                );
            }
            continue;
        }
        for flag in command.flags {
            if command.name == "doctor" && *flag == "--online" {
                continue;
            }
            let mut args = vec![command.name];
            match (command.name, *flag) {
                ("plugin", "--project") => args.extend(["list", "--project"]),
                ("export", "-s" | "--session" | "-o" | "--output") | ("acp", "--profile") => {
                    args.extend([*flag, "standard"]);
                }
                _ => args.push(flag),
            }
            let extra: &[(&str, &str)] = if command.name == "update" {
                &[("AXIO_UPDATE_URL", "http://127.0.0.1:9")]
            } else {
                &[]
            };
            let run = home.run(&[], &args, extra);
            let all = text(&run);
            assert!(
                !all.contains("unknown option"),
                "axio {} rejected {}:\n{all}",
                args.join(" "),
                flag
            );
        }
    }
}

fn bash_completions(script: &str, words: &[&str]) -> Option<String> {
    if Command::new("bash")
        .arg("-c")
        .arg("exit 0")
        .output()
        .is_err()
    {
        return None;
    }
    let path = std::env::temp_dir().join(format!("axio-bash-complete-{}", std::process::id()));
    std::fs::write(&path, script).unwrap();
    let listed = words
        .iter()
        .map(|word| format!("'{}'", word.replace('\'', "'\\''")))
        .collect::<Vec<_>>()
        .join(" ");
    let program = format!(
        r#"source '{}'
COMP_WORDS=({listed})
COMP_CWORD={}
COMP_LINE="${{COMP_WORDS[*]}}"
COMP_POINT=${{#COMP_LINE}}
_axio
printf '%s\n' "${{COMPREPLY[@]}}"
"#,
        path.display(),
        words.len() - 1
    );
    let run = Command::new("bash")
        .arg("-c")
        .arg(program)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&path);
    let mut all = String::from_utf8_lossy(&run.stdout).into_owned();
    all.push_str(&String::from_utf8_lossy(&run.stderr));
    assert!(run.status.success(), "bash completion failed: {all}");
    Some(all)
}
