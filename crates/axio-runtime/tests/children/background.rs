//! Background command tests: `shell` with `background` starts a command
//! through the process door and `process` polls, feeds and stops it by
//! handle, and nothing it started outlives its stop or the session.

use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use axio_runtime::background::{NAME, OPEN, Processes};
use axio_runtime::outputs::{Budget, Outputs};
use axio_runtime::process::Limits;
use axio_runtime::shell::{Environment, Shell};
use axio_runtime::{Cancel, Runtime};
use serde_json::json;

use crate::common::{BUDGET, REAPED, Scratch, WATCHDOG, base_env, gone_within, runtime, tree};

fn shell(scratch: &Scratch) -> Shell {
    let vars = base_env().into_iter().chain([scratch.env()]);
    Shell::new(scratch.path(), Environment::from_vars(vars, &[]))
}

fn platform<'a>(unix: &'a str, windows: &'a str) -> &'a str {
    if cfg!(windows) { windows } else { unix }
}

fn start(shell: &Shell, runtime: &Runtime, command: &str) -> Result<String, String> {
    let arguments = json!({ "command": command, "background": true }).to_string();
    shell.run(runtime, &arguments, &Cancel::new())
}

fn call(processes: &Processes, arguments: serde_json::Value) -> Result<String, String> {
    processes
        .call(&arguments.to_string(), &Cancel::new())
        .map(|text| text.replace("\r\n", "\n"))
}

fn poll(processes: &Processes, handle: &str, wait: u64) -> String {
    call(
        processes,
        json!({ "handle": handle, "action": "poll", "wait": wait }),
    )
    .unwrap()
}

/// Polls until the command has ended, and returns every result.
fn poll_to_end(processes: &Processes, handle: &str) -> Vec<String> {
    let deadline = Instant::now() + WATCHDOG;
    let mut results = Vec::new();
    loop {
        let text = poll(processes, handle, 5);
        let running = text.starts_with(&format!("{handle} is running"));
        results.push(text);
        if !running {
            return results;
        }
        assert!(Instant::now() < deadline, "{results:?}");
    }
}

/// A script that says it is ready, then answers each line of input.
fn talker(scratch: &Scratch) -> &'static str {
    if cfg!(windows) {
        fs::write(
            scratch.path().join("talk.cmd"),
            "@echo off\r\necho ready\r\nset /p first=\r\nif errorlevel 1 exit /b 3\r\necho got %first%\r\n\
             set /p second=\r\nif errorlevel 1 exit /b 3\r\necho then %second%\r\nexit /b 3\r\n",
        )
        .unwrap();
        "talk.cmd"
    } else {
        fs::write(
            scratch.path().join("talk.sh"),
            "echo ready\nread first || exit 3\necho \"got $first\"\nread second || exit 3\n\
             echo \"then $second\"\nexit 3\n",
        )
        .unwrap();
        "sh talk.sh"
    }
}

fn line(text: &str) -> String {
    format!("{text}{}", platform("\n", "\r\n"))
}

#[test]
fn the_declaration_names_its_actions_and_shell_offers_background() {
    let tool = Processes::tool();
    assert_eq!(tool.name(), NAME);
    assert_eq!(tool.effect(), axio_core::Effect::Mutating);
    for word in ["poll", "write", "stop", "end_input", "wait"] {
        assert!(tool.description().contains(word), "{word}");
    }
    let scratch = Scratch::new();
    let shell = shell(&scratch);
    assert!(
        shell.tool().parameters()["properties"]["background"]["type"] == "boolean",
        "{}",
        shell.tool().parameters()
    );
}

