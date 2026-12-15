//! Escape sequences and control characters in model text (SEC-018).
//! `axio ask` removes them from an answer it writes to a terminal and
//! from its diagnostics, keeps the model's bytes when the answer is
//! redirected, and escapes them in JSON.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::{Workspace, ask, events, result, text};

/// An answer streamed in pieces. They set the clipboard with OSC 52,
/// ended by BEL and, as C1 controls, by ST; set the title with an OSC 0
/// split across pieces; erase the screen; colour text; and reverse a file
/// name with a bidirectional override.
const HOSTILE: [&str; 5] = [
    "Safe \u{1b}]52;c;c2VjcmV0\u{7}text",
    " \u{1b}]0;owned",
    " title\u{1b}\\",
    "\u{1b}[2J\u{1b}[31mred\u{1b}[0m",
    " \u{9d}52;c;c2VjcmV0\u{9c}file\u{202e}txt.exe\n",
];

/// What a terminal is shown of it.
#[cfg(unix)]
const SAFE: &str = "Safe text red file<U+202E>txt.exe\n";

fn script(workspace: &Workspace) -> PathBuf {
    let steps: Vec<Value> = HOSTILE.iter().map(|text| json!({ "text": text })).collect();
    workspace.put("hostile.json", &json!({ "replies": [steps] }).to_string());
    workspace.0.join("hostile.json")
}

/// No C0 control other than tab, line feed and carriage return, no DEL,
/// no C1 control, which UTF-8 encodes as 0xC2 0x80..=0x9F, and no
/// right-to-left override.
fn assert_inert(bytes: &[u8]) {
    let shown = String::from_utf8_lossy(bytes);
    assert!(
        !shown
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r')),
        "{shown:?}"
    );
    assert!(!shown.contains('\u{202e}'), "{shown:?}");
}

/// Runs `axio ask` with a terminal as stdout and returns what the
/// terminal received, where each line feed arrives after a carriage
/// return, and what went to stderr, which is checked to be inert.
#[cfg(unix)]
fn on_terminal(workspace: &Workspace, script: &std::path::Path) -> (String, String) {
    use std::fs::File;
    use std::io::Read;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    fn drain(master: &mut File, shown: &mut Vec<u8>) {
        let mut buffer = [0; 4096];
        loop {
            match master.read(&mut buffer) {
                Ok(0) => return,
                Ok(count) => shown.extend_from_slice(&buffer[..count]),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return,
                // Linux reports EIO once no process holds the other side.
                Err(error) if error.raw_os_error() == Some(libc::EIO) => return,
                Err(error) => panic!("reading the terminal: {error}"),
            }
        }
    }

    let (mut master, terminal) = super::interactive::open();
    let mut command = super::ask_command(workspace, Some(script), &["Say hello"]);
    command.stdout(Stdio::from(terminal.try_clone().unwrap()));
    let mut child = super::start(&mut command);
    drop(command);
    let mut shown = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("axio ask did not finish");
        }
        drain(&mut master, &mut shown);
        std::thread::sleep(Duration::from_millis(10));
    }
    drain(&mut master, &mut shown);
    drop(terminal);
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_inert(&shown);
    assert_inert(&output.stderr);
    (String::from_utf8(shown).unwrap(), text(&output.stderr))
}

#[cfg(unix)]
#[test]
fn an_answer_on_a_terminal_loses_escape_sequences_and_controls() {
    let workspace = Workspace::new();
    let (shown, error) = on_terminal(&workspace, &script(&workspace));
    assert_eq!(shown, SAFE.replace('\n', "\r\n"));
    assert!(error.is_empty(), "{error}");
}

#[cfg(unix)]
#[test]
fn a_sequence_left_open_on_a_terminal_ends_with_its_message() {
    let workspace = Workspace::new();
    workspace.put("work/notes.txt", "notes\n");
    let read = json!({ "id": "read-1", "name": "read_file", "arguments": { "path": "notes.txt" } });
    let script = json!({ "replies": [
        [{ "text": "Look\u{1b}]0;never ends" }, { "tool_call": read }],
        [{ "text": "Done.\n" }],
    ] });
    workspace.put("open.json", &script.to_string());
    let (shown, error) = on_terminal(&workspace, &workspace.0.join("open.json"));
    // The read's row on stderr comes after the answer's line has ended.
    assert_eq!(shown, "Look\r\nDone.\r\n");
    assert_eq!(error, "Read notes.txt\n");
}

#[test]
fn a_redirected_answer_keeps_the_model_bytes() {
    let workspace = Workspace::new();
    let output = ask(&workspace, Some(&script(&workspace)), &["Say hello"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), HOSTILE.concat());
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
}

#[test]
fn json_escapes_every_control_and_keeps_the_text() {
    let workspace = Workspace::new();
    let output = ask(
        &workspace,
        Some(&script(&workspace)),
        &["--json", "Say hello"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_inert(&output.stdout);
    let events = events(&output);
    let deltas: String = events
        .iter()
        .filter(|event| event["type"] == "item.delta")
        .map(|event| event["delta"].as_str().unwrap())
        .collect();
    assert_eq!(deltas, HOSTILE.concat());
    assert_eq!(result(&events)["text"], HOSTILE.concat());
}

#[test]
fn diagnostics_lose_escape_sequences_from_model_text() {
    let workspace = Workspace::new();
    // The refusal names the call and quotes the command it refused.
    let call = json!({
        "id": "call\u{1b}[2J-1",
        "name": "shell",
        "arguments": { "command": "printf '\u{1b}]52;c;c2VjcmV0\u{7}\u{9b}31m'" },
    });
    let script = json!({ "replies": [[{ "tool_call": call }], [{ "text": "Done.\n" }]] });
    workspace.put("call.json", &script.to_string());
    let output = ask(
        &workspace,
        Some(&workspace.0.join("call.json")),
        &["--allow", "shell:echo *", "Probe"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "Done.\n");
    assert_inert(&output.stderr);
    // Rules judge a POSIX command without its quotes; a Windows line keeps them.
    let part = if cfg!(windows) {
        "printf ''"
    } else {
        "printf "
    };
    assert_eq!(
        text(&output.stderr),
        format!(
            "Refused shell (call-1): \"{part}\" matches no allow rule, so it needs \
             approval, and a headless run cannot ask.\n"
        )
    );
}
