//! Resuming and branching in the interactive session: the exit line,
//! `--continue`, `--session`, `/branch`, compaction across both and a log
//! in a newer format.

use std::fs;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use super::super::resume::{bound_log, edit_notes, line, newer_log, recorded_output, records};
use super::super::scenario::assert_unlocked;
use super::super::server::{Reply, Server};
use super::super::{
    ANSWER, DEV_KEY, ENDPOINT, KEY, MODEL, READ, TEXT, Workspace, ask_responses, fixture,
    request_parts,
};
use super::{AFTER_GUARD, COLS, ROWS, Session, session_log};

/// The id in the exit line, which names the command that resumes.
pub(super) fn exit_line(session: &mut Session) -> String {
    let contents = session.contents();
    let line = contents
        .lines()
        .find(|line| line.contains("axio --session "))
        .unwrap_or_else(|| panic!("no exit line:\n{contents}"));
    let command = line.split(": ").nth(1).expect("a command after the colon");
    let args: Vec<&str> = command.split_whitespace().collect();
    assert_eq!(args[..2], ["axio", "--session"], "{line}");
    args[2].to_owned()
}

fn prompts(records: &[Value]) -> Vec<&str> {
    records
        .iter()
        .filter(|record| record["kind"] == "prompt")
        .map(|record| record["body"]["text"].as_str().unwrap())
        .collect()
}

#[test]
fn the_exit_line_resumes_the_session_without_reprinting_it() {
    let workspace = Workspace::new();
    // Script replies follow the session's requests, one each.
    let reply = r#"[{"text": "Hello from the script.\n"}]"#;
    workspace.put(
        "twice.json",
        &format!(r#"{{"replies": [{reply}, {reply}]}}"#),
    );
    let script = workspace.0.join("twice.json");
    let mut session = Session::launch(&workspace, Some(&script), &["--continue"], &[]);
    session.shows("No earlier session in this folder");
    session.type_until(b"Say hello\r", "Hello from the script.");
    session.idle();
    session.type_until(b"Once more\r", "› Once more");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    let id = exit_line(&mut session);
    assert_eq!(session_log(&workspace)[0]["body"]["id"], id.as_str());

    let mut resumed = Session::launch(&workspace, Some(&script), &["--session", &id], &[]);
    resumed.shows("Resumed session");
    resumed.shows("› Once more");
    resumed.shows("Hello from the script.");
    let contents = resumed.contents();
    assert!(!contents.contains("Say hello"), "{contents}");
    resumed.type_until(b"Third\r", "› Third");
    resumed.idle();
    resumed.send(b"\x04");
    assert!(resumed.exit().success());
    assert_eq!(exit_line(&mut resumed), id);

    let mut continued = Session::launch(&workspace, Some(&script), &["--continue"], &[]);
    continued.shows("› Third");
    continued.send(b"\x04");
    assert!(continued.exit().success());
    assert_eq!(
        prompts(&session_log(&workspace)),
        ["Say hello", "Once more", "Third"]
    );
}

#[test]
fn branching_sends_the_earlier_turns_and_the_revised_prompt() {
    let workspace = Workspace::new();
    let server = Server::start((0..4).map(|_| Reply::stream(TEXT)).collect());
    let url = server.url();
    let vars = [
        (MODEL, "fixture-model"),
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    for prompt in ["one", "two", "three"] {
        session.send(prompt.as_bytes());
        session.send(b"\r");
        session.shows(&format!("› {prompt}"));
        session.idle();
    }
    let before = session_log(&workspace);
    session.type_until(b"/branch\r", "Branch before which prompt?");
    // Newest first: down once is the second prompt.
    session.send(b"\x1b[B");
    session.type_until(b"\r", "Branched before");
    session.type_until(b" again", "› two again");
    session.send(b"\r");
    session.until("the fourth answer", |contents| {
        contents.matches("Hello, world.").count() == 4
    });
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());

    let mut bodies = Vec::new();
    for _ in 0..4 {
        bodies.push(request_parts(&server.request()).1);
        server.closed();
    }
    let answer = json!({"type":"message", "role":"assistant", "content":"Hello, world. 雪🌱"});
    assert_eq!(
        bodies[2]["input"],
        json!([
            {"type":"message", "role":"user", "content":"one"},
            answer,
            {"type":"message", "role":"user", "content":"two"},
            answer,
            {"type":"message", "role":"user", "content":"three"},
        ])
    );
    assert_eq!(
        bodies[3]["input"],
        json!([
            {"type":"message", "role":"user", "content":"one"},
            answer,
            {"type":"message", "role":"user", "content":"two again"},
        ])
    );

    // The old branch is still in the log, unchanged.
    let after = session_log(&workspace);
    assert_eq!(after[..before.len()], before[..]);
    let id = after[0]["body"]["id"].as_str().unwrap().to_owned();
    let all = records(&workspace, &id);
    assert_eq!(prompts(&all), ["one", "two", "three", "two again"]);
    let parent = |text: &str| {
        all.iter()
            .find(|record| record["body"]["text"] == text)
            .map(|record| record["parent"].clone())
            .unwrap()
    };
    assert_eq!(parent("two again"), parent("two"));
    // No file changed.
    assert_eq!(fs::read_dir(workspace.work()).unwrap().count(), 0);

    // Resuming continues the new branch.
    let mut resumed = Session::launch(&workspace, None, &["--session", &id], &vars);
    resumed.shows("› two again");
    resumed.send(b"\x04");
    assert!(resumed.exit().success());
}

/// A branch keeps what the model had seen at the prompt it starts
/// before: a change the abandoned branch made is news to it, so an edit
/// that assumes that change fails as stale and writes nothing.
#[test]
fn a_branch_keeps_what_the_model_saw_at_its_fork_point() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "a draft\n");
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions": {"allow": ["edit_file"]}}"#,
    );
    let script = json!({"replies": [
        [{"tool_call": {"id": "read-1", "name": "read_file", "arguments": {"path": "notes.txt"}}}],
        [{"text": "Looked at the notes.\n"}],
        edit_notes("edit-1", "draft", "final"),
        [{"text": "Made them final.\n"}],
        edit_notes("edit-2", "final", "done"),
        [{"text": "Tried again.\n"}],
    ]});
    workspace.put("branch.json", &script.to_string());
    let script = workspace.0.join("branch.json");
    let mut session = Session::launch(&workspace, Some(&script), &[], &[]);
    session.type_until(b"Look\r", "Looked at the notes.");
    session.idle();
    session.type_until(b"Finish\r", "Made them final.");
    session.idle();
    assert_eq!(workspace.get("work/notes.txt"), "a final\n");

    // Newest first: Enter branches before the second prompt.
    session.type_until(b"/branch\r", "Branch before which prompt?");
    session.type_until(b"\r", "Branched before");
    session.type_until(b" again", "› Finish again");
    session.type_until(b"\r", "Tried again.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());

    assert_eq!(workspace.get("work/notes.txt"), "a final\n");
    let log = session_log(&workspace);
    let output = recorded_output(&log, "edit-2");
    assert!(output.starts_with("stale: "), "{output}");
}

