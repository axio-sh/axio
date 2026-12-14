//! The first usable task from start to finish, headless: in a synthetic
//! repository with a real bug and a test command, Axio finds and reads
//! the code, explains the bug, edits it, runs the tests, reads the
//! failure, corrects its fix and summarises. The run is stopped while
//! the tests run and continued with `--continue`; nothing completed runs
//! again. The model is the loopback Responses server, so every request
//! goes through the real provider and its bodies show what the model saw.

use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::resume::records;
use super::server::{Reply, Server};
use super::{Workspace, events, request_parts, responses_command, result, start, text};

/// Bounds every wait for something the run should already be doing.
pub(super) const WATCHDOG: Duration = Duration::from_secs(20);

/// The synthetic repository on this platform: a program that says whether
/// a year is a leap year, its tests, an instruction file and the commands
/// that search and test it. Commands run in the platform's shell, which is
/// all the tests need.
pub(super) struct Repo {
    /// The program, with its bug: every year divisible by 4 is a leap year.
    pub(super) code: &'static str,
    pub(super) original: &'static str,
    /// The first fix, which also turns 2000 into a common year, and the
    /// correction, as exact replacements.
    first: (&'static str, &'static str),
    second: (&'static str, &'static str),
    /// The line the fixes change, before and after both.
    pub(super) line: (usize, &'static str, &'static str),
    pub(super) tests: &'static str,
    pub(super) test_script: &'static str,
    instructions: &'static str,
    /// The command that finds the code and the one that runs the tests.
    pub(super) find: &'static str,
    pub(super) test: &'static str,
}

/// The tests log every run in `runs.log`. While a file named `hold`
/// exists, a run writes `held` and then waits to be interrupted. On Unix
/// each line of the log holds the shell's process id, and `held` that of
/// the command it waits for.
#[cfg(unix)]
pub(super) const REPO: Repo = Repo {
    code: "leap.sh",
    original: "# Prints \"leap\" if the year in $1 is a leap year, otherwise \"common\".\n\
               if [ $(($1 % 4 == 0)) = 1 ]; then\n\
               \x20 echo leap\n\
               else\n\
               \x20 echo common\n\
               fi\n",
    first: ("$1 % 4 == 0", "$1 % 4 == 0 && $1 % 100 != 0"),
    second: ("$1 % 100 != 0", "($1 % 100 != 0 || $1 % 400 == 0)"),
    line: (
        2,
        "if [ $(($1 % 4 == 0)) = 1 ]; then",
        "if [ $(($1 % 4 == 0 && ($1 % 100 != 0 || $1 % 400 == 0))) = 1 ]; then",
    ),
    tests: "test.sh",
    test_script: "# Checks leap.sh against years whose answer is known.\n\
                  echo $$ >> runs.log\n\
                  if [ -f hold ]; then sleep 30 & echo $! > held.tmp && mv held.tmp held && wait; fi\n\
                  status=0\n\
                  for case in 2024:leap 2023:common 1900:common 2000:leap; do\n\
                  \x20 year=${case%:*}\n\
                  \x20 expected=${case#*:}\n\
                  \x20 actual=$(sh leap.sh \"$year\")\n\
                  \x20 if [ \"$actual\" = \"$expected\" ]; then\n\
                  \x20   echo \"ok $year is $expected\"\n\
                  \x20 else\n\
                  \x20   echo \"FAILED $year: expected $expected, got $actual\"\n\
                  \x20   status=1\n\
                  \x20 fi\n\
                  done\n\
                  exit $status\n",
    instructions: "# Years\n\nRun the tests with `sh test.sh` before you finish.\n",
    find: "grep -rn leap .",
    test: "sh test.sh",
};

