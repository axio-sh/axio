//! Extra front-end captures taken from main at 5923b33.
//! AXIO_ADAPTER_GOLDEN_UPDATE=1 records only these new snapshots.

use super::*;
use std::process::{Child, ExitStatus};
use std::thread::JoinHandle;

struct Model {
    running: mpsc::Sender<()>,
    server: JoinHandle<String>,
    port: u16,
}

impl Model {
    fn start(replies: Vec<String>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (running, exited) = mpsc::channel();
        let server = std::thread::spawn(move || serve(listener, &replies, exited));
        Self {
            running,
            server,
            port,
        }
    }

    fn finish(self) -> String {
        drop(self.running);
        self.server.join().unwrap()
    }
}

fn sse(events: &[Value]) -> String {
    let mut body = String::new();
    for event in events {
        writeln!(body, "data: {event}\n").unwrap();
    }
    body.push_str("data: [DONE]\n\n");
    body
}

fn calls(calls: &[(&str, &str, Value)]) -> String {
    let mut events = Vec::new();
    for (index, (id, name, input)) in calls.iter().enumerate() {
        let input = input.to_string();
        // Split each call's input between provider deltas.
        events.push(json!({"choices": [{"delta": {"tool_calls": [
            {"index": index, "id": id, "function": {"name": name, "arguments": "{"}}
        ]}}]}));
        events.push(json!({"choices": [{"delta": {"tool_calls": [
            {"index": index, "function": {"arguments": &input[1..]}}
        ]}}]}));
    }
    events.push(
        json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}],
                       "usage": {"prompt_tokens": 20, "completion_tokens": 4}}),
    );
    sse(&events)
}

fn answer() -> String {
    sse(&[
        json!({"choices": [{"delta": {"content": "**Done.**\n"}}]}),
        json!({"choices": [{"delta": {"content": "A \"quoted\" λ.\n"}}]}),
        json!({"choices": [{"delta": {}, "finish_reason": "stop"}],
               "usage": {"prompt_tokens": 36, "completion_tokens": 7,
                         "prompt_tokens_details": {"cached_tokens": 8}}}),
    ])
}

struct Fixture {
    temp: Temp,
    home: PathBuf,
    work: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = Temp::new();
        for dir in [
            "axio-home",
            "work",
            "home",
            "tmp",
            "config",
            "cache",
            "data",
            "state",
        ] {
            fs::create_dir(temp.0.join(dir)).unwrap();
        }
        let home = temp.0.join("axio-home");
        let work = temp.0.join("work");
        fs::write(work.join("note.txt"), "cedar\n").unwrap();
        Self { temp, home, work }
    }

    fn command(&self, model: &Model) -> Command {
        let mut command = fixture_command(&self.temp.0, &self.home, &self.work, model.port);
        command
            .env("AXIO_MODEL", "golden/fixture")
            .env("AXIO_CONTEXT_WINDOW", "8192")
            .env("AXIO_PERMISSION_MODE", "default")
            .env("NO_COLOR", "1");
        command
    }

    fn normalize(&self, raw: &str) -> String {
        normalize_json(raw, &self.home, &self.work)
    }
}

fn compare(name: &str, actual: &str) {
    snapshot(
        name,
        actual,
        std::env::var("AXIO_ADAPTER_GOLDEN_UPDATE").as_deref() == Ok("1"),
    );
}

struct Process {
    child: Child,
    output: Receiver<String>,
    trace: String,
    stderr: PathBuf,
}