#[test]
fn a_session_in_a_newer_format_opens_read_only() {
    let workspace = Workspace::new();
    let log = newer_log(&workspace, "later");
    let script = fixture("answer.json");
    let mut session = Session::launch(&workspace, Some(&script), &["--session", "lat"], &[]);
    session.shows("newer version of Axio (format 2)");
    session.shows("› From the future");
    session.shows("Hello from later.");
    session.shows("1 record from a newer version of Axio is not shown.");
    session.send(b"Hi\r");
    session.until("the refusal again", |contents| {
        contents.matches("newer version of Axio").count() == 2
    });
    session.shows("› Hi");
    session.send(b"\x03");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(!session.contents().contains("axio --session"));
    assert_eq!(workspace.get("data/sessions/later.jsonl"), log);
}

/// The log a run killed while its command ran leaves: the call is
/// durable, its result is not.
#[test]
fn a_resumed_session_names_a_call_that_may_have_partly_run() {
    let workspace = Workspace::new();
    let work = fs::canonicalize(workspace.work()).unwrap();
    let header = json!({"format": 1, "id": "killed", "created": 0, "workspace": work});
    let call = r#"{"type":"tool_call","call_id":"count-1","name":"shell","arguments":"{\"command\":\"sh count.sh\"}"}"#;
    let log = [
        line(0, "session", &header.to_string()),
        line(1, "prompt", r#"{"text":"Count"}"#),
        line(2, "commit", "{}"),
        line(3, "item", call),
        line(4, "commit", "{}"),
    ]
    .concat();
    workspace.put("data/sessions/killed.jsonl", &log);
    let script = fixture("answer.json");
    let mut session = Session::launch(&workspace, Some(&script), &["--continue"], &[]);
    session.shows("› Count");
    session.shows("Axio exited before the last turn ended.");
    session.shows("May have partly run: run sh count.sh. It was not run again.");
    session.send(b"\x04");
    assert!(session.exit().success());
    let records = records(&workspace, "killed");
    let result = &records[5]["body"];
    assert_eq!(result["call_id"], "count-1");
    assert_eq!(result["status"], "interrupted");
    assert_eq!(records[6]["kind"], "commit");
    assert!(!workspace.work().join("counter").exists());
}

/// A file whose read outweighs a summary, so compacting it shortens the
/// conversation.
fn long_notes(workspace: &Workspace) {
    workspace.put(
        "work/notes.txt",
        &format!("one\n{}", "filler line\n".repeat(100)),
    );
}

/// The role or type of each input item, with its text.
fn shown(body: &Value) -> Vec<(String, String)> {
    body["input"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            let kind = item["role"].as_str().or(item["type"].as_str()).unwrap();
            (
                kind.to_owned(),
                item["content"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect()
}

#[test]
fn a_compacted_session_continues_from_its_summary() {
    let workspace = Workspace::new();
    long_notes(&workspace);
    let first = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(ANSWER),
        Reply::stream(TEXT),
    ]);
    let url = first.url();
    let vars = [
        (MODEL, "fixture-model"),
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    session.type_until(b"Change one to two\r", "notes.txt now says two.");
    session.idle();
    session.type_until(b"/compact\r", "Compacted 3 items");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    for _ in 0..3 {
        first.request();
        first.closed();
    }
    assert!(first.finish().is_empty());

    let second = Server::start(vec![Reply::stream(TEXT)]);
    let url = second.url();
    let vars = [
        (MODEL, "fixture-model"),
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
    ];
    let mut resumed = Session::launch(&workspace, None, &["--continue"], &vars);
    resumed.shows("Resumed session");
    resumed.shows("notes.txt now says two.");
    resumed.type_until(b"Say hello\r", "Hello, world.");
    resumed.idle();
    resumed.send(b"\x04");
    assert!(resumed.exit().success());
    let body = request_parts(&second.request()).1;
    second.closed();
    assert!(second.finish().is_empty());
    // The prompt and the final answer are there word for word; the read
    // they led to is the summary's.
    let input = shown(&body);
    assert_eq!(input.len(), 4, "{input:?}");
    assert_eq!(input[0], ("user".into(), "Change one to two".into()));
    assert_eq!(input[1].0, "user");
    assert!(
        input[1].1.contains("## Progress\nHello, world."),
        "{input:?}"
    );
    assert_eq!(
        input[2],
        ("assistant".into(), "notes.txt now says two.".into())
    );
    assert_eq!(input[3], ("user".into(), "Say hello".into()));
    assert!(!body.to_string().contains("filler line"));

    // `axio ask` continues the same conversation.
    let third = Server::start(vec![Reply::stream(TEXT)]);
    let output = ask_responses(
        &workspace,
        &third,
        &["--model", "fixture-model", "--continue", "Once more"],
    );
    assert!(output.status.success(), "{output:?}");
    let body = request_parts(&third.request()).1;
    third.closed();
    assert!(third.finish().is_empty());
    let input = shown(&body);
    let kinds: Vec<&str> = input.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(
        kinds,
        ["user", "user", "assistant", "user", "assistant", "user"]
    );
    assert!(
        input[1].1.contains("## Progress\nHello, world."),
        "{input:?}"
    );
    assert_eq!(input[5], ("user".into(), "Once more".into()));
    assert!(!body.to_string().contains("filler line"));
}

#[test]
fn a_resumed_session_compacts_before_its_next_prompt() {
    let workspace = Workspace::new();
    long_notes(&workspace);
    let first = Server::start(vec![Reply::stream(READ), Reply::stream(ANSWER)]);
    let url = first.url();
    let vars = [
        (MODEL, "fixture-model"),
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    session.type_until(b"Change one to two\r", "notes.txt now says two.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    for _ in 0..2 {
        first.request();
        first.closed();
    }
    assert!(first.finish().is_empty());

    let second = Server::start(vec![Reply::stream(TEXT), Reply::stream(TEXT)]);
    let url = second.url();
    let vars = [
        (MODEL, "fixture-model"),
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
    ];
    let mut resumed = Session::launch(&workspace, None, &["--continue"], &vars);
    resumed.shows("Resumed session");
    resumed.type_until(b"/compact\r", "Compacted 3 items");
    resumed.idle();
    // The summary is not shown, so this is the answer.
    resumed.type_until(b"Say hello\r", "Hello, world.");
    resumed.idle();
    resumed.send(b"\x04");
    assert!(resumed.exit().success());
    let summary = request_parts(&second.request()).1;
    second.closed();
    let body = request_parts(&second.request()).1;
    second.closed();
    assert!(second.finish().is_empty());
    assert!(summary.get("tools").is_none(), "the summary request");
    assert!(summary.to_string().contains("filler line"));
    let input = shown(&body);
    let kinds: Vec<&str> = input.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(kinds, ["user", "user", "assistant", "user"]);
    assert!(
        input[1].1.contains("## Progress\nHello, world."),
        "{input:?}"
    );
    assert_eq!(input[3], ("user".into(), "Say hello".into()));
    assert!(!body.to_string().contains("filler line"));
    let records = session_log(&workspace);
    assert_eq!(
        records
            .iter()
            .filter(|record| record["kind"] == "compaction")
            .count(),
        1
    );
}

#[test]
fn branching_before_a_compaction_rebuilds_the_conversation_from_the_log() {
    let workspace = Workspace::new();
    long_notes(&workspace);
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(ANSWER),
        Reply::stream(TEXT),
        Reply::stream(TEXT),
        Reply::stream(TEXT),
    ]);
    let url = server.url();
    let vars = [
        (MODEL, "fixture-model"),
        (DEV_KEY, KEY),
        (ENDPOINT, url.as_str()),
    ];
    let mut session = Session::launch(&workspace, None, &[], &vars);
    session.type_until(b"Change one to two\r", "notes.txt now says two.");
    session.idle();
    session.type_until(b"Say hello\r", "Hello, world.");
    session.idle();
    session.type_until(b"/compact\r", "Compacted 3 items");
    session.idle();
    // The newest prompt was sent before the compaction was recorded.
    session.type_until(b"/branch\r", "Branch before which prompt?");
    session.type_until(b"\r", "Branched before");
    session.type_until(b" again", "› Say hello again");
    session.send(b"\r");
    // The summary is not shown, so this is the second answer on screen.
    session.until("the revised answer", |contents| {
        contents.matches("Hello, world.").count() == 2
    });
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());

    let mut bodies = Vec::new();
    for _ in 0..5 {
        bodies.push(request_parts(&server.request()).1);
        server.closed();
    }
    assert!(server.finish().is_empty());
    assert!(bodies[3].get("tools").is_none(), "the summary request");
    // The branch starts before the checkpoint, so the read is back in
    // full and there is no summary.
    let input = shown(&bodies[4]);
    let kinds: Vec<&str> = input.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "user",
            "function_call",
            "function_call_output",
            "assistant",
            "user"
        ]
    );
    assert_eq!(input[4], ("user".into(), "Say hello again".into()));
    let output = bodies[4]["input"][2]["output"].as_str().unwrap();
    assert!(output.contains("filler line"), "{output}");
    assert!(!bodies[4].to_string().contains("## Ledger"));

    // The checkpoint stays in the log, on the branch it was written on.
    let records = session_log(&workspace);
    assert_eq!(
        records
            .iter()
            .filter(|record| record["kind"] == "compaction")
            .count(),
        1
    );
}

