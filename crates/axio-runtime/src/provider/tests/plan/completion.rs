//! Validate the end of a ChatGPT reply after the text or calls have streamed.
use super::*;

fn changed_stream(fixture: &[u8], change: impl FnOnce(&mut Vec<Value>)) -> Reply {
    let mut events: Vec<Value> = std::str::from_utf8(fixture)
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    change(&mut events);
    let mut wire = String::new();
    for (index, mut event) in events.into_iter().enumerate() {
        event["sequence_number"] = json!(index);
        wire.push_str(&format!("data: {event}\n\n"));
    }
    Reply::stream(wire.as_bytes())
}

fn omit_snapshot(events: &mut [Value]) {
    events.last_mut().unwrap()["response"]["output"] = json!([]);
}

fn pad_text(events: &mut Vec<Value>) {
    let at = events
        .iter()
        .position(|e| e["type"] == "response.output_text.done")
        .unwrap();
    let mut padding = events[at - 1].clone();
    padding["delta"] = json!("");
    events.insert(at, padding);
}

fn with_plan_replies(replies: Vec<Reply>, check: impl FnOnce(&Runtime, &mut Responses)) {
    let folder = Folder::new();
    let mut script = grants(credentials());
    script.extend(replies);
    let server = Server::start(script);
    let store = chatgpt::Store::fixture(folder.path(), &server.base());
    let runtime = Runtime::start(Config::default()).unwrap();
    store
        .login(&runtime, &Cancel::new(), None, browser)
        .unwrap();
    let mut provider = Responses::chatgpt(store.session("example").unwrap());
    check(&runtime, &mut provider);
    released(runtime);
    assert!(
        !server
            .finish()
            .iter()
            .any(|e| matches!(e, Event::Extra | Event::Failed(_)))
    );
}

#[test]
fn chatgpt_end_of_reply_can_omit_the_duplicate_output_after_item_done() {
    let replies = vec![
        changed_stream(TEXT, |events| {
            events.last_mut().unwrap()["response"]
                .as_object_mut()
                .unwrap()
                .remove("output");
        }),
        changed_stream(TEXT, |events| omit_snapshot(events))
            .stream_head(200, Some("application/octet-stream")),
        changed_stream(TEXT, |events| {
            events.last_mut().unwrap()["response"]["output"] = Value::Null
        }),
    ];
    with_plan_replies(replies, |runtime, provider| {
        for _ in 0..3 {
            let end = ask(runtime, provider);
            assert!(
                matches!(&end.items[..], [Item::Message { text }] if text == "Hello, world. 雪🌱")
            );
            assert_eq!(end.outcome, Ok(()), "{:?}", provider.failure());
            assert_eq!(provider.usage()[0].unwrap().total, 18);
            assert_eq!(provider.attempts(), 1);
        }
    });
}

#[test]
fn chatgpt_end_of_reply_skips_an_explicit_empty_text_delta() {
    let reply = changed_stream(TEXT, pad_text);
    with_plan_replies(vec![reply], |runtime, provider| {
        let end = ask(runtime, provider);
        assert_eq!(end.outcome, Ok(()), "{:?}", provider.failure());
        assert!(matches!(&end.items[..], [Item::Message { text }] if text == "Hello, world. 雪🌱"));
        assert_eq!(provider.attempts(), 1);
    });
}

