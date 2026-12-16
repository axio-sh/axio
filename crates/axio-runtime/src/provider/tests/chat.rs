//! The Chat Completions provider against a loopback server replaying the
//! synthetic streams in `crates/axio-openai/tests/fixtures/chat`. No test
//! reads the environment's keys or uses the network beyond loopback.

use super::*;
use crate::provider::chat::Chat;

const READ: &[u8] = include_bytes!("../../../../axio-openai/tests/fixtures/chat/read-call.sse");
const EDIT: &[u8] = include_bytes!("../../../../axio-openai/tests/fixtures/chat/edit-call.sse");
const ANSWER: &[u8] = include_bytes!("../../../../axio-openai/tests/fixtures/chat/answer.sse");
const TEXT: &[u8] = include_bytes!("../../../../axio-openai/tests/fixtures/chat/text.sse");
const ERROR: &[u8] = include_bytes!("../../../../axio-openai/tests/fixtures/chat/error.sse");
const LENGTH: &[u8] = include_bytes!("../../../../axio-openai/tests/fixtures/chat/length.sse");
const THINK: &[u8] =
    include_bytes!("../../../../axio-openai/tests/fixtures/chat/reasoning-call.sse");

/// A local server's own synthetic key, configured for the endpoint.
const LOCAL_KEY: &str = "synthetic-local-server-key-0123456789";

fn local(server: &Server, key: Option<&str>) -> Chat {
    let key = key.map(|key| Key::new(key).unwrap());
    Chat::local(&server.base(), "fixture-model", key).unwrap()
}

