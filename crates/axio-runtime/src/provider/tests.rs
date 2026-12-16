//! The provider against a loopback server replaying the synthetic streams
//! in `crates/axio-openai/tests/fixtures`. No test reads the environment's
//! key or uses the network beyond loopback.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use axio_core::{Ended, Entry, Event as Turned, Item, Prompt, Status, Tool, turn};
use serde_json::{Value, json};

use super::*;
use crate::Config;
use crate::files::Files;

mod anthropic;
mod chat;
mod plan;
mod retry;
mod server;

use server::{BOUND, Event, Reply, Server};

const READ: &[u8] = include_bytes!("../../../axio-openai/tests/fixtures/read-call.sse");
const EDIT: &[u8] = include_bytes!("../../../axio-openai/tests/fixtures/edit-call.sse");
const ANSWER: &[u8] = include_bytes!("../../../axio-openai/tests/fixtures/answer.sse");
const TEXT: &[u8] = include_bytes!("../../../axio-openai/tests/fixtures/text.sse");
const ERROR: &[u8] = include_bytes!("../../../axio-openai/tests/fixtures/error.sse");
const INCOMPLETE: &[u8] = include_bytes!("../../../axio-openai/tests/fixtures/incomplete.sse");

/// A synthetic key. Tests assert it reaches nothing but the header.
const KEY: &str = "sk-synthetic-provider-test-0123456789";
/// From cancellation to the turn's return.
const BUDGET: Duration = Duration::from_millis(100);
/// From cancellation to the server seeing the connection close.
const TAIL: Duration = Duration::from_secs(1);
const GRACE: Duration = Duration::from_secs(1);
/// One attempt per request, for tests that classify a failure rather than
/// send it again.
const ONCE: Policy = Policy {
    attempts: 1,
    ..Policy::DEFAULT
};

fn provider(server: &Server) -> Responses {
    Responses::new("fixture-model", Key::new(KEY).unwrap())
        .endpoint(&server.url())
        .unwrap()
}

/// A private folder removed on drop.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!(
            "axio-provider-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        Folder(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn released(runtime: Runtime) {
    let started = Instant::now();
    while runtime.exchanges() > 0 {
        assert!(started.elapsed() < TAIL, "an exchange is still running");
        thread::sleep(Duration::from_millis(1));
    }
    runtime.shutdown(GRACE).expect("nothing outlives shutdown");
}

/// The request's head, lower-cased, and its JSON body.
fn split(request: &str) -> (String, String) {
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    (head.to_ascii_lowercase(), body.to_owned())
}

