//! The Messages provider against a loopback server replaying the synthetic
//! streams in `crates/axio-anthropic/tests/fixtures`. No test reads the
//! environment's key or uses the network beyond loopback.

use super::*;
use crate::provider::anthropic::{ENDPOINT, KEY_VARIABLE, Messages, Usage, VERSION};

const READ: &[u8] = include_bytes!("../../../../axio-anthropic/tests/fixtures/read-call.sse");
const EDIT: &[u8] = include_bytes!("../../../../axio-anthropic/tests/fixtures/edit-call.sse");
const ANSWER: &[u8] = include_bytes!("../../../../axio-anthropic/tests/fixtures/answer.sse");
const TEXT: &[u8] = include_bytes!("../../../../axio-anthropic/tests/fixtures/text.sse");
const ERROR: &[u8] = include_bytes!("../../../../axio-anthropic/tests/fixtures/error.sse");
const MAX_TOKENS: &[u8] =
    include_bytes!("../../../../axio-anthropic/tests/fixtures/max-tokens.sse");

/// A synthetic key. Tests assert it reaches nothing but its header.
const KEY: &str = "sk-ant-synthetic-provider-test-0123456789";

fn provider(server: &Server) -> Messages {
    let url = server.url().replace("/v1/responses", "/v1/messages");
    Messages::new("fixture-model", Key::new(KEY).unwrap())
        .endpoint(&url)
        .unwrap()
}

/// Runs a turn with no tools against the server and returns its outcome.
fn ask(runtime: &Runtime, provider: &mut Messages) -> Ended {
    let (turn, _) = turn();
    turn.run_steps(
        "Say hello.",
        &[],
        4,
        |request, stream| provider.step(runtime, request, stream),
        |_| unreachable!("no tools"),
        |_| Ok(()),
    )
}

fn usage(input: u64, output: u64, cached: u64, written: u64) -> Option<Usage> {
    Some(Usage {
        input,
        output,
        total: input + output,
        cached: Some(cached),
        cache_write: Some(written),
    })
}

