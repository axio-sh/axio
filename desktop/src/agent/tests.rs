use super::*;
use crate::project::fixture;
use std::time::{Duration, Instant};

fn finish(a: &mut Agent) {
    let end = Instant::now() + Duration::from_secs(6);
    while a.running() {
        assert!(Instant::now() < end, "turn did not exit");
        a.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn parser_never_displays_reasoning_or_treats_a_partial_reply_as_success() {
    let mut reply = Answer::default();
    reply
        .event(br#"{"type":"turn.started","session":"local-one","version":1}"#)
        .unwrap();
    reply
        .event(br#"{"type":"item.delta","kind":"reasoning","delta":"hidden"}"#)
        .unwrap();
    reply
        .event(br#"{"type":"item.delta","kind":"message","delta":"visible"}"#)
        .unwrap();
    assert_eq!(reply.text, "visible");
    assert!(!reply.complete());
    assert!(reply.event(b"{").is_err());
}

#[test]
#[ignore = "requires locally built engine"]
fn bundled_engine_streams_resumes_and_stops_without_accessing_an_account() {
    let dir = fixture();
    let data = fixture();
    let mut a = Agent::default();
    let script = data.join("script.json");
    let run = |a: &mut Agent, script_text: &str| {
        std::fs::write(&script, script_text).unwrap();
        let cmd = fixture_command(&dir, &data, &script);
        a.start(cmd, "--test\nsecond line").unwrap();
    };
    run(
        &mut a,
        r#"{"replies":[[{"text":"first"},{"pause_ms":450},{"text":" reply"}]]}"#,
    );
    let end = Instant::now() + Duration::from_secs(4);
    while a.last().text.is_empty() && Instant::now() < end {
        a.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(a.running());
    assert_eq!(a.last().text, "first");
    finish(&mut a);
    assert!(a.last().complete(), "{:?}", a.last().status);
    let session = a.session.clone().unwrap();
    run(&mut a, r#"{"replies":[[{"text":"second"}]]}"#);
    finish(&mut a);
    assert_eq!(a.last().text, "second");
    assert_eq!(a.session.as_deref(), Some(session.as_str()));
    run(
        &mut a,
        r#"{"replies":[[{"text":"partial"},{"pause_ms":15000}]]}"#,
    );
    let end = Instant::now() + Duration::from_secs(4);
    while a.last().text.is_empty() && Instant::now() < end {
        a.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    a.stop();
    finish(&mut a);
    assert_eq!(a.last().text, "partial");
    assert_eq!(a.last().status, "Stopped");
}

fn fixture_command(dir: &Path, data: &Path, script: &Path) -> Command {
    let mut cmd = command(
        Path::new(&std::env::var_os("AXIO_TEST_ENGINE").expect("test engine")),
        dir,
        None,
    );
    cmd.env_clear()
        .env("HOME", data)
        .env("AXIO_DIR", data)
        .env("AXIO_DEV_SCRIPT", script)
        .env("PATH", "/usr/bin:/bin");
    cmd
}

#[test]
#[ignore = "requires locally built engine"]
fn agent_refuses_shell_and_file_writes_even_if_provider_requests_them() {
    let dir = fixture();
    let data = fixture();
    let script = data.join("script.json");
    std::fs::write(&script,r#"{"replies":[[{"tool_call":{"id":"c1","name":"shell","arguments":{"command":"touch marker"}}},{"tool_call":{"id":"c2","name":"write_file","arguments":{"path":"touched.txt","content":"test"}}}],[{"text":"done"}]]}"#).unwrap();
    let mut a = Agent::default();
    a.start(fixture_command(&dir, &data, &script), "fixture")
        .unwrap();
    finish(&mut a);
    assert!(!dir.join("marker").exists() && !dir.join("touched.txt").exists());
    assert_eq!(a.last().status, "Tool refused");
    assert!(!a.last().complete());
}

#[test]
fn tool_steps_name_their_target_and_link_only_files_inside_the_project() {
    let dir = fixture();
    let other = fixture();
    let outside = format!(
        "../{}/README.md",
        other.file_name().unwrap().to_string_lossy()
    );
    let mut answer = Answer {
        root: dir.to_path_buf(),
        ..Default::default()
    };
    let call = |id: u64, name: &str, arguments: serde_json::Value| {
        let item = serde_json::json!({"type":"tool_call","call_id":format!("c{id}"),"name":name,"arguments":arguments.to_string()});
        let mut started = item.clone();
        started["arguments"] = "".into();
        [
            serde_json::json!({"type":"item.started","id":id,"item":started}).to_string(),
            serde_json::json!({"type":"item.completed","id":id,"item":item,"stop":null})
                .to_string(),
        ]
    };
    answer
        .event(br#"{"type":"turn.started","session":"local-one","version":1}"#)
        .unwrap();
    let [started, completed] = call(1, "read_file", serde_json::json!({"path":"src/clock.rs"}));
    answer.event(started.as_bytes()).unwrap();
    // The arguments arrive with the completed call.
    assert_eq!(answer.tools[0].name, "Read file");
    assert_eq!(answer.tools[0].target, "");
    answer.event(completed.as_bytes()).unwrap();
    let long = "x".repeat(300);
    for (id, name, arguments) in [
        (2, "read_file", serde_json::json!({"path": outside})),
        (3, "read_file", serde_json::json!({"path":"axio:copy/0"})),
        (
            4,
            "read_file",
            serde_json::json!({"path":"src/clock.rs\u{1b}[31m\u{202e}\nnext"}),
        ),
        (
            5,
            "find_files",
            serde_json::json!({"pattern":"**/*.rs","path":"src"}),
        ),
        (6, "shell", serde_json::json!({"command": long})),
        (7, "update_tasks", serde_json::json!({"tasks":[]})),
        (8, "search_files", serde_json::json!({"pattern":"tide"})),
    ] {
        for line in call(id, name, arguments) {
            answer.event(line.as_bytes()).unwrap();
        }
    }
    // A reply sent again voids the calls it had started.
    answer
        .event(br#"{"type":"step.retrying","step":1,"purpose":"turn","attempt":2,"attempts":3,"delay_ms":0,"reason":"network","status":null,"sent":true,"broken":true,"discarded":[8]}"#)
        .unwrap();
    let shown: Vec<_> = answer
        .tools
        .iter()
        .map(|s| (s.name, s.target.as_str(), s.file.as_deref()))
        .collect();
    assert_eq!(
        shown[..6],
        [
            ("Read file", "src/clock.rs", Some("src/clock.rs")),
            ("Read file", &*outside, None),
            ("Read file", "axio:copy/0", None),
            ("Read file", "src/clock.rs[31m next", None),
            ("Find files", "**/*.rs in src", None),
            ("Shell requested", shown[5].1, None),
        ]
    );
    assert!(shown[5].1.starts_with("xxx") && shown[5].1.ends_with('…'));
    assert!(shown[5].1.chars().count() <= 81);
    assert_eq!(shown[6], ("Tool requested", "", None));
    assert_eq!(shown.len(), 7);
}

#[test]
fn redaction_keeps_the_message_and_removes_credentials_and_home_paths() {
    // Built from parts so the repository's privacy check sees no home path.
    let mac = format!("/{}/example", "Users");
    let text = "Provider failed: 401 Unauthorized.\n\
        OPENAI_API_KEY=sk-proj-Ab12Cd34Ef56Gh78Ij90Kl12\n\
        Authorization: Bearer abc.def\n\
        {\"error\": {\"api_key\": \"short1\", \"model\": \"m\"}}\n\
        Read MAC/proj/notes.md and LINUX/.config/axio/auth.json\n\
        Proxy https://user:hunter2@example.invalid/v1 for ops@example.invalid\n\
        jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.c2lnbmF0dXJlMTIzNDU2Nzg5MA\n\
        ghp_0123456789abcdefABCDEF0123456789abcd AKIAIOSFODNN7EXAMPLE\n\
        password=hunter3 more\n\
        GET https://api.example.invalid/v1?api_key=k9&x=1 failed\n\
        RandomLettersOnlyKeyWithNoDigitsAtAllHere\n\
        \u{1b}]52;c;aGk=\u{7} \u{202e}reversed\u{85}\n";
    let text = text
        .replace("MAC", &mac)
        .replace("LINUX", &format!("/{}/someone", "home"));
    let shown = redact(&text, Some(Path::new(&mac)));
    for secret in [
        "sk-proj",
        "Ab12Cd34",
        "abc.def",
        "short1",
        &*mac,
        "someone",
        "hunter2",
        "ops@",
        "eyJhbGci",
        "c2lnbmF0",
        "ghp_",
        "AKIAIOSFODNN7",
        "hunter3",
        "k9",
        "RandomLetters",
        "\u{1b}",
        "\u{7}",
        "\u{202e}",
        "\u{85}",
    ] {
        assert!(!shown.contains(secret), "{secret:?} in {shown}");
    }
    for kept in [
        "Provider failed: 401 Unauthorized.",
        "OPENAI_API_KEY=",
        "Authorization: [redacted]",
        "GET https://api.example.invalid/v1?api_key=[redacted]",
        "~/proj/notes.md",
        "~/.config/axio/auth.json",
        "reversed",
    ] {
        assert!(shown.contains(kept), "{kept:?} missing from {shown}");
    }
}

#[test]
fn redaction_bounds_what_it_shows() {
    let many = "a line of engine output\n".repeat(500);
    let shown = redact(&many, None);
    assert!(shown.len() <= 2100, "{}", shown.len());
    assert!(shown.lines().count() <= 25);
    assert!(shown.ends_with('…'));
    assert_eq!(redact("\n \n", None), "");
}

#[test]
fn a_turn_that_cannot_start_says_why_and_keeps_only_redacted_output() {
    let dir = fixture();
    let mut cmd = Command::new("/bin/sh");
    cmd.env_clear().current_dir(&*dir).arg("-c").arg(
        "echo 'No model is configured. Choose one with --model.' >&2; \
         echo 'Authorization: Bearer synthetic-token-0000aaaa1111' >&2; exit 2",
    );
    let mut agent = Agent::default();
    agent.start(cmd, "check").unwrap();
    finish(&mut agent);
    let answer = agent.last();
    assert_eq!(answer.status, "Could not start");
    assert!(
        answer.cause.contains("No model is configured"),
        "{}",
        answer.cause
    );
    assert!(!answer.cause.contains('\n'));
    assert!(answer.diagnostic.contains("No model is configured"));
    assert!(!answer.diagnostic.contains("synthetic-token"));
    assert!(!answer.diagnostic.contains("0000aaaa"));
}

#[test]
#[ignore = "requires locally built engine"]
fn a_failed_turn_names_the_provider_and_shows_the_engine_error() {
    let dir = fixture();
    let data = fixture();
    let script = data.join("script.json");
    std::fs::write(&script, r#"{"replies":[[{"text":"part"},{"fail":true}]]}"#).unwrap();
    let mut a = Agent::default();
    a.start(fixture_command(&dir, &data, &script), "fixture")
        .unwrap();
    finish(&mut a);
    assert_eq!(a.last().status, "Turn failed");
    assert!(a.last().cause.contains("provider"), "{}", a.last().cause);
    assert!(a.last().diagnostic.contains("Provider failed."));
    assert_eq!(a.last().text, "part");
}

#[test]
fn contradictory_turn_outcomes_cannot_be_shown_as_complete() {
    let mut answer = Answer::default();
    answer
        .event(br#"{"type":"turn.started","session":"a","version":1}"#)
        .unwrap();
    answer
        .event(br#"{"type":"turn.ended","outcome":"failed"}"#)
        .unwrap();
    assert!(answer.event(br#"{"type":"result","session":"a","version":1,"turn_outcome":"completed","outcome":"completed","exit_code":0,"cleanup":"complete"}"#).is_err());
}

#[test]
#[ignore = "requires locally built engine"]
fn engine_reads_a_project_file_and_refuses_to_replace_a_busy_turn() {
    let dir = fixture();
    let data = fixture();
    let script = data.join("script.json");
    std::fs::write(&script,r#"{"replies":[[{"tool_call":{"id":"read-1","name":"read_file","arguments":{"path":"README.md"}}}],[{"text":"checked"}]]}"#).unwrap();
    let mut a = Agent::default();
    a.start(fixture_command(&dir, &data, &script), "check")
        .unwrap();
    assert!(
        a.start(fixture_command(&dir, &data, &script), "replace")
            .is_err()
    );
    finish(&mut a);
    assert!(a.last().complete(), "{:?}", a.last().status);
    assert_eq!(a.last().text, "checked");
    let step = &a.last().tools[0];
    assert_eq!(a.last().tools.len(), 1);
    assert_eq!(
        (step.name, step.target.as_str(), step.file.as_deref()),
        ("Read file", "README.md", Some("README.md"))
    );
    assert_eq!(a.last().prompt, "check");
}

#[test]
fn an_engine_started_while_the_app_ignores_interrupts_can_still_be_interrupted() {
    let dir = fixture();
    let mut cmd = Command::new("/bin/sh");
    cmd.env_clear()
        .current_dir(&*dir)
        .arg("-c")
        .arg("kill -INT $$; echo survived > survived");
    let mut agent = Agent::default();
    crate::work::ignoring_interrupts(|| agent.start(cmd, "check")).unwrap();
    finish(&mut agent);
    assert!(
        !dir.join("survived").exists(),
        "the engine inherited an ignored SIGINT"
    );
}

#[test]
fn closing_a_running_turn_allows_the_child_to_record_its_interruption() {
    let dir = fixture();
    let mut cmd = Command::new("/bin/sh");
    cmd.env_clear().current_dir(&*dir).arg("-c").arg("trap '/bin/sleep 0.7; echo saved > interrupted; exit 130' INT; echo started > ready; while :; do /bin/sleep 0.02; done");
    let mut agent = Agent::default();
    agent.start(cmd, "check").unwrap();
    let end = Instant::now() + Duration::from_secs(2);
    while !dir.join("ready").exists() {
        assert!(Instant::now() < end, "child did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(agent);
    assert!(dir.join("interrupted").exists());
}
