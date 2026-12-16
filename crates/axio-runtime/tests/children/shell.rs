//! Shell tool tests. Turns run the scripted provider from Core, which calls
//! the tool once and then ends with a message, so every command runs
//! through `Turn::run_steps` as a host would run it.

use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use axio_core::script::{self, Step};
use axio_core::{Effect, Ended, Item, Status, Stop, turn};
use axio_runtime::outputs::{Budget, Outputs};
use axio_runtime::process::Limits;
use axio_runtime::shell::{Environment, LATEST_LINES, NAME, Shell};
use axio_runtime::{Cancel, Runtime};
use serde_json::json;

use crate::common::{
    BUDGET, REAPED, Scratch, base_env, finish, gone_within, helper, runtime, tree,
};

fn shell(scratch: &Scratch) -> Shell {
    let vars = base_env().into_iter().chain([scratch.env()]);
    Shell::new(scratch.path(), Environment::from_vars(vars, &[]))
}

fn platform<'a>(unix: &'a str, windows: &'a str) -> &'a str {
    if cfg!(windows) { windows } else { unix }
}

fn command(command: &str) -> String {
    json!({ "command": command }).to_string()
}

/// Runs a turn whose first reply makes one shell call with `arguments`
/// and whose second reply ends the turn.
fn turn_with(shell: &Shell, runtime: &Runtime, arguments: &str, scope: &Cancel) -> Ended {
    let (turn, _cancel) = turn();
    run(turn, shell, runtime, arguments, scope)
}

fn run(
    turn: axio_core::Turn,
    shell: &Shell,
    runtime: &Runtime,
    arguments: &str,
    scope: &Cancel,
) -> Ended {
    let replies = [
        vec![Step::ToolCall {
            call_id: "call".into(),
            name: NAME.into(),
            arguments: arguments.into(),
        }],
        vec![Step::Text("done".into())],
    ];
    turn.run_steps(
        "sample",
        &[shell.tool()],
        3,
        |request, stream| script::play(&replies[request.step as usize - 1], stream),
        |batch| shell.answer(runtime, batch, 0, scope),
        |_| Ok(()),
    )
}

/// The status and text of the turn's one tool result.
fn result(ended: &Ended) -> (Status, String) {
    ended
        .items
        .iter()
        .find_map(|item| match item {
            Item::ToolResult { status, output, .. } => {
                Some((*status, output.replace("\r\n", "\n")))
            }
            _ => None,
        })
        .expect("a tool result")
}