#[test]
fn runs_a_file_task_across_three_requests() {
    let folder = Folder::new();
    fs::write(folder.path().join("notes.txt"), "one\n").unwrap();
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(EDIT),
        Reply::stream(ANSWER),
    ]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = provider(&server);
    let mut files = Files::new(folder.path()).unwrap();
    let tools = Files::tools();
    let (turn, _) = turn();
    let mut text = String::new();
    let ended = turn.run_steps(
        Prompt {
            instructions: "Be brief.",
            text: "Change one to two in notes.txt.",
            ..Prompt::default()
        },
        &tools,
        10,
        |request, stream| provider.step(&runtime, request, stream),
        |batch| files.execute(batch),
        |event| {
            if let Turned::ItemDelta {
                kind: axio_core::Kind::Message,
                delta,
                ..
            } = event
            {
                text.push_str(delta);
            }
            Ok(())
        },
    );
    assert_eq!(ended.outcome, Ok(()), "{:?}", provider.failure());
    assert_eq!(ended.steps, 3);
    assert_eq!(text, "Editing notes.txt.notes.txt now says two.");
    assert_eq!(
        fs::read_to_string(folder.path().join("notes.txt")).unwrap(),
        "two\n"
    );
    let kinds: Vec<_> = ended
        .items
        .iter()
        .map(|item| match item {
            Item::ToolResult { status, .. } => format!("{:?} {status:?}", item.kind()),
            _ => format!("{:?}", item.kind()),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "Reasoning",
            "ToolCall",
            "ToolResult Done",
            "Reasoning",
            "Message",
            "ToolCall",
            "ToolResult Done",
            "Message"
        ]
    );
    assert_eq!(
        provider.usage(),
        [
            usage(310, 40, 0, 300),
            usage(420, 52, 310, 100),
            usage(520, 9, 420, 90)
        ]
    );

    let mut requests = Vec::new();
    for _ in 0..3 {
        requests.push(split(&server.request()));
        server.closed();
    }
    let key = KEY.to_ascii_lowercase();
    for (head, body) in &requests {
        assert!(head.starts_with("post /v1/messages http/1.1\r\n"), "{head}");
        assert!(head.contains("\r\ncontent-type: application/json"));
        assert!(head.contains("\r\naccept: text/event-stream"));
        assert!(head.contains("\r\nuser-agent: axio/"));
        assert!(head.contains(&format!("\r\nanthropic-version: {VERSION}")));
        assert!(head.contains(&format!("\r\nx-api-key: {key}")));
        assert!(!head.contains("authorization"));
        assert_eq!(head.matches(&key).count(), 1);
        assert!(!body.contains(KEY));
    }
    let bodies: Vec<Value> = requests
        .iter()
        .map(|(_, body)| serde_json::from_str(body).unwrap())
        .collect();
    for body in &bodies {
        assert_eq!(body["model"], "fixture-model");
        assert_eq!(body["stream"], true);
        assert_eq!(body["max_tokens"], 32_768);
        let ephemeral = json!({"type":"ephemeral"});
        assert_eq!(body["cache_control"], ephemeral);
        assert_eq!(body["system"][0]["text"], "Be brief.");
        assert_eq!(body["system"][0]["cache_control"], ephemeral);
        let names: Vec<_> = body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "read_file",
                "edit_file",
                "write_file",
                "find_files",
                "search_files"
            ]
        );
    }
    let messages = |n: usize| bodies[n]["messages"].as_array().unwrap().clone();
    assert_eq!(
        messages(0),
        [
            json!({"role":"user", "content":[{"type":"text", "text":"Change one to two in notes.txt."}]})
        ]
    );
    let second = messages(1);
    assert_eq!(second.len(), 3);
    assert_eq!(
        second[1],
        json!({"role":"assistant", "content":[
            {"type":"thinking", "thinking":"Reading the file first.",
             "signature":"synthetic-signature-read"},
            {"type":"tool_use", "id":"toolu_read", "name":"read_file",
             "input":{"path":"notes.txt"}}]})
    );
    let result = &second[2]["content"][0];
    assert_eq!(result["type"], "tool_result");
    assert_eq!(result["tool_use_id"], "toolu_read");
    assert!(result["content"].as_str().unwrap().contains("one"));
    assert_eq!(result.get("is_error"), None);
    let third = messages(2);
    let roles: Vec<_> = third.iter().map(|m| m["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["user", "assistant", "user", "assistant", "user"]);
    let types: Vec<_> = third[3]["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|block| block["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["thinking", "text", "tool_use"]);
    assert_eq!(
        third[3]["content"][0]["signature"],
        "synthetic-signature-edit"
    );
    // Each request extends the one before it byte for byte.
    for pair in requests.windows(2) {
        let earlier = &pair[0].1;
        let prefix = &earlier[..earlier.len() - "]}".len()];
        assert!(pair[1].1.starts_with(prefix));
    }
    assert!(server.finish().iter().all(|e| !matches!(e, Event::Extra)));
    released(runtime);
}

/// Earlier turns come before the prompt without their thinking, which
/// carries no signature once its turn is over. A prompt after a turn that
/// ended in tool results joins their user message, after them.
#[test]
fn a_later_turn_sends_the_earlier_turns_before_its_prompt() {
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = provider(&server);
    let history = [
        Entry::Prompt("Read notes.txt.".into()),
        Entry::Item(Item::Reasoning {
            text: "Reading it.".into(),
        }),
        Entry::Item(Item::ToolCall {
            call_id: "toolu_read".into(),
            name: "read_file".into(),
            arguments: r#"{"path":"notes.txt"}"#.into(),
        }),
        Entry::Item(Item::ToolResult {
            call_id: "toolu_read".into(),
            status: Status::Interrupted,
            output: "may have partly run".into(),
        }),
        Entry::Item(Item::Steer {
            text: "Check the path.".into(),
        }),
        Entry::Prompt("Try again.".into()),
        Entry::Item(Item::Message {
            text: "It says one.".into(),
        }),
    ];
    let (turn, _) = turn();
    let ended = turn.run_steps(
        Prompt {
            history: &history,
            text: "Say hello.",
            ..Prompt::default()
        },
        &[],
        4,
        |request, stream| provider.step(&runtime, request, stream),
        |_| unreachable!("no tools"),
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Ok(()), "{:?}", provider.failure());
    let (_, body) = split(&server.request());
    server.closed();
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        body["messages"],
        json!([
            {"role":"user", "content":[{"type":"text", "text":"Read notes.txt."}]},
            {"role":"assistant", "content":[{"type":"tool_use", "id":"toolu_read",
             "name":"read_file", "input":{"path":"notes.txt"}}]},
            {"role":"user", "content":[
                {"type":"tool_result", "tool_use_id":"toolu_read",
                 "content":"may have partly run", "is_error":true},
                {"type":"text", "text":"Check the path."},
                {"type":"text", "text":"Try again."}]},
            {"role":"assistant", "content":[{"type":"text", "text":"It says one."}]},
            {"role":"user", "content":[{"type":"text", "text":"Say hello."}]},
        ])
    );
    // No instructions, no system prompt.
    assert_eq!(body.get("system"), None);
    released(runtime);
}

