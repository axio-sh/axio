use super::tools::{read_tool, write_tool};
use super::{WATCHDOG, describe};
use crate::script::{self, Step};
use crate::{
    Batch, Ended, Entry, Event, Item, Prompt, Reason, Request, Status, Stop, Stream, Tool, turn,
};
use std::collections::HashSet;
use std::io;
use std::sync::mpsc;
use std::thread;

fn tool_call(call_id: &str, name: &str, arguments: &str) -> Step {
    Step::ToolCall {
        call_id: call_id.into(),
        name: name.into(),
        arguments: arguments.into(),
    }
}

fn read(call_id: &str) -> Step {
    tool_call(
        call_id,
        "read_file",
        &format!(r#"{{"path":"{call_id}.txt"}}"#),
    )
}

fn write(call_id: &str) -> Step {
    tool_call(
        call_id,
        "write_file",
        &format!(r#"{{"path":"{call_id}.txt","text":"new"}}"#),
    )
}

fn call_item(call_id: &str, name: &str, arguments: &str) -> Item {
    Item::ToolCall {
        call_id: call_id.into(),
        name: name.into(),
        arguments: arguments.into(),
    }
}

fn result(call_id: &str, status: Status, output: &str) -> Item {
    Item::ToolResult {
        call_id: call_id.into(),
        status,
        output: output.into(),
    }
}

/// Fails the way a provider does when a call in its history has no
/// result, or a result has no earlier call.
fn assert_answered(items: &[Item]) {
    let mut calls = HashSet::new();
    let mut answered = HashSet::new();
    for item in items {
        match item {
            Item::ToolCall { call_id, .. } => assert!(calls.insert(call_id), "{items:?}"),
            Item::ToolResult { call_id, .. } => {
                assert!(calls.contains(call_id), "{items:?}");
                assert!(answered.insert(call_id), "{items:?}");
            }
            _ => {}
        }
    }
    assert_eq!(calls, answered, "{items:?}");
}

/// Plays one scripted reply per step and records each request's items,
/// rejecting a history with an unanswered call.
struct Scripted {
    replies: Vec<Vec<Step>>,
    requests: Vec<Vec<Item>>,
}

impl Scripted {
    fn new(replies: Vec<Vec<Step>>) -> Self {
        Scripted {
            replies,
            requests: Vec::new(),
        }
    }

    fn reply(&mut self, request: &Request<'_>, stream: &mut Stream<'_>) -> Result<(), Stop> {
        assert_eq!(request.prompt, "sample");
        assert_eq!(request.step as usize, self.requests.len() + 1);
        assert_answered(request.items);
        self.requests.push(request.items.to_vec());
        let index = (request.step as usize - 1).min(self.replies.len() - 1);
        script::play(&self.replies[index], stream)
    }
}

/// Answers every call with its arguments and records each batch.
fn echo(batches: &mut Vec<Vec<String>>, batch: &mut Batch<'_>) -> Result<(), Stop> {
    let calls: Vec<_> = batch
        .calls()
        .iter()
        .map(|call| (call.call_id.to_string(), call.arguments.to_string()))
        .collect();
    batches.push(calls.iter().map(|(id, _)| id.clone()).collect());
    for (index, (_, arguments)) in calls.into_iter().enumerate() {
        batch.report(index, Ok(format!("ran {arguments}")))?;
    }
    Ok(())
}

fn run(
    tools: &[Tool],
    limit: u32,
    provider: &mut Scripted,
    executor: impl FnMut(&mut Batch<'_>) -> Result<(), Stop>,
    events: &mut Vec<String>,
) -> Ended {
    let (turn, _cancel) = turn();
    turn.run_steps(
        "sample",
        tools,
        limit,
        |request, stream| provider.reply(request, stream),
        executor,
        |event| {
            events.push(describe(event));
            Ok(())
        },
    )
}

#[test]
fn each_request_holds_every_earlier_result_in_order() {
    let mut provider = Scripted::new(vec![
        vec![Step::Text("Looking.".into()), read("a")],
        vec![read("b")],
        vec![Step::Text("Both read.".into())],
    ]);
    let mut batches = Vec::new();
    let mut events = Vec::new();
    let ended = run(
        &[read_tool()],
        3,
        &mut provider,
        |batch| echo(&mut batches, batch),
        &mut events,
    );
    let a = call_item("a", "read_file", r#"{"path":"a.txt"}"#);
    let a_result = result("a", Status::Done, r#"ran {"path":"a.txt"}"#);
    let b = call_item("b", "read_file", r#"{"path":"b.txt"}"#);
    let b_result = result("b", Status::Done, r#"ran {"path":"b.txt"}"#);
    let looking = Item::Message {
        text: "Looking.".into(),
    };
    assert_eq!(ended.outcome, Ok(()));
    assert_eq!(ended.steps, 3);
    assert_eq!(
        provider.requests,
        [
            vec![],
            vec![looking.clone(), a.clone(), a_result.clone()],
            vec![
                looking.clone(),
                a.clone(),
                a_result.clone(),
                b.clone(),
                b_result.clone()
            ],
        ]
    );
    let answer = Item::Message {
        text: "Both read.".into(),
    };
    assert_eq!(ended.items, [looking, a, a_result, b, b_result, answer]);
    assert_eq!(batches, [vec!["a".to_string()], vec!["b".to_string()]]);
    let steps: Vec<_> = events.iter().filter(|e| e.starts_with("step")).collect();
    assert_eq!(steps, ["step 1", "step 2", "step 3"]);
    assert_eq!(events.last().unwrap(), "turn ended Ok(())");
}

#[test]
fn a_reply_without_tool_calls_ends_the_turn_after_one_request() {
    let mut provider = Scripted::new(vec![vec![Step::Text("Done.".into())]]);
    let mut events = Vec::new();
    let ended = run(
        &[read_tool()],
        3,
        &mut provider,
        |_| unreachable!(),
        &mut events,
    );
    assert_eq!(ended.outcome, Ok(()));
    assert_eq!(ended.steps, 1);
    assert_eq!(provider.requests.len(), 1);
    assert_eq!(
        events,
        [
            "turn started".to_string(),
            "step 1".into(),
            format!("1 started {:?}", Item::message()),
            "1 Message \"Done.\"".into(),
            format!(
                "1 completed {:?} None",
                Item::Message {
                    text: "Done.".into()
                }
            ),
            "turn ended Ok(())".into(),
        ]
    );
}

#[test]
fn the_step_limit_ends_a_turn_that_keeps_calling_tools() {
    let mut provider = Scripted::new(vec![vec![read("a")], vec![read("b")], vec![read("c")]]);
    let mut batches = Vec::new();
    let mut events = Vec::new();
    let ended = run(
        &[read_tool()],
        3,
        &mut provider,
        |batch| echo(&mut batches, batch),
        &mut events,
    );
    assert_eq!(ended.outcome, Err(Stop::StepLimit));
    assert_eq!(ended.steps, 3);
    assert_eq!(provider.requests.len(), 3);
    assert_eq!(batches, [vec!["a".to_string()], vec!["b".to_string()]]);
    assert_answered(&ended.items);
    let Some(Item::ToolResult {
        call_id,
        status,
        output,
    }) = ended.items.last()
    else {
        panic!("{:?}", ended.items)
    };
    assert_eq!(call_id, "c");
    assert_eq!(*status, Status::NotRun(Reason::Stopped(Stop::StepLimit)));
    assert!(output.contains("step limit"), "{output}");
    assert_eq!(events.last().unwrap(), "turn ended Err(StepLimit)");
}

#[test]
fn a_zero_step_limit_sends_no_request() {
    let mut provider = Scripted::new(vec![vec![]]);
    let mut events = Vec::new();
    let ended = run(&[], 0, &mut provider, |_| unreachable!(), &mut events);
    assert_eq!(ended.outcome, Err(Stop::StepLimit));
    assert_eq!((ended.steps, ended.items.len()), (0, 0));
    assert_eq!(events, ["turn started", "turn ended Err(StepLimit)"]);
}

#[test]
fn a_call_cut_off_with_its_reply_is_answered_without_running() {
    let tools = [read_tool()];
    let mut requests = Vec::new();
    let (turn, _cancel) = turn();
    let ended = turn.run_steps(
        "sample",
        &tools,
        3,
        |request, stream| {
            requests.push(request.items.to_vec());
            if request.step == 2 {
                return stream.text("Shorter next time.");
            }
            stream.text("Writing.")?;
            let id = stream.start(Item::tool_call("a", "read_file"))?;
            // The reply ends at its output limit inside the arguments.
            stream.delta(id, r#"{"path":"#)
        },
        |_| unreachable!(),
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Ok(()));
    let cut = call_item("a", "read_file", r#"{"path":"#);
    let Item::ToolResult { status, output, .. } = &requests[1][2] else {
        panic!("{requests:?}")
    };
    assert_eq!(*status, Status::NotRun(Reason::Truncated));
    assert!(output.contains("cut off") && output.contains("shorter call"));
    assert_eq!(requests[1][1], cut);
    assert_eq!(ended.items[..3], requests[1][..]);
}

#[test]
fn invalid_and_unknown_calls_are_explained_to_the_model_without_running() {
    let mut provider = Scripted::new(vec![
        vec![
            tool_call("a", "read_file", r#"{"limit":1}"#),
            tool_call("b", "read_file", "not json"),
            tool_call("c", "delete_all", "{}"),
        ],
        vec![Step::Text("Fixed.".into())],
    ]);
    let mut events = Vec::new();
    let ended = run(
        &[read_tool()],
        3,
        &mut provider,
        |_| unreachable!(),
        &mut events,
    );
    assert_eq!(ended.outcome, Ok(()));
    let results: Vec<_> = provider.requests[1]
        .iter()
        .filter_map(|item| match item {
            Item::ToolResult { status, output, .. } => Some((*status, output.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(results.len(), 3);
    assert_eq!(results[0].0, Status::NotRun(Reason::Invalid));
    assert_eq!(
        results[0].1,
        r#"Invalid arguments for read_file: missing required property "/path". Arguments received: {"limit":1}"#
    );
    assert_eq!(results[1].0, Status::NotRun(Reason::Invalid));
    assert!(results[1].1.contains("not valid JSON") && results[1].1.ends_with("not json"));
    assert_eq!(
        results[2],
        (
            Status::NotRun(Reason::Unknown),
            r#"No tool named "delete_all" is available."#
        )
    );
}

#[test]
fn valid_arguments_reach_the_executor_unchanged() {
    let arguments = "{ \"path\" : \"a b.txt\",\n \"limit\": 3 }";
    let mut provider = Scripted::new(vec![vec![tool_call("a", "read_file", arguments)], vec![]]);
    let mut seen = Vec::new();
    let mut events = Vec::new();
    let ended = run(
        &[read_tool()],
        3,
        &mut provider,
        |batch| {
            seen.extend(batch.calls().iter().map(|call| {
                (
                    call.call_id.to_string(),
                    call.name.to_string(),
                    call.arguments.to_string(),
                )
            }));
            batch.report(0, Err("no such file".into()))
        },
        &mut events,
    );
    assert_eq!(ended.outcome, Ok(()));
    assert_eq!(
        seen,
        [("a".into(), "read_file".into(), arguments.to_string())]
    );
    assert_eq!(
        provider.requests[1][1],
        result("a", Status::Failed, "no such file")
    );
}

#[test]
fn mutating_calls_run_alone_in_reply_order_and_reads_share_a_batch() {
    let mut provider = Scripted::new(vec![
        vec![read("a"), read("b"), write("c"), write("d"), read("e")],
        vec![],
    ]);
    let mut batches = Vec::new();
    let mut events = Vec::new();
    let ended = run(
        &[read_tool(), write_tool()],
        3,
        &mut provider,
        |batch| {
            // Answer a shared batch out of order; results keep reply order.
            if batch.calls().len() == 2 {
                batches.push(vec!["a".to_string(), "b".to_string()]);
                batch.report(1, Ok("b".into()))?;
                return batch.report(0, Ok("a".into()));
            }
            echo(&mut batches, batch)
        },
        &mut events,
    );
    assert_eq!(ended.outcome, Ok(()));
    assert_eq!(batches, [vec!["a", "b"], vec!["c"], vec!["d"], vec!["e"]]);
    let order: Vec<_> = ended
        .items
        .iter()
        .map(|item| match item {
            Item::ToolCall { call_id, .. } => format!("call {call_id}"),
            Item::ToolResult { call_id, .. } => format!("result {call_id}"),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        order,
        [
            "call a", "call b", "call c", "call d", "call e", "result a", "result b", "result c",
            "result d", "result e"
        ]
    );
    // Results are items: started as running, then completed with the output.
    assert!(
        events
            .iter()
            .any(|e| e.ends_with(&format!("started {:?}", result("e", Status::Running, ""))))
    );
}

#[test]
fn cancelling_during_a_batch_answers_every_call_and_starts_no_other() {
    let mut provider = Scripted::new(vec![vec![read("a"), read("b"), write("c")]]);
    let (turn, cancel) = turn();
    let mut batches = 0;
    let mut events = Vec::new();
    let ended = turn.run_steps(
        "sample",
        &[read_tool(), write_tool()],
        3,
        |request, stream| provider.reply(request, stream),
        |batch| {
            batches += 1;
            cancel.request();
            assert_eq!(batch.check(), Err(Stop::Cancelled));
            // A result that arrives after the stop is not recorded.
            assert_eq!(batch.report(0, Ok("late".into())), Err(Stop::Cancelled));
            Err(Stop::Cancelled)
        },
        |event| {
            events.push(describe(event));
            Ok(())
        },
    );
    assert_eq!(ended.outcome, Err(Stop::Cancelled));
    assert_eq!(batches, 1);
    assert_answered(&ended.items);
    let results: Vec<_> = ended.items[3..]
        .iter()
        .map(|item| match item {
            Item::ToolResult {
                call_id, status, ..
            } => (call_id.as_str(), *status),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        results,
        [
            ("a", Status::Interrupted),
            ("b", Status::Interrupted),
            ("c", Status::NotRun(Reason::Stopped(Stop::Cancelled))),
        ]
    );
    assert!(!events.iter().any(|e| e.contains("late")));
    let last = &events[events.len() - 4..];
    assert!(last[0].contains("Interrupted") && last[0].ends_with("Some(Cancelled)"));
    assert!(last[1].contains("started") && last[1].contains("NotRun"));
    assert!(last[2].contains("completed") && last[2].ends_with("Some(Cancelled)"));
    assert_eq!(last[3], "turn ended Err(Cancelled)");
}

#[test]
fn cancellation_wakes_an_executor_through_the_stop_token() {
    let mut provider = Scripted::new(vec![vec![read("a")]]);
    let (turn, cancel) = turn();
    let (entered, ready) = mpsc::channel();
    let ended = thread::scope(|scope| {
        let worker = scope.spawn(|| {
            turn.run_steps(
                "sample",
                &[read_tool()],
                3,
                |request, stream| provider.reply(request, stream),
                |batch| {
                    let (wake, woken) = mpsc::channel();
                    let _registration = batch
                        .stop_token()
                        .register(move || wake.send(()).unwrap())?;
                    entered.send(()).unwrap();
                    woken.recv_timeout(WATCHDOG).unwrap();
                    batch.check()
                },
                |_| Ok(()),
            )
        });
        ready.recv_timeout(WATCHDOG).unwrap();
        cancel.request();
        worker.join().unwrap()
    });
    assert_eq!(ended.outcome, Err(Stop::Cancelled));
    assert_eq!(
        ended.items[1],
        result("a", Status::Interrupted, &interrupted_text())
    );
}

fn interrupted_text() -> String {
    "The turn stopped while this call was running, so its outcome is unknown and it may \
     have partly run."
        .into()
}

#[test]
fn a_stop_during_a_reply_answers_its_calls_without_running_them() {
    for (fail, stop) in [(true, Stop::Provider), (false, Stop::Cancelled)] {
        let (turn, cancel) = turn();
        let ended = turn.run_steps(
            "sample",
            &[read_tool()],
            3,
            |_, stream| {
                script::play(&[read("a")], stream)?;
                stream.text("partial")?;
                let id = stream.start(Item::tool_call("b", "read_file"))?;
                stream.delta(id, "{")?;
                if fail {
                    return Err(Stop::Provider);
                }
                cancel.request();
                stream.text("late")
            },
            |_| unreachable!(),
            |_| Ok(()),
        );
        assert_eq!(ended.outcome, Err(stop));
        assert_eq!(ended.steps, 1);
        assert_answered(&ended.items);
        let reason = Status::NotRun(Reason::Stopped(stop));
        let statuses: Vec<_> = ended
            .items
            .iter()
            .map(|item| match item {
                Item::ToolResult { status, .. } => Some(*status),
                _ => None,
            })
            .collect();
        assert_eq!(statuses, [None, None, None, Some(reason), Some(reason)]);
        assert_eq!(
            ended.items[1],
            Item::Message {
                text: "partial".into()
            }
        );
        assert_eq!(ended.items[2], call_item("b", "read_file", "{"));
    }
}

#[test]
fn an_executor_that_leaves_a_call_unanswered_fails_the_turn() {
    let mut provider = Scripted::new(vec![vec![read("a"), read("b")]]);
    let mut events = Vec::new();
    let ended = run(
        &[read_tool()],
        3,
        &mut provider,
        |batch| batch.report(1, Ok("b".into())),
        &mut events,
    );
    assert_eq!(ended.outcome, Err(Stop::Tool));
    assert_eq!(
        ended.items[2..],
        [
            result("a", Status::Interrupted, &interrupted_text()),
            result("b", Status::Done, "b"),
        ]
    );
}

#[test]
fn misreporting_a_batch_fails_the_turn() {
    for index in [1, 2] {
        let mut provider = Scripted::new(vec![vec![read("a"), read("b")]]);
        let mut events = Vec::new();
        let ended = run(
            &[read_tool()],
            3,
            &mut provider,
            |batch| {
                batch.report(1, Ok("b".into()))?;
                assert_eq!(batch.report(index, Ok("again".into())), Err(Stop::Tool));
                batch.report(0, Ok("a".into()))
            },
            &mut events,
        );
        assert_eq!(ended.outcome, Err(Stop::Tool));
        assert_answered(&ended.items);
        assert!(!events.iter().any(|e| e.contains("again")));
    }
}

#[test]
fn an_output_failure_still_answers_every_call_once() {
    let mut provider = Scripted::new(vec![vec![read("a"), write("b")]]);
    let (turn, _cancel) = turn();
    let mut events = Vec::new();
    let ended = turn.run_steps(
        "sample",
        &[read_tool(), write_tool()],
        3,
        |request, stream| provider.reply(request, stream),
        |batch| batch.report(0, Ok("a".into())),
        |event| {
            let failed = matches!(
                event,
                Event::ItemCompleted {
                    item: Item::ToolResult { .. },
                    ..
                }
            );
            events.push(describe(event));
            if failed {
                Err(io::ErrorKind::BrokenPipe.into())
            } else {
                Ok(())
            }
        },
    );
    assert_eq!(ended.outcome, Err(Stop::Output));
    assert_answered(&ended.items);
    // The first result was offered once and kept; the unstarted mutation
    // is answered with a marker.
    assert_eq!(ended.items[2], result("a", Status::Done, "a"));
    assert!(matches!(
        ended.items[3],
        Item::ToolResult {
            status: Status::NotRun(Reason::Stopped(Stop::Output)),
            ..
        }
    ));
    let completed = events.iter().filter(|e| e.contains("completed")).count();
    assert_eq!(completed, 4, "{events:?}");
}

#[test]
fn a_turn_stopped_before_it_starts_sends_nothing() {
    let (turn, cancel) = turn();
    cancel.request();
    let ended = turn.run_steps(
        "sample",
        &[],
        3,
        |_, _| unreachable!(),
        |_| unreachable!(),
        |_| unreachable!(),
    );
    assert_eq!(ended.outcome, Err(Stop::Cancelled));
    assert_eq!((ended.steps, ended.items.len()), (0, 0));
}

#[test]
fn a_refused_call_is_answered_without_running_and_the_turn_continues() {
    let mut provider = Scripted::new(vec![
        vec![write("a"), read("b"), read("c")],
        vec![Step::Text("Understood.".into())],
    ]);
    let mut events = Vec::new();
    let mut ran = Vec::new();
    let ended = run(
        &[read_tool(), write_tool()],
        3,
        &mut provider,
        |batch| {
            for index in 0..batch.calls().len() {
                let call = batch.calls()[index];
                if call.call_id == "b" || call.name == "write_file" {
                    batch.refuse(index, format!("Refused {}.", call.call_id))?;
                } else {
                    ran.push(call.call_id.to_string());
                    batch.report(index, Ok("ran".into()))?;
                }
            }
            Ok(())
        },
        &mut events,
    );
    assert_eq!(ended.outcome, Ok(()));
    assert_eq!(ran, ["c"]);
    let refused = Status::NotRun(Reason::Refused);
    assert_eq!(
        provider.requests[1][3..],
        [
            result("a", refused, "Refused a."),
            result("b", refused, "Refused b."),
            result("c", Status::Done, "ran"),
        ]
    );
    assert!(events.contains(&format!(
        "4 completed {:?} None",
        result("a", refused, "Refused a.")
    )));

    // Answering a refused call again fails the turn like any second answer.
    let mut provider = Scripted::new(vec![vec![read("a")], vec![]]);
    let ended = run(
        &[read_tool()],
        3,
        &mut provider,
        |batch| {
            batch.refuse(0, "No.".into())?;
            batch.report(0, Ok("ran".into()))
        },
        &mut Vec::new(),
    );
    assert_eq!(ended.outcome, Err(Stop::Tool));
}

#[test]
fn every_request_of_a_later_turn_carries_the_earlier_turns() {
    let earlier = [
        Entry::Prompt("First".into()),
        Entry::Item(call_item("a", "read_file", r#"{"path":"a.txt"}"#)),
        Entry::Item(result("a", Status::Done, "one")),
        Entry::Item(Item::Message {
            text: "It says one.".into(),
        }),
        Entry::Prompt("Second".into()),
    ];
    let replies = [vec![read("b")], vec![Step::Text("Done.".into())]];
    let mut seen = Vec::new();
    let (turn, _cancel) = turn();
    let ended = turn.run_steps(
        Prompt {
            history: &earlier,
            text: "sample",
            ..Prompt::default()
        },
        &[read_tool()],
        3,
        |request, stream| {
            seen.push((request.history.to_vec(), request.items.len()));
            script::play(&replies[request.step as usize - 1], stream)
        },
        |batch| batch.report(0, Ok("two".into())),
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Ok(()));
    assert_eq!(seen, [(earlier.to_vec(), 0), (earlier.to_vec(), 2)]);
    // The turn's own items exclude the earlier turns.
    assert_eq!(ended.items.len(), 3);
}

#[test]
fn a_discarded_reply_leaves_nothing_and_its_ids_are_not_reused() {
    let (turn, _) = turn();
    let mut events = Vec::new();
    let mut attempts = 0;
    let ended = turn.run_steps(
        "sample",
        &[read_tool()],
        4,
        |request, stream: &mut Stream<'_>| {
            assert!(request.items.is_empty(), "the discarded reply is not sent");
            attempts += 1;
            // A completed item and an open one, then the reply breaks off.
            let thought = stream.start(Item::reasoning())?;
            stream.delta(thought, "partial thought")?;
            stream.complete(thought)?;
            stream.text("Partial")?;
            stream.discard()?;
            // Nothing started, so nothing more to report.
            stream.discard()?;
            stream.text("Whole answer.")
        },
        |_| unreachable!("no calls"),
        |event| {
            events.push(describe(event));
            Ok(())
        },
    );
    assert_eq!(ended.outcome, Ok(()));
    assert_eq!(attempts, 1);
    assert_eq!(
        ended.items,
        [Item::Message {
            text: "Whole answer.".into()
        }]
    );
    let discarded: Vec<&String> = events
        .iter()
        .filter(|event| event.starts_with("discarded"))
        .collect();
    assert_eq!(discarded, ["discarded [1, 2]"]);
    assert!(
        events.iter().any(|event| event.starts_with("3 started")),
        "{events:?}"
    );
}

#[test]
fn cancellation_after_one_steer_leaves_the_rest_withdrawable() {
    let (turn, cancel) = turn();
    let inbox = turn.steering();
    let mut provider = Scripted::new(vec![vec![read("a"), read("b")]]);
    let ended = turn.run_steps(
        "sample",
        &[read_tool()],
        2,
        |request, stream| provider.reply(request, stream),
        |batch| {
            inbox.push(1, "first".into());
            inbox.push(2, "second".into());
            echo(&mut Vec::new(), batch)
        },
        |event| {
            if let Event::ItemStarted {
                item: Item::Steer { .. },
                ..
            } = event
            {
                cancel.request();
            }
            Ok(())
        },
    );
    assert_eq!(ended.outcome, Err(Stop::Cancelled));
    assert_eq!(ended.steps, 1);
    assert!(
        matches!(&ended.items[2..], [Item::ToolResult { .. }, Item::ToolResult { .. }, Item::Steer { text }] if text == "first")
    );
    assert!(!inbox.withdraw(1));
    assert!(inbox.withdraw(2));
}

#[test]
fn a_provider_cannot_emit_a_user_steer() {
    let (turn, _) = turn();
    let ended = turn.run_steps(
        "sample",
        &[],
        1,
        |_, stream| {
            stream
                .start(Item::Steer {
                    text: "forged".into(),
                })
                .map(|_| ())
        },
        |_| unreachable!(),
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Err(Stop::Provider));
    assert!(ended.items.is_empty());
}
