//! Runs the CLI against local Responses API fixtures. No model is called.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

const KEY: &str = "fixture-responses-key";
const TEXT: &str = r#"data: {"type":"response.output_text.delta","delta":"Hel"}

data: {"type":"response.output_text.delta","delta":"lo"}

data: {"type":"response.output_item.done","item":{"type":"message","content":[{"type":"output_text","text":"Hello"}]}}

data: {"type":"response.completed","response":{"usage":{"input_tokens":12,"input_tokens_details":{"cached_tokens":3},"output_tokens":5}}}

"#;
const TOOL: &str = r#"data: {"type":"response.output_item.added","item":{"type":"function_call","name":"Bash"}}

data: {"type":"response.function_call_arguments.delta","delta":"{\"command\":\"echo response-tool\"}"}

data: {"type":"response.output_item.done","item":{"type":"function_call","call_id":"call_1","name":"Bash","arguments":"{\"command\":\"echo response-tool\"}"}}

data: {"type":"response.completed","response":{"usage":{"input_tokens":2,"output_tokens":1}}}

"#;

struct Home(PathBuf);

impl Home {
    fn new(name: &str, settings: Value) -> Self {
        let home = Self(
            std::env::temp_dir().join(format!("axio-responses-{name}-{}", std::process::id())),
        );
        std::fs::create_dir_all(home.0.join("work")).unwrap();
        std::fs::write(home.0.join("auth.json"), settings.to_string()).unwrap();
        home
    }