/// Runs a turn with no tools against the server and returns its outcome.
fn ask(runtime: &Runtime, provider: &mut Responses) -> Ended {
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
fn sends_the_instructions_and_the_conversation_before_the_prompt() {
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = provider(&server).cache_key("session-1");
    let history = [
        Entry::Prompt("Read a.txt".into()),
        Entry::Item(Item::Reasoning {
            text: "No encrypted content to replay.".into(),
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
    let (_, body) = split(&server.request());
    server.closed();
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["instructions"], "Follow AGENTS.md.");
    assert_eq!(
        body["input"],
        json!([
            {"type":"message", "role":"user", "content":"Read a.txt"},
            {"type":"function_call", "call_id":"call_a", "name":"read_file",
             "arguments":"{\"path\":\"a.txt\"}"},
            {"type":"function_call_output", "call_id":"call_a", "output":"1\talpha"},
            {"type":"message", "role":"assistant", "content":"It says alpha."},
            {"type":"message", "role":"user", "content":"## Goal\nRead files."},
            {"type":"message", "role":"user", "content":"Say hello."},
        ])
    );
    released(runtime);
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
    let mut provider = provider(&server).cache_key("session-1").reasoning(true);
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
    for (head, body) in &requests {
        assert!(
            head.starts_with("post /v1/responses http/1.1\r\n"),
            "{head}"
        );
        assert!(head.contains("\r\ncontent-type: application/json"));
        assert!(head.contains("\r\naccept: text/event-stream"));
        assert!(head.contains("\r\nuser-agent: axio/"));
        assert!(head.contains(&format!(
            "\r\nauthorization: bearer {}",
            KEY.to_ascii_lowercase()
        )));
        assert_eq!(head.matches(&KEY.to_ascii_lowercase()).count(), 1);
        assert!(!body.contains(KEY));
    }
    let bodies: Vec<Value> = requests
        .iter()
        .map(|(_, body)| serde_json::from_str(body).unwrap())
        .collect();
    for body in &bodies {
        assert_eq!(body["model"], "fixture-model");
        assert_eq!(body["prompt_cache_key"], "session-1");
        assert_eq!(
            (&body["store"], &body["stream"]),
            (&json!(false), &json!(true))
        );
        assert_eq!(body["include"], json!(["reasoning.encrypted_content"]));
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
    let input = |n: usize| bodies[n]["input"].as_array().unwrap().clone();
    assert_eq!(
        input(0),
        [json!({"type":"message", "role":"user", "content":"Change one to two in notes.txt."})]
    );
    let second = input(1);
    assert_eq!(second.len(), 4);
    assert_eq!(
        second[1],
        json!({"type":"reasoning", "id":"rs_read", "encrypted_content":"synthetic-encrypted-reasoning-2",
               "summary":[{"type":"summary_text", "text":"Reading the file first."}]})
    );
    assert_eq!(
        second[2],
        json!({"type":"function_call", "call_id":"call_read", "name":"read_file",
               "arguments":"{\"path\":\"notes.txt\"}"})
    );
    assert_eq!(second[3]["type"], "function_call_output");
    assert_eq!(second[3]["call_id"], "call_read");
    assert!(second[3]["output"].as_str().unwrap().contains("one"));
    let third = input(2);
    let types: Vec<_> = third
        .iter()
        .map(|item| item["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        [
            "message",
            "reasoning",
            "function_call",
            "function_call_output",
            "reasoning",
            "message",
            "function_call",
            "function_call_output"
        ]
    );
    assert_eq!(
        third[4]["encrypted_content"],
        "synthetic-encrypted-reasoning-3"
    );
    assert_eq!(third[5]["role"], "assistant");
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
fn a_later_turn_sends_the_earlier_turns_before_its_prompt() {
    let server = Server::start(vec![Reply::stream(TEXT)]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut provider = provider(&server).reasoning(true);
    let history = [
        Entry::Prompt("Read notes.txt.".into()),
        // Reasoning from an earlier turn has no encrypted content to send.
        Entry::Item(Item::Reasoning {
            text: "Reading it.".into(),
        }),
        Entry::Item(Item::ToolCall {
            call_id: "call_read".into(),
            name: "read_file".into(),
            arguments: r#"{"path":"notes.txt"}"#.into(),
        }),
        Entry::Item(Item::ToolResult {
            call_id: "call_read".into(),
            status: Status::Interrupted,
            output: "may have partly run".into(),
        }),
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
        body["input"],
        json!([
            {"type":"message", "role":"user", "content":"Read notes.txt."},
            {"type":"function_call", "call_id":"call_read", "name":"read_file",
             "arguments":"{\"path\":\"notes.txt\"}"},
            {"type":"function_call_output", "call_id":"call_read", "output":"may have partly run"},
            {"type":"message", "role":"assistant", "content":"It says one."},
            {"type":"message", "role":"user", "content":"Say hello."},
        ])
    );
    released(runtime);
}

#[test]
fn classifies_failures_without_bodies_or_the_key() {
    let echo = format!(
        r#"{{"error":{{"message":"Incorrect API key provided: {KEY}","type":"invalid_request_error","code":"invalid_api_key"}}}}"#
    );
    let code = |code: &str| format!(r#"{{"error":{{"message":"{KEY}","code":"{code}"}}}}"#);
    let refusal = String::from_utf8(TEXT.to_vec()).unwrap().replacen(
        r#""type":"output_text","annotations":[],"logprobs":[],"text":"""#,
        r#""type":"refusal","refusal":"""#,
        1,
    );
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
            Reply::status(500, "application/json", "{}"),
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
                &format!(
                    r#"{{"error":{{"message":"{KEY}","type":"invalid_request_error","code":"unsupported_value"}}}}"#
                ),
            ),
            Failure::Status {
                status: 500,
                class: Class::Invalid,
            },
        ),
        (
            Reply::status(503, "text/plain", "busy"),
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
        (Reply::stream(INCOMPLETE), Failure::Incomplete),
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
    let after = server.finish();
    assert!(
        after.iter().all(|e| !matches!(e, Event::Extra)),
        "{after:?}"
    );
    released(runtime);
}

#[test]
fn refuses_plain_http_beyond_loopback() {
    let key = || Key::new(KEY).unwrap();
    for url in [
        "http://api.example.test/v1/responses",
        "http://10.0.0.1/v1/responses",
        "http://[::ffff:127.0.0.1]/v1/responses",
        "ftp://127.0.0.1/v1/responses",
        "http://user@127.0.0.1/v1/responses",
        "/v1/responses",
    ] {
        let refused = Responses::new("model", key()).endpoint(url);
        assert_eq!(refused.err(), Some(Failure::Endpoint), "{url}");
    }
    for url in [
        "https://gateway.example.test/v1/responses",
        "http://127.0.0.1:8080/v1/responses",
        "http://127.8.9.10/v1/responses",
        "http://[::1]:8080/v1/responses",
        "http://LocalHost:11434/v1/responses",
    ] {
        assert!(
            Responses::new("model", key()).endpoint(url).is_ok(),
            "{url}"
        );
    }
    assert_eq!(Responses::new("model", key()).endpoint, ENDPOINT);
}

#[test]
fn a_plain_http_endpoint_must_connect_to_loopback() {
    // The name passes the endpoint check, and the address it resolves to
    // is checked again before connecting.
    let server = Server::start(Vec::new());
    let port = server.addr.port();
    let resolve: crate::lookup::Resolve =
        Arc::new(move |_, _| Ok(vec![([192, 0, 2, 1], port).into()]));
    let runtime = Runtime::start(Config {
        resolve,
        ..Config::default()
    })
    .unwrap();
    let mut provider = Responses::new("fixture-model", Key::new(KEY).unwrap())
        .endpoint(&format!("http://localhost:{port}/v1/responses"))
        .unwrap();
    let ended = ask(&runtime, &mut provider);
    assert_eq!(ended.outcome, Err(Stop::Provider));
    assert_eq!(provider.failure(), Some(Failure::NotLoopback));
    assert!(server.finish().is_empty(), "a refused request connected");
    released(runtime);
}

#[test]
fn reads_the_key_only_from_its_variable() {
    let mut asked = Vec::new();
    let key = Key::named(KEY_VARIABLE, |name| {
        asked.push(name.to_owned());
        Some(KEY.into())
    })
    .unwrap();
    assert_eq!(asked, [KEY_VARIABLE]);
    assert!(!format!("{key:?}").contains(KEY));
    assert_eq!(Key::named(KEY_VARIABLE, |_| None).err(), Some(Failure::Key));
    for bad in ["", "two words", "line\nbreak", "é"] {
        assert_eq!(
            Key::named(KEY_VARIABLE, |_| Some(bad.into())).err(),
            Some(Failure::Key)
        );
    }
}

/// Runs a turn while another thread cancels it once `ready` returns, and
/// returns the outcome with the time from cancellation to return.
fn cancelled(
    runtime: &Runtime,
    provider: &mut Responses,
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
    let closed = server.closed().elapsed();
    assert!(closed < TAIL);
    released(runtime);
}

#[test]
fn cancels_while_reading_the_body() {
    // Through the first text delta, and part of the next event.
    let text = std::str::from_utf8(TEXT).unwrap();
    let first = text.find("\"delta\":\"Hello\"").unwrap();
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
    let release = release;
    let mut provider = Responses::new("fixture-model", Key::new(KEY).unwrap())
        .endpoint("http://localhost:9/v1/responses")
        .unwrap();
    let (ended, waited) = cancelled(
        &runtime,
        &mut provider,
        move || started.recv_timeout(BOUND).unwrap(),
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Err(Stop::Cancelled));
    assert!(waited < BUDGET, "returned {waited:?} after cancellation");
    drop(release);
    released(runtime);
}

#[test]
fn a_reply_cut_off_mid_call_never_runs_the_call() {
    let text = std::str::from_utf8(READ).unwrap();
    let cut = text.find(r#""delta":"th\""#).unwrap();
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