#[test]
fn chatgpt_end_of_reply_reports_only_the_failed_check_without_retrying() {
    let cases = [
        (
            changed_stream(TEXT, |events| {
                events.last_mut().unwrap()["response"]["id"] = json!("private-fixture")
            }),
            "response.completed identity",
        ),
        (
            changed_stream(TEXT, |events| {
                events.last_mut().unwrap()["response"]["output"][0]["content"][0]["text"] =
                    json!("private-fixture")
            }),
            "response.completed snapshot",
        ),
        (
            changed_stream(TEXT, |events| {
                events.last_mut().unwrap()["response"]["usage"]["total_tokens"] = json!(1)
            }),
            "response.completed usage",
        ),
        (
            changed_stream(TEXT, |events| {
                let at = events.len() - 2;
                events.remove(at);
                events.last_mut().unwrap()["response"]["output"] = json!([]);
            }),
            "response.completed unfinished",
        ),
        (
            changed_stream(TEXT, |events| {
                let delta = events
                    .iter_mut()
                    .find(|e| e["type"] == "response.output_text.delta")
                    .unwrap();
                delta.as_object_mut().unwrap().remove("delta");
            }),
            "response.output_text.delta",
        ),
        (
            changed_stream(TEXT, |events| {
                let event = events
                    .iter_mut()
                    .find(|e| e["type"] == "response.output_text.done")
                    .unwrap();
                event["text"] = json!("private-fixture");
            }),
            "response.output_text.done",
        ),
        (
            changed_stream(TEXT, |events| {
                events.last_mut().unwrap()["type"] = json!("private-fixture")
            }),
            "unknown event",
        ),
    ];
    let (replies, checks): (Vec<_>, Vec<_>) = cases.into_iter().unzip();
    with_plan_replies(replies, |runtime, provider| {
        for check in checks {
            assert_eq!(ask(runtime, provider).outcome, Err(Stop::Provider));
            let failure = provider.failure().unwrap();
            assert!(!format!("{failure} {failure:?}").contains("private-fixture"));
            assert!(failure.to_string().contains(check), "{check}: {failure}");
            assert!(provider.usage().is_empty());
            assert_eq!(provider.attempts(), 1);
        }
    });
}

#[test]
fn only_the_chatgpt_route_accepts_an_omitted_final_snapshot() {
    let server = Server::start(vec![
        changed_stream(TEXT, |events| omit_snapshot(events)),
        changed_stream(TEXT, pad_text),
    ]);
    let runtime = Runtime::start(Config::default()).unwrap();
    let mut api = provider(&server);
    for _ in 0..2 {
        assert_eq!(ask(&runtime, &mut api).outcome, Err(Stop::Provider));
        assert_eq!(api.failure(), Some(Failure::Protocol));
    }
    released(runtime);
}

#[test]
fn chatgpt_end_of_reply_requires_verified_tools_before_a_compact_completion() {
    let replies = vec![
        changed_stream(READ, |events| {
            let item = events
                .iter_mut()
                .find(|event| {
                    event["type"] == "response.output_item.done"
                        && event["item"]["type"] == "function_call"
                })
                .unwrap();
            item["item"]["arguments"] = json!("{}");
            events.last_mut().unwrap()["response"]["output"] = json!([]);
        }),
        changed_stream(READ, |events| {
            events.last_mut().unwrap()["response"]["output"]
                .as_array_mut()
                .unwrap()
                .pop();
        }),
        changed_stream(READ, |events| omit_snapshot(events)),
        changed_stream(ANSWER, |events| omit_snapshot(events)),
    ];
    with_plan_replies(replies, |runtime, provider| {
        let work = Folder::new();
        fs::write(work.path().join("notes.txt"), "one\n").unwrap();
        let mut files = Files::new(work.path()).unwrap();
        for valid in [false, false, true] {
            let mut calls = 0;
            let (turn, _) = turn();
            let ended = turn.run_steps(
                "Read notes.txt.",
                &Files::tools(),
                3,
                |request, stream| provider.step(runtime, request, stream),
                |batch| {
                    calls += 1;
                    files.execute(batch)
                },
                |_| Ok(()),
            );
            assert_eq!(calls, usize::from(valid));
            assert_eq!(
                ended.outcome,
                if valid { Ok(()) } else { Err(Stop::Provider) }
            );
        }
    });
}