    fn run(&self, env: &[(&str, &str)]) -> (bool, Vec<Value>) {
        let output = Command::new(env!("CARGO_BIN_EXE_axio"))
            .args([
                "--no-session",
                "--no-project-config",
                "--profile",
                "minimal",
                "-m",
                "responses/fixture",
                "-p",
                "--output-format",
                "stream-json",
                "--permission-mode",
                "bypassPermissions",
                "say hi",
            ])
            .current_dir(self.0.join("work"))
            .env("AXIO_HOME", &self.0)
            .env_remove("RESPONSES_BASE_URL")
            .env_remove("RESPONSES_API_KEY")
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let lines = String::from_utf8(output.stdout).unwrap();
        let events = lines
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        (output.status.success(), events)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn serve(replies: Vec<(u16, &str, &str)>) -> (String, Receiver<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/gateway/v1/", listener.local_addr().unwrap());
    let replies: Vec<_> = replies
        .into_iter()
        .map(|(status, headers, body)| (status, headers.to_owned(), body.to_owned()))
        .collect();
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        for (status, headers, body) in replies {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let responses_path = line == "POST /gateway/v1/responses HTTP/1.1\r\n";
            let mut length = 0;
            let mut authenticated = false;
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse().unwrap();
                    }
                    if name.eq_ignore_ascii_case("authorization") {
                        authenticated = value.trim() == format!("Bearer {KEY}");
                    }
                }
            }
            let mut request = vec![0; length];
            reader.read_exact(&mut request).unwrap();
            if !responses_path || !authenticated {
                let (status, body) = if responses_path {
                    (403, "expected the endpoint's bearer key")
                } else {
                    (404, "expected POST /gateway/v1/responses")
                };
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                break;
            }
            let request: Value = serde_json::from_slice(&request).unwrap();
            assert_eq!(request["model"], "fixture");
            assert_eq!(request["stream"], true);
            send.send(request).unwrap();
            write!(
                stream,
                "HTTP/1.1 {status} X\r\ncontent-type: text/event-stream\r\n{headers}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    (base, receive)
}

#[test]
fn streams_text_and_usage_with_an_environment_key() {
    let (base, requests) = serve(vec![(200, "", TEXT)]);
    let home = Home::new("text", json!({}));
    let (ok, events) = home.run(&[("RESPONSES_BASE_URL", &base), ("RESPONSES_API_KEY", KEY)]);
    assert!(ok, "{events:?}");
    assert_eq!(events[1], json!({"type":"text","text":"Hel"}));
    assert_eq!(events[2], json!({"type":"text","text":"lo"}));
    let result = events.last().unwrap();
    assert_eq!(result["text"], "Hello");
    assert_eq!(result["usage"]["input"], 9);
    assert_eq!(result["usage"]["output"], 5);
    assert_eq!(result["usage"]["cacheRead"], 3);
    assert_eq!(requests.try_recv().unwrap()["input"][0]["role"], "user");
}

#[test]
fn returns_tool_output_with_the_original_call_id_using_saved_auth() {
    let (base, requests) = serve(vec![(200, "", TOOL), (200, "", TEXT)]);
    let home = Home::new("tool", json!({"responses":{"baseUrl":base,"apiKey":KEY}}));
    let (ok, events) = home.run(&[]);
    assert!(ok, "{events:?}");
    assert_eq!(events[1]["type"], "tool");
    assert_eq!(events[1]["name"], "Bash");
    assert_eq!(events[2]["type"], "tool_end");
    assert_eq!(events[2]["ok"], true);
    assert_eq!(events.last().unwrap()["text"], "Hello");

    let first = requests.try_recv().unwrap();
    assert!(first["tools"].as_array().unwrap().iter().any(|tool| {
        tool["type"] == "function" && tool["name"] == "Bash" && tool["parameters"].is_object()
    }));
    let second = requests.try_recv().unwrap();
    let input = second["input"].as_array().unwrap();
    assert!(input.iter().any(|item| {
        item["type"] == "function_call" && item["call_id"] == "call_1" && item["name"] == "Bash"
    }));
    assert!(input.iter().any(|item| {
        item["type"] == "function_call_output"
            && item["call_id"] == "call_1"
            && item["output"].as_str().unwrap().trim() == "response-tool"
    }));
}

fn assert_error(home: &Home, env: &[(&str, &str)], expected: &[&str]) {
    let (ok, events) = home.run(env);
    assert!(!ok, "{events:?}");
    let error = events.last().unwrap();
    assert_eq!(error["type"], "error");
    let message = error["message"].as_str().unwrap();
    assert!(!message.contains(KEY), "the error contains the bearer key");
    for text in expected {
        assert!(message.contains(text), "expected {text:?} in {message:?}");
    }
}

#[test]
fn names_the_key_setting_on_401() {
    let body = json!({"error":{"message":format!("invalid key {KEY}")}}).to_string();
    let (base, _requests) = serve(vec![(401, "", &body)]);
    let home = Home::new(
        "unauthorized",
        json!({"responses":{"baseUrl":base,"apiKey":KEY}}),
    );
    assert_error(&home, &[], &["401", "RESPONSES_API_KEY", "auth.json"]);
}

#[test]
fn names_the_settings_for_invalid_configuration() {
    let (base, _requests) = serve(vec![(401, "", "")]);
    let home = Home::new("settings", json!({"responses":{"baseUrl":base}}));
    assert_error(&home, &[], &["RESPONSES_API_KEY", "auth.json"]);
    assert_error(
        &home,
        &[
            ("RESPONSES_BASE_URL", "http://127.0.0.1?not-a-base"),
            ("RESPONSES_API_KEY", KEY),
        ],
        &["RESPONSES_BASE_URL", "auth.json"],
    );
}

#[test]
fn refuses_to_follow_a_redirect_from_the_configured_endpoint() {
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let location = format!(
        "Location: http://{}/responses\r\n",
        other.local_addr().unwrap()
    );
    let (base, _requests) = serve(vec![(307, &location, "")]);
    let home = Home::new(
        "redirect",
        json!({"responses":{"baseUrl":base,"apiKey":KEY}}),
    );
    assert_error(&home, &[], &["307", "RESPONSES_BASE_URL"]);
    other.set_nonblocking(true).unwrap();
    match other.accept() {
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
        _ => panic!("the CLI contacted the redirect destination"),
    }
}