/// Runs a turn with no tools against the server and returns its outcome.
fn ask(runtime: &Runtime, provider: &mut Chat) -> Ended {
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

#[test]
fn a_keyless_local_server_runs_a_file_task_across_three_requests() {
    let folder = Folder::new();
    fs::write(folder.path().join("notes.txt"), "one\n").unwrap();
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(EDIT),
        Reply::stream(ANSWER),
    ]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = local(&server, None);
    let mut files = Files::new(folder.path()).unwrap();
    let tools = Files::tools();
    let (turn, _) = turn();
    let mut text = String::new();
    let ended = turn.run_steps(
        "Change one to two in notes.txt.",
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
    let reported: Vec<_> = provider
        .usage()
        .iter()
        .map(|usage| usage.map(|u| (u.input, u.output, u.cached)))
        .collect();
    assert_eq!(
        reported,
        [
            Some((310, 40, Some(0))),
            Some((420, 52, Some(310))),
            Some((520, 9, Some(420)))
        ]
    );

    let mut requests = Vec::new();
    for _ in 0..3 {
        requests.push(split(&server.request()));
        server.closed();
    }
    for (head, _) in &requests {
        assert!(
            head.starts_with("post /v1/chat/completions http/1.1\r\n"),
            "{head}"
        );
        assert!(head.contains("\r\ncontent-type: application/json"));
        assert!(head.contains("\r\naccept: text/event-stream"));
        assert!(head.contains("\r\nuser-agent: axio/"));
        assert!(!head.contains("authorization"), "{head}");
    }
    let bodies: Vec<Value> = requests
        .iter()
        .map(|(_, body)| serde_json::from_str(body).unwrap())
        .collect();
    for body in &bodies {
        assert_eq!(body["model"], "fixture-model");
        assert_eq!(body["stream"], true);
        assert_eq!(body["stream_options"], json!({"include_usage": true}));
        let names: Vec<_> = body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["function"]["name"].as_str().unwrap())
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
        [json!({"role": "user", "content": "Change one to two in notes.txt."})]
    );
    let second = messages(1);
    assert_eq!(second.len(), 3);
    assert_eq!(
        second[1],
        json!({"role": "assistant", "content": null, "tool_calls": [
            {"id": "call_read", "type": "function",
             "function": {"name": "read_file", "arguments": "{\"path\":\"notes.txt\"}"}}]})
    );
    assert_eq!(second[2]["role"], "tool");
    assert_eq!(second[2]["tool_call_id"], "call_read");
    assert!(second[2]["content"].as_str().unwrap().contains("one"));
    let third = messages(2);
    let roles: Vec<_> = third
        .iter()
        .map(|message| message["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["user", "assistant", "tool", "assistant", "tool"]);
    assert_eq!(third[3]["content"], "Editing notes.txt.");
    assert_eq!(third[3]["tool_calls"][0]["id"], "call_edit");
    // Each request extends the one before it byte for byte.
    for pair in requests.windows(2) {
        let earlier = &pair[0].1;
        let prefix = &earlier[..earlier.len() - "]}".len()];
        assert!(pair[1].1.starts_with(prefix));
    }
    assert!(server.finish().iter().all(|e| !matches!(e, Event::Extra)));
    released(runtime);
}

#[test]
fn a_configured_key_travels_only_in_the_authorization_header() {
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = local(&server, Some(LOCAL_KEY));
    let ended = ask(&runtime, &mut provider);
    assert_eq!(ended.outcome, Ok(()), "{:?}", provider.failure());
    let (head, body) = split(&server.request());
    server.closed();
    assert!(head.contains(&format!(
        "\r\nauthorization: bearer {}",
        LOCAL_KEY.to_ascii_lowercase()
    )));
    assert_eq!(head.matches(&LOCAL_KEY.to_ascii_lowercase()).count(), 1);
    assert!(!body.contains(LOCAL_KEY));
    assert!(!format!("{provider:?}").contains(LOCAL_KEY));
    released(runtime);
}

#[test]
fn sends_the_instructions_and_the_conversation_before_the_prompt() {
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = local(&server, None);
    let history = [
        Entry::Prompt("Read a.txt".into()),
        Entry::Item(Item::Reasoning {
            text: "Never sent back.".into(),
        }),
        Entry::Item(Item::ToolCall {
            call_id: "call_a".into(),
            name: "read_file".into(),
            arguments: r#"{"path":"a.txt"}"#.into(),
        }),
        Entry::Item(Item::ToolResult {
            call_id: "call_a".into(),
            status: Status::Done,
            output: "1\talpha".into(),
        }),
        Entry::Item(Item::Steer {
            text: "Give the value.".into(),
        }),
        Entry::Item(Item::Message {
            text: "It says alpha.".into(),
        }),
        Entry::Summary("## Goal\nRead files.".into()),
    ];
    let (turn, _) = turn();
    let ended = turn.run_steps(
        Prompt {
            instructions: "Follow AGENTS.md.",
            history: &history,
            text: "Say hello.",
        },
        &[],
        1,
        |request, stream| provider.step(&runtime, request, stream),
        |_| unreachable!("no tools"),
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Ok(()), "{:?}", provider.failure());
    assert_eq!(
        ended.items,
        [Item::Message {
            text: "Hello, world. 雪🌱".into()
        }]
    );
    let (_, body) = split(&server.request());
    server.closed();
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body.get("tools"), None);
    assert_eq!(
        body["messages"],
        json!([
            {"role": "system", "content": "Follow AGENTS.md."},
            {"role": "user", "content": "Read a.txt"},
            {"role": "assistant", "content": null, "tool_calls": [
                {"id": "call_a", "type": "function",
                 "function": {"name": "read_file", "arguments": "{\"path\":\"a.txt\"}"}}]},
            {"role": "tool", "tool_call_id": "call_a", "content": "1\talpha"},
            {"role": "user", "content": "Give the value."},
            {"role": "assistant", "content": "It says alpha."},
            {"role": "user", "content": "## Goal\nRead files."},
            {"role": "user", "content": "Say hello."},
        ])
    );
    released(runtime);
}

#[test]
fn classifies_failures_without_bodies_or_the_key() {
    let echo = format!(
        r#"{{"error":{{"message":"Incorrect API key provided: {LOCAL_KEY}","type":"invalid_request_error","code":"invalid_api_key"}}}}"#
    );
    let code = |code: &str| format!(r#"{{"error":{{"message":"{LOCAL_KEY}","code":"{code}"}}}}"#);
    // Some local servers give a numeric code and a type.
    let numeric = r#"{"error":{"code":500,"message":"synthetic","type":"server_error"}}"#;
    let cases = [
        (
            Reply::status(401, "application/json", &echo),
            Failure::Status {
                status: 401,
                class: Class::Authentication,
            },
        ),
        (
            Reply::status(429, "application/json", &code("rate_limit_exceeded")),
            Failure::Status {
                status: 429,
                class: Class::RateLimit,
            },
        ),
        (
            Reply::status(429, "application/json", &code("insufficient_quota")),
            Failure::Status {
                status: 429,
                class: Class::Quota,
            },
        ),
        (
            Reply::status(400, "application/json", &code("context_length_exceeded")),
            Failure::Status {
                status: 400,
                class: Class::ContextLength,
            },
        ),
        (
            Reply::status(404, "text/html", "<p>no</p>"),
            Failure::Status {
                status: 404,
                class: Class::Invalid,
            },
        ),
        (
            Reply::status(500, "application/json", numeric),
            Failure::Status {
                status: 500,
                class: Class::Server,
            },
        ),
        // A server error that blames the request would fail again.
        (
            Reply::status(
                500,
                "application/json",
                r#"{"error":{"code":500,"message":"synthetic","type":"invalid_request_error"}}"#,
            ),
            Failure::Status {
                status: 500,
                class: Class::Invalid,
            },
        ),
        (
            Reply::status(503, "text/plain", "loading model"),
            Failure::Status {
                status: 503,
                class: Class::Overloaded,
            },
        ),
        (
            Reply::status(200, "application/json", "{}"),
            Failure::NotStream,
        ),
        (
            Reply::stream(ERROR),
            Failure::Broken {
                class: Class::Server,
            },
        ),
        (Reply::stream(LENGTH), Failure::Incomplete),
        (Reply::stream(&TEXT[..TEXT.len() / 2]), Failure::Truncated),
        (Reply::stream(b"data: [1]\n\n"), Failure::Protocol),
    ];
    let (replies, expected): (Vec<_>, Vec<_>) = cases.into_iter().unzip();
    let server = Server::start(replies);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = local(&server, Some(LOCAL_KEY)).retries(ONCE);
    for failure in expected {
        let ended = ask(&runtime, &mut provider);
        assert_eq!(ended.outcome, Err(Stop::Provider));
        assert_eq!(provider.failure(), Some(failure));
        for shown in [
            format!("{failure}"),
            format!("{failure:?}"),
            format!("{provider:?}"),
        ] {
            assert!(!shown.contains(LOCAL_KEY), "{shown}");
        }
        server.request();
        server.closed();
    }
    assert!(server.finish().iter().all(|e| !matches!(e, Event::Extra)));
    released(runtime);
}

#[test]
fn never_follows_a_redirect_with_or_without_a_key() {
    for key in [Some(LOCAL_KEY), None] {
        let server = Server::start(vec![
            Reply::status(307, "text/plain", "").header("location", "http://127.0.0.1:9/elsewhere"),
        ]);
        let runtime = Runtime::start(Config::default()).unwrap();
        let mut provider = local(&server, key);
        let ended = ask(&runtime, &mut provider);
        assert_eq!(ended.outcome, Err(Stop::Provider));
        assert_eq!(provider.failure(), Some(Failure::Redirect { status: 307 }));
        server.request();
        server.closed();
        let after = server.finish();
        assert!(
            after.iter().all(|e| !matches!(e, Event::Extra)),
            "{after:?}"
        );
        released(runtime);
    }
}

#[test]
fn a_local_server_must_be_reached_on_a_loopback_address() {
    // Any name will do while it resolves to loopback.
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let resolve: crate::lookup::Resolve = {
        let addr = server.addr;
        Arc::new(move |_, _| Ok(vec![addr]))
    };
    let runtime = Runtime::start(Config {
        resolve,
        ..Config::default()
    })
    .unwrap();
    let base = format!("http://models.test:{}/v1", server.addr.port());
    let mut provider = Chat::local(&base, "fixture-model", None).unwrap();
    assert_eq!(ask(&runtime, &mut provider).outcome, Ok(()));
    let (head, _) = split(&server.request());
    assert!(head.contains(&format!("\r\nhost: models.test:{}", server.addr.port())));
    server.closed();
    released(runtime);

    // A name that resolves beyond loopback is refused before anything is
    // sent, with or without a key.
    let server = Server::start(Vec::new());
    let port = server.addr.port();
    let resolve: crate::lookup::Resolve =
        Arc::new(move |_, _| Ok(vec![([192, 0, 2, 1], port).into()]));
    let runtime = Runtime::start(Config {
        resolve,
        ..Config::default()
    })
    .unwrap();
    for key in [Some(LOCAL_KEY), None] {
        let base = format!("http://localhost:{port}/v1");
        let key = key.map(|key| Key::new(key).unwrap());
        let mut provider = Chat::local(&base, "fixture-model", key).unwrap();
        let ended = ask(&runtime, &mut provider);
        assert_eq!(ended.outcome, Err(Stop::Provider));
        assert_eq!(provider.failure(), Some(Failure::NotLoopback));
        let shown = Failure::NotLoopback.to_string();
        assert!(shown.contains("loopback"), "{shown}");
    }
    assert!(server.finish().is_empty(), "a refused request connected");
    released(runtime);
}

#[test]
fn only_a_local_endpoint_may_use_plain_http() {
    let key = || Some(Key::new(LOCAL_KEY).unwrap());
    for base in [
        "http://127.0.0.1:8080/v1",
        "http://localhost:8080/v1",
        "http://[::1]:8080/v1",
        "http://gateway.example.test/v1",
    ] {
        let refused = Chat::remote(base, "model", key());
        assert_eq!(refused.err(), Some(Failure::Endpoint), "{base}");
    }
    for base in [
        "http://10.0.0.1:8080/v1",
        "http://[::ffff:127.0.0.1]:8080/v1",
        "ftp://127.0.0.1/v1",
        "http://user@127.0.0.1/v1",
        "http://127.0.0.1:8080/v1?key=value",
        "http://127.0.0.1:8080/v1#models",
        "/v1",
    ] {
        assert_eq!(
            Chat::local(base, "model", None).err(),
            Some(Failure::Endpoint),
            "{base}"
        );
        assert_eq!(
            Chat::remote(base, "model", None).err(),
            Some(Failure::Endpoint),
            "{base}"
        );
    }
    for (base, url) in [
        (
            "https://gateway.example.test/v1",
            "https://gateway.example.test/v1/chat/completions",
        ),
        (
            "https://gateway.example.test/v1/",
            "https://gateway.example.test/v1/chat/completions",
        ),
    ] {
        assert_eq!(Chat::remote(base, "model", key()).unwrap().url(), url);
    }
    for (base, url) in [
        (
            "http://127.0.0.1:8080/v1",
            "http://127.0.0.1:8080/v1/chat/completions",
        ),
        (
            "http://llm.test:8080",
            "http://llm.test:8080/chat/completions",
        ),
        (
            "https://localhost:8443/v1",
            "https://localhost:8443/v1/chat/completions",
        ),
    ] {
        assert_eq!(Chat::local(base, "model", None).unwrap().url(), url);
    }
}

#[test]
fn cancels_while_waiting_for_the_response_head() {
    let server = Server::start(vec![Reply::silent()]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = local(&server, None);
    let (turn, cancel) = turn();
    let (ended, waited) = thread::scope(|scope| {
        let canceller = scope.spawn(|| {
            server.request();
            let at = Instant::now();
            cancel.request();
            at
        });
        let ended = turn.run_steps(
            "Say hello.",
            &[],
            4,
            |request, stream| provider.step(&runtime, request, stream),
            |_| unreachable!("no tools"),
            |_| Ok(()),
        );
        let returned = Instant::now();
        let at = canceller.join().unwrap();
        (ended, returned.saturating_duration_since(at))
    });
    assert_eq!(ended.outcome, Err(Stop::Cancelled));
    assert!(waited < BUDGET, "returned {waited:?} after cancellation");
    assert_eq!(provider.failure(), None);
    assert!(server.closed().elapsed() < TAIL);
    released(runtime);
}

/// A synthetic OpenCode Go key and session id. The session id looks like a
/// path, so the tests can show none of it leaves the machine.
const GO_KEY: &str = "synthetic-go-key-0123456789";
const SESSION: &str = "/synthetic/home/project/session-0001";

/// An OpenCode Go provider whose requests go to the loopback server
/// instead of the official endpoint, so no test calls the service.
fn go(server: &Server) -> Chat {
    Chat::opencode_go("synthetic-go-model", Key::new(GO_KEY).unwrap())
        .unwrap()
        .through(&server.base())
}

/// The value of the request head's only `x-opencode-session` header.
fn session_header(head: &str) -> Option<String> {
    let values: Vec<_> = head
        .lines()
        .filter_map(|line| line.strip_prefix("x-opencode-session: "))
        .collect();
    assert!(values.len() <= 1, "{head}");
    values.first().map(|value| (*value).to_owned())
}

#[test]
fn opencode_go_uses_only_its_official_endpoint() {
    let provider = Chat::opencode_go("synthetic-go-model", Key::new(GO_KEY).unwrap()).unwrap();
    assert_eq!(
        provider.url(),
        "https://opencode.ai/inference/go/openai/v1/chat/completions"
    );
    assert!(!format!("{provider:?}").contains(GO_KEY));
    let provider = provider.session(SESSION);
    assert_eq!(
        provider.url(),
        "https://opencode.ai/inference/go/openai/v1/chat/completions"
    );
    assert!(!format!("{provider:?}").contains(SESSION));
    for id in ["", "  "] {
        assert_eq!(
            Chat::opencode_go(id, Key::new(GO_KEY).unwrap()).err(),
            Some(Failure::Request)
        );
    }
}

#[test]
fn opencode_go_sends_a_stable_opaque_session_and_names_axio() {
    let server = Server::start(vec![
        Reply::stream(TEXT),
        Reply::stream(TEXT),
        Reply::stream(TEXT),
    ]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut first = go(&server).session(SESSION);
    let mut again = go(&server).session(SESSION);
    let mut other = go(&server).session("/synthetic/home/project/session-0002");
    let mut heads = Vec::new();
    for provider in [&mut first, &mut again, &mut other] {
        let ended = ask(&runtime, provider);
        assert_eq!(ended.outcome, Ok(()), "{:?}", provider.failure());
        let (head, body) = split(&server.request());
        server.closed();
        assert!(
            head.starts_with("post /v1/chat/completions http/1.1\r\n"),
            "{head}"
        );
        assert!(head.contains("\r\nuser-agent: axio/"), "{head}");
        assert!(head.contains(&format!(
            "\r\nauthorization: bearer {}",
            GO_KEY.to_ascii_lowercase()
        )));
        assert!(!head.contains("synthetic/home"), "{head}");
        assert!(!body.contains("synthetic/home"), "{body}");
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["model"], "synthetic-go-model");
        heads.push(head);
    }
    let sessions: Vec<_> = heads
        .iter()
        .map(|head| session_header(head).expect("a session header"))
        .collect();
    for session in &sessions {
        assert_eq!(session.len(), 32, "{session}");
        assert!(
            session
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "{session}"
        );
    }
    assert_eq!(sessions[0], sessions[1]);
    assert_ne!(sessions[0], sessions[2]);
    assert!(server.finish().iter().all(|e| !matches!(e, Event::Extra)));
    released(runtime);
}

#[test]
fn opencode_go_without_a_session_sends_no_session_header() {
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = go(&server);
    let ended = ask(&runtime, &mut provider);
    assert_eq!(ended.outcome, Ok(()), "{:?}", provider.failure());
    let (head, _) = split(&server.request());
    server.closed();
    assert_eq!(session_header(&head), None);
    assert!(head.contains("\r\nuser-agent: axio/"), "{head}");
    released(runtime);
}

#[test]
fn other_endpoints_never_send_the_session_header() {
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = local(&server, Some(LOCAL_KEY)).session(SESSION);
    let ended = ask(&runtime, &mut provider);
    assert_eq!(ended.outcome, Ok(()), "{:?}", provider.failure());
    let (head, body) = split(&server.request());
    server.closed();
    assert!(!head.contains("x-opencode"), "{head}");
    assert!(!head.contains("synthetic/home"), "{head}");
    assert!(!body.contains("synthetic/home"), "{body}");
    let remote = Chat::remote(
        "https://models.example.test/v1",
        "fixture-model",
        Some(Key::new(LOCAL_KEY).unwrap()),
    )
    .unwrap()
    .session(SESSION);
    assert!(!format!("{remote:?}").contains(SESSION));
    released(runtime);
}

#[test]
fn opencode_go_asks_for_the_output_limit_and_other_endpoints_for_none() {
    let server = Server::start(vec![
        Reply::stream(TEXT),
        Reply::stream(TEXT),
        Reply::stream(TEXT),
    ]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let sent = |provider: &mut Chat| {
        let ended = ask(&runtime, provider);
        assert_eq!(ended.outcome, Ok(()), "{:?}", provider.failure());
        let (_, body) = split(&server.request());
        server.closed();
        serde_json::from_str::<Value>(&body).unwrap()
    };
    let mut provider = go(&server);
    assert_eq!(provider.output_limit(), Some(MAX_OUTPUT_TOKENS));
    assert_eq!(sent(&mut provider)["max_tokens"], 32_768);
    // The limit the two highest reasoning levels bring.
    provider.set_output_limit(65_536);
    assert_eq!(sent(&mut provider)["max_tokens"], 65_536);
    // An endpoint the user defines keeps its server's own limit.
    let mut provider = local(&server, None);
    provider.set_output_limit(65_536);
    assert_eq!(provider.output_limit(), None);
    assert_eq!(sent(&mut provider).get("max_tokens"), None);
    assert!(server.finish().iter().all(|e| !matches!(e, Event::Extra)));
    released(runtime);
}

#[test]
fn opencode_go_never_follows_a_redirect() {
    let server = Server::start(vec![
        Reply::status(307, "text/plain", "").header("location", "http://127.0.0.1:9/elsewhere"),
    ]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = go(&server).session(SESSION);
    let ended = ask(&runtime, &mut provider);
    assert_eq!(ended.outcome, Err(Stop::Provider));
    assert_eq!(provider.failure(), Some(Failure::Redirect { status: 307 }));
    server.request();
    server.closed();
    assert!(server.finish().iter().all(|e| !matches!(e, Event::Extra)));
    released(runtime);
}

/// The reasoning in `reasoning-call.sse`.
const THOUGHT: &str = "The task names notes.txt, so read it first.";

/// Runs a turn that reads `notes.txt` with the file tools, from a reply
/// that reasons before its call, and returns the second request's body.
fn tool_turn(runtime: &Runtime, server: &Server, provider: &mut Chat) -> Value {
    let folder = Folder::new();
    fs::write(folder.path().join("notes.txt"), "one\n").unwrap();
    let mut files = Files::new(folder.path()).unwrap();
    let tools = Files::tools();
    let (turn, _) = turn();
    let ended = turn.run_steps(
        "What does notes.txt say?",
        &tools,
        4,
        |request, stream| provider.step(runtime, request, stream),
        |batch| files.execute(batch),
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Ok(()), "{:?}", provider.failure());
    assert_eq!(ended.steps, 2);
    let (_, first) = split(&server.request());
    server.closed();
    let (_, second) = split(&server.request());
    server.closed();
    let first: Value = serde_json::from_str(&first).unwrap();
    assert!(!first.to_string().contains("reasoning_content"), "{first}");
    serde_json::from_str(&second).unwrap()
}

#[test]
fn opencode_go_sends_a_tool_reply_reasoning_back_in_the_next_request() {
    let server = Server::start(vec![Reply::stream(THINK), Reply::stream(ANSWER)]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let body = tool_turn(&runtime, &server, &mut go(&server));
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(
        messages[1],
        json!({"role": "assistant", "content": null, "reasoning_content": THOUGHT,
               "tool_calls": [{"id": "call_read", "type": "function",
                   "function": {"name": "read_file", "arguments": "{\"path\":\"notes.txt\"}"}}]})
    );
    assert_eq!(messages[2]["role"], "tool");
    assert!(server.finish().iter().all(|e| !matches!(e, Event::Extra)));
    released(runtime);
}

#[test]
fn other_endpoints_never_send_reasoning_back() {
    let server = Server::start(vec![Reply::stream(THINK), Reply::stream(ANSWER)]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let body = tool_turn(&runtime, &server, &mut local(&server, None));
    assert!(!body.to_string().contains("reasoning_content"), "{body}");
    assert!(!body.to_string().contains("read it first"), "{body}");
    assert_eq!(
        body["messages"][1],
        json!({"role": "assistant", "content": null,
               "tool_calls": [{"id": "call_read", "type": "function",
                   "function": {"name": "read_file", "arguments": "{\"path\":\"notes.txt\"}"}}]})
    );
    assert!(server.finish().iter().all(|e| !matches!(e, Event::Extra)));
    released(runtime);
}

/// The reasoning of earlier turns goes back too, but only in a request
/// that declares tools: without them the model does not use it.
#[test]
fn opencode_go_sends_earlier_reasoning_back_only_with_tools() {
    let history = [
        Entry::Prompt("Read a.txt".into()),
        Entry::Item(Item::Reasoning {
            text: "Read it.".into(),
        }),
        Entry::Item(Item::ToolCall {
            call_id: "call_a".into(),
            name: "read_file".into(),
            arguments: r#"{"path":"a.txt"}"#.into(),
        }),
        Entry::Item(Item::ToolResult {
            call_id: "call_a".into(),
            status: Status::Done,
            output: "1\talpha".into(),
        }),
        Entry::Item(Item::Reasoning {
            text: "Answer.".into(),
        }),
        Entry::Item(Item::Message {
            text: "It says alpha.".into(),
        }),
    ];
    let server = Server::start(vec![Reply::stream(TEXT), Reply::stream(TEXT)]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = go(&server);
    let tools = Files::tools();
    for declared in [&tools[..], &[]] {
        let (turn, _) = turn();
        let ended = turn.run_steps(
            Prompt {
                instructions: "",
                history: &history,
                text: "Say hello.",
            },
            declared,
            1,
            |request, stream| provider.step(&runtime, request, stream),
            |_| unreachable!("no calls"),
            |_| Ok(()),
        );
        assert_eq!(ended.outcome, Ok(()), "{:?}", provider.failure());
        let (_, body) = split(&server.request());
        server.closed();
        let body: Value = serde_json::from_str(&body).unwrap();
        let messages = &body["messages"];
        if declared.is_empty() {
            assert!(!body.to_string().contains("reasoning_content"), "{body}");
        } else {
            assert_eq!(messages[1]["reasoning_content"], "Read it.");
            assert_eq!(messages[3]["reasoning_content"], "Answer.");
        }
        assert_eq!(messages[1]["tool_calls"][0]["id"], "call_a");
        assert_eq!(messages[3]["content"], "It says alpha.");
        assert_eq!(
            messages[4],
            json!({"role": "user", "content": "Say hello."})
        );
    }
    assert!(server.finish().iter().all(|e| !matches!(e, Event::Extra)));
    released(runtime);
}
