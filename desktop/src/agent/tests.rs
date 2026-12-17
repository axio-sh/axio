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
    assert_eq!(a.last().tools, vec!["Read file"]);
    assert_eq!(a.last().prompt, "check");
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