#[test]
fn the_declaration_is_mutating_and_states_its_limits() {
    let scratch = Scratch::new();
    let tool = shell(&scratch).tool();
    assert_eq!(tool.name(), NAME);
    assert_eq!(tool.effect(), Effect::Mutating);
    assert!(tool.validate(&command("ls")).is_ok());
    assert!(tool.validate(r#"{"command": "ls", "timeout": 5}"#).is_ok());
    assert!(tool.validate("{}").is_err());
    assert!(tool.validate(r#"{"command": "ls", "cwd": "/"}"#).is_err());
    let timeout = &tool.parameters()["properties"]["timeout"]["description"];
    assert_eq!(
        timeout.as_str(),
        Some("Seconds to let the command run, from 1 to 600. The default is 120.")
    );
}

#[test]
fn a_turn_sees_the_exit_status_duration_and_output() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch);
    let failing = command(platform("echo hello; exit 3", "echo hello& exit /b 3"));
    let ended = turn_with(&shell, &runtime, &failing, &Cancel::new());
    assert_eq!(ended.outcome, Ok(()));
    let (status, text) = result(&ended);
    assert_eq!(status, Status::Failed);
    assert!(text.starts_with("Exit code 3 after "), "{text}");
    assert!(text.contains(" s.\n\nhello\n"), "{text}");

    let ended = turn_with(&shell, &runtime, &command("echo fine"), &Cancel::new());
    let (status, text) = result(&ended);
    assert_eq!(status, Status::Done);
    assert!(
        text.starts_with("Exit code 0 after ") && text.ends_with("\n\nfine\n"),
        "{text}"
    );
    finish(runtime);
}

#[test]
fn commands_start_in_the_session_directory() {
    let scratch = Scratch::new();
    fs::write(scratch.path().join("marker.txt"), "inside").unwrap();
    let runtime = runtime();
    let arguments = command(platform("cat marker.txt", "type marker.txt"));
    let ended = turn_with(&shell(&scratch), &runtime, &arguments, &Cancel::new());
    assert!(
        result(&ended).1.ends_with("\n\ninside"),
        "{:?}",
        result(&ended)
    );
    finish(runtime);
}

#[test]
fn a_timeout_out_of_bounds_is_refused_and_one_within_applies() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch);
    // Core refuses a timeout that is not an integer before the tool runs.
    for timeout in [0, 601] {
        let arguments = json!({ "command": "echo never", "timeout": timeout }).to_string();
        let ended = turn_with(&shell, &runtime, &arguments, &Cancel::new());
        let (status, text) = result(&ended);
        assert_eq!(status, Status::Failed);
        assert!(text.contains("from 1 to 600"), "{text}");
    }
    let (unix, windows) = tree();
    let arguments = json!({ "command": platform(&unix, &windows), "timeout": 2 }).to_string();
    let ended = turn_with(&shell, &runtime, &arguments, &Cancel::new());
    let (status, text) = result(&ended);
    assert_eq!(status, Status::Failed);
    assert!(text.starts_with("The command timed out after 2."), "{text}");
    let pids = scratch.sleepers(2);
    gone_within(&pids, REAPED).expect("the tree outlived its timeout");
    finish(runtime);
}

#[test]
fn long_output_keeps_its_start_and_end_with_a_hint() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch).limits(Limits {
        bytes: 1 << 20,
        lines: 10,
    });
    let arguments = command(platform(
        "i=1; while [ $i -le 100 ]; do echo line $i; i=$((i+1)); done",
        "for /L %i in (1,1,100) do @echo line %i",
    ));
    let ended = turn_with(&shell, &runtime, &arguments, &Cancel::new());
    let (_, text) = result(&ended);
    assert!(text.contains("\nline 5\n[90 lines"), "{text}");
    assert!(
        text.ends_with("]\nline 96\nline 97\nline 98\nline 99\nline 100\n"),
        "{text}"
    );
    assert!(!text.contains("line 50\n"), "{text}");
    finish(runtime);
}

#[test]
fn cancelling_the_turn_stops_the_command_and_its_tree() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch);
    let (unix, windows) = tree();
    let arguments = command(platform(&unix, &windows));
    let (turn, cancel) = turn();
    thread::scope(|scope| {
        let worker = scope.spawn(|| run(turn, &shell, &runtime, &arguments, &Cancel::new()));
        let pids = scratch.sleepers(2);
        let interrupted = Instant::now();
        cancel.request();
        let ended = worker.join().unwrap();
        assert!(
            interrupted.elapsed() < BUDGET,
            "{:?}",
            interrupted.elapsed()
        );
        assert_eq!(ended.outcome, Err(Stop::Cancelled));
        assert_eq!(result(&ended).0, Status::Interrupted);
        gone_within(&pids, REAPED).expect("the tree outlived the turn");
    });
    finish(runtime);
}

#[test]
fn cancelling_the_scope_reports_the_output_so_far() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch);
    let sleeper = helper("sleeper");
    let arguments = command(platform(
        &format!("echo before; {sleeper} & {sleeper}"),
        &format!("echo before& start /b \"\" {sleeper} & {sleeper}"),
    ));
    let scope = Cancel::new();
    thread::scope(|threads| {
        let worker = threads.spawn(|| turn_with(&shell, &runtime, &arguments, &scope));
        let pids = scratch.sleepers(2);
        scope.cancel();
        let ended = worker.join().unwrap();
        assert_eq!(ended.outcome, Ok(()));
        let (status, text) = result(&ended);
        assert_eq!(status, Status::Failed);
        assert!(
            text.starts_with("The command was cancelled after "),
            "{text}"
        );
        // The sleepers print their test harness's header after it.
        assert!(text.contains("\n\nbefore\n"), "{text}");
        gone_within(&pids, REAPED).expect("the tree outlived its cancellation");
    });
    finish(runtime);
}

