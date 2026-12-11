use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[allow(dead_code)]
#[path = "../src/cli.rs"]
mod cli;

#[test]
fn every_shells_completion_names_every_subcommand_from_the_table() {
    for shell in cli::Shell::ALL {
        let script = cli::completion(shell).unwrap();
        for command in cli::COMMANDS {
            assert!(
                script.contains(command.name),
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
        let mut command = Command::new(env!("CARGO_BIN_EXE_axio"));
        command
            .arg("doctor")
            .args(args)
            .current_dir(self.root.join("work"))
            .env_clear()
            .env("HOME", self.root.join("home"))
            .env("USERPROFILE", self.root.join("home"))
            .env("TERM", "xterm-256color")
            .env("NO_COLOR", "1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        if let Some(path) = std::env::var_os("PATH") {
            command.env("PATH", path);
        }
        for name in ["SystemRoot", "WINDIR"] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        command.output().unwrap()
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