/// The instructions become the system prompt, which ends the stable prefix
/// and carries its cache marker. A summary is user text like a prompt, so
/// the messages still alternate, and tool results still lead the user
/// message that answers them.
#[test]
fn sends_the_instructions_and_a_compacted_conversation() {
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = provider(&server);
    let history = [
        Entry::Prompt("Read a.txt".into()),
        Entry::Item(Item::Message {
            text: "It says alpha.".into(),
        }),
        Entry::Summary("## Goal\nRead files.".into()),
        Entry::Prompt("Read b.txt".into()),
        Entry::Item(Item::Reasoning {
            text: "No signature to replay.".into(),
        }),
        Entry::Item(Item::ToolCall {
            call_id: "toolu_b".into(),
            name: "read_file".into(),
            arguments: r#"{"path":"b.txt"}"#.into(),
        }),
        Entry::Item(Item::ToolResult {
            call_id: "toolu_b".into(),
            status: Status::Interrupted,
            output: "may have partly run".into(),
        }),
    ];
    let tools = Files::tools();
    let (turn, _) = turn();
    let ended = turn.run_steps(
        Prompt {
            instructions: "Follow AGENTS.md.",
            history: &history,
            text: "Say hello.",
        },
        &tools,
        1,
        |request, stream| provider.step(&runtime, request, stream),
        |_| unreachable!("the reply has no calls"),
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Ok(()), "{:?}", provider.failure());
    let (_, body) = split(&server.request());
    server.closed();
    let body: Value = serde_json::from_str(&body).unwrap();
    let ephemeral = json!({"type":"ephemeral"});
    assert_eq!(
        body["system"],
        json!([{"type":"text", "text":"Follow AGENTS.md.", "cache_control":ephemeral}])
    );
    let declared = body["tools"].as_array().unwrap();
    assert!(
        declared
            .iter()
            .all(|tool| tool.get("cache_control").is_none())
    );
    assert_eq!(
        body["messages"],
        json!([
            {"role":"user", "content":[{"type":"text", "text":"Read a.txt"}]},
            {"role":"assistant", "content":[{"type":"text", "text":"It says alpha."}]},
            {"role":"user", "content":[
                {"type":"text", "text":"## Goal\nRead files."},
                {"type":"text", "text":"Read b.txt"}]},
            {"role":"assistant", "content":[{"type":"tool_use", "id":"toolu_b",
             "name":"read_file", "input":{"path":"b.txt"}}]},
            {"role":"user", "content":[
                {"type":"tool_result", "tool_use_id":"toolu_b",
                 "content":"may have partly run", "is_error":true},
                {"type":"text", "text":"Say hello."}]},
        ])
    );
    released(runtime);
}

