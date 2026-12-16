use super::*;
use serde_json::{Value, json};

mod items;
mod transcript;

#[test]
fn bounded_text_request() {
    let prompt = "雪\n\"\\\0🌱";
    let bytes = request("fixture", prompt).unwrap();
    let actual: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        actual,
        json!({"model":"fixture", "input":prompt, "stream":true, "store":false,
               "max_output_tokens":1024})
    );
    let worst = "\0".repeat(65_536);
    assert!(request("fixture", &worst).unwrap().len() <= 512 * 1024);
    assert_eq!(request("fixture", &(worst + "a")), Err(Error::Limit));
    assert_eq!(request("fixture", " \t"), Err(Error::Input));
    assert_eq!(request("", "prompt"), Err(Error::Input));
}

fn events() -> Vec<Value> {
    let item = json!({"id":"m", "type":"message", "role":"assistant",
                      "status":"in_progress", "content":[]});
    let part = json!({"type":"output_text", "text":"雪🌱"});
    let done = json!({"id":"m", "type":"message", "role":"assistant",
                      "status":"completed", "content":[part]});
    let usage = json!({"input_tokens":5, "output_tokens":3, "total_tokens":8,
                       "input_tokens_details":{"cached_tokens":2},
                       "output_tokens_details":{"reasoning_tokens":1}});
    vec![
        json!({"type":"response.created",
               "response":{"id":"r", "status":"in_progress", "output":[]}}),
        json!({"type":"response.output_item.added", "output_index":0, "item":item}),
        json!({"type":"response.content_part.added", "output_index":0, "item_id":"m",
               "content_index":0, "part":{"type":"output_text", "text":""}}),
        json!({"type":"response.output_text.delta", "output_index":0,
               "content_index":0, "item_id":"m", "delta":"雪"}),
        json!({"type":"response.output_text.delta", "output_index":0,
               "content_index":0, "item_id":"m", "delta":"🌱"}),
        json!({"type":"response.output_text.done", "output_index":0,
               "content_index":0, "item_id":"m", "text":"雪🌱"}),
        json!({"type":"response.content_part.done", "output_index":0,
               "content_index":0, "item_id":"m", "part":part}),
        json!({"type":"response.output_item.done", "output_index":0, "item":done}),
        json!({"type":"response.completed", "response":{"id":"r", "status":"completed",
               "output":[done], "usage":usage}}),
    ]
}

fn wire(events: &[Value]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (n, event) in events.iter().enumerate() {
        let mut event = event.clone();
        event["sequence_number"] = json!(n);
        bytes.extend_from_slice(b"data: ");
        serde_json::to_writer(&mut bytes, &event).unwrap();
        bytes.extend_from_slice(b"\r\n\r\n");
    }
    bytes
}

fn play<'a>(chunks: impl IntoIterator<Item = &'a [u8]>) -> (Result<Option<Usage>, Error>, String) {
    let (turn, _) = axio_core::turn();
    let mut text = String::new();
    let mut outcome = None;
    let result = turn.run(
        "prompt",
        |_, stream| {
            outcome = Some(decode(chunks, stream));
            Ok(())
        },
        |s| {
            text.push_str(s);
            Ok(())
        },
    );
    result.unwrap();
    (outcome.unwrap(), text)
}

#[test]
fn split_unicode_deltas_and_optional_usage() {
    let mut events = events();
    let bytes = wire(&events);
    for size in [1, 7, 31, bytes.len()] {
        let (usage, text) = play(bytes.chunks(size));
        assert_eq!(text, "雪🌱");
        assert_eq!(
            usage,
            Ok(Some(Usage {
                input: 5,
                output: 3,
                total: 8,
                cached: Some(2),
                cache_write: None,
                reasoning: Some(1),
            }))
        );
    }
    // Tokens written to the cache are reported beside those read from it.
    events[8]["response"]["usage"]["input_tokens_details"]["cache_write_tokens"] = json!(3);
    let usage = play([wire(&events).as_slice()]).0.unwrap().unwrap();
    assert_eq!(usage.cache_write, Some(3));
    events[8]["response"]["usage"]["input_tokens_details"]["cache_write_tokens"] = json!(6);
    assert_eq!(play([wire(&events).as_slice()]).0, Err(Error::Protocol));
    events[8]["response"]["usage"] = Value::Null;
    assert_eq!(play([wire(&events).as_slice()]).0, Ok(None));
}

