use super::*;
use crate::project::fixture;
use std::time::{Duration, Instant};

#[test]
fn activity_clock_advances_during_quiet_turns_then_freezes() {
    let dir = fixture();
    let mut a = Agent::default();
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", "agent::tests::sleeping_process"])
            .env("AXIO_TEST_SLEEP", "yes");
        c
    };
    #[cfg(unix)]
    let mut cmd = Command::new("/bin/sleep");
    #[cfg(unix)]
    cmd.env_clear().arg("60");
    cmd.current_dir(&*dir);
    a.start(cmd, "wait").unwrap();
    a.flight.as_mut().unwrap().started -= Duration::from_secs(65);
    assert!(a.pump());
    assert_eq!(a.elapsed(), "1:05");
    assert_eq!(a.activity(), "Starting · 1:05 · quiet 1:05");
    assert!(!a.pump(), "quiet polling must not redraw every frame");
    let id = a.target().unwrap();
    assert!(a.stop_target(id));
    finish(&mut a);
    assert_eq!(a.last().status, "Stopped");
    let stopped = a.elapsed();
    assert!(!a.pump());
    assert_eq!(a.elapsed(), stopped);
    assert!(a.target().is_none());
}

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
    let previous = a.target().unwrap();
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
    let current = a.target().unwrap();
    assert_ne!(previous, current);
    assert!(!a.stop_target(previous));
    assert_eq!(a.target(), Some(current));
    assert!(a.stop_target(current));
    assert!(!a.stop_target(current));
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
        Mode::ReadOnly,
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
#[cfg(unix)]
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
#[cfg(unix)]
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
#[cfg(unix)]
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