#[test]
fn chatgpt_end_of_reply_still_requires_a_completion_after_the_text() {
    let (prefix, _) = std::str::from_utf8(TEXT)
        .unwrap()
        .split_once("event: response.completed")
        .unwrap();
    let replies = ["[DONE]", "private-fixture"]
        .map(|data| Reply::stream(format!("{prefix}data: {data}\n\n").as_bytes()));
    with_plan_replies(replies.into(), |runtime, provider| {
        for expected in ["missing response.completed", "event data"] {
            let end = ask(runtime, provider);
            assert_eq!(end.outcome, Err(Stop::Provider));
            assert!(
                matches!(&end.items[..], [Item::Message { text }] if text == "Hello, world. 雪🌱")
            );
            let message = provider.failure().unwrap().to_string();
            assert!(
                message.contains(expected) && !message.contains("private-fixture"),
                "{message}"
            );
            assert_eq!(provider.attempts(), 1);
        }
    });
}

fn annotation() -> Value {
    json!({
        "type": "response.output_text.annotation.added",
        "item_id": "msg_text", "output_index": 0, "content_index": 0, "annotation_index": 0,
        "annotation": {"type":"file_citation","file_id":"f","index":0,"filename":"private-fixture"}
    })
}

fn before_completion(events: &mut Vec<Value>, event: Value) {
    assert_eq!(events.last().unwrap()["type"], "response.completed");
    events.insert(events.len() - 1, event);
}

#[test]
fn chatgpt_waits_for_completion_through_additional_notifications() {
    let extra = json!({"type":"fixture.stats", "response_id":"resp_text",
                       "usage":{"total_tokens":90}, "details":"private-fixture"});
    let replies = vec![
        changed_stream(TEXT, |events| before_completion(events, extra)),
        changed_stream(TEXT, |events| {
            let at = events
                .iter()
                .position(|e| e["type"] == "response.output_text.done")
                .unwrap();
            events.insert(at, annotation());
        }),
        changed_stream(TEXT, |events| {
            let progress = events[1].clone();
            before_completion(events, progress);
            omit_snapshot(events);
        }),
    ];
    with_plan_replies(replies, |runtime, provider| {
        for kind in ["metadata", "annotation", "progress"] {
            let end = ask(runtime, provider);
            assert_eq!(end.outcome, Ok(()), "{kind}: {:?}", provider.failure());
            assert!(
                matches!(&end.items[..], [Item::Message { text }] if text == "Hello, world. 雪🌱")
            );
            assert_eq!(provider.usage()[0].unwrap().total, 18);
            assert_eq!(provider.attempts(), 1);
        }
    });
}

#[test]
fn chatgpt_notifications_cannot_change_or_complete_the_reply() {
    let mut wrong_item = annotation();
    wrong_item["item_id"] = json!("private-fixture");
    let cases = [
        (wrong_item, "annotation"),
        (
            json!({"type":"fixture.stats","output_index":0,"item_id":"private-fixture"}),
            "identity",
        ),
        (
            json!({"type":"fixture.stats","output_index":0,"item_id":"msg_text","content_index":1}),
            "identity",
        ),
        (
            json!({"type":"fixture.stats","content":["private-fixture"]}),
            "unknown event",
        ),
        (json!({"type":"response.created"}), "response.created"),
        (
            json!({"type":"response.in_progress","response":{"status":"in_progress","id":"private-fixture"}}),
            "response.in_progress",
        ),
        (
            json!({"type":"fixture.stats","response_id":"private-fixture"}),
            "identity",
        ),
        (
            json!({"type":"private-fixture","delta":"private-fixture"}),
            "unknown event",
        ),
        (
            json!({"type":"private-fixture","item":{"type":"function_call","id":"private-fixture"}}),
            "unknown event",
        ),
        (
            json!({"type":"private-fixture","error":{"message":"private-fixture"}}),
            "unknown event",
        ),
        (json!({"type":"response.cancelled"}), "cancel"),
        (json!({"type":"response.done"}), "unknown event"),
    ];
    let (replies, checks): (Vec<_>, Vec<_>) = cases
        .into_iter()
        .map(|(extra, check)| {
            (
                changed_stream(TEXT, |events| before_completion(events, extra)),
                check,
            )
        })
        .unzip();
    with_plan_replies(replies, |runtime, provider| {
        for check in checks {
            let end = ask(runtime, provider);
            assert_eq!(end.outcome, Err(Stop::Provider));
            let failure = provider.failure().unwrap();
            assert!(failure.to_string().contains(check), "{check}: {failure}");
            assert!(!format!("{failure} {failure:?}").contains("private-fixture"));
            assert_eq!(provider.attempts(), 1);
            assert!(provider.usage().is_empty());
        }
    });
}