#[test]
fn polls_return_only_new_output_and_input_reaches_the_command() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch);
    let command = talker(&scratch);
    let started = start(&shell, &runtime, command).unwrap();
    assert!(
        started.starts_with(&format!("Started {command} in the background as bg-1.")),
        "{started}"
    );
    let processes = shell.processes();
    assert_eq!(processes.handles(), ["bg-1"]);

    let ready = poll(processes, "bg-1", 20);
    assert!(ready.starts_with("bg-1 is running after "), "{ready}");
    assert!(ready.ends_with("\n\nready\n"), "{ready}");
    let quiet = poll(processes, "bg-1", 0);
    assert!(quiet.ends_with(" No new output."), "{quiet}");

    let sent = call(
        processes,
        json!({"handle": "bg-1", "action": "write", "input": line("one")}),
    );
    assert_eq!(
        sent.unwrap(),
        format!("Sent {} bytes to the input of bg-1.", line("one").len())
    );
    let answered = poll(processes, "bg-1", 20);
    assert!(answered.ends_with("\n\ngot one\n"), "{answered}");

    call(
        processes,
        json!({"handle": "bg-1", "action": "write", "input": line("two")}),
    )
    .unwrap();
    let rest = poll_to_end(processes, "bg-1").concat();
    assert!(rest.contains("then two\n"), "{rest}");
    assert!(rest.contains("bg-1 exited with code 3 after "), "{rest}");
    assert!(!rest.contains("got one"), "{rest}");
    assert!(processes.handles().is_empty());
    crate::common::finish(runtime);
}

#[test]
fn an_exit_is_announced_once_after_the_next_result() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch);
    // A fast exit can put the only notice on the start result itself.
    // Keep the child alive until the start result has been collected.
    let command = platform("sh bye.sh", "bye.cmd");
    let (name, script) = if cfg!(windows) {
        (
            "bye.cmd",
            "@echo off\r\n:wait\r\nif not exist release goto wait\r\necho bye\r\nexit /b 3\r\n",
        )
    } else {
        (
            "bye.sh",
            "while [ ! -f release ]; do sleep 0.01; done\necho bye\nexit 3\n",
        )
    };
    fs::write(scratch.path().join(name), script).unwrap();
    let started = start(&shell, &runtime, command).unwrap();
    assert!(!started.contains("[Background"), "{started}");
    fs::write(scratch.path().join("release"), b"").unwrap();
    let processes = shell.processes();
    let deadline = Instant::now() + WATCHDOG;
    // The next result of any tool carries the note.
    let result = loop {
        let result = shell
            .run(
                &runtime,
                &json!({"command": "echo hi"}).to_string(),
                &Cancel::new(),
            )
            .unwrap()
            .replace("\r\n", "\n");
        if result.contains("[Background") {
            break result;
        }
        assert!(Instant::now() < deadline, "{result}");
        thread::sleep(Duration::from_millis(10));
    };
    assert!(
        result.contains(&format!(
            "\n\n[Background command bg-1 ({command}) exited with code 3 after "
        )) && result.ends_with(" Poll it for its last output.]"),
        "{result}"
    );
    assert_eq!(processes.notices(), None);
    assert_eq!(processes.noted(Ok("x".into())), Ok("x".into()));

    // The handle stays open for its last output, then closes.
    let last = poll(processes, "bg-1", 0);
    assert!(last.starts_with("bg-1 exited with code 3 after "), "{last}");
    assert!(last.ends_with("\n\nbye\n"), "{last}");
    let gone = call(processes, json!({"handle": "bg-1", "action": "poll"})).unwrap_err();
    assert!(
        gone.starts_with("No background command is open as bg-1."),
        "{gone}"
    );
    crate::common::finish(runtime);
}

#[test]
fn end_input_closes_the_input_and_later_writes_are_refused() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch);
    start(&shell, &runtime, "sort").unwrap();
    let processes = shell.processes();
    let sent = call(
        processes,
        json!({"handle": "bg-1", "action": "write", "input": format!("{}{}", line("b"), line("a")), "end_input": true}),
    )
    .unwrap();
    assert!(
        sent.ends_with(" bytes to the input of bg-1 and closed it."),
        "{sent}"
    );
    let refused = call(
        processes,
        json!({"handle": "bg-1", "action": "write", "input": "c"}),
    )
    .unwrap_err();
    assert!(
        refused == "The input of bg-1 was closed, so it takes no more."
            || refused.starts_with("bg-1 has ended or is stopping"),
        "{refused}"
    );
    let all = poll_to_end(processes, "bg-1").concat();
    assert!(all.contains("a\nb\n"), "{all}");
    assert!(all.contains("bg-1 exited with code 0 after "), "{all}");
    crate::common::finish(runtime);
}