/// A finished session of the workspace's folder, one answered turn per
/// prompt, last written `ago` before now.
fn past_session(workspace: &Workspace, id: &str, prompts: &[&str], ago: Duration) {
    let work = fs::canonicalize(workspace.work()).unwrap();
    let header = json!({"format": 1, "id": id, "created": 0, "workspace": work});
    let mut log = vec![line(0, "session", &header.to_string())];
    for (n, prompt) in prompts.iter().enumerate() {
        let seq = 3 * n as u64 + 1;
        log.push(line(seq, "prompt", &json!({"text": prompt}).to_string()));
        let answer = json!({"type": "message", "text": format!("Answered: {prompt}")});
        log.push(line(seq + 1, "item", &answer.to_string()));
        log.push(line(seq + 2, "commit", "{}"));
    }
    let name = format!("data/sessions/{id}.jsonl");
    workspace.put(&name, &log.concat());
    fs::File::options()
        .write(true)
        .open(workspace.0.join(name))
        .unwrap()
        .set_modified(SystemTime::now() - ago)
        .unwrap();
}

const HOUR: Duration = Duration::from_secs(3_600);

/// The names in the sessions folder, sorted.
fn logs(workspace: &Workspace) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(workspace.data().join("sessions"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".jsonl"))
        .collect();
    names.sort();
    names
}