#[test]
fn streams_before_completion_and_stops_reading_at_the_terminal_event() {
    let bytes = wire(&events());
    let prefix = wire(&events()[..4]);
    let (turn, _) = axio_core::turn();
    let seen = std::cell::Cell::new(0);
    let tail = std::iter::once_with(|| {
        assert_eq!(seen.get(), 1);
        &bytes[prefix.len()..]
    });
    let input = std::iter::once(prefix.as_slice())
        .chain(tail)
        .chain(std::iter::once_with(|| panic!("read after completion")));
    let result = turn.run(
        "prompt",
        |_, stream| {
            decode(input, stream)?;
            Ok(())
        },
        |_| {
            seen.set(seen.get() + 1);
            Ok(())
        },
    );
    assert_eq!(result, Ok(()));
    assert_eq!(seen.get(), 2);
}

#[test]
fn rejects_wrong_identity_order_and_actions() {
    let bad = [
        (1, "/item/type", json!("function_call")),
        (2, "/content_index", json!(1)),
        (3, "/item_id", json!("other")),
        (4, "/output_index", json!(1)),
        (5, "/type", json!("response.unknown")),
        (5, "/text", json!("changed")),
        (6, "/part/text", json!("changed")),
        (7, "/item/content/0/text", json!("changed")),
        (7, "/item/id", json!("other")),
        (8, "/response/id", json!("other")),
        (8, "/response/status", json!("failed")),
        (8, "/response/output/0/type", json!("function_call")),
        (8, "/response/usage/total_tokens", json!(9)),
    ];
    for (index, path, value) in bad {
        let mut events = events();
        *events[index].pointer_mut(path).unwrap() = value;
        assert_eq!(play([wire(&events).as_slice()]).0, Err(Error::Protocol));
    }
    let mut duplicate = events();
    duplicate.insert(2, duplicate[1].clone());
    assert_eq!(play([wire(&duplicate).as_slice()]).0, Err(Error::Protocol));
}

#[test]
fn preserves_a_flushed_prefix_on_unsuccessful_endings() {
    let bytes = wire(&events()[..4]);
    assert_eq!(
        play([bytes.as_slice()]),
        (Err(Error::EarlyEof), "雪".into())
    );
    for (kind, status, error) in [
        ("response.failed", "failed", Error::Failed),
        ("response.incomplete", "incomplete", Error::Incomplete),
    ] {
        let mut partial = events();
        partial.truncate(4);
        partial.push(json!({"type":kind, "response":{"id":"r", "status":status}}));
        assert_eq!(play([wire(&partial).as_slice()]), (Err(error), "雪".into()));
    }
    let mut refused = events();
    refused[2]["part"] = json!({"type":"refusal","refusal":"private"});
    assert_eq!(
        play([wire(&refused).as_slice()]),
        (Err(Error::Refusal), String::new())
    );
}

#[test]
fn cancellations_and_sink_failures_prevent_more_delivery() {
    for interrupted in [true, false] {
        let (turn, cancel) = axio_core::turn();
        let bytes = wire(&events());
        let mut count = 0;
        let result = turn.run(
            "prompt",
            |_, stream| {
                decode([bytes.as_slice()], stream)?;
                Ok(())
            },
            |_| {
                count += 1;
                if interrupted {
                    cancel.request();
                }
                Err(std::io::Error::other("closed"))
            },
        );
        let expected = if interrupted {
            Stop::Cancelled
        } else {
            Stop::Output
        };
        assert_eq!(result, Err(expected));
        assert_eq!(count, 1);
    }
}