#[test]
fn stopping_ends_the_whole_tree_and_closes_the_handle() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch);
    let (unix, windows) = tree();
    start(&shell, &runtime, platform(&unix, &windows)).unwrap();
    let pids = scratch.sleepers(2);
    let processes = shell.processes();
    let stopped = call(processes, json!({"handle": "bg-1", "action": "stop"})).unwrap();
    assert!(stopped.starts_with("bg-1 was stopped after "), "{stopped}");
    assert!(
        gone_within(&pids, REAPED).is_some(),
        "the tree outlived its stop"
    );
    assert!(processes.handles().is_empty());
    let written = call(
        processes,
        json!({"handle": "bg-1", "action": "write", "input": "x"}),
    )
    .unwrap_err();
    assert!(written.starts_with("No background command is open as bg-1."));
    crate::common::finish(runtime);
}

#[test]
fn closing_the_session_ends_every_background_tree() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch);
    let (unix, windows) = tree();
    start(&shell, &runtime, platform(&unix, &windows)).unwrap();
    start(&shell, &runtime, platform(&unix, &windows)).unwrap();
    let pids = scratch.sleepers(4);
    assert_eq!(shell.processes().handles(), ["bg-1", "bg-2"]);
    finish_with_sleepers(runtime, &pids);
}

#[test]
fn dropping_the_handles_stops_their_commands() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch);
    let (unix, windows) = tree();
    start(&shell, &runtime, platform(&unix, &windows)).unwrap();
    let pids = scratch.sleepers(2);
    drop(shell);
    assert!(
        gone_within(&pids, WATCHDOG).is_some(),
        "a dropped handle left its tree running"
    );
    crate::common::finish(runtime);
}

#[test]
fn cancelling_a_wait_returns_at_once_and_leaves_the_command_running() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch);
    let (unix, windows) = tree();
    start(&shell, &runtime, platform(&unix, &windows)).unwrap();
    let pids = scratch.sleepers(2);
    // Read what the start printed, so the wait has nothing new to return.
    poll(shell.processes(), "bg-1", 0);
    let cancel = Cancel::new();
    let canceller = {
        let cancel = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            cancel.cancel();
            Instant::now()
        })
    };
    let arguments = json!({"handle": "bg-1", "action": "poll", "wait": 30}).to_string();
    let result = shell.processes().call(&arguments, &cancel).unwrap();
    let returned = Instant::now();
    let cancelled = canceller.join().unwrap();
    assert!(returned.duration_since(cancelled) < BUDGET);
    assert!(result.starts_with("bg-1 is running after "), "{result}");
    assert!(pids.iter().all(|&pid| crate::common::alive(pid)));
    finish_with_sleepers(runtime, &pids);
}