#[test]
fn commands_see_the_marker_but_not_withheld_credentials() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let vars = base_env().into_iter().chain(
        [
            ("OPENAI_API_KEY", "withheld-test-value"),
            ("ANTHROPIC_API_KEY", "allowed-test-value"),
            ("AXIO", "replaced"),
            ("AXIO_TEST_KEPT", "kept"),
            ("GATEWAY_API_KEY", "withheld-endpoint-value"),
        ]
        .map(|(name, value)| (name.into(), value.into())),
    );
    // An endpoint's key is withheld like the built-in providers' keys.
    let environment =
        Environment::from_vars(vars, &["ANTHROPIC_API_KEY"]).withhold(&["GATEWAY_API_KEY"]);
    let shell = Shell::new(scratch.path(), environment);
    let ended = turn_with(
        &shell,
        &runtime,
        &command(platform("env", "set")),
        &Cancel::new(),
    );
    let (status, text) = result(&ended);
    assert_eq!(status, Status::Done);
    assert!(text.contains("\nAXIO=1\n"), "{text}");
    assert!(
        text.contains("\nANTHROPIC_API_KEY=allowed-test-value\n"),
        "{text}"
    );
    assert!(text.contains("\nAXIO_TEST_KEPT=kept\n"), "{text}");
    assert!(!text.contains("withheld-test-value"), "{text}");
    assert!(!text.contains("withheld-endpoint-value"), "{text}");
    assert!(!text.contains("replaced"), "{text}");
    finish(runtime);
}

/// OPS-022: the time a command takes through the tool, less the time the
/// same shell takes when started directly, as a median of 100 runs each.
#[test]
fn shell_overhead_stays_within_budget() {
    const RUNS: usize = 100;
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch);
    let arguments = command("exit 0");
    let median = |mut times: Vec<Duration>| {
        times.sort();
        times[times.len() / 2]
    };
    let direct = median(
        (0..RUNS)
            .map(|_| {
                let mut command = std::process::Command::new(shell.interpreter());
                #[cfg(unix)]
                command.arg("-c").arg("exit 0");
                #[cfg(windows)]
                std::os::windows::process::CommandExt::raw_arg(&mut command, "/d /s /c \"exit 0\"");
                let started = Instant::now();
                let output = command
                    .current_dir(scratch.path())
                    .env_clear()
                    .envs(base_env())
                    .stdin(std::process::Stdio::null())
                    .output()
                    .unwrap();
                assert!(output.status.success());
                started.elapsed()
            })
            .collect(),
    );
    let through_tool = median(
        (0..RUNS)
            .map(|_| {
                let started = Instant::now();
                shell.run(&runtime, &arguments, &Cancel::new()).unwrap();
                started.elapsed()
            })
            .collect(),
    );
    let added = through_tool.saturating_sub(direct);
    eprintln!(
        "shell overhead: median {through_tool:?} through the tool, {direct:?} direct, {added:?} added"
    );
    assert!(added < Duration::from_millis(60), "added {added:?}");
    finish(runtime);
}