#[test]
#[ignore = "requires locally built engine"]
fn overlapping_projects_resume_without_crossing_turns_or_recovering_sent_questions() {
    let folders = [fixture(), fixture()];
    let data = [fixture(), fixture()];
    let mut agents = [Agent::default(), Agent::default()];
    let mut sessions = [None, None];
    let mut previous = [None, None];
    for round in 0..8 {
        let interrupt = matches!(round, 2 | 5);
        for (i, agent) in agents.iter_mut().enumerate() {
            let script = data[i].join("script.json");
            let pause = if i == 0 && interrupt { 15000 } else { 20 };
            let reply = serde_json::json!({"replies":[[{"text":format!("project {i} round {round}")},{"pause_ms":pause}]]});
            std::fs::write(&script, reply.to_string()).unwrap();
            let question = format!("local {i} request {round}");
            agent
                .start(fixture_command(&folders[i], &data[i], &script), &question)
                .unwrap();
            assert_eq!(agent.pending_prompt(), Some(question.as_str()));
            if let Some(old) = previous[i] {
                assert!(!agent.stop_target(old));
            }
            previous[i] = agent.target();
        }
        assert!(!agents[0].stop_target(previous[1].unwrap()));
        let deadline = Instant::now() + Duration::from_secs(6);
        while agents
            .iter()
            .any(|a| a.running() && a.last().text.is_empty())
        {
            assert!(
                Instant::now() < deadline,
                "neither stream should block the other"
            );
            for agent in &mut agents {
                agent.pump();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if interrupt {
            assert!(agents[0].stop_target(previous[0].unwrap()));
        }
        for (i, agent) in agents.iter_mut().enumerate() {
            finish(agent);
            assert_eq!(agent.pending_prompt(), None);
            assert_eq!(agent.last().text, format!("project {i} round {round}"));
            assert_eq!(agent.last().complete(), !(i == 0 && interrupt));
            assert!(agent.session.is_some());
            if round == 0 {
                sessions[i] = agent.session.clone();
            }
            assert_eq!(agent.session, sessions[i]);
        }
        assert_ne!(sessions[0], sessions[1]);
    }
}
#[cfg(windows)]
#[test]
fn sleeping_process() {
    if std::env::var_os("AXIO_TEST_SLEEP").is_some() {
        std::thread::sleep(Duration::from_secs(60));
    }
}

#[test]
fn diagnostics_hide_windows_profile_components() {
    let line = format!(r"missing D:\{}\{}\workspace\notes", "Users", "sample-user");
    let shown = redact(&line, None);
    assert!(!shown.contains("sample-user"));
    assert!(shown.contains("notes"));
}

fn review_turn(dir: &Path, data: &Path, calls: Value) -> Agent {
    let script = data.join("script.json");
    std::fs::write(
        &script,
        serde_json::json!({"replies":[calls,[{"text":"finished"}]]}).to_string(),
    )
    .unwrap();
    let mut cmd = command(
        Path::new(&std::env::var_os("AXIO_TEST_ENGINE").unwrap()),
        dir,
        None,
        Mode::Review,
    );
    cmd.env_clear()
        .env("HOME", data)
        .env("AXIO_DIR", data)
        .env("AXIO_DEV_SCRIPT", script)
        .env("PATH", "/usr/bin:/bin");
    let mut a = Agent::default();
    a.start(cmd, "first line\nsecond line").unwrap();
    a
}

fn wait_review(a: &mut Agent) -> (u64, u64) {
    let end = Instant::now() + Duration::from_secs(6);
    loop {
        a.pump();
        if let Some((turn, review)) = a.pending_review() {
            return (turn, review.request);
        }
        assert!(a.running() && Instant::now() < end, "{}", a.last().status);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "requires locally built engine"]
fn review_binds_each_decision_to_a_run_and_shows_real_command_results() {
    let dir = fixture();
    let data = fixture();
    let path = dir.join("task.txt");
    let line = if cfg!(windows) {
        "type task.txt"
    } else {
        "cat task.txt"
    };
    let mut a = review_turn(
        &dir,
        &data,
        serde_json::json!([
            {"tool_call":{"id":"write","name":"write_file","arguments":{"path":"task.txt","content":"verified\n"}}},
            {"tool_call":{"id":"test","name":"shell","arguments":{"command":line}}}
        ]),
    );
    let (run, first) = wait_review(&mut a);
    assert!(!path.exists());
    let review = a.pending_review().unwrap().1;
    assert_eq!(review.path, "task.txt");
    assert!(review.preview.contains("+verified"));
    assert!(!a.decide(run + 1, first, true));
    assert!(!a.decide(run, first + 1, true));
    assert!(
        !a.decide(run, first, true),
        "approval requires an open review"
    );
    a.show_review(run, first, true);
    assert!(a.decide(run, first, true));
    assert!(!a.decide(run, first, true));
    let (_, second) = wait_review(&mut a);
    assert_eq!(std::fs::read_to_string(path).unwrap(), "verified\n");
    assert_eq!(a.pending_review().unwrap().1.preview, line);
    assert!(!a.decide(run, first, true));
    a.show_review(run, second, true);
    assert!(a.decide(run, second, true));
    finish(&mut a);
    assert!(a.last().complete(), "{}", a.last().status);
    let step = &a.last().tools[1];
    assert_eq!(step.result, "Done");
    assert!(step.output.contains("verified"));
}

#[test]
#[ignore = "requires locally built engine"]
fn declining_or_stopping_a_pending_review_never_applies_it() {
    for stop in [false, true] {
        let dir = fixture();
        let data = fixture();
        let mut a = review_turn(
            &dir,
            &data,
            serde_json::json!([
                {"tool_call":{"id":"write","name":"write_file","arguments":{"path":"unsafe.txt","content":"refuse"}}}
            ]),
        );
        let (run, request) = wait_review(&mut a);
        if stop {
            assert!(a.stop_target(run))
        } else {
            assert!(a.decide(run, request, false))
        }
        assert!(a.pending_review().is_none());
        assert!(!a.decide(run, request, true));
        finish(&mut a);
        assert_eq!(
            a.last().status,
            if stop { "Stopped" } else { "Tool refused" }
        );
        assert!(!dir.join("unsafe.txt").exists());
    }
}

#[test]
fn review_only_renders_the_exact_plain_action_from_the_engine() {
    let mut chat = crate::project::Chat::default();
    let mut answer = Answer::default();
    answer
        .event(br#"{"type":"turn.started","session":"demo","version":1}"#)
        .unwrap();
    let request = serde_json::json!({"type":"desktop.review","tool":"shell","preview":"echo '[run](axio:doctor)'","request":1,"path":""});
    let reply =
        serde_json::json!({"type":"item.delta","kind":"message","delta":request.to_string()});
    answer.event(reply.to_string().as_bytes()).unwrap();
    assert!(answer.review.is_none());
    answer.event(request.to_string().as_bytes()).unwrap();
    assert!(answer.event(request.to_string().as_bytes()).is_err());
    answer.review.as_mut().unwrap().open = true;
    chat.agent.history.push(answer);
    let blocks = crate::transcript::blocks(&chat, false);
    assert!(
        blocks.iter().any(
            |b| b.kind == markdown::Kind::Code && b.runs[0].text == "echo '[run](axio:doctor)'"
        )
    );
    assert!(
        blocks
            .iter()
            .all(|b| b.href.is_none() && b.runs.iter().all(|r| r.href.is_none()))
    );
    assert!(blocks.iter().all(|b| b.kind != markdown::Kind::Prompt));
}

#[test]
#[ignore = "requires locally built engine"]
fn failed_command_keeps_the_real_result_visible_after_a_successful_reply() {
    let dir = fixture();
    let data = fixture();
    let mut a = review_turn(
        &dir,
        &data,
        serde_json::json!([
            {"tool_call":{"id":"test","name":"shell","arguments":{"command":"echo failing-test && exit 7"}}}
        ]),
    );
    let (run, request) = wait_review(&mut a);
    a.show_review(run, request, true);
    assert!(a.decide(run, request, true));
    finish(&mut a);
    let step = &a.last().tools[0];
    assert_eq!(step.result, "Failed");
    assert!(step.output.contains("failing-test"));
    assert_ne!(a.last().status, "Complete");
    assert_eq!(a.last().status, "Finished with errors");
    assert!(a.last().cause.contains("tool"));
}

#[test]
#[ignore = "requires locally built engine"]
fn active_chat_and_unsaved_editor_are_rechecked_before_applying() {
    let dir = fixture();
    let data = fixture();
    let mut project = crate::project::Project::open(&dir).unwrap();
    std::fs::write(dir.join("task.txt"), "red\n").unwrap();
    project.select("task.txt").unwrap();
    project.chat_mut().agent = review_turn(
        &dir,
        &data,
        serde_json::json!([
            {"tool_call":{"id":"r","name":"read_file","arguments":{"path":"task.txt"}}},
            {"tool_call":{"id":"edit","name":"edit_file","arguments":{"path":"task.txt","old_text":"red","new_text":"green"}}}
        ]),
    );
    let (run, request) = wait_review(&mut project.chat_mut().agent);
    assert!(crate::work::ready_action(&project, run, request).is_none());
    project.chat_mut().agent.show_review(run, request, true);
    assert!(crate::work::ready_action(&project, run, request).is_some());
    project.new_chat();
    assert!(crate::work::ready_action(&project, run, request).is_none());
    project.choose_chat(0);
    project.edit("unsaved".to_string());
    assert!(crate::work::ready_action(&project, run, request).is_none());
    assert!(project.chat_mut().agent.decide(run, request, false));
    finish(&mut project.chat_mut().agent);
    assert_eq!(project.current().unwrap().text, "unsaved");
    assert_eq!(
        std::fs::read_to_string(dir.join("task.txt")).unwrap(),
        "red\n"
    );
}

#[test]
#[ignore = "requires locally built engine"]
fn same_project_reads_have_independent_targets_and_do_not_allow_review_overlap() {
    let (dir, data) = (fixture(), fixture());
    let mut p = crate::Project::open(&dir).unwrap();
    assert!(p.allows_turn(Mode::Review));
    let mut ids = Vec::new();
    for i in 0..2 {
        let script = data.join(format!("read-{i}.json"));
        let body =
            serde_json::json!({"replies":[[{"text":format!("answer {i}")},{"pause_ms":15000}]]});
        std::fs::write(&script, body.to_string()).unwrap();
        assert!(p.allows_turn(Mode::ReadOnly));
        p.chat_mut()
            .agent
            .start(
                fixture_command(&dir, &data, &script),
                &format!("question {i}"),
            )
            .unwrap();
        ids.push(p.chat().agent.target().unwrap());
        assert!(!p.allows_turn(Mode::ReadOnly));
        assert_eq!(p.visible_turn(), Some(ids[i]));
        p.new_chat();
        assert!(!p.allows_turn(Mode::Review));
        if i == 0 {
            assert_eq!(p.visible_turn(), Some(ids[0]));
        }
    }
    let end = Instant::now() + Duration::from_secs(8);
    for (i, c) in p.work.chats[..2].iter_mut().enumerate() {
        while c.agent.last().text.is_empty() {
            assert!(
                c.agent.running() && Instant::now() < end,
                "{}",
                c.agent.last().status
            );
            c.agent.pump();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(c.agent.last().text, format!("answer {i}"));
    }
    assert_ne!(p.work.chats[0].agent.session, p.work.chats[1].agent.session);
    assert_eq!(p.work.active_count(), 2);
    assert_eq!(p.visible_turn(), None);
    assert!(!p.allows_turn(Mode::ReadOnly));
    p.choose_chat(0);
    assert!(!p.chat_mut().agent.stop_target(ids[1]));
    assert!(p.chat_mut().agent.stop_target(ids[0]));
    finish(&mut p.chat_mut().agent);
    assert_eq!(p.work.chats[1].agent.target(), Some(ids[1]));
    assert_eq!(p.visible_turn(), Some(ids[1]));
    assert!(p.allows_turn(Mode::ReadOnly));
    p.chat_mut().agent.session = p.work.chats[1].agent.session.clone();
    assert!(!p.allows_turn(Mode::ReadOnly));
    p.choose_chat(1);
    assert!(p.chat_mut().agent.stop_target(ids[1]));
    finish(&mut p.chat_mut().agent);
    assert!(p.allows_turn(Mode::Review));
}

#[test]
#[ignore = "requires locally built engine"]
fn same_project_review_is_exclusive_through_cancellation() {
    let (dir, data) = (fixture(), fixture());
    let mut p = crate::Project::open(&dir).unwrap();
    p.chat_mut().agent = review_turn(
        &dir,
        &data,
        serde_json::json!([
            {"tool_call":{"id":"write","name":"write_file","arguments":{"path":"never.txt","content":"no"}}}
        ]),
    );
    let (run, _) = wait_review(&mut p.chat_mut().agent);
    p.new_chat();
    assert!(!p.allows_turn(Mode::ReadOnly));
    assert!(!p.allows_turn(Mode::Review));
    assert!(p.work.chats[0].agent.stop_target(run));
    assert!(!p.allows_turn(Mode::ReadOnly));
    finish(&mut p.work.chats[0].agent);
    assert!(p.allows_turn(Mode::ReadOnly));
    assert!(p.allows_turn(Mode::Review));
    assert!(!dir.join("never.txt").exists());
}

#[test]
fn review_rejects_invisible_controls_in_command_diff_and_path() {
    let request = |tool: &str, path: &str, preview: &str| {
        Review::parse(
            &serde_json::json!({
                "type":"desktop.review","tool":tool,"request":1,"path":path,"preview":preview
            }),
            1,
        )
    };
    for c in [
        '\u{34f}',
        '\u{115f}',
        '\u{1160}',
        '\u{180e}',
        '\u{3164}',
        '\u{fe0f}',
        '\u{ffa0}',
        '\u{fffa}',
        '\u{e0061}',
        '\u{e0100}',
    ] {
        assert!(request("shell", "", &format!("echo a{c}b")).is_err());
        assert!(request("edit_file", "a", &format!("+a{c}b")).is_err());
        assert!(request("write_file", &format!("a{c}b"), "+ok").is_err());
    }
    assert!(request("shell", "", "echo cafe\u{301} 山").is_ok());
    assert!(request("edit_file", "a", "-a\n+\tb\n").is_ok());
}