impl Process {
    fn spawn(fixture: &Fixture, mut command: Command) -> Self {
        let stderr = fixture.temp.0.join("stderr");
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(fs::File::create(&stderr).unwrap())
            .spawn()
            .unwrap();
        let pipe = child.stdout.take().unwrap();
        let (tx, output) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(pipe);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || tx.send(line).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            output,
            trace: String::new(),
            stderr,
        }
    }

    fn send(&mut self, message: Value) {
        let input = self.child.stdin.as_mut().unwrap();
        writeln!(input, "{message}").unwrap();
        input.flush().unwrap();
    }

    fn until(&mut self, predicate: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + LIMIT;
        loop {
            let line = self
                .output
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|e| {
                    panic!(
                        "{e}: {}\n{}",
                        self.trace,
                        fs::read_to_string(&self.stderr).unwrap()
                    )
                });
            self.trace.push_str(&line);
            let frame: Value = serde_json::from_str(&line).unwrap();
            if predicate(&frame) {
                return frame;
            }
        }
    }

    fn finish(mut self) -> (ExitStatus, String, String) {
        self.child.stdin.take();
        let deadline = Instant::now() + LIMIT;
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "axio timed out: {}", self.trace);
            std::thread::sleep(POLL);
        };
        for line in &self.output {
            self.trace.push_str(&line);
        }
        (
            status,
            std::mem::take(&mut self.trace),
            fs::read_to_string(&self.stderr).unwrap(),
        )
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn print_trace() -> String {
    let mut trace = String::new();
    for (format, failure) in [
        ("text", false),
        ("json", false),
        ("stream-json", false),
        ("stream-json", true),
    ] {
        let fixture = Fixture::new();
        let replies = if failure {
            vec![sse(&[json!({"error": {"message": "fixture error"}})])]
        } else {
            vec![
                calls(&[
                    ("read", "Read", json!({"file_path": "note.txt"})),
                    ("bash", "Bash", json!({"command": "echo refused"})),
                ]),
                answer(),
            ]
        };
        let model = Model::start(replies);
        let mut command = fixture.command(&model);
        command.args([
            "--no-session",
            "--no-project-config",
            "--profile",
            "minimal",
            "-p",
        ]);
        if format != "text" {
            command.args(["--output-format", format]);
        }
        command.arg("Check @note.txt");
        let (status, stdout, stderr) = Process::spawn(&fixture, command).finish();
        model.finish();
        // Escape the two streams independently so even CRs and trailing blanks are visible.
        writeln!(
            trace,
            "{format} (exit {}):\nstdout {}\nstderr {}",
            status.code().unwrap(),
            json!(fixture.normalize(&stdout)),
            json!(fixture.normalize(&stderr))
        )
        .unwrap();
    }
    trace
}

#[test]
#[cfg(feature = "tui")]
fn golden_print_adapters() {
    compare("print.txt", &print_trace());
}

#[test]
#[cfg(not(feature = "tui"))]
fn golden_cli_only_print_adapters() {
    let trace = print_trace();
    let json = trace.find("\njson (").unwrap() + 1;
    let (text, protocols) = trace.split_at(json);
    compare("print-cli-text.txt", text);

    let legacy = include_str!("print.txt").replace("\r\n", "\n");
    let json = legacy.find("\njson (").unwrap() + 1;
    assert_eq!(protocols, &legacy[json..]);
}

