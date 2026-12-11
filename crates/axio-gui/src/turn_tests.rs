use super::*;
use crate::transcript::Transcript;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::{process::Command, time::Duration};

const CASE: &str = "AXIO_GUI_REPLAY_CASE";
const FIRST: &str = include_str!("../tests/streams/permission.sse");
const END: &str = include_str!("../tests/streams/end.sse");
const ERROR: &str = include_str!("../tests/streams/error.sse");
const WAIT: Duration = Duration::from_secs(15);

fn serve(mut stream: TcpStream, reply: &str, complete: bool) {
    stream.set_read_timeout(Some(WAIT)).unwrap();
    let mut request = BufReader::new(&mut stream);
    let mut line = String::new();
    request.read_line(&mut line).unwrap();
    assert_eq!(line, "POST /v1/messages HTTP/1.1\r\n");
    let mut length = None;
    loop {
        line.clear();
        assert_ne!(request.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = Some(value.trim().parse::<usize>().unwrap());
        }
    }
    request.read_exact(&mut vec![0; length.unwrap()]).unwrap();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
        reply.len() + usize::from(!complete) * 1000,
    )
    .unwrap();
    if !complete {
        // Leave the provider waiting when the GUI sends Stop.
        let _ = stream.read(&mut [0]);
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn replays_an_anthropic_turn_with_permissions_and_stop() {
    if let Ok(case) = std::env::var(CASE) {
        replay_in_child(&case);
        return;
    }

    let root =
        Scratch(std::env::temp_dir().join(format!("axio-gui-replay-{}", std::process::id())));
    std::fs::create_dir(&root.0).unwrap();
    for case in ["once", "project", "deny", "dismiss", "stop", "error"] {
        let folder = root.0.join(case);
        std::fs::create_dir(&folder).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "turn::tests::replays_an_anthropic_turn_with_permissions_and_stop",
                "--nocapture",
            ])
            .current_dir(&folder)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &folder)
            .env("USERPROFILE", &folder)
            .env("AXIO_HOME", folder.join("axio"))
            .env("AXIO_MODEL", "anthropic/claude-fixture")
            .env("AXIO_PROFILE", "minimal")
            .env("ANTHROPIC_BASE_URL", base)
            .env("ANTHROPIC_API_KEY", "local-test-key")
            .env(CASE, case);
        for name in [
            "SystemRoot",
            "WINDIR",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "AXIO_BASH",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        let mut child = command.spawn().unwrap();
        let count = if matches!(case, "stop" | "error") {
            1
        } else {
            2
        };
        let deadline = std::time::Instant::now() + WAIT;
        for ix in 0..count {
            let stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if std::time::Instant::now() >= deadline
                            || child.try_wait().unwrap().is_some()
                        {
                            let _ = child.kill();
                            let _ = child.wait();
                            panic!("{case}: no provider request {}", ix + 1);
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("accept provider request: {e}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            if case == "stop" {
                let (prefix, _) = FIRST
                    .split_once("data: {\"type\":\"content_block_stop\",\"index\":1}")
                    .unwrap();
                serve(stream, prefix, false);
            } else if case == "error" {
                serve(stream, ERROR, true);
            } else {
                serve(stream, if ix == 0 { FIRST } else { END }, true);
            }
        }
        assert!(child.wait().unwrap().success(), "{case}");
    }
}

fn replay_in_child(case: &str) {
    let cwd = std::env::current_dir().unwrap();
    let home = cwd.join("axio");
    let path = cwd.join("session.jsonl");
    let header = serde_json::json!({"type":"session","version":1,"cwd":cwd,"created_ms":0});
    std::fs::write(&path, format!("{header}\n")).unwrap();
    let worker = Worker::spawn(home.clone(), path.clone(), cwd.clone(), Arc::default()).unwrap();
    let turn = worker.send("Run the project check.".into()).unwrap();
    let mut transcript = Transcript::new(&cwd);
    let mut asked = false;
    let result = loop {
        match turn.updates.recv_timeout(WAIT).unwrap() {
            Update::Row(item) => {
                if case == "stop" && matches!(&item, Item::Reply(_)) {
                    turn.stop();
                }
                transcript.push(item);
            }
            Update::Permission(request) => {
                assert!(!asked);
                asked = true;
                assert!(
                    request
                        .detail
                        .as_deref()
                        .unwrap()
                        .contains("touch permission.txt")
                );
                let choice = match case {
                    "once" => Some(0),
                    "project" => request
                        .options
                        .iter()
                        .position(|o| o.ends_with("in this project")),
                    "deny" => Some(request.options.len() - 1),
                    "dismiss" => None,
                    _ => panic!("unexpected permission request"),
                };
                request.reply(choice);
            }
            Update::Done(result) => break result,
        }
    };
    transcript.finish_turn(result);
    let items = &transcript.items;
    if case == "error" {
        assert!(!asked);
        assert_eq!(
            items.as_slice(),
            [Item::Notice {
                text: "invalid_request_error: Fixture request declined".into(),
                error: true,
            }]
        );
        return;
    }
    assert!(
        items
            .iter()
            .any(|item| matches!(item, Item::Thinking(s) if s.contains("before changing")))
    );
    assert!(
        items
            .iter()
            .any(|item| matches!(item, Item::Reply(s) if s.contains("Project check")))
    );
    assert_eq!(asked, case != "stop");
    let ran = matches!(case, "once" | "project");
    assert_eq!(cwd.join("permission.txt").exists(), ran);
    assert_eq!(home.join("permissions.json").exists(), case == "project");
    if case == "project" {
        assert!(!axio_core::permissions::project_rules(&home, &cwd).is_empty());
    }
    let saved = std::fs::read_to_string(path).unwrap();
    if case == "stop" {
        assert!(items.contains(&Item::Stopped));
        assert!(saved.contains("interrupted the previous turn"));
    } else {
        assert!(saved.contains("The command returned."));
        assert_eq!(saved.contains("the user declined this call"), !ran);
    }
}