/// The Windows command interpreter has no comparisons in arithmetic, so
/// the rule is counted instead: divisible by 4, less divisible by 100,
/// plus divisible by 400. Batch files keep CRLF line endings, which
/// labels need.
#[cfg(windows)]
pub(super) const REPO: Repo = Repo {
    code: "leap.cmd",
    original: "@echo off\r\n\
               rem Prints \"leap\" if the year in %1 is a leap year, otherwise \"common\".\r\n\
               set /a \"leap=!(%1 %% 4)\"\r\n\
               if %leap% == 1 (echo leap) else (echo common)\r\n",
    first: ("!(%1 %% 4)", "!(%1 %% 4) - !(%1 %% 100)"),
    second: ("- !(%1 %% 100)", "- !(%1 %% 100) + !(%1 %% 400)"),
    line: (
        3,
        "set /a \"leap=!(%1 %% 4)\"",
        "set /a \"leap=!(%1 %% 4) - !(%1 %% 100) + !(%1 %% 400)\"",
    ),
    tests: "test.cmd",
    test_script: "@echo off\r\n\
                  rem Checks leap.cmd against years whose answer is known.\r\n\
                  echo run>>runs.log\r\n\
                  if exist hold (\r\n\
                  \x20 echo held>held.tmp\r\n\
                  \x20 move held.tmp held >nul\r\n\
                  \x20 ping -n 31 127.0.0.1 >nul\r\n\
                  )\r\n\
                  set status=0\r\n\
                  call :check 2024 leap\r\n\
                  call :check 2023 common\r\n\
                  call :check 1900 common\r\n\
                  call :check 2000 leap\r\n\
                  exit /b %status%\r\n\
                  \r\n\
                  :check\r\n\
                  for /f %%r in ('leap.cmd %1') do set actual=%%r\r\n\
                  if \"%actual%\" == \"%2\" (echo ok %1 is %2) else (echo FAILED %1: expected %2, got %actual%& set status=1)\r\n\
                  exit /b\r\n",
    instructions: "# Years\n\nRun the tests with `test.cmd` before you finish.\n",
    find: "findstr /s /n leap *",
    test: "test.cmd",
};

impl Repo {
    /// Writes the repository into the workspace's folder.
    pub(super) fn create(&self, workspace: &Workspace) {
        workspace.put(&format!("work/{}", self.code), self.original);
        workspace.put(&format!("work/{}", self.tests), self.test_script);
        workspace.put("work/AGENTS.md", self.instructions);
    }

    /// The program after the first fix.
    pub(super) fn fixed_once(&self) -> String {
        self.original.replacen(self.first.0, self.first.1, 1)
    }

    /// The program after the correction.
    pub(super) fn fixed(&self) -> String {
        self.fixed_once().replacen(self.second.0, self.second.1, 1)
    }

    /// The rules that let a headless run search, test and edit.
    pub(super) fn find_rule(&self) -> String {
        format!("shell:{} *", self.find.split(' ').next().unwrap())
    }

    pub(super) fn test_rule(&self) -> String {
        format!("shell:{}", self.test)
    }

    /// The model's replies for the whole task, one per request. The first
    /// four end with the test run that is interrupted; the rest continue.
    /// The continued session keeps what the model read and changed before,
    /// so its correction applies without reading the program again.
    pub(super) fn replies(&self) -> Vec<Vec<u8>> {
        let shell = |id, command: &str| Part::call(id, "shell", json!({ "command": command }));
        let edit = |id, (old, new): (&str, &str)| {
            Part::call(
                id,
                "edit_file",
                json!({"path": self.code, "old_text": old, "new_text": new}),
            )
        };
        let read = |id, path: &str| Part::call(id, "read_file", json!({ "path": path }));
        let explain = format!(
            "The bug is in {}: every year divisible by 4 counts as a leap year, but a \
             century year is a leap year only when it is divisible by 400, so 1900 is common.",
            self.code
        );
        let summary = format!(
            "Fixed. {} now follows the full rule and all four tests pass.\n\n{}",
            self.code,
            self.final_diff()
        );
        [
            vec![
                Part::Text("I'll look for the leap year code.".into()),
                shell("find", self.find),
            ],
            vec![read("read-code", self.code), read("read-tests", self.tests)],
            vec![Part::Text(explain), edit("fix-1", self.first)],
            vec![shell("test-1", self.test)],
            vec![
                Part::Text(
                    "The last test run was interrupted, so I'll run the tests again.".into(),
                ),
                shell("test-2", self.test),
            ],
            vec![
                Part::Text(
                    "2000 failed: my fix ruled out every century year, but one divisible by \
                     400 is still a leap year."
                        .into(),
                ),
                edit("fix-2", self.second),
            ],
            vec![shell("test-3", self.test)],
            vec![Part::Text(summary)],
        ]
        .iter()
        .enumerate()
        .map(|(n, parts)| stream(n + 1, parts))
        .collect()
    }