fn rpc(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn acp_answer(process: &mut Process, ask: &Value, choice: &str) {
    process.send(json!({"jsonrpc": "2.0", "id": ask["id"], "result": {
        "outcome": {"outcome": "selected", "optionId": choice}
    }}));
}

#[test]
fn golden_acp_turns() {
    let fixture = Fixture::new();
    let model = Model::start(vec![
        calls(&[
            (
                "write",
                "Write",
                json!({"file_path": "new.txt", "content": "river\n"}),
            ),
            (
                "edit",
                "Edit",
                json!({"file_path": "note.txt", "old_string": "cedar", "new_string": "willow"}),
            ),
        ]),
        answer(),
        calls(&[("bash", "Bash", json!({"command": "sleep 20"}))]),
    ]);
    let mut command = fixture.command(&model);
    command.args(["acp", "--profile", "minimal"]);
    let mut acp = Process::spawn(&fixture, command);
    acp.send(rpc(100, "initialize", json!({"protocolVersion": 1})));
    acp.until(|v| v["id"] == 100);
    acp.send(rpc(
        101,
        "session/new",
        json!({"cwd": fixture.work, "mcpServers": []}),
    ));
    let session = acp.until(|v| v["id"] == 101);
    let sid = session["result"]["sessionId"].as_str().unwrap();
    // Handshake metadata is outside the turn adapter.
    acp.trace.clear();
    let prompt = |id| {
        rpc(
            id,
            "session/prompt",
            json!({"sessionId": sid,
        "prompt": [{"type": "text", "text": "Check @note.txt"}]}),
        )
    };
    acp.send(prompt(102));
    let permission = |v: &Value| v["method"] == "session/request_permission";
    let ask = acp.until(permission);
    acp_answer(&mut acp, &ask, "0");
    let ask = acp.until(permission);
    acp.send(rpc(
        104,
        "_axio/steer",
        json!({"sessionId": sid, "id": "note", "text": "Check the quote too."}),
    ));
    acp.until(|v| v["id"] == 104);
    acp_answer(&mut acp, &ask, "2");
    acp.until(|v| v["id"] == 102);
    acp.send(prompt(103));
    let ask = acp.until(permission);
    acp_answer(&mut acp, &ask, "0");
    acp.until(|v| v["params"]["update"]["status"] == "in_progress");
    acp.send(json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": sid}}));
    acp.until(|v| v["id"] == 103);
    let (status, stdout, stderr) = acp.finish();
    assert!(status.success(), "{status}");
    assert_eq!(stderr, "");
    assert_eq!(
        fs::read_to_string(fixture.work.join("new.txt")).unwrap(),
        "river\n"
    );
    assert_eq!(
        fs::read_to_string(fixture.work.join("note.txt")).unwrap(),
        "cedar\n"
    );
    assert!(model.finish().contains("Check the quote too."));
    let mut stdout = fixture.normalize(&stdout).replace(sid, "<SESSION>");
    // These estimates count absolute paths in the system prompt and tool results.
    for label in ["System prompt", "Messages"] {
        let key = format!(r#""label":"{label}","tokens":"#);
        let mut next = 0;
        while let Some(after) = stdout[next..].find(&key) {
            let first = next + after + key.len();
            let end = first
                + stdout[first..]
                    .bytes()
                    .take_while(u8::is_ascii_digit)
                    .count();
            let marker = r#""<TOKENS>""#;
            assert!(first < end, "expected a token estimate");
            stdout.replace_range(first..end, marker);
            next = first + marker.len();
        }
    }
    // The model list reaches the ACP server from a background thread, so its
    // config_option_update can land anywhere in the stream, or after it ends.
    // Its contents are axio's own option list; only its timing varies.
    let stdout: String = stdout
        .lines()
        .filter(|l| !l.contains(r#""sessionUpdate":"config_option_update""#))
        .map(|l| format!("{l}\n"))
        .collect();
    compare("acp.jsonl", &stdout);
}

#[test]
fn golden_attached_child() {
    let fixture = Fixture::new();
    let model = Model::start(vec![
        calls(&[
            (
                "write",
                "Write",
                json!({"file_path": "new.txt", "content": "river\n"}),
            ),
            (
                "edit",
                "Edit",
                json!({"file_path": "note.txt", "old_string": "cedar", "new_string": "willow"}),
            ),
            ("remote", "mcp__fixture__echo", json!({"text": "λ"})),
        ]),
        answer(),
    ]);
    let mut command = fixture.command(&model);
    command.args(["agent", "--attached"]);
    let mut child = Process::spawn(&fixture, command);
    child.send(json!({"task": "Check @note.txt", "model": "golden/fixture",
        "tools": ["Write", "Edit", "mcp__fixture__echo"], "sessionDir": fixture.home,
        "canAsk": true, "permissions": {"mode": "default", "allow": ["mcp__fixture__echo"]},
        "mcp": [{"name": "mcp__fixture__echo", "description": "Fixture echo",
                 "schema": {"type": "object"}}]}));
    let start = child.until(|v| v["type"] == "start");
    let session = Path::new(start["session"].as_str().unwrap())
        .file_stem()
        .unwrap()
        .to_str()
        .unwrap();
    for choice in [0, 2] {
        let ask = child.until(|v| v["type"] == "ask");
        child.send(json!({"type": "answer", "id": ask["id"], "choice": choice}));
    }
    let call = child.until(|v| v["type"] == "mcp_call");
    child.send(
        json!({"type": "mcp_result", "id": call["id"], "ok": true, "text": "remote result",
        "images": [{"type": "image", "media_type": "image/png", "data": "iVBORw0KGgo="}]}),
    );
    child.until(|v| v["type"] == "result");
    let (status, stdout, stderr) = child.finish();
    assert!(status.success(), "{status}");
    assert_eq!(stderr, "");
    let requests = model.finish();
    assert!(requests.contains("data:image/png;base64,iVBORw0KGgo="));
    // The generated basename appears in both start and result frames.
    let stdout = fixture.normalize(&stdout).replace(session, "<SESSION>");
    compare("child.jsonl", &stdout);
}

#[test]
fn golden_attached_child_eof() {
    let fixture = Fixture::new();
    let model = Model::start(vec![calls(&[(
        "remote",
        "mcp__fixture__echo",
        json!({"text": "wait"}),
    )])]);
    let mut command = fixture.command(&model);
    command.args(["agent", "--attached"]);
    let mut child = Process::spawn(&fixture, command);
    child.send(
        json!({"task": "Wait for the parent", "model": "golden/fixture",
        "tools": ["mcp__fixture__echo"], "sessionDir": fixture.home,
        "mcp": [{"name": "mcp__fixture__echo", "description": "Fixture echo",
                 "schema": {"type": "object"}}]}),
    );
    let start = child.until(|v| v["type"] == "start");
    child.until(|v| v["type"] == "mcp_call");
    let (status, stdout, stderr) = child.finish();
    assert_eq!(status.code(), Some(1));
    assert_eq!(stderr, "");
    model.finish();
    let session = Path::new(start["session"].as_str().unwrap())
        .file_stem()
        .unwrap()
        .to_str()
        .unwrap();
    let stdout = fixture.normalize(&stdout).replace(session, "<SESSION>");
    compare("child-eof.jsonl", &stdout);
}