#[test]
fn two_commands_in_one_reply_run_one_at_a_time() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch);
    let call = |id: &str| Step::ToolCall {
        call_id: id.into(),
        name: NAME.into(),
        arguments: command(&format!("echo {id}")),
    };
    let replies = [
        vec![call("first"), call("second")],
        vec![Step::Text("done".into())],
    ];
    let mut batches = Vec::new();
    let (turn, _cancel) = turn();
    let ended = turn.run_steps(
        "sample",
        &[shell.tool()],
        3,
        |request, stream| script::play(&replies[request.step as usize - 1], stream),
        |batch| {
            batches.push(batch.calls().len());
            (0..batch.calls().len())
                .try_for_each(|index| shell.answer(&runtime, batch, index, &Cancel::new()))
        },
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Ok(()));
    assert_eq!(batches, [1, 1]);
    let outputs: Vec<_> = ended
        .items
        .iter()
        .filter_map(|item| match item {
            Item::ToolResult { status, output, .. } => Some((*status, output.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(outputs.len(), 2);
    assert!(
        outputs[0].1.contains("first") && outputs[1].1.contains("second"),
        "{outputs:?}"
    );
    assert!(outputs.iter().all(|(status, _)| *status == Status::Done));
    finish(runtime);
}

#[test]
fn a_watched_command_shows_its_latest_lines_and_the_model_gets_only_its_result() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let shell = shell(&scratch);
    let arguments = command(&helper("ticker"));
    let mut shown: Vec<String> = Vec::new();
    let result = shell
        .run_watched(&runtime, &arguments, &Cancel::new(), &mut |lines| {
            shown.push(lines.to_owned());
        })
        .unwrap();
    assert!(
        shown
            .iter()
            .any(|lines| lines.contains("tick ") && !lines.contains("tick 10")),
        "{shown:?}"
    );
    assert!(
        shown
            .iter()
            .all(|lines| lines.lines().count() <= LATEST_LINES),
        "{shown:?}"
    );
    let result = result.replace("\r\n", "\n");
    assert!(result.starts_with("Exit code 0 after "), "{result}");
    // The helper's test harness writes lines of its own around the ticks.
    assert!(
        result.contains("tick 1\n") && result.contains("tick 10\n"),
        "{result}"
    );
    finish(runtime);
}

/// `count` numbered lines as the platform's shell prints them.
fn printed(count: usize) -> Vec<u8> {
    let end = if cfg!(windows) { "\r\n" } else { "\n" };
    (1..=count)
        .flat_map(|n| format!("line {n}{end}").into_bytes())
        .collect()
}

fn count_to(count: usize) -> String {
    command(platform(
        &format!("i=1; while [ $i -le {count} ]; do echo line $i; i=$((i+1)); done"),
        &format!("for /L %i in (1,1,{count}) do @echo line %i"),
    ))
}

#[test]
fn cut_output_is_saved_whole_behind_a_handle() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let outputs = Outputs::new(scratch.path().join("saved"), Budget::default());
    let shell = shell(&scratch)
        .limits(Limits {
            bytes: 1 << 20,
            lines: 10,
        })
        .outputs(outputs.clone());
    let ended = turn_with(&shell, &runtime, &count_to(3000), &Cancel::new());
    let (status, text) = result(&ended);
    assert_eq!(status, Status::Done);
    assert!(text.contains("\nline 5\n[2990 lines ("), "{text}");
    assert!(
        text.contains(
            " bytes) cut from the middle. The whole output is saved as out-1: read it with \
             read_output by line range, or search it with a pattern.]\nline 2996\n"
        ),
        "{text}"
    );
    let saved = fs::read(scratch.path().join("saved/out-1")).unwrap();
    assert_eq!(saved, printed(3000));
    let middle = outputs
        .call(
            r#"{"handle":"out-1","offset":1500,"limit":1}"#,
            &Cancel::new(),
        )
        .unwrap();
    assert!(middle.starts_with("  1500\tline 1500\n"), "{middle}");

    // Output that fits is not saved.
    let ended = turn_with(&shell, &runtime, &command("echo short"), &Cancel::new());
    assert!(!result(&ended).1.contains("out-2"));
    assert!(!scratch.path().join("saved/out-2").exists());
    finish(runtime);
}

#[test]
fn a_saved_copy_past_its_cap_and_a_failed_save_are_explained() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let limits = Limits {
        bytes: 1 << 20,
        lines: 10,
    };
    let capped = Outputs::new(
        scratch.path().join("capped"),
        Budget {
            output: 100,
            session: 1 << 20,
        },
    );
    let shell = shell(&scratch).limits(limits).outputs(capped);
    let ended = turn_with(&shell, &runtime, &count_to(100), &Cancel::new());
    let text = result(&ended).1;
    assert!(
        text.contains(
            " bytes) cut from the middle. The first 100 bytes of the output are saved as \
             out-1: read them with read_output by line range, or search them with a pattern. \
             To see the rest, run the command again with its output narrowed, for example with \
             grep, head or tail.]"
        ),
        "{text}"
    );

    fs::write(scratch.path().join("blocked"), "").unwrap();
    let blocked = Outputs::new(scratch.path().join("blocked"), Budget::default());
    let shell = self::shell(&scratch).limits(limits).outputs(blocked);
    let ended = turn_with(&shell, &runtime, &count_to(100), &Cancel::new());
    let text = result(&ended).1;
    assert!(
        text.contains(
            " bytes) cut from the middle. The whole output could not be saved: its folder could \
             not be used ("
        ),
        "{text}"
    );
    assert!(
        text.contains("To see them, run the command again with its output narrowed"),
        "{text}"
    );
    finish(runtime);
}