    /// The whole change, as the summary shows it.
    pub(super) fn final_diff(&self) -> String {
        let (number, before, after) = self.line;
        format!(
            "--- a/{code}\n+++ b/{code}\n@@ -{number} +{number} @@\n-{before}\n+{after}\n",
            code = self.code
        )
    }
}

pub(super) const PROMPT: &str =
    "Years like 1900 come out as leap years. Find the bug, fix it and make the tests pass.";
pub(super) const CONTINUE: &str = "Carry on.";

// ---- The model ------------------------------------------------------------

/// One output of a reply: text for the user or a tool call.
pub(super) enum Part {
    Text(String),
    Call {
        id: &'static str,
        name: &'static str,
        arguments: String,
    },
}

impl Part {
    fn call(id: &'static str, name: &'static str, arguments: Value) -> Part {
        Part::Call {
            id,
            name,
            arguments: arguments.to_string(),
        }
    }
}

/// A Responses event stream for reply `n`, shaped as the codec's recorded
/// fixtures are, so the provider decodes it as it would a real one.
fn stream(n: usize, parts: &[Part]) -> Vec<u8> {
    let id = format!("resp_{n}");
    let mut events = vec![json!({
        "type": "response.created",
        "response": {"id": id, "status": "in_progress", "output": []},
    })];
    let mut output = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        let at = json!(index);
        match part {
            Part::Text(text) => {
                let item = format!("msg_{n}_{index}");
                let message = |status: &str, content: Value| {
                    json!({"id": item, "type": "message", "role": "assistant",
                           "status": status, "content": content})
                };
                let part = json!({"type": "output_text", "text": text});
                let done = message("completed", json!([part]));
                let (head, tail) = text.split_at(text.len() / 2);
                events.extend([
                    json!({"type": "response.output_item.added", "output_index": at,
                           "item": message("in_progress", json!([]))}),
                    json!({"type": "response.content_part.added", "output_index": at,
                           "item_id": item, "content_index": 0,
                           "part": {"type": "output_text", "text": ""}}),
                    json!({"type": "response.output_text.delta", "output_index": at,
                           "item_id": item, "content_index": 0, "delta": head}),
                    json!({"type": "response.output_text.delta", "output_index": at,
                           "item_id": item, "content_index": 0, "delta": tail}),
                    json!({"type": "response.output_text.done", "output_index": at,
                           "item_id": item, "content_index": 0, "text": text}),
                    json!({"type": "response.content_part.done", "output_index": at,
                           "item_id": item, "content_index": 0, "part": part}),
                    json!({"type": "response.output_item.done", "output_index": at,
                           "item": done}),
                ]);
                output.push(done);
            }
            Part::Call {
                id: call_id,
                name,
                arguments,
            } => {
                let item = format!("fc_{n}_{index}");
                let call = |status: &str, arguments: &str| {
                    json!({"id": item, "type": "function_call", "status": status,
                           "arguments": arguments, "call_id": call_id, "name": name})
                };
                let done = call("completed", arguments);
                events.extend([
                    json!({"type": "response.output_item.added", "output_index": at,
                           "item": call("in_progress", "")}),
                    json!({"type": "response.function_call_arguments.delta",
                           "output_index": at, "item_id": item, "delta": arguments}),
                    json!({"type": "response.function_call_arguments.done",
                           "output_index": at, "item_id": item, "arguments": arguments}),
                    json!({"type": "response.output_item.done", "output_index": at,
                           "item": done}),
                ]);
                output.push(done);
            }
        }
    }
    events.push(json!({
        "type": "response.completed",
        "response": {"id": id, "status": "completed", "output": output},
    }));
    let mut bytes = Vec::new();
    for (sequence, mut event) in events.into_iter().enumerate() {
        event["sequence_number"] = json!(sequence);
        let kind = event["type"].as_str().unwrap().to_owned();
        bytes.extend_from_slice(format!("event: {kind}\ndata: {event}\n\n").as_bytes());
    }
    bytes
}

