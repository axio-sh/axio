//! `axio -p --output-format json|stream-json` as a real process, against a
//! local server that plays written replies. No model is called.

use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

const SAYS_HI: &str = concat!(
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"},\"finish_reason\":null}]}\n\n",
    "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    "data: [DONE]\n\n"
);

const RUNS_ECHO: &str = concat!(
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"Bash\",\"arguments\":\"{\\\"command\\\":\\\"echo out\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
    "data: [DONE]\n\n"
);

/// Answers one request after another with `replies`, each a whole HTTP
/// response body with its status line's code.
fn serve(listener: TcpListener, replies: Vec<(u16, &'static str)>) {
    std::thread::spawn(move || {
        for (status, body) in replies {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
            }
            let mut sent = vec![0; length];
            reader.read_exact(&mut sent).unwrap();
            let kind = if status == 200 {
                "text/event-stream"
            } else {
                "application/json"
            };
            let mut stream = stream;
            write!(
                stream,
                "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
}

/// A home whose only provider is the local server, and the folder to run in.
fn home(name: &str, port: u16) -> PathBuf {
    let home = std::env::temp_dir().join(format!("axio-print-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("work")).unwrap();
    std::fs::write(
        home.join("auth.json"),
        format!(r#"{{"filed": {{"baseUrl": "http://127.0.0.1:{port}/v1", "apiKey": "k"}}}}"#),
    )
    .unwrap();
    home
}

fn axio(home: &PathBuf, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_axio"))
        .args([
            "-p",
            "--no-session",
            "--no-project-config",
            "--profile",
            "minimal",
        ])
        .args(["-m", "filed/m"])
        .args(args)
        .current_dir(home.join("work"))
        .env("AXIO_HOME", home)
        .env("NO_COLOR", "1")
        .env_remove("FILED_API_KEY")
        .env_remove("FILED_BASE_URL")
        .env_remove("AXIO_MODEL")
        .env_remove("AXIO_PROFILE")
        .env_remove("AXIO_PERMISSION_MODE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

fn lines(out: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON ({e}): {l}")))
        .collect()
}

#[test]
fn json_prints_the_answer_as_one_object() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let home = home("json", listener.local_addr().unwrap().port());
    serve(listener, vec![(200, SAYS_HI)]);
    let out = axio(&home, &["--output-format", "json", "say hi"]);
    let got = lines(&out);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0]["type"], "result");
    assert_eq!(got[0]["text"], "hi");
    assert_eq!(got[0]["model"], "filed/m");
    assert_eq!(got[0]["session"], Value::Null);
    assert!(got[0]["usage"]["output"].is_u64(), "{got:?}");
    assert!(out.status.success());
}

#[test]
fn stream_json_prints_each_step_as_a_line() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let home = home("stream", listener.local_addr().unwrap().port());
    serve(listener, vec![(200, RUNS_ECHO), (200, SAYS_HI)]);
    let out = axio(
        &home,
        &[
            "--output-format",
            "stream-json",
            "--permission-mode",
            "bypassPermissions",
            "run it",
        ],
    );
    let got = lines(&out);
    let kinds: Vec<&str> = got.iter().map(|l| l["type"].as_str().unwrap()).collect();
    assert_eq!(
        kinds,
        ["start", "tool", "tool_end", "text", "result"],
        "{got:?}"
    );
    assert_eq!(got[0]["model"], "filed/m");
    assert_eq!(got[1]["name"], "Bash");
    assert_eq!(got[1]["input"]["command"], "echo out");
    assert_eq!(got[2]["ok"], true);
    assert!(got[2]["text"].as_str().unwrap().contains("out"), "{got:?}");
    assert_eq!(got[3]["text"], "hi");
    assert_eq!(got[4]["text"], "hi");
    assert!(out.status.success());
}

#[test]
fn json_reports_a_refused_call() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let home = home("refused", listener.local_addr().unwrap().port());
    serve(listener, vec![(200, RUNS_ECHO), (200, SAYS_HI)]);
    let out = axio(&home, &["--output-format", "json", "run it"]);
    let got = lines(&out);
    assert_eq!(got.len(), 1, "{got:?}");
    let refused = got[0]["refused"].as_array().unwrap();
    assert_eq!(refused.len(), 1, "{got:?}");
    assert_eq!(refused[0]["name"], "Bash");
    assert!(
        refused[0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("not run:"),
        "{got:?}"
    );
}

#[test]
fn json_reports_a_failure_as_an_error_object() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let home = home("error", listener.local_addr().unwrap().port());
    serve(listener, vec![(401, r#"{"error":{"message":"bad key"}}"#)]);
    let out = axio(&home, &["--output-format", "json", "say hi"]);
    let got = lines(&out);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0]["type"], "error");
    assert!(
        got[0]["message"].as_str().unwrap().contains("401"),
        "{got:?}"
    );
    assert!(!out.status.success());
}

#[test]
fn an_unknown_output_format_is_refused() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let home = home("unknown", listener.local_addr().unwrap().port());
    let out = axio(&home, &["--output-format", "yaml", "say hi"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("text, json or stream-json"), "{err}");
    assert!(out.stdout.is_empty());
    assert!(!out.status.success());
}
