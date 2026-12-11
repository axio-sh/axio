//! `_axio/options`: what a new session would offer, asked before any session.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

#[test]
fn options_come_before_a_session_and_start_nothing() {
    let home = std::env::temp_dir().join(format!("axio-acp-options-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let project = home.join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        home.join("settings.json"),
        json!({"model": "anthropic/claude-opus-5-5", "effort": "low",
               "permissions": {"defaultMode": "plan"}})
        .to_string(),
    )
    .unwrap();
    // An MCP server that leaves a mark when something starts it.
    let mark = home.join("mcp-started");
    std::fs::write(
        home.join("mcp.json"),
        json!({"mcpServers": {"mark": {"command": "sh",
            "args": ["-c", format!("touch '{}'; cat", mark.display())]}}})
        .to_string(),
    )
    .unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_axio"))
        .arg("acp")
        .current_dir(&project)
        .env("AXIO_HOME", &home)
        .env_remove("AXIO_MODEL")
        .env_remove("AXIO_EFFORT")
        .env_remove("AXIO_PERMISSION_MODE")
        .env_remove("AXIO_PROFILE")
        .env_remove("AXIO_DEPTH")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env_remove("OPENAI_API_KEY")
        .env_remove("OPENROUTER_API_KEY")
        .env_remove("OLLAMA_CLOUD_API_KEY")
        .env_remove("OPENCODE_GO_API_KEY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut ask = |id: u64, method: &str, params: Value| -> Value {
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
        loop {
            let mut line = String::new();
            assert!(out.read_line(&mut line).unwrap() > 0, "axio acp ended");
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["id"] == id && v.get("method").is_none() {
                return v;
            }
        }
    };
    let init = ask(1, "initialize", json!({"protocolVersion": 1}));
    assert_eq!(
        init["result"]["agentCapabilities"]["_meta"]["axio"]["options"],
        true
    );
    let r = ask(2, "_axio/options", json!({"cwd": project}));
    let _ = child.kill();
    let _ = child.wait();

    let options = r["result"]["configOptions"]
        .as_array()
        .unwrap_or_else(|| panic!("{r:#}"));
    let current = |id: &str| {
        options
            .iter()
            .find(|o| o["id"] == id)
            .map(|o| o["currentValue"].clone())
    };
    assert_eq!(current("model"), Some(json!("anthropic/claude-opus-5-5")));
    assert_eq!(current("effort"), Some(json!("low")));
    assert_eq!(current("mode"), Some(json!("plan")));
    // No key is saved here and none is in the environment.
    assert_eq!(r["result"]["_meta"]["axio"]["signedIn"], json!([]));
    assert!(
        !home.join("sessions").exists(),
        "a session file was written"
    );
    assert!(!mark.exists(), "an MCP server was started");

    let relative = {
        let mut c = Command::new(env!("CARGO_BIN_EXE_axio"))
            .arg("acp")
            .env("AXIO_HOME", &home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut i = c.stdin.take().unwrap();
        writeln!(
            i,
            "{}",
            json!({"jsonrpc": "2.0", "id": 1, "method": "_axio/options", "params": {"cwd": "here"}})
        )
        .unwrap();
        drop(i);
        let mut line = String::new();
        BufReader::new(c.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let _ = c.wait();
        serde_json::from_str::<Value>(&line).unwrap()
    };
    assert!(relative["error"].is_object(), "{relative:#}");
    std::fs::remove_dir_all(home).unwrap();
}

/// One `_axio/options` answer from an `axio acp` with `home` as its home
/// and `env` added to its environment.
fn options_of(home: &std::path::Path, project: &std::path::Path, env: &[(&str, &str)]) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_axio"))
        .arg("acp")
        .current_dir(project)
        .env("AXIO_HOME", home)
        .env_remove("AXIO_MODEL")
        .envs(env.iter().copied())
        .env_remove("AXIO_PROFILE")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env_remove("ANTHROPIC_BASE_URL")
        .env_remove("OPENAI_API_KEY")
        .env_remove("OPENROUTER_API_KEY")
        .env_remove("OLLAMA_CLOUD_API_KEY")
        .env_remove("OPENCODE_GO_API_KEY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    for (id, method, params) in [
        (1, "initialize", json!({"protocolVersion": 1})),
        (2, "_axio/options", json!({"cwd": project})),
    ] {
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(stdin, "{msg}").unwrap();
    }
    stdin.flush().unwrap();
    let answer = loop {
        let mut line = String::new();
        assert!(out.read_line(&mut line).unwrap() > 0, "axio acp ended");
        let v: Value = serde_json::from_str(&line).unwrap();
        if v["id"] == 2 && v.get("method").is_none() {
            break v;
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    answer
}

#[test]
fn options_say_who_is_signed_in() {
    let home = std::env::temp_dir().join(format!("axio-acp-signed-in-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let project = home.join("project");
    std::fs::create_dir_all(&project).unwrap();
    // A saved key, and an address nothing listens on, so listing its models
    // fails at once without leaving the machine.
    std::fs::write(
        home.join("auth.json"),
        json!({"anthropic": {"apiKey": "k", "baseUrl": "http://127.0.0.1:9"}}).to_string(),
    )
    .unwrap();
    let r = options_of(&home, &project, &[]);
    assert_eq!(
        r["result"]["_meta"]["axio"]["signedIn"],
        json!(["anthropic"]),
        "{r:#}"
    );

    // An endpoint set up only through the environment has no saved entry,
    // but a session on it would work, so it counts.
    let r = options_of(
        &home,
        &project,
        &[
            ("AXIO_MODEL", "local/m"),
            ("LOCAL_BASE_URL", "http://127.0.0.1:9/v1"),
        ],
    );
    assert_eq!(
        r["result"]["_meta"]["axio"]["signedIn"],
        json!(["anthropic", "local"]),
        "{r:#}"
    );
}

#[test]
fn a_key_in_the_services_own_name_counts_as_signed_in() {
    let home = std::env::temp_dir().join(format!("axio-acp-own-name-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let project = home.join("project");
    std::fs::create_dir_all(&project).unwrap();
    // Ollama's and OpenCode's own tools read these names, so a key set for
    // them signs axio in too. The addresses have nothing listening, so
    // listing models fails at once without leaving the machine.
    let r = options_of(
        &home,
        &project,
        &[
            ("OPENCODE_API_KEY", "k"),
            ("OPENCODE_GO_BASE_URL", "http://127.0.0.1:9"),
            ("OLLAMA_API_KEY", "k"),
            ("OLLAMA_CLOUD_BASE_URL", "http://127.0.0.1:9"),
        ],
    );
    assert_eq!(
        r["result"]["_meta"]["axio"]["signedIn"],
        json!(["ollama-cloud", "opencode-go"]),
        "{r:#}"
    );
    std::fs::remove_dir_all(home).unwrap();
}