/// A loopback server that serves these replies in order.
pub(super) fn serve(replies: &[Vec<u8>]) -> Server {
    Server::start(replies.iter().map(|body| Reply::stream(body)).collect())
}

/// The JSON bodies of the next `count` requests the server read.
pub(super) fn bodies(server: &Server, count: usize) -> Vec<Value> {
    (0..count)
        .map(|_| {
            let body = request_parts(&server.request()).1;
            server.closed();
            body
        })
        .collect()
}

/// Each input item of a request as its type, or role for a message, and
/// the call it belongs to.
pub(super) fn shape(body: &Value) -> Vec<String> {
    body["input"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| match item["type"].as_str().unwrap() {
            "message" => item["role"].as_str().unwrap().to_owned(),
            kind => format!("{kind} {}", item["call_id"].as_str().unwrap()),
        })
        .collect()
}

/// The output the request sent for a call.
pub(super) fn output<'a>(body: &'a Value, call_id: &str) -> &'a str {
    body["input"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "function_call_output" && item["call_id"] == call_id)
        .and_then(|item| item["output"].as_str())
        .unwrap_or_else(|| panic!("no output for {call_id}: {body}"))
}

// ---- Checks after the task ------------------------------------------------

/// Each session log record as its kind, or for an item its type with the
/// call and status it reports, and the name of the file a result records
/// the model saw.
pub(super) fn log_shape(records: &[Value]) -> Vec<String> {
    records
        .iter()
        .filter(|record| matches!(record["kind"].as_str(), Some("prompt" | "item")))
        .map(|record| {
            let body = &record["body"];
            match body["type"].as_str() {
                None => "prompt".to_owned(),
                Some("tool_call") => format!("call {}", body["call_id"].as_str().unwrap()),
                Some("tool_result") => {
                    let mut shape = format!(
                        "{} {}",
                        body["call_id"].as_str().unwrap(),
                        body["status"].as_str().unwrap()
                    );
                    if let Some(seen) = body.get("seen") {
                        let path = seen["path"].as_str().unwrap();
                        let name = path.rsplit(['/', '\\']).next().unwrap();
                        let sha256 = seen["sha256"].as_str().unwrap();
                        assert_eq!(sha256.len(), 64, "{seen}");
                        shape.push_str(&format!(" seen {name}"));
                    }
                    shape
                }
                Some(kind) => kind.to_owned(),
            }
        })
        .collect()
}

/// The names in a folder, sorted.
pub(super) fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// No process holds the session's lock: Axio released it and no command
/// it started kept a copy.
pub(super) fn assert_unlocked(workspace: &Workspace, id: &str) {
    let lock = workspace.data().join("sessions").join(format!("{id}.lock"));
    File::open(lock)
        .unwrap()
        .try_lock()
        .expect("the session lock is free");
}

/// Every process the tests ran has exited. The log holds each run's
/// process id on Unix; on Windows a process still running in the folder
/// would keep it from being removed.
pub(super) fn assert_no_command_left(workspace: &Workspace) {
    #[cfg(unix)]
    for line in workspace.get("work/runs.log").lines() {
        let pid: libc::pid_t = line.parse().unwrap();
        wait_gone(pid);
    }
    fs::remove_dir_all(workspace.work()).expect("nothing holds the workspace");
}

