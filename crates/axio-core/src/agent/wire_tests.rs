//! The bytes a fixture session sends to each provider: a turn with the
//! whole history, the compaction request and the turn after it. They are
//! checked against recordings in `wire/`; GOLDEN_UPDATE=1 records them again.

use super::*;
use crate::provider::Usage;
use crate::testserve::serve;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;

struct Quiet;
impl FrontEnd for Quiet {
    fn event(&mut self, _: Event<'_>) {}
}

fn opaque(provider: &str, value: Value) -> Block {
    Block::Opaque {
        provider: provider.into(),
        value,
    }
}

fn text(t: &str) -> Block {
    Block::Text { text: t.into() }
}

/// Every kind of block, in both roles, with text that needs escaping.
fn history() -> Vec<Message> {
    vec![
        Message::User {
            content: vec![
                text(
                    "Fix the \"parser\" in src/a.rs\nand run tests ✓ — naïve 😀 \u{1} </tag> \\ /",
                ),
                Block::Image {
                    media_type: "image/png".into(),
                    data: "iVBORw0KGgo=".into(),
                },
                text(""),
                text("second paragraph\ttab"),
            ],
        },
        Message::Assistant {
            content: vec![
                opaque(
                    "anthropic",
                    json!({"type": "thinking", "thinking": "plan", "signature": "sig"}),
                ),
                opaque(
                    "chatgpt",
                    json!({"type": "reasoning", "id": "rs_1", "encrypted_content": "enc", "summary": []}),
                ),
                text("I'll read it."),
                Block::ToolCall {
                    id: "call_1".into(),
                    name: "Read".into(),
                    input: json!({"path": "src/a.rs", "limit": 20, "z": null, "a": [1.5, true]}),
                },
                Block::ToolCall {
                    id: "call_2".into(),
                    name: "Bash".into(),
                    input: Value::String("{\"command\":\"cargo test\"".into()),
                },
            ],
        },
        Message::User {
            content: vec![
                Block::ToolResult {
                    id: "call_1".into(),
                    output: "fn main() {}\n// sixty lines\u{7f}\r\n".into(),
                    is_error: false,
                },
                Block::ToolResult {
                    id: "call_2".into(),
                    output: "error: test failed\n".into(),
                    is_error: true,
                },
            ],
        },
        Message::Assistant {
            content: vec![Block::ToolCall {
                id: "call_3".into(),
                name: "Odd".into(),
                input: json!([1, 2]),
            }],
        },
        Message::User {
            content: vec![
                Block::ToolResult {
                    id: "call_3".into(),
                    output: "é".repeat(2_100),
                    is_error: false,
                },
                text("and keep going"),
            ],
        },
        Message::Assistant {
            content: vec![
                opaque(
                    "anthropic",
                    json!({"type": "server_tool_use", "id": "srv_1", "name": "web_search", "input": {"query": "q"}}),
                ),
                opaque(
                    "anthropic",
                    json!({"type": "web_search_tool_result", "tool_use_id": "srv_1", "content": []}),
                ),
                text("It was "),
                text("1916"),
                opaque(
                    "anthropic",
                    json!({"type": "axio_citations", "citations": [{"type": "web_search_result_location", "url": "https://e.x", "title": "E", "cited_text": "1916"}]}),
                ),
                text(", in Petoskey."),
            ],
        },
    ]
}

fn tools() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "Read".into(),
            description: "Reads a file.".into(),
            schema: json!({"type": "object", "properties": {"path": {"type": "string"}, "limit": {"type": "integer"}}, "required": ["path"]}),
        },
        ToolSpec {
            name: "Bash".into(),
            description: "Runs a command.".into(),
            schema: json!({"type": "object", "properties": {"command": {"type": "string"}}}),
        },
    ]
}

const REPLIES: [&str; 3] = ["done", "<summary>the summary</summary>", "done again"];

fn fixture(model: &str) -> Agent {
    let mut a = Agent::new(
        Model::parse(model),
        std::env::temp_dir(),
        "You are \"axio\".\nBe brief ✓".into(),
    );
    a.tools = tools();
    a.messages = history();
    a
}

/// A turn, the compaction and the turn after it.
fn run(a: &mut Agent) {
    a.prompt("next", &mut Quiet).unwrap();
    assert!(a.compact("manual", &mut Quiet).unwrap());
    a.prompt("after", &mut Quiet).unwrap();
}

fn check(name: &str, requests: &[Vec<u8>]) {
    assert_eq!(requests.len(), 3, "{name}");
    let got = requests.join(&b"\n=====\n"[..]);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/agent/wire")
        .join(name);
    if std::env::var("GOLDEN_UPDATE").as_deref() == Ok("1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &got).unwrap();
    }
    let want = std::fs::read(&path).unwrap();
    assert!(
        got == want,
        "{name} changed:\n{}",
        String::from_utf8_lossy(&got)
    );
}

/// Records each request's body as the provider module would send it.
fn recorded(model: &str, wire: fn(&Request) -> Vec<u8>, setup: impl FnOnce(&mut Agent)) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let mut a = fixture(model);
    setup(&mut a);
    a.complete = Arc::new(move |req, _| {
        let mut log = log.lock().unwrap();
        log.push(wire(req));
        Ok(Reply {
            content: vec![text(REPLIES[log.len() - 1])],
            stop: Stop::EndTurn,
            usage: Usage::default(),
        })
    });
    run(&mut a);
    let name = format!("{}.json", model.split('/').next().unwrap());
    check(&name, &seen.lock().unwrap());
}

#[test]
fn chat_completions_requests_are_the_recorded_bytes() {
    let n = Arc::new(AtomicUsize::new(0));
    let server = serve(move |_| {
        let reply = REPLIES[n.fetch_add(1, Ordering::Relaxed)];
        let stream = format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({"choices": [{"delta": {"content": reply}, "finish_reason": "stop"}]})
        );
        format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{stream}",
            stream.len()
        )
    });
    // SAFETY: names only this test reads.
    unsafe {
        std::env::set_var("WIRE_GOLDEN_BASE_URL", &server.base);
        std::env::set_var("WIRE_GOLDEN_API_KEY", "k-wire");
    }
    let mut a = fixture("wire-golden/model-1");
    a.effort = Some("high".into());
    run(&mut a);
    let port = server.base.rsplit(':').next().unwrap().to_string();
    let requests: Vec<Vec<u8>> = server
        .raw
        .lock()
        .unwrap()
        .iter()
        .map(|r| {
            String::from_utf8(r.clone())
                .unwrap()
                .replace(&format!("127.0.0.1:{port}"), "127.0.0.1:PORT")
                .into_bytes()
        })
        .collect();
    check("chat-completions.http", &requests);
}

#[test]
fn anthropic_requests_are_the_recorded_bytes() {
    recorded(
        "anthropic/claude-opus-5-5",
        provider::anthropic::wire_body,
        |a| {
            a.effort = Some("max".into());
            a.fast = true;
            a.modules.websearch = true;
        },
    );
}

#[test]
fn responses_requests_are_the_recorded_bytes() {
    recorded("chatgpt/gpt-5.5", provider::responses::wire_body, |a| {
        a.effort = Some("max".into());
    });
}

#[test]
fn opencode_requests_are_the_recorded_bytes() {
    recorded("opencode-go/glm-5.3", provider::openai::wire_body, |a| {
        a.effort = Some("low".into());
    });
}