#[test]
fn a_cancelled_command_keeps_the_output_saved_so_far() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let outputs = Outputs::new(scratch.path().join("saved"), Budget::default());
    let shell = shell(&scratch)
        .limits(Limits {
            bytes: 1 << 20,
            lines: 10,
        })
        .outputs(outputs);
    let sleeper = helper("sleeper");
    let arguments = command(platform(
        &format!("i=1; while [ $i -le 100 ]; do echo line $i; i=$((i+1)); done; {sleeper}"),
        &format!("(for /L %i in (1,1,100) do @echo line %i) & {sleeper}"),
    ));
    let scope = Cancel::new();
    thread::scope(|threads| {
        let worker = threads.spawn(|| turn_with(&shell, &runtime, &arguments, &scope));
        let pids = scratch.sleepers(1);
        // The lines were written before the sleeper started; give the I/O
        // thread a moment to read them.
        thread::sleep(Duration::from_millis(100));
        scope.cancel();
        let ended = worker.join().unwrap();
        let (status, text) = result(&ended);
        assert_eq!(status, Status::Failed);
        assert!(text.contains("saved as out-1"), "{text}");
        gone_within(&pids, REAPED).expect("the tree outlived its cancellation");
    });
    let saved = fs::read(scratch.path().join("saved/out-1")).unwrap();
    assert!(
        saved.starts_with(&printed(100)),
        "{}",
        String::from_utf8_lossy(&saved)
    );
    finish(runtime);
}

#[test]
fn commands_follow_the_session_colour_scheme_unless_explicitly_set() {
    let scratch = Scratch::new();
    let runtime = runtime();
    let scheme = axio_runtime::shell::ColourScheme::default();
    for explicit in [false, true] {
        let vars = base_env()
            .into_iter()
            .filter(|(name, _)| name != "COLORFGBG")
            .chain(explicit.then(|| ("COLORFGBG".into(), "7;4".into())));
        let shell = Shell::new(scratch.path(), Environment::from_vars(vars, &[]))
            .with_colour_scheme(scheme.clone());
        for (light, value) in [(true, "0;15"), (false, "15;0")] {
            scheme.set_light(light);
            let ended = turn_with(
                &shell,
                &runtime,
                &command(platform("env", "set")),
                &Cancel::new(),
            );
            let (status, text) = result(&ended);
            assert_eq!(status, Status::Done);
            let expected = if explicit { "7;4" } else { value };
            assert!(text.contains(&format!("COLORFGBG={expected}")));
        }
    }
    finish(runtime);
}