#[test]
fn stops_between_incomplete_chunks_without_waiting_for_text() {
    let (turn, cancel) = axio_core::turn();
    let input = std::iter::once_with(|| {
        cancel.request();
        b"data: {".as_slice()
    })
    .chain(std::iter::once_with(|| panic!("read after cancellation")));
    let result = turn.run(
        "prompt",
        |_, stream| {
            decode(input, stream)?;
            Ok(())
        },
        |_| panic!("unexpected output"),
    );
    assert_eq!(result, Err(Stop::Cancelled));
}

#[test]
fn enforces_body_and_output_limits_before_admission() {
    let mut input = (":".to_owned() + &"x".repeat(4093) + "\n\n").repeat(1024);
    assert_eq!(input.len(), 4 * 1024 * 1024);
    assert_eq!(play([input.as_bytes()]).0, Err(Error::EarlyEof));
    input.push(':');
    assert_eq!(play([input.as_bytes()]).0, Err(Error::Limit));

    let mut entries = events();
    entries.truncate(5);
    for entry in &mut entries[3..] {
        entry["delta"] = json!("x".repeat(128 * 1024));
    }
    let (result, text) = play([wire(&entries).as_slice()]);
    assert_eq!(result, Err(Error::EarlyEof));
    assert_eq!(text.len(), 256 * 1024);
    entries[4]["delta"] = json!("x".repeat(128 * 1024 + 1));
    let (result, text) = play([wire(&entries).as_slice()]);
    assert_eq!(result, Err(Error::Limit));
    assert_eq!(text.len(), 128 * 1024);
}

#[test]
fn rejects_malformed_frames_and_duplicate_sequence_numbers() {
    let bytes = wire(&events()[..4]);
    for bad in [
        "data: {\n\n",
        "data: {\"type\":\"error\",\"sequence_number\":3}\n\n",
        "event: other\ndata: {\"type\":\"error\",\"sequence_number\":4}\n\n",
    ] {
        let (result, text) = play([bytes.as_slice(), bad.as_bytes()]);
        assert_eq!(text, "雪");
        assert_eq!(result, Err(Error::Protocol));
    }
}

#[test]
fn requires_objects_for_nested_records() {
    for (index, path, value) in [
        (2, "/part", json!(["output_text", ""])),
        (8, "/response/usage", json!([5, 3, 8, null, null])),
    ] {
        let mut entries = events();
        *entries[index].pointer_mut(path).unwrap() = value;
        assert_eq!(play([wire(&entries).as_slice()]).0, Err(Error::Protocol));
    }
}

#[test]
fn hides_reasoning_and_checks_its_identity_and_status() {
    let mut entries = events();
    for event in &mut entries[1..8] {
        event["output_index"] = json!(1);
    }
    let reasoning = json!({"id":"reason", "type":"reasoning", "status":"completed",
                           "encrypted_content":"private", "summary":[]});
    let output = &mut entries[8]["response"]["output"];
    output.as_array_mut().unwrap().insert(0, reasoning.clone());
    entries.insert(
        1,
        json!({"type":"response.output_item.added", "output_index":0,
               "item":{"id":"reason", "type":"reasoning"}}),
    );
    entries.insert(
        2,
        json!({"type":"response.output_item.done", "output_index":0, "item":reasoning}),
    );
    entries.insert(
        1,
        json!({"type":"response.in_progress",
               "response":{"id":"r", "status":"in_progress", "output":[]}}),
    );
    let (result, text) = play([wire(&entries).as_slice()]);
    assert!(result.is_ok());
    assert_eq!(text, "雪🌱");
    entries[3]["item"]["status"] = json!("failed");
    assert_eq!(play([wire(&entries).as_slice()]).0, Err(Error::Protocol));
}