#[test]
fn a_cut_poll_says_so_and_the_end_names_the_saved_output() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let outputs = Outputs::new(scratch.path().join("outputs"), Budget::default());
    let shell = shell(&scratch)
        .limits(Limits {
            bytes: 200,
            lines: 10,
        })
        .outputs(outputs.clone());
    fs::write(
        scratch.path().join(platform("count.sh", "count.cmd")),
        platform(
            "i=1; while [ $i -le 500 ]; do echo line $i; i=$((i+1)); done\n",
            "@for /L %%i in (1,1,500) do @echo line %%i\r\n@exit /b 0\r\n",
        ),
    )
    .unwrap();
    let started = start(&shell, &runtime, platform("sh count.sh", "count.cmd")).unwrap();
    // Polling as the child writes can consume every chunk before any
    // individual poll crosses the limit. Wait for the exit without
    // consuming output, including when start already carried the notice.
    let deadline = Instant::now() + WATCHDOG;
    while !started.contains("[Background") && shell.processes().notices().is_none() {
        assert!(Instant::now() < deadline, "count did not exit");
        thread::sleep(Duration::from_millis(10));
    }
    let last = poll(shell.processes(), "bg-1", 0);
    assert!(last.starts_with("bg-1 exited with code 0 after "), "{last}");
    assert!(
        last.contains("cut from the middle of the new output."),
        "{last}"
    );
    assert!(
        last.contains("line 1\n") && last.contains("line 500\n"),
        "{last}"
    );
    assert!(shell.processes().handles().is_empty());
    assert!(
        last.contains("The whole output is saved as out-1: read it with read_output"),
        "{last}"
    );
    let saved = outputs
        .call(
            &json!({"handle": "out-1", "offset": 500}).to_string(),
            &Cancel::new(),
        )
        .unwrap();
    assert!(saved.contains("line 500"), "{saved}");
    crate::common::finish(runtime);
}

#[test]
fn starts_past_the_limit_or_with_a_timeout_are_refused() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch);
    let timed = json!({"command": "sort", "background": true, "timeout": 5}).to_string();
    let refused = shell.run(&runtime, &timed, &Cancel::new()).unwrap_err();
    assert!(
        refused.starts_with("A background command has no timeout"),
        "{refused}"
    );
    for _ in 0..OPEN {
        start(&shell, &runtime, "sort").unwrap();
    }
    let full = start(&shell, &runtime, "sort").unwrap_err();
    assert!(
        full.starts_with(&format!("{OPEN} background commands are open.")),
        "{full}"
    );
    let processes = shell.processes();
    for (arguments, failure) in [
        (
            json!({"handle": "bg-1", "action": "poll", "wait": 61}),
            "wait must be",
        ),
        (
            json!({"handle": "bg-1", "action": "jump"}),
            "action must be",
        ),
        (json!({"handle": "bg-1", "action": "write"}), "write needs"),
        (json!({"action": "poll"}), "The arguments need a \"handle\""),
        (
            json!({"handle": "bg-99", "action": "poll"}),
            "No background command",
        ),
    ] {
        let error = call(processes, arguments).unwrap_err();
        assert!(error.starts_with(failure), "{error}");
    }
    call(processes, json!({"handle": "bg-1", "action": "stop"})).unwrap();
    let next = start(&shell, &runtime, "sort").unwrap();
    assert!(next.contains(&format!(" as bg-{}.", OPEN + 1)), "{next}");
    crate::common::finish(runtime);
}

#[cfg(unix)]
fn finish_with_sleepers(runtime: Runtime, pids: &[u32]) {
    crate::common::finish(runtime);
    assert!(
        gone_within(pids, Duration::ZERO).is_some(),
        "a background tree outlived the session"
    );
}

#[cfg(windows)]
fn finish_with_sleepers(runtime: Runtime, pids: &[u32]) {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    // Opening by id after shutdown can find an unrelated process that
    // reused the id. Keep each original process object through shutdown.
    let mut sleepers = Vec::new();
    for &pid in pids {
        // SAFETY: each successful open transfers one handle to OwnedHandle.
        let process = unsafe {
            let raw = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            assert!(
                !raw.is_null(),
                "open sleeper {pid}: {}",
                std::io::Error::last_os_error()
            );
            OwnedHandle::from_raw_handle(raw)
        };
        // SAFETY: the process handle is live and has synchronize access.
        let state = unsafe { WaitForSingleObject(process.as_raw_handle(), 0) };
        assert_eq!(state, WAIT_TIMEOUT, "sleeper {pid} exited before shutdown");
        sleepers.push((pid, process));
    }
    crate::common::finish(runtime);
    for (pid, process) in sleepers {
        // SAFETY: the same owned handle remains open for this zero-time check.
        let state = unsafe { WaitForSingleObject(process.as_raw_handle(), 0) };
        assert_eq!(state, WAIT_OBJECT_0, "sleeper {pid} outlived the session");
    }
}