#[test]
fn classifies_failures_without_bodies_or_the_key() {
    let error = |kind: &str| {
        format!(
            r#"{{"type":"error","error":{{"type":"{kind}","message":"Synthetic {KEY}"}},"request_id":"req_synthetic"}}"#
        )
    };
    let status = |status, class| Failure::Status { status, class };
    let refusal = String::from_utf8(MAX_TOKENS.to_vec())
        .unwrap()
        .replace("\"max_tokens\"", "\"refusal\"");
    let cases = [
        (
            Reply::status(401, "application/json", &error("authentication_error")),
            status(401, Class::Authentication),
        ),
        (
            Reply::status(403, "application/json", &error("permission_error")),
            status(403, Class::Authentication),
        ),
        (
            Reply::status(429, "application/json", &error("rate_limit_error")),
            status(429, Class::RateLimit),
        ),
        (
            Reply::status(402, "application/json", &error("billing_error")),
            status(402, Class::Quota),
        ),
        (
            Reply::status(400, "application/json", &error("invalid_request_error")),
            status(400, Class::Invalid),
        ),
        (
            Reply::status(404, "application/json", &error("not_found_error")),
            status(404, Class::Invalid),
        ),
        (
            Reply::status(413, "application/json", &error("request_too_large")),
            status(413, Class::Invalid),
        ),
        (
            Reply::status(500, "application/json", &error("api_error")),
            status(500, Class::Server),
        ),
        // A server error that blames the request would fail again.
        (
            Reply::status(500, "application/json", &error("invalid_request_error")),
            status(500, Class::Invalid),
        ),
        (
            Reply::status(529, "application/json", &error("overloaded_error")),
            status(529, Class::Overloaded),
        ),
        (
            Reply::status(200, "application/json", "{}"),
            Failure::NotStream,
        ),
        (
            Reply::stream(ERROR),
            Failure::Broken {
                class: Class::Overloaded,
            },
        ),
        (Reply::stream(MAX_TOKENS), Failure::Incomplete),
        (Reply::stream(refusal.as_bytes()), Failure::Refusal),
        (Reply::stream(&TEXT[..TEXT.len() / 2]), Failure::Truncated),
        (Reply::stream(b"data: {}\n\n"), Failure::Protocol),
    ];
    let (replies, expected): (Vec<_>, Vec<_>) = cases.into_iter().unzip();
    let server = Server::start(replies);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = provider(&server).retries(ONCE);
    for failure in expected {
        let ended = ask(&runtime, &mut provider);
        assert_eq!(ended.outcome, Err(Stop::Provider));
        assert_eq!(provider.failure(), Some(failure));
        for shown in [
            format!("{failure}"),
            format!("{failure:?}"),
            format!("{provider:?}"),
        ] {
            assert!(!shown.contains(KEY), "{shown}");
        }
        server.request();
        server.closed();
    }
    assert!(server.finish().iter().all(|e| !matches!(e, Event::Extra)));
    released(runtime);
}