#[test]
fn validates_usage_without_inventing_missing_details() {
    let mut entries = events();
    let usage = json!({"input_tokens":5, "output_tokens":3, "total_tokens":8});
    entries[8]["response"]["usage"] = usage;
    let actual = play([wire(&entries).as_slice()]).0.unwrap().unwrap();
    assert_eq!((actual.cached, actual.reasoning), (None, None));
    for bad in [
        json!({"input_tokens":u64::MAX, "output_tokens":1, "total_tokens":0}),
        json!({"input_tokens":5, "output_tokens":3, "total_tokens":8,
               "input_tokens_details":{"cached_tokens":6}}),
        json!({"input_tokens":5, "output_tokens":3, "total_tokens":8,
               "output_tokens_details":{"reasoning_tokens":4}}),
    ] {
        entries[8]["response"]["usage"] = bad;
        assert_eq!(play([wire(&entries).as_slice()]).0, Err(Error::Protocol));
    }
}

#[test]
fn escaped_unicode_and_additive_fields_survive_every_split() {
    let mut entries = events();
    entries[0]["response"]["extra"] = json!({"ignored":[1, 2, 3]});
    let input = String::from_utf8(wire(&entries)).unwrap();
    let input = input.replace('🌱', r"\ud83c\udf31");
    let bytes = input.as_bytes();
    for n in 0..=bytes.len() {
        let (usage, text) = play([&bytes[..n], &bytes[n..]]);
        assert!(usage.is_ok());
        assert_eq!(text, "雪🌱");
    }
}

#[test]
fn interrupted_successful_write_is_the_last_one() {
    let (turn, cancel) = axio_core::turn();
    let bytes = wire(&events());
    let mut text = String::new();
    let result = turn.run(
        "prompt",
        |_, stream| {
            let outcome = decode([bytes.as_slice()], stream);
            assert_eq!(outcome, Err(Error::Stopped(Stop::Cancelled)));
            Ok(())
        },
        |fragment| {
            text.push_str(fragment);
            cancel.request();
            Ok(())
        },
    );
    assert_eq!(result, Err(Stop::Cancelled));
    assert_eq!(text, "雪");
}