fn run_edit(runtime: &Runtime, provider: &mut Responses, root: &Path) -> (Ended, usize) {
    let mut files = Files::new(root).unwrap();
    let (turn, _) = turn();
    let mut batches = 0;
    let end = turn.run_steps(
        "Change one to two in notes.txt.",
        &Files::tools(),
        4,
        |request, stream| provider.step(runtime, request, stream),
        |batch| {
            batches += 1;
            files.execute(batch)
        },
        |_| Ok(()),
    );
    (end, batches)
}

#[test]
fn chatgpt_rejects_foreign_or_changing_tool_namespaces_before_editing() {
    let local = Some("axio");
    let other = Some("other");
    let cases = [
        [other, other, other],
        [local, other, local],
        [local, local, other],
        [local, local, None],
        [None, local, local],
    ];
    let mut replies = Vec::new();
    for [added, done, completed] in cases {
        replies.push(Reply::stream(READ));
        replies.push(changed_stream(EDIT, |events| {
            // The third output item in the edit fixture is the tool call.
            events[16]["item"]["namespace"] = json!(added);
            events[21]["item"]["namespace"] = json!(done);
            events[22]["response"]["output"][2]["namespace"] = json!(completed);
        }));
    }
    with_plan_replies(replies, |runtime, provider| {
        let work = Folder::new();
        let path = work.path().join("notes.txt");
        fs::write(&path, "one\n").unwrap();
        for namespaces in cases {
            let (end, batches) = run_edit(runtime, provider, work.path());
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                "one\n",
                "{namespaces:?}"
            );
            assert_eq!(batches, 1, "only the read may run");
            assert_eq!(end.outcome, Err(Stop::Provider));
            assert!(matches!(
                provider.failure(),
                Some(Failure::PlanProtocol { .. })
            ));
        }
    });
}

#[test]
fn chatgpt_requires_completion_before_an_edit_after_notifications() {
    let edit = |failure| {
        changed_stream(EDIT, |events| {
            before_completion(
                events,
                json!({"type":"fixture.stats","output_index":1,
                                          "item_id":"msg_edit","content_index":0}),
            );
            if failure {
                before_completion(
                    events,
                    json!({"type":"response.failed",
                "response":{"id":"resp_edit","status":"failed",
                "error":{"code":"subscription_sharing_usage_limit_exceeded"}}}),
                );
            }
        })
    };
    let replies = vec![
        Reply::stream(READ),
        edit(true),
        Reply::stream(READ),
        edit(false),
        Reply::stream(ANSWER),
    ];
    with_plan_replies(replies, |runtime, provider| {
        let work = Folder::new();
        let path = work.path().join("notes.txt");
        fs::write(&path, "one\n").unwrap();
        for (failure, expected) in [(Some(PLAN_LIMIT), "one\n"), (None, "two\n")] {
            let (end, batches) = run_edit(runtime, provider, work.path());
            assert_eq!(provider.failure(), failure);
            assert_eq!(end.outcome.is_ok(), failure.is_none());
            assert_eq!(batches, if failure.is_some() { 1 } else { 2 });
            assert_eq!(fs::read_to_string(&path).unwrap(), expected);
        }
    });
}