#[test]
fn resume_lists_this_folders_sessions_and_continues_the_chosen_one() {
    let workspace = Workspace::new();
    past_session(
        &workspace,
        "older",
        &[
            "Fix the \u{1b}[31mresize\ttest\nand its second line",
            "Then the docs",
        ],
        72 * HOUR,
    );
    past_session(&workspace, "newer", &["Add a flag"], 2 * HOUR);
    let elsewhere =
        json!({"format": 1, "id": "elsewhere", "created": 0, "workspace": "/elsewhere"});
    workspace.put(
        "data/sessions/elsewhere.jsonl",
        &[
            line(0, "session", &elsewhere.to_string()),
            line(1, "prompt", r#"{"text":"Not this folder"}"#),
        ]
        .concat(),
    );
    let newer_before = workspace.get("data/sessions/newer.jsonl");
    // Script replies follow the session's requests, one each.
    let reply = r#"[{"text": "Hello from the script.\n"}]"#;
    workspace.put(
        "twice.json",
        &format!(r#"{{"replies": [{reply}, {reply}]}}"#),
    );
    let mut session = Session::start(&workspace, Some(&workspace.0.join("twice.json")));
    // A turn first, so the session left behind has a log and a worker.
    session.type_until(b"First\r", "Hello from the script.");
    session.idle();
    let known = ["elsewhere.jsonl", "newer.jsonl", "older.jsonl"];
    let first = logs(&workspace)
        .into_iter()
        .find(|name| !known.contains(&name.as_str()))
        .unwrap()
        .trim_end_matches(".jsonl")
        .to_owned();
    session.type_until(b"/resume\r", "Resume which session?");
    session.shows("Add a flag");
    // Newest first; when it was last active, its size in turns, and its
    // first prompt on one line with control characters escaped.
    let contents = session.contents();
    let newer = contents.find("2 h ago · 1 turn  · Add a flag");
    let older = contents.find("3 days ago · 2 turns · Fix the <U+001B>[31mresize test …");
    assert!(newer.is_some() && older.is_some(), "{contents}");
    assert!(newer < older, "{contents}");
    assert!(!contents.contains("second line"), "{contents}");
    assert!(!contents.contains("Not this folder"), "{contents}");

    session.send(b"\x1b[B");
    session.type_until(b"\r", "Resumed session older after 2 turns.");
    session.shows("› Then the docs");
    session.shows("Answered: Then the docs");
    // Typed at once, the prompt waits for the left session to close.
    session.send(b"Say hello\r");
    session.until("the second answer", |contents| {
        contents.matches("Hello from the script.").count() == 2
    });
    session.idle();
    // The session left behind is closed while this one goes on.
    assert_unlocked(&workspace, &first);
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(exit_line(&mut session), "older");

    assert_eq!(
        prompts(&records(&workspace, "older")),
        [
            "Fix the \u{1b}[31mresize\ttest\nand its second line",
            "Then the docs",
            "Say hello"
        ]
    );
    assert_eq!(workspace.get("data/sessions/newer.jsonl"), newer_before);
    // The session left behind kept its turn.
    assert_eq!(prompts(&records(&workspace, &first)), ["First"]);
    let mut expected = vec![
        "elsewhere.jsonl".to_owned(),
        format!("{first}.jsonl"),
        "newer.jsonl".into(),
        "older.jsonl".into(),
    ];
    expected.sort();
    assert_eq!(logs(&workspace), expected);
}

#[test]
fn the_picker_shows_no_sessions_one_in_use_and_a_newer_format_and_esc_keeps_the_session() {
    let workspace = Workspace::new();
    let script = fixture("answer.json");
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"/resume\r", "No other session in this folder to resume.");
    session.send(b"\x1b");
    session.until("the picker to close", |contents| {
        !contents.contains("No other session")
    });
    session.type_until(b"Say hello\r", "Hello from the script.");
    session.idle();
    let id = session_log(&workspace)[0]["body"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let newer = newer_log(&workspace, "later");
    past_session(&workspace, "busy", &["Held elsewhere"], HOUR);
    let mut other = Session::launch(&workspace, Some(&script), &["--session", "busy"], &[]);
    other.shows("Resumed session busy");

    // The current session is not listed. The newest row is picked.
    session.type_until(b"/resume\r", "Resume which session?");
    session.shows("Held elsewhere");
    let contents = session.contents();
    assert!(
        contents.contains("newer format · From the future"),
        "{contents}"
    );
    assert!(contents.contains("in use · Held elsewhere"), "{contents}");
    assert_eq!(contents.matches("Say hello").count(), 1, "{contents}");
    session.type_until(b"\r", "That session was written by a newer version of Axio");
    session.send(b"\x1b[B");
    session.type_until(b"\r", "That session is open in another Axio");
    session.type_until(b"busy", "ID busy · 1/1");
    assert!(!session.visible().contains("From the future"));
    session.type_until(b"\r", "That session is open in another Axio");
    session.send(b"\x1b");
    session.until("the picker to close", |contents| {
        !contents.contains("Resume which session?")
    });
    assert!(!session.contents().contains("Resumed session"));
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(exit_line(&mut session), id);

    other.send(b"\x04");
    assert!(other.exit().success());
    assert_eq!(exit_line(&mut other), "busy");
    assert_eq!(workspace.get("data/sessions/later.jsonl"), newer);
    assert_eq!(prompts(&records(&workspace, &id)), ["Say hello"]);
}

#[test]
fn the_picker_keeps_to_narrow_windows_and_lists_the_newest_hundred() {
    let workspace = Workspace::new();
    fs::create_dir_all(workspace.data().join("sessions")).unwrap();
    for n in 0..150_u32 {
        let prompt = format!("Prompt number {n} with words that never fit a narrow window");
        past_session(
            &workspace,
            &format!("s{n:03}"),
            &[&prompt],
            HOUR + Duration::from_secs(60 * u64::from(n)),
        );
    }
    // Listing and choosing open no connection: the server waits its
    // whole bound for one.
    let server = Server::start(vec![Reply::silent()]);
    let mut session = Session::responses(&workspace, &server, &[]);
    session.resize(40, 30);
    session.type_until(b"/resume\r", "Resume which session?");
    session.shows("50 older sessions not listed");
    // Each row is cut to the width rather than wrapped, and the full list
    // keeps the heading on screen.
    session.shows("1 h ago · 1 turn · Prompt number 0 wi…");
    assert_heading(&session);
    for _ in 0..120 {
        session.send(b"\x1b[B");
    }
    session.shows("Prompt number 99 w…");
    assert_heading(&session);
    let contents = session.contents();
    assert!(!contents.contains("Prompt number 100"), "{contents}");
    assert!(!contents.contains("never fit"), "{contents}");
    session.type_until(b"\r", "Resumed session s099");
    // Wide again, so the exit line fits one row.
    session.resize(COLS, ROWS);
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(exit_line(&mut session), "s099");
    let events = server.finish();
    assert!(
        matches!(&events[..], [super::super::server::Event::Failed(_)]),
        "{events:?}"
    );
}

/// The picker's heading is on the visible screen, not only in scrollback.
fn assert_heading(session: &Session) {
    let visible = session.visible();
    assert!(visible.contains("Resume which session?"), "{visible}");
}

#[test]
fn a_full_list_without_older_sessions_keeps_the_heading_on_screen() {
    let workspace = Workspace::new();
    fs::create_dir_all(workspace.data().join("sessions")).unwrap();
    for n in 0..20_u64 {
        past_session(
            &workspace,
            &format!("s{n:02}"),
            &[&format!("Prompt {n}")],
            HOUR + Duration::from_secs(60 * n),
        );
    }
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    session.type_until(b"/resume\r", "Prompt 0");
    session.shows("Enter continues it");
    assert_heading(&session);
    for _ in 0..25 {
        session.send(b"\x1b[B");
    }
    session.shows("Prompt 19");
    assert_heading(&session);
    assert!(!session.contents().contains("older session"));
    session.send(b"\x1b");
    session.until("the picker to close", |contents| {
        !contents.contains("Enter continues it")
    });
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn a_failed_branch_keeps_the_original_history_and_can_be_retried() {
    let workspace = Workspace::new();
    workspace.put(
        "branch-retry.json",
        r#"{"replies":[[{"text":"First reply.\n"}]]}"#,
    );
    let script = workspace.0.join("branch-retry.json");
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Original draft\r", "First reply.");
    session.idle();
    let records = session_log(&workspace);
    let id = records[0]["body"]["id"].as_str().unwrap();
    let path = workspace.data().join(format!("sessions/{id}.jsonl"));
    let moved = path.with_extension("moved");
    session.type_until(b"/branch\r", "Branch before which prompt?");
    // The worker must reread the log, even though its writer is still open.
    fs::rename(&path, &moved).unwrap();
    session.type_until(b"\r", "Could not record the session");
    fs::rename(&moved, &path).unwrap();
    let screen = session.contents();
    assert!(!screen.contains("Branched before"), "{screen}");
    session.type_until(b"/branch\r", "Branch before which prompt?");
    session.type_until(b"\r", "Branched before");
    session.type_until(b" revised", "› Original draft revised");
    session.send(b"\x15\x04");
    assert!(session.exit().success());
}

#[test]
fn activity_details_do_not_follow_the_user_into_a_new_session() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "a draft\n");
    let script = json!({"replies": [
        [{"tool_call": {"id": "read-1", "name": "read_file", "arguments": {"path": "notes.txt"}}}],
        [{"text": "Looked at the notes.\n"}],
    ]});
    workspace.put("details.json", &script.to_string());
    let mut session = Session::start(&workspace, Some(&workspace.0.join("details.json")));
    session.type_until(b"Look\r", "Looked at the notes.");
    session.idle();
    session.type_until(b"/new\r", "Started a new session.");
    session.send(b"\x0f");
    session.until("activity status", |s| {
        s.contains("No activity has finished yet.") || s.contains("Enter shows its details")
    });
    assert!(session.contents().contains("No activity has finished yet."));
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn a_session_from_another_folder_asks_before_it_is_opened() {
    let workspace = Workspace::new();
    workspace.put("one/notes.txt", "one's notes");
    workspace.put("work/notes.txt", "this folder's notes");
    let one = fs::canonicalize(workspace.0.join("one")).unwrap();
    let here = fs::canonicalize(workspace.work()).unwrap();
    let log = bound_log(&workspace, "bound-1", &one);
    workspace.put(
        "reply.json",
        r#"{"replies": [[{"text": "Hello from here.\n"}]]}"#,
    );
    let script = workspace.0.join("reply.json");

    // Declining, or Esc, leaves the session closed and its log as it was.
    for key in [&b"n"[..], b"\x1b"] {
        let mut session = Session::launch(&workspace, Some(&script), &["--session", "bound"], &[]);
        session.shows("Continue session bound-1 in this folder?");
        // Long paths are shortened from the start.
        for folder in [&one, &here] {
            let folder = folder.to_str().unwrap();
            session.shows(&folder[folder.len().saturating_sub(40)..]);
        }
        assert!(!session.contents().contains("Resumed session"));
        std::thread::sleep(AFTER_GUARD);
        session.type_until(key, "stays closed and unchanged");
        // A prompt is refused and kept as the draft.
        session.send(b"Say hello\r");
        session.until("the prompt to be refused", |contents| {
            contents.matches("stays closed and unchanged").count() == 2
        });
        session.type_until(b"\x03", "Ask Axio");
        session.send(b"\x04");
        assert!(session.exit().success());
        assert!(!session.contents().contains("axio --session bound-1\n"));
        assert_eq!(workspace.get("data/sessions/bound-1.jsonl"), log);
    }

    // Its folder has moved: the question says so, and yes continues here.
    fs::rename(workspace.0.join("one"), workspace.0.join("moved")).unwrap();
    let mut session = Session::launch(&workspace, Some(&script), &["--session", "bound-1"], &[]);
    session.shows("That folder no longer exists.");
    std::thread::sleep(AFTER_GUARD);
    session.type_until(b"y", "Resumed session bound-1");
    session.type_until(b"Say hello\r", "Hello from here.");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(exit_line(&mut session), "bound-1");
    let records = records(&workspace, "bound-1");
    assert_eq!(prompts(&records), ["Edit notes.txt", "Say hello"]);
    assert_eq!(records[0]["body"]["workspace"], one.to_str().unwrap());
    assert_eq!(workspace.get("moved/notes.txt"), "one's notes");
    assert_eq!(workspace.get("work/notes.txt"), "this folder's notes");
}

#[test]
fn open_session_ages_advance_without_a_key() {
    let workspace = Workspace::new();
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    past_session(
        &workspace,
        "recent",
        &["Check the time"],
        Duration::from_secs(58),
    );
    session.type_until(b"/resume\r", "Check the time");
    session.shows("1 min ago");
    session.send(b"\x1b");
    session.until("the picker to close", |screen| {
        !screen.contains("Check the time")
    });
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn branching_before_an_old_logs_first_prompt_supplies_the_current_model() {
    let workspace = Workspace::new();
    past_session(&workspace, "older", &["Original"], Duration::ZERO);
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let mut session = Session::responses(&workspace, &server, &["--continue"]);
    session.shows("Resumed session");
    session.type_until(b"/branch\r", "Branch before which prompt?");
    session.type_until(b"\r", "Branched before");
    session.type_until(b" revised\r", "Hello, world.");
    session.idle();
    let (_, body) = request_parts(&server.request());
    server.closed();
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(
        body["input"]
            .to_string()
            .contains("Current model: openai:fixture-model")
    );
    assert!(server.finish().is_empty());
}

#[test]
fn task_progress_updates_in_place_and_follows_the_resumed_branch() {
    let workspace = Workspace::new();
    let plan = |id: &str, first: &str, second: &str| {
        json!([{"tool_call":{
            "id":id, "name":"update_tasks", "arguments":{"tasks":[
                {"title":"Read notes", "status":first},
                {"title":"Check dates", "status":second}
            ]}
        }}])
    };
    let script = json!({"replies":[
        plan("start","active","pending"), [{"text":"Started."}],
        plan("next","done","active"), [{"text":"Progressed."}],
        plan("bad","active","active"), [{"text":"Rejected."}]
    ]});
    workspace.put("tasks.json", &script.to_string());
    let script = workspace.0.join("tasks.json");
    let mut session = Session::launch(&workspace, Some(&script), &[], &[]);
    session.type_until(b"Plan\r", "Started.");
    session.until("the idle task footer", |screen| {
        screen.contains("Tasks 0/2 · Read notes") && !screen.contains("Esc stops")
    });
    assert!(
        session.visible().contains("Tasks 0/2 · Read notes"),
        "{}",
        session.visible()
    );
    session.type_until(b"\x14", "[ ] Check dates");
    session.type_until(b"\x14", "Tasks 0/2 · Read notes");
    session.type_until(b"Advance\r", "Progressed.");
    session.until("the idle task footer", |screen| {
        screen.contains("Tasks 1/2 · Check dates") && !screen.contains("Esc stops")
    });
    assert!(session.visible().contains("Tasks 1/2 · Check dates"));
    assert!(!session.visible().contains("Tasks 0/2"));
    session.type_until(b"Invalid\r", "Rejected.");
    session.until("the idle task footer", |screen| {
        screen.contains("Tasks 1/2 · Check dates") && !screen.contains("Esc stops")
    });
    assert!(session.visible().contains("Tasks 1/2 · Check dates"));
    session.send(b"\x04");
    assert!(session.exit().success());
    let mut session = Session::launch(&workspace, Some(&script), &["--continue"], &[]);
    session.shows("Tasks 1/2 · Check dates");
    session.type_until(b"/tasks\r", "[x] Read notes");
    session.shows("[>] Check dates");
    session.type_until(b"/branch\r", "Branch before which prompt?");
    session.type_until(b"\x1b[B\r", "Branched before");
    session.shows("Tasks 0/2 · Read notes");
    session.type_until(b"\x15/new\r", "Started a new session.");
    session.type_until(b"/tasks\r", "No tasks in this session.");
    session.send(b"\x04");
    assert!(session.exit().success());
}

#[test]
fn denied_task_updates_never_appear_in_the_session() {
    let workspace = Workspace::new();
    workspace.put(
        "tasks.json",
        r#"{"replies":[
        [{"tool_call":{"id":"deny","name":"update_tasks","arguments":{
            "tasks":[{"title":"Do not display this","status":"active"}]}}}],
        [{"text":"Finished."}]
    ]}"#,
    );
    let script = workspace.0.join("tasks.json");
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions":{"deny":["update_tasks"]}}"#,
    );
    let mut session = Session::launch(&workspace, Some(&script), &[], &[]);
    session.type_until(b"Plan\r", "Finished.");
    session.idle();
    session.type_until(b"/tasks\r", "No tasks in this session.");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert!(
        session_log(&workspace)
            .iter()
            .any(|r| r["body"]["call_id"] == "deny" && r["body"]["reason"] == "refused")
    );
    let mut resumed = Session::launch(&workspace, Some(&script), &["--continue"], &[]);
    resumed.type_until(b"/tasks\r", "No tasks in this session.");
    resumed.send(b"\x04");
    assert!(resumed.exit().success());
}