#[test]
fn refuses_early_completion_and_malformed_content() {
    let mut entries = events();
    for prefix in 0..entries.len() {
        let bytes = wire(&entries[..prefix]);
        assert_eq!(play([bytes.as_slice()]).0, Err(Error::EarlyEof));
    }
    entries.remove(6);
    assert_eq!(play([wire(&entries).as_slice()]).0, Err(Error::Protocol));

    let bytes = String::from_utf8(wire(&events())).unwrap();
    for bad in [
        bytes.replace("🌱", r"\ud83c"),
        bytes.replace(r#""delta":"雪""#, r#""delta":"x","delta":"雪""#),
        bytes.replace(['🌱', '雪'], " "),
    ] {
        assert_eq!(play([bad.as_bytes()]).0, Err(Error::Protocol));
    }
}

#[test]
fn a_rate_limit_before_any_item_is_busy() {
    let error = json!({"type":"error", "code":"rate_limit_exceeded", "message":"Synthetic.",
                       "param":null});
    let failed = json!({"type":"response.failed", "response":{"id":"r", "status":"failed",
                        "output":[], "error":{"code":"rate_limit_exceeded",
                                              "message":"Synthetic."}}});
    let created = events()[0].clone();
    for stream in [vec![error.clone()], vec![created.clone(), failed.clone()]] {
        assert_eq!(
            play([wire(&stream).as_slice()]),
            (Err(Error::Busy(Busy::RateLimit)), String::new())
        );
    }
    // A server error breaks the reply off wherever it comes. Another code
    // is a failure, and so is a rate limit once an item has begun.
    let mut server = error.clone();
    server["code"] = json!("server_error");
    assert_eq!(
        play([wire(&[server]).as_slice()]).0,
        Err(Error::Broken(Busy::Server))
    );
    let mut other = error.clone();
    other["code"] = json!("invalid_prompt");
    assert_eq!(play([wire(&[other]).as_slice()]).0, Err(Error::Failed));
    let mut begun = events();
    begun.truncate(4);
    begun.push(error);
    assert_eq!(
        play([wire(&begun).as_slice()]),
        (Err(Error::Failed), "雪".into())
    );
}

#[test]
fn chatgpt_requests_group_functions_and_replay_their_namespace_without_api_limits() {
    let options = Options {
        model: "sample",
        max_output_tokens: 2048,
        cache_key: None,
        reasoning: false,
        effort: None,
        instructions: Some("Help."),
    };
    let tools = [Function {
        name: "read_file",
        description: "Read",
        parameters: &json!({"type":"object"}),
    }];
    let input = [
        Input::User("Read"),
        Input::Call {
            call_id: "c1",
            name: "read_file",
            arguments: "{}",
        },
        Input::Output {
            call_id: "c1",
            output: "done",
        },
    ];
    let plan: Value =
        serde_json::from_slice(&encode_chatgpt(&options, &tools, &input).unwrap()).unwrap();
    assert!(plan.get("max_output_tokens").is_none());
    assert_eq!(plan["tools"][0]["type"], "namespace");
    assert_eq!(plan["tools"][0]["name"], "axio");
    assert_eq!(plan["tools"][0]["tools"][0]["name"], "read_file");
    assert_eq!(plan["input"][1]["namespace"], "axio");
    assert_eq!(plan["input"][2]["call_id"], "c1");
    assert_eq!(plan["store"], false);
    assert_eq!(plan["stream"], true);
    let api: Value = serde_json::from_slice(&encode(&options, &tools, &input).unwrap()).unwrap();
    assert_eq!(api["max_output_tokens"], 2048);
    assert_eq!(api["tools"][0]["type"], "function");
    assert!(api["input"][1].get("namespace").is_none());
}

#[test]
fn plan_notifications_still_require_an_ordered_terminal_event() {
    fn plan(bytes: &[u8]) -> Result<Option<Reply>, Error> {
        let (turn, _) = axio_core::turn();
        let mut outcome = None;
        let _ = turn.run(
            "prompt",
            |_, stream| {
                let mut decoder = Decoder::chatgpt();
                for chunk in bytes.chunks(3) {
                    outcome = Some(decoder.push(chunk, stream));
                    if !matches!(outcome, Some(Ok(None))) {
                        break;
                    }
                }
                Ok(())
            },
            |_| Ok(()),
        );
        outcome.unwrap()
    }

    let mut entries = events();
    let completed = entries.pop().unwrap();
    let notice = json!({"type":"fixture.stats","details":"private-fixture"});
    entries.push(notice.clone());
    let prefix = wire(&entries);
    assert_eq!(plan(&prefix), Ok(None));
    entries.push(completed);
    let bytes = wire(&entries);
    assert_eq!(play([&bytes[..]]).0, Err(Error::Protocol));
    assert_eq!(plan(&bytes).unwrap().unwrap().usage.unwrap().total, 8);

    for (suffix, check) in [
        (
            "data: {\"type\":\"fixture.stats\",\"sequence_number\":8}\n\n",
            "event sequence",
        ),
        (
            "event: response.completed\ndata: {\"type\":\"fixture.stats\",\"sequence_number\":9}\n\n",
            "event name",
        ),
        ("data: [DONE]\n\n", "missing response.completed"),
    ] {
        assert_eq!(
            plan(&[&prefix[..], suffix.as_bytes()].concat()),
            Err(Error::PlanProtocol(check))
        );
    }
    for (event, error) in [
        (
            json!({"type":"response.failed","response":{"id":"r","status":"failed",
                "error":{"code":"subscription_sharing_usage_limit_exceeded"}}}),
            Error::PlanLimit,
        ),
        (
            json!({"type":"response.incomplete","response":{"id":"r","status":"incomplete"}}),
            Error::Incomplete,
        ),
        (
            json!({"type":"error","code":"private-fixture"}),
            Error::Failed,
        ),
    ] {
        *entries.last_mut().unwrap() = event;
        assert_eq!(plan(&wire(&entries)), Err(error));
    }
    assert_eq!(
        plan(&wire(&[notice])),
        Err(Error::PlanProtocol(
            "unexpected event before response.created"
        ))
    );
}