#[test]
fn never_follows_a_redirect_with_the_key() {
    let server = Server::start(vec![
        Reply::status(307, "text/plain", "").header("location", "http://127.0.0.1:9/elsewhere"),
    ]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = provider(&server);
    let ended = ask(&runtime, &mut provider);
    assert_eq!(ended.outcome, Err(Stop::Provider));
    assert_eq!(provider.failure(), Some(Failure::Redirect { status: 307 }));
    server.request();
    server.closed();
    assert!(server.finish().iter().all(|e| !matches!(e, Event::Extra)));
    released(runtime);
}

#[test]
fn refuses_plain_http_beyond_loopback_and_reads_only_its_variable() {
    let key = || Key::new(KEY).unwrap();
    for url in [
        "http://api.example.test/v1/messages",
        "http://user@127.0.0.1/v1/messages",
        "/v1/messages",
    ] {
        let refused = Messages::new("model", key()).endpoint(url);
        assert_eq!(refused.err(), Some(Failure::Endpoint), "{url}");
    }
    for url in [
        "https://gateway.example.test/v1/messages",
        "http://127.0.0.1:8080/v1/messages",
        "http://LocalHost:8080/v1/messages",
    ] {
        assert!(Messages::new("model", key()).endpoint(url).is_ok(), "{url}");
    }
    assert!(ENDPOINT.starts_with("https://"));

    let mut asked = Vec::new();
    let found = Key::named(KEY_VARIABLE, |name| {
        asked.push(name.to_owned());
        Some(KEY.into())
    });
    assert!(found.is_ok());
    assert_eq!(asked, ["ANTHROPIC_API_KEY"]);
    assert_eq!(Key::named(KEY_VARIABLE, |_| None).err(), Some(Failure::Key));
}

/// Runs a turn while another thread cancels it once `ready` returns, and
/// returns the outcome with the time from cancellation to return.
fn cancelled(
    runtime: &Runtime,
    provider: &mut Messages,
    ready: impl FnOnce() + Send,
    emit: impl FnMut(Turned<'_>) -> std::io::Result<()>,
) -> (Ended, Duration) {
    let (turn, cancel) = turn();
    thread::scope(|scope| {
        let canceller = scope.spawn(move || {
            ready();
            let at = Instant::now();
            cancel.request();
            at
        });
        let ended = turn.run_steps(
            "Say hello.",
            &[],
            4,
            |request, stream| provider.step(runtime, request, stream),
            |_| unreachable!("no tools"),
            emit,
        );
        let returned = Instant::now();
        let at = canceller.join().unwrap();
        (ended, returned.saturating_duration_since(at))
    })
}

#[test]
fn cancels_during_name_lookup() {
    let (entered, started) = mpsc::channel();
    let (release, gate) = mpsc::channel::<()>();
    let gate = std::sync::Mutex::new(gate);
    let resolve: crate::lookup::Resolve = Arc::new(move |_, _| {
        let _ = entered.send(());
        let _ = gate.lock().unwrap().recv_timeout(BOUND);
        Err(std::io::Error::other("released"))
    });
    let runtime = Runtime::start(Config {
        resolve,
        ..Config::default()
    })
    .unwrap();
    let mut provider = Messages::new("fixture-model", Key::new(KEY).unwrap())
        .endpoint("http://localhost:9/v1/messages")
        .unwrap();
    let (ended, waited) = cancelled(
        &runtime,
        &mut provider,
        move || started.recv_timeout(BOUND).unwrap(),
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Err(Stop::Cancelled));
    assert!(waited < BUDGET, "returned {waited:?} after cancellation");
    assert_eq!(provider.failure(), None);
    drop(release);
    released(runtime);
}

#[test]
fn cancels_while_waiting_for_the_response_head() {
    let server = Server::start(vec![Reply::silent()]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = provider(&server);
    let (ended, waited) = cancelled(
        &runtime,
        &mut provider,
        || {
            server.request();
        },
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Err(Stop::Cancelled));
    assert!(waited < BUDGET, "returned {waited:?} after cancellation");
    assert_eq!(provider.failure(), None);
    assert!(server.closed().elapsed() < TAIL);
    released(runtime);
}

#[test]
fn cancels_while_reading_the_body() {
    // Through the first text delta, and part of the next event.
    let text = std::str::from_utf8(TEXT).unwrap();
    let first = text.find("\"text\":\"Hello\"").unwrap();
    let sent = first + text[first..].find("\n\n").unwrap() + 40;
    let server = Server::start(vec![Reply::stream(TEXT).stall_after(sent)]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = provider(&server);
    let (delivered, seen) = mpsc::channel();
    let mut completed = Vec::new();
    let (ended, waited) = cancelled(
        &runtime,
        &mut provider,
        move || {
            seen.recv_timeout(BOUND).unwrap();
        },
        |event| {
            match event {
                Turned::ItemDelta { delta, .. } => delivered.send(delta.to_owned()).unwrap(),
                Turned::ItemCompleted { item, stop, .. } => completed.push((item.clone(), stop)),
                _ => {}
            }
            Ok(())
        },
    );
    assert_eq!(ended.outcome, Err(Stop::Cancelled));
    assert!(waited < BUDGET, "returned {waited:?} after cancellation");
    assert_eq!(
        completed,
        [(
            Item::Message {
                text: "Hello".into()
            },
            Some(Stop::Cancelled)
        )]
    );
    assert_eq!(provider.failure(), None);
    assert!(server.closed().elapsed() < TAIL);
    released(runtime);
}

#[test]
fn a_reply_cut_off_mid_call_never_runs_the_call() {
    let text = std::str::from_utf8(READ).unwrap();
    let cut = text.find("tes.txt").unwrap();
    let server = Server::start(vec![Reply::stream(&READ[..cut])]);
    let runtime = Runtime::start(Config::default()).unwrap();
    // Only the attempt that breaks off; a call it cut never runs.
    let mut provider = provider(&server).retries(ONCE);
    let tools = [Tool::new(
        "read_file",
        "",
        json!({"type":"object"}),
        axio_core::Effect::ReadOnly,
    )
    .unwrap()];
    let (turn, _) = turn();
    let ended = turn.run_steps(
        "Read it.",
        &tools,
        4,
        |request, stream| provider.step(&runtime, request, stream),
        |_| unreachable!("a cut-off call never runs"),
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Err(Stop::Provider));
    assert_eq!(provider.failure(), Some(Failure::Truncated));
    assert!(
        matches!(
            ended.items.last(),
            Some(Item::ToolResult {
                status: Status::NotRun(_),
                ..
            })
        ),
        "{:?}",
        ended.items
    );
    server.request();
    server.closed();
    released(runtime);
}