#[test]
fn resume_filters_typeahead_and_paste_by_prompt_and_id_before_switching() {
    let workspace = Workspace::new();
    past_session(&workspace, "red-01", &["Review notes"], HOUR);
    past_session(
        &workspace,
        "blue-02",
        &["Review specs\nCafé release"],
        2 * HOUR,
    );
    past_session(&workspace, "blue-03", &["Document changes"], 3 * HOUR);
    let mut session = Session::start(&workspace, Some(&fixture("answer.json")));
    // The query is in the same read as the command, before the listing returns.
    session.type_until(b"/resume\rBLUE", "Review specs");
    assert!(
        !session.visible().contains("Review notes"),
        "{}",
        session.visible()
    );
    session.shows("Document changes");
    session.type_until(b"\x1b[B", "ID blue-03");
    session.type_until(" CAFÉ".as_bytes(), "ID blue-02");
    assert!(!session.visible().contains("Document changes"));
    session.type_until(b"z\r", "No matching sessions");
    session.type_until(b"\x7f", "ID blue-02");
    session.type_until(b"\x15\x1b[200~red\rnotes\x1b[201~", "ID red-01");
    assert!(!session.visible().contains("Resumed session"));
    session.type_until(b"\x1b", "Ask Axio");
    session.type_until(b"/resume blue-03\r", "ID blue-03");
    session.type_until(b"\r", "Resumed session blue-03");
    session.send(b"\x04");
    assert!(session.exit().success());
    assert_eq!(exit_line(&mut session), "blue-03");
    assert_eq!(logs(&workspace).len(), 3);
}