/// Waits for a process to be gone.
#[cfg(unix)]
pub(super) fn wait_gone(pid: libc::pid_t) {
    let deadline = Instant::now() + WATCHDOG;
    // SAFETY: probes a process id without signalling it.
    while unsafe { libc::kill(pid, 0) } == 0 {
        assert!(Instant::now() < deadline, "process {pid} survived");
        thread::sleep(Duration::from_millis(10));
    }
}

/// Waits for the held test run to report itself.
pub(super) fn wait_held(workspace: &Workspace, mut pump: impl FnMut()) -> String {
    let held = workspace.work().join("held");
    let deadline = Instant::now() + WATCHDOG;
    while !held.exists() {
        assert!(Instant::now() < deadline, "the tests were not held");
        pump();
        thread::sleep(Duration::from_millis(10));
    }
    fs::read_to_string(held).unwrap().trim().to_owned()
}

// ---- The headless run -----------------------------------------------------

/// A running `axio ask --json` whose stdout lines arrive on a channel, so
/// every wait is bounded. Dropping it kills the run.
struct Live {
    child: Child,
    lines: Receiver<String>,
    reader: Option<JoinHandle<()>>,
}

impl Live {
    fn start(command: &mut Command) -> Live {
        let mut child = start(command);
        let stdout = child.stdout.take().unwrap();
        let (sender, lines) = mpsc::channel();
        let reader = thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { return };
                if sender.send(line).is_err() {
                    return;
                }
            }
        });
        Live {
            child,
            lines,
            reader: Some(reader),
        }
    }

    /// The events up to and including the first that `last` accepts.
    fn until(&self, last: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut seen = Vec::new();
        loop {
            let line = self
                .lines
                .recv_timeout(WATCHDOG)
                .unwrap_or_else(|_| panic!("the run stopped writing events: {seen:?}"));
            let event: Value = serde_json::from_str(&line).expect(&line);
            let done = last(&event);
            seen.push(event);
            if done {
                return seen;
            }
        }
    }

    /// Kills the run outright, as a crash or a closed terminal would.
    fn kill(mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        if let Some(reader) = self.reader.take() {
            reader.join().unwrap();
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// On Unix the command's process group outlives a killed Axio, a gap
/// containment will close; the test ends it.
#[cfg(unix)]
fn end_group(pid: &str) {
    let pid: libc::pid_t = pid.parse().unwrap();
    // SAFETY: looks up and signals the group of a process the tests started.
    unsafe {
        let group = libc::getpgid(pid);
        assert!(group > 0, "the held command is gone");
        libc::kill(-group, libc::SIGKILL);
    }
    wait_gone(pid);
}

/// The last request of the task: every input item, as [`shape`] gives
/// it. Each call is followed by its one result.
pub(super) const CONVERSATION: [&str; 22] = [
    "user",
    "assistant",
    "function_call find",
    "function_call_output find",
    "function_call read-code",
    "function_call read-tests",
    "function_call_output read-code",
    "function_call_output read-tests",
    "assistant",
    "function_call fix-1",
    "function_call_output fix-1",
    "function_call test-1",
    "function_call_output test-1",
    "user",
    "assistant",
    "function_call test-2",
    "function_call_output test-2",
    "assistant",
    "function_call fix-2",
    "function_call_output fix-2",
    "function_call test-3",
    "function_call_output test-3",
];

/// What the model is told about the call that was running when Axio
/// stopped.
pub(super) const SETTLED: &str = "Axio stopped while this call was running, so its outcome is \
                                  unknown and it may have partly run. It was not run again.";

#[test]
fn a_bug_is_found_fixed_and_tested_across_an_interruption() {
    let repo = &REPO;
    let workspace = Workspace::new();
    repo.create(&workspace);
    workspace.put("work/hold", "");
    let replies = repo.replies();
    let rules = [repo.find_rule(), repo.test_rule()];
    let mut started = vec!["--json", "--model", "fixture-model", "--allow", "edit_file"];
    started.extend(["--allow", &rules[0], "--allow", &rules[1]]);
    let mut continued = started.clone();
    started.push(PROMPT);
    continued.extend(["--continue", CONTINUE]);

    // The task runs until its first test run, which is held, and Axio is
    // killed there, as a crash or a closed terminal would stop it.
    let first = serve(&replies[..4]);
    let live = Live::start(&mut responses_command(&workspace, &first, &started));
    let seen = live.until(|event| {
        event["type"] == "item.started"
            && event["item"]["type"] == "tool_result"
            && event["item"]["call_id"] == "test-1"
    });
    let held = wait_held(&workspace, || {});
    live.kill();
    #[cfg(unix)]
    end_group(&held);
    #[cfg(windows)]
    assert_eq!(held, "held");
    fs::remove_file(workspace.work().join("hold")).unwrap();
    fs::remove_file(workspace.work().join("held")).unwrap();
    assert_eq!(
        workspace.get(&format!("work/{}", repo.code)),
        repo.fixed_once()
    );
    assert_eq!(workspace.get("work/runs.log").lines().count(), 1);

    assert_eq!(seen[0]["type"], "turn.started");
    let id = seen[0]["session"].as_str().unwrap().to_owned();
    assert_eq!(seen[1]["type"], "instructions");
    assert_eq!(seen[1]["files"][0]["name"], "AGENTS.md");
    // The edit ran under its rule, and its result shows the exact diff.
    let fix = seen
        .iter()
        .find(|event| {
            event["type"] == "item.completed"
                && event["item"]["type"] == "tool_result"
                && event["item"]["call_id"] == "fix-1"
        })
        .expect("the edit's result");
    assert_eq!(fix["item"]["status"], "done", "{fix}");
    let diff = fix["item"]["output"].as_str().unwrap();
    let (line, original, _) = repo.line;
    let once = repo.fixed_once();
    let fixed_once = once.lines().nth(line - 1).unwrap();
    assert!(diff.contains("+1 -1"), "{diff}");
    assert!(diff.contains(&format!("\n-{original}")), "{diff}");
    assert!(diff.contains(&format!("\n+{fixed_once}")), "{diff}");

    // Each request carries the instructions and everything so far: the
    // model found the code, read it and the tests, and saw its edit.
    let before = bodies(&first, 4);
    assert!(first.finish().is_empty());
    for body in &before {
        let instructions = body["instructions"].as_str().unwrap();
        assert!(instructions.contains(repo.instructions), "{instructions}");
        assert_eq!(body["input"][0]["content"], PROMPT);
    }
    assert!(output(&before[1], "find").contains(repo.code));
    assert!(output(&before[2], "read-code").contains(original));
    assert!(output(&before[2], "read-tests").contains("2000"));
    assert_eq!(output(&before[3], "fix-1"), diff);

    // Continuing names the interrupted run, which is not run again, and
    // the task finishes.
    let second = serve(&replies[4..]);
    let finished = start(&mut responses_command(&workspace, &second, &continued))
        .wait_with_output()
        .unwrap();
    assert_eq!(
        finished.status.code(),
        Some(0),
        "{}",
        text(&finished.stderr)
    );
    assert_eq!(
        text(&finished.stderr),
        "shell (test-1) may have partly run when the session last stopped; it was not run \
         again.\n"
    );
    let events = events(&finished);
    assert_eq!(events[0]["type"], "turn.started");
    assert_eq!(events[0]["session"], id.as_str());
    let result = result(&events);
    assert_eq!(result["outcome"], "completed");
    assert_eq!(result["exit_code"], 0);
    assert_eq!(result["steps"], 4);
    assert_eq!(result["refusals"], json!([]));
    assert!(
        result["text"]
            .as_str()
            .unwrap()
            .ends_with(&repo.final_diff())
    );
    let calls: Vec<(&str, &str)> = result["tool_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| {
            (
                call["call_id"].as_str().unwrap(),
                call["status"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        calls,
        [("test-2", "failed"), ("fix-2", "done"), ("test-3", "done"),]
    );

    let after = bodies(&second, 4);
    assert!(second.finish().is_empty());
    for body in &after {
        let instructions = body["instructions"].as_str().unwrap();
        assert!(instructions.contains(repo.instructions), "{instructions}");
    }
    // The continued conversation starts as the first run's did, with the
    // interrupted call answered and nothing in it run again.
    let earlier = before[3]["input"].as_array().unwrap();
    assert_eq!(
        after[0]["input"].as_array().unwrap()[..earlier.len()],
        earlier[..]
    );
    assert_eq!(output(&after[0], "test-1"), SETTLED);
    // The model read the failure, corrected the fix without reading the
    // program again, since it is as the model left it, and saw the tests
    // pass.
    let failed = output(&after[1], "test-2");
    assert!(failed.starts_with("Exit code 1"), "{failed}");
    assert!(
        failed.contains("FAILED 2000: expected leap, got common"),
        "{failed}"
    );
    let corrected = output(&after[2], "fix-2");
    let (_, _, fixed) = repo.line;
    assert!(
        corrected.contains(&format!("\n-{fixed_once}")),
        "{corrected}"
    );
    assert!(corrected.contains(&format!("\n+{fixed}")), "{corrected}");
    let passed = output(&after[3], "test-3");
    assert!(passed.starts_with("Exit code 0"), "{passed}");
    assert!(passed.contains("ok 2000 is leap") && !passed.contains("FAILED"));
    assert_eq!(shape(&after[3]), CONVERSATION);

    // Each edit landed once, the interrupted run never ran again, and the
    // session keeps the whole task.
    assert_eq!(workspace.get(&format!("work/{}", repo.code)), repo.fixed());
    assert_eq!(
        workspace.get(&format!("work/{}", repo.tests)),
        repo.test_script
    );
    assert_eq!(workspace.get("work/runs.log").lines().count(), 3);
    assert_task_log(&records(&workspace, &id));

    // Nothing is left: no temporary file, no lock and no process.
    let mut files = vec!["AGENTS.md", repo.code, "runs.log", repo.tests];
    files.sort();
    assert_eq!(names(&workspace.work()), files);
    assert_eq!(names(&workspace.data()), ["sessions"]);
    assert_eq!(
        names(&workspace.data().join("sessions")),
        [format!("{id}.jsonl"), format!("{id}.lock")]
    );
    assert_unlocked(&workspace, &id);
    assert_no_command_left(&workspace);
}

/// The session log of the whole task: both prompts and every item, with
/// the interrupted run answered once, each edit's result recorded once,
/// and each completed read and edit naming the file the model saw.
pub(super) fn assert_task_log(records: &[Value]) {
    let read_code = format!("read-code done seen {}", REPO.code);
    let read_tests = format!("read-tests done seen {}", REPO.tests);
    let fix_1 = format!("fix-1 done seen {}", REPO.code);
    let fix_2 = format!("fix-2 done seen {}", REPO.code);
    assert_eq!(
        log_shape(records),
        [
            "prompt",
            "message",
            "call find",
            "find done",
            "call read-code",
            "call read-tests",
            read_code.as_str(),
            read_tests.as_str(),
            "message",
            "call fix-1",
            fix_1.as_str(),
            "call test-1",
            "test-1 interrupted",
            "prompt",
            "message",
            "call test-2",
            "test-2 failed",
            "message",
            "call fix-2",
            fix_2.as_str(),
            "call test-3",
            "test-3 done",
            "message",
        ]
    );
    let prompts: Vec<&Value> = records
        .iter()
        .filter(|record| record["kind"] == "prompt")
        .map(|record| &record["body"]["text"])
        .collect();
    assert_eq!(prompts, [PROMPT, CONTINUE]);
    assert_eq!(records.last().unwrap()["kind"], "commit");
}
