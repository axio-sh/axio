//! Decoding the synthetic fixtures and variations on them. Every stream is
//! hand-written; none comes from a live provider.

use super::*;
use axio_core::{Event, Item};
use serde_json::{Value, json};

mod request;

const TEXT: &[u8] = include_bytes!("../tests/fixtures/text.sse");
const THINKING: &[u8] = include_bytes!("../tests/fixtures/thinking.sse");
const READ: &[u8] = include_bytes!("../tests/fixtures/read-call.sse");
const EDIT: &[u8] = include_bytes!("../tests/fixtures/edit-call.sse");
const ANSWER: &[u8] = include_bytes!("../tests/fixtures/answer.sse");
const CALLS: &[u8] = include_bytes!("../tests/fixtures/calls.sse");
const ERROR: &[u8] = include_bytes!("../tests/fixtures/error.sse");
const MAX_TOKENS: &[u8] = include_bytes!("../tests/fixtures/max-tokens.sse");

fn message(text: &str) -> Item {
    Item::Message { text: text.into() }
}

fn reasoning(text: &str) -> Item {
    Item::Reasoning { text: text.into() }
}

fn call(call_id: &str, name: &str, arguments: &str) -> Item {
    Item::ToolCall {
        call_id: call_id.into(),
        name: name.into(),
        arguments: arguments.into(),
    }
}

fn signed(text: &str, signature: &str) -> Thinking {
    Thinking::Signed {
        text: text.into(),
        signature: signature.into(),
    }
}

fn usage(input: u64, output: u64, cached: u64, written: u64) -> Usage {
    Usage {
        input,
        output,
        total: input + output,
        cached: Some(cached),
        cache_write: Some(written),
    }
}

/// Decodes the chunks into a turn and returns the result, every event the
/// turn reported, as text, and each completed item in start order.
fn run<'a>(
    chunks: impl IntoIterator<Item = &'a [u8]>,
) -> (Result<Reply, Error>, Vec<String>, Vec<Item>) {
    let (turn, _) = axio_core::turn();
    let mut outcome = None;
    let mut seen = Vec::new();
    let mut items = Vec::new();
    let _ = turn.run_events(
        "prompt",
        |_, stream| {
            outcome = Some(decode(chunks, stream));
            Ok(())
        },
        |event| {
            seen.push(format!("{event:?}"));
            if let Event::ItemCompleted { id, item, .. } = event {
                items.push((id, item.clone()));
            }
            Ok(())
        },
    );
    items.sort_by_key(|(id, _)| *id);
    (
        outcome.unwrap(),
        seen,
        items.into_iter().map(|(_, item)| item).collect(),
    )
}

fn decoded(bytes: &[u8]) -> (Result<Reply, Error>, Vec<Item>) {
    let (result, _, items) = run([bytes]);
    (result, items)
}

/// The fixture's events as JSON.
fn events(fixture: &[u8]) -> Vec<Value> {
    std::str::from_utf8(fixture)
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .map(|data| serde_json::from_str(data).unwrap())
        .collect()
}

/// Each event with its name line, as the API sends it.
fn wire(events: &[Value]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for event in events {
        bytes.extend_from_slice(b"event: ");
        bytes.extend_from_slice(event["type"].as_str().unwrap().as_bytes());
        bytes.extend_from_slice(b"\ndata: ");
        serde_json::to_writer(&mut bytes, event).unwrap();
        bytes.extend_from_slice(b"\n\n");
    }
    bytes
}

/// A fixture with the items, thinking and usage it decodes to.
type Case = (&'static [u8], Vec<Item>, Vec<Thinking>, Usage);

fn fixtures() -> [Case; 6] {
    [
        (
            TEXT,
            vec![message("Hello, world. 雪🌱")],
            vec![],
            usage(12, 6, 0, 0),
        ),
        (
            THINKING,
            vec![
                reasoning("Weighing the question."),
                reasoning(""),
                message("Done thinking."),
            ],
            vec![
                signed("Weighing the question.", "synthetic-signature-thinking"),
                Thinking::Redacted {
                    data: "synthetic-redacted-thinking".into(),
                },
            ],
            usage(30, 25, 0, 0),
        ),
        (
            READ,
            vec![
                reasoning("Reading the file first."),
                call("toolu_read", "read_file", r#"{"path": "notes.txt"}"#),
            ],
            vec![signed(
                "Reading the file first.",
                "synthetic-signature-read",
            )],
            usage(310, 40, 0, 300),
        ),
        (
            EDIT,
            vec![
                reasoning("Changing one to two."),
                message("Editing notes.txt."),
                call(
                    "toolu_edit",
                    "edit_file",
                    r#"{"path": "notes.txt", "old_text": "one", "new_text": "two"}"#,
                ),
            ],
            vec![signed("Changing one to two.", "synthetic-signature-edit")],
            usage(420, 52, 310, 100),
        ),
        (
            ANSWER,
            vec![message("notes.txt now says two.")],
            vec![],
            usage(520, 9, 420, 90),
        ),
        (
            CALLS,
            vec![
                message("Reading both."),
                call("toolu_a", "read_file", r#"{"path": "a.txt"}"#),
                call("toolu_b", "read_file", r#"{"path": "b.txt"}"#),
            ],
            vec![],
            usage(40, 30, 0, 0),
        ),
    ]
}

#[test]
fn decodes_every_fixture_at_every_chunk_size() {
    for (fixture, items, thinking, usage) in fixtures() {
        for size in 1..=fixture.len() {
            let (result, _, decoded) = run(fixture.chunks(size));
            let reply = result.unwrap();
            assert_eq!(decoded, items, "chunks of {size}");
            assert_eq!(reply.thinking, thinking);
            assert_eq!(reply.usage, Some(usage));
        }
    }
}

#[test]
fn thinking_matches_only_the_text_core_received() {
    let thought = signed("Weighing.", "sig");
    assert!(thought.matches("Weighing."));
    assert!(!thought.matches("Weighing.!"));
    assert!(!thought.matches(""));
    let redacted = Thinking::Redacted { data: "d".into() };
    assert!(redacted.matches(""));
    assert!(!redacted.matches("d"));
}

#[test]
fn a_split_at_every_byte_boundary_reports_the_same_events() {
    for (fixture, ..) in fixtures() {
        let (whole, expected, _) = run([fixture]);
        let whole = whole.unwrap();
        for cut in 0..=fixture.len() {
            let (result, seen, _) = run([&fixture[..cut], &fixture[cut..]]);
            assert_eq!(result.as_ref(), Ok(&whole), "cut at {cut}");
            assert_eq!(seen, expected, "cut at {cut}");
        }
    }
}

#[test]
fn stops_reading_at_message_stop() {
    let (turn, _) = axio_core::turn();
    let chunks = std::iter::once(TEXT).chain(std::iter::once_with(|| -> &[u8] {
        panic!("read after message_stop")
    }));
    let mut reply = None;
    turn.run(
        "prompt",
        |_, stream| {
            reply = Some(decode(chunks, stream));
            Ok(())
        },
        |_| Ok(()),
    )
    .unwrap();
    assert!(reply.unwrap().is_ok());
    // Bytes after the terminal event are never looked at.
    let mut tail = TEXT.to_vec();
    tail.extend_from_slice(b"\xff\xff");
    assert!(decoded(&tail).0.is_ok());
}

#[test]
fn reports_errors_and_unfinished_replies_after_their_prefix() {
    let (result, items) = decoded(ERROR);
    assert_eq!(result, Err(Error::Broken(Busy::Overloaded)));
    assert_eq!(items, [message("Partial")]);

    let (result, items) = decoded(MAX_TOKENS);
    assert_eq!(result, Err(Error::Incomplete));
    assert_eq!(items, [message("Cut short")]);

    for (reason, error) in [
        ("max_tokens", Error::Incomplete),
        ("model_context_window_exceeded", Error::Incomplete),
        ("pause_turn", Error::Incomplete),
        ("refusal", Error::Refusal),
        ("a_future_reason", Error::Protocol),
    ] {
        let mut events = events(MAX_TOKENS);
        let at = events.len() - 2;
        events[at]["delta"]["stop_reason"] = json!(reason);
        assert_eq!(decoded(&wire(&events)).0, Err(error), "{reason}");
    }
}

#[test]
fn every_truncated_body_ends_early() {
    for (fixture, ..) in fixtures() {
        let end = fixture.len() - b"\n".len();
        for cut in 0..end {
            let (result, _) = decoded(&fixture[..cut]);
            assert_eq!(result, Err(Error::EarlyEof), "cut at {cut}");
        }
    }
}

#[test]
fn a_call_cut_off_by_the_end_of_the_body_stays_open() {
    let text = std::str::from_utf8(READ).unwrap();
    let cut = text.find("tes.txt").unwrap();
    let (turn, _) = axio_core::turn();
    let mut completed = Vec::new();
    let result = turn.run_events(
        "prompt",
        |_, stream| {
            assert_eq!(decode([&READ[..cut]], stream), Err(Error::EarlyEof));
            Err(Stop::Provider)
        },
        |event| {
            if let Event::ItemCompleted { item, stop, .. } = event {
                completed.push((item.clone(), stop));
            }
            Ok(())
        },
    );
    assert_eq!(result, Err(Stop::Provider));
    // Core completes the open call as cut off; the decoder never does.
    assert_eq!(
        completed,
        [
            (reasoning("Reading the file first."), None),
            (
                call("toolu_read", "read_file", r#"{"path": "no"#),
                Some(Stop::Provider)
            ),
        ]
    );
}

#[test]
fn ignores_pings_and_unknown_events() {
    let mut events = events(CALLS);
    events.insert(0, json!({"type":"ping"}));
    events.insert(
        3,
        json!({"type":"a_future_event", "detail":{"nested":[1, 2]}}),
    );
    events.insert(7, json!({"type":"ping"}));
    let (result, items) = decoded(&wire(&events));
    assert_eq!(result.unwrap().usage, Some(usage(40, 30, 0, 0)));
    assert_eq!(items, fixtures()[5].1);
}

#[test]
fn a_call_without_input_gets_an_empty_object() {
    let mut events = events(READ);
    events.retain(|event| {
        event["delta"]["partial_json"]
            .as_str()
            .is_none_or(str::is_empty)
    });
    let (result, items) = decoded(&wire(&events));
    assert!(result.is_ok());
    assert_eq!(items[1], call("toolu_read", "read_file", "{}"));
}

#[test]
fn usage_adds_cache_reads_and_writes_to_the_input() {
    let mut events = events(TEXT);
    events[0]["message"]["usage"] = json!({"input_tokens":3, "cache_creation_input_tokens":null,
                                           "cache_read_input_tokens":null, "output_tokens":1});
    let usage = decoded(&wire(&events)).0.unwrap().usage.unwrap();
    assert_eq!(
        usage,
        Usage {
            input: 3,
            output: 6,
            total: 9,
            cached: None,
            cache_write: None,
        }
    );
    events[0]["message"]
        .as_object_mut()
        .unwrap()
        .remove("usage");
    let at = events.len() - 2;
    events[at].as_object_mut().unwrap().remove("usage");
    assert_eq!(decoded(&wire(&events)).0.unwrap().usage, None);

    let mut overflow = self::events(TEXT);
    overflow[0]["message"]["usage"]["cache_read_input_tokens"] = json!(u64::MAX);
    assert_eq!(decoded(&wire(&overflow)).0, Err(Error::Protocol));
}

#[test]
fn rejects_events_out_of_order_or_with_the_wrong_shape() {
    type Change = fn(&mut Vec<Value>);
    let cases: [(&str, Change); 22] = [
        ("block before message_start", |e| {
            e.remove(0);
        }),
        ("second message_start", |e| {
            let start = e[0].clone();
            e.insert(1, start);
        }),
        ("message not from the assistant", |e| {
            e[0]["message"]["role"] = json!("user");
        }),
        ("message with content", |e| {
            e[0]["message"]["content"] = json!([{"type":"text", "text":"x"}]);
        }),
        ("message already stopped", |e| {
            e[0]["message"]["stop_reason"] = json!("end_turn");
        }),
        ("message without an id", |e| {
            e[0]["message"]["id"] = json!("two words");
        }),
        ("block skips an index", |e| {
            e[1]["index"] = json!(1);
        }),
        ("delta for another block", |e| {
            e[3]["index"] = json!(1);
        }),
        ("stop for another block", |e| {
            e[6]["index"] = json!(1);
        }),
        ("block opened twice", |e| {
            let start = e[1].clone();
            e.insert(2, start);
        }),
        ("text that starts with text", |e| {
            e[1]["content_block"]["text"] = json!("x");
        }),
        ("unsupported block", |e| {
            e[1]["content_block"] =
                json!({"type":"server_tool_use", "id":"s", "name":"web", "input":{}});
        }),
        ("unsupported delta", |e| {
            e[3]["delta"] = json!({"type":"citations_delta", "citation":{}});
        }),
        ("delta of another kind", |e| {
            e[3]["delta"] = json!({"type":"input_json_delta", "partial_json":"{}"});
        }),
        ("delta without its text", |e| {
            e[3]["delta"] = json!({"type":"text_delta"});
        }),
        ("message_delta inside a block", |e| {
            let at = e.len() - 2;
            let stop = e.remove(at);
            e.insert(at - 1, stop);
        }),
        ("message_stop without a stop reason", |e| {
            let at = e.len() - 2;
            e.remove(at);
        }),
        ("message_delta without a stop reason", |e| {
            let at = e.len() - 2;
            e[at]["delta"]["stop_reason"] = Value::Null;
        }),
        ("tool_use stop without a call", |e| {
            let at = e.len() - 2;
            e[at]["delta"]["stop_reason"] = json!("tool_use");
        }),
        ("event name that differs from its type", |_| {}),
        ("positional record", |e| {
            e[6] = json!(["content_block_stop", 0]);
        }),
        ("negative index", |e| {
            e[6]["index"] = json!(-1);
        }),
    ];
    for (name, change) in cases {
        let mut events = events(TEXT);
        change(&mut events);
        let mut bytes = wire_lenient(&events);
        if name == "event name that differs from its type" {
            bytes = String::from_utf8(bytes)
                .unwrap()
                .replacen("event: content_block_stop", "event: content_block_delta", 1)
                .into_bytes();
        }
        assert_eq!(decoded(&bytes).0, Err(Error::Protocol), "{name}");
    }
}

/// Like `wire`, but an event without a string type gets no name line.
fn wire_lenient(events: &[Value]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for event in events {
        if let Some(kind) = event["type"].as_str() {
            bytes.extend_from_slice(format!("event: {kind}\n").as_bytes());
        }
        bytes.extend_from_slice(b"data: ");
        serde_json::to_writer(&mut bytes, event).unwrap();
        bytes.extend_from_slice(b"\n\n");
    }
    bytes
}

#[test]
fn rejects_inconsistent_calls_and_thinking() {
    type Change = fn(&mut Vec<Value>);
    // Indexes into read-call.sse: 2 thinking start, 3 thinking delta,
    // 4 signature, 6 call start, 12 message_delta.
    let cases: [(&str, Change); 9] = [
        ("thinking without a signature", |e| {
            e.remove(4);
        }),
        ("thinking after its signature", |e| {
            let thought = e[3].clone();
            e.insert(5, thought);
        }),
        ("thinking that starts with text", |e| {
            e[2]["content_block"]["thinking"] = json!("x");
        }),
        ("call with input before its deltas", |e| {
            e[6]["content_block"]["input"] = json!({"path":"x"});
        }),
        ("call without input", |e| {
            e[6]["content_block"]
                .as_object_mut()
                .unwrap()
                .remove("input");
        }),
        ("call with a bad id", |e| {
            e[6]["content_block"]["id"] = json!("two words");
        }),
        ("call with a bad name", |e| {
            e[6]["content_block"]["name"] = json!("");
        }),
        ("calls that end the turn", |e| {
            e[12]["delta"]["stop_reason"] = json!("end_turn");
        }),
        ("redacted thinking without data", |e| {
            e[2]["content_block"] = json!({"type":"redacted_thinking", "data":""});
            e.drain(3..5);
        }),
    ];
    for (name, change) in cases {
        let mut events = events(READ);
        change(&mut events);
        assert_eq!(decoded(&wire(&events)).0, Err(Error::Protocol), "{name}");
    }
}

#[test]
fn rejects_malformed_frames() {
    for bytes in [
        b"data: {}\n\n".as_slice(),
        b"data: [\n\n",
        b"data: \"message_start\"\n\n",
        b"event: message_start\ndata: \xff\n\n",
    ] {
        assert_eq!(decoded(bytes).0, Err(Error::Protocol));
    }
}

#[test]
fn bounds_blocks_output_and_the_body() {
    // 64 blocks fit; a 65th does not.
    for (blocks, expected) in [(64, true), (65, false)] {
        let mut events = vec![events(TEXT)[0].clone()];
        for index in 0..blocks {
            events.push(json!({"type":"content_block_start", "index":index,
                               "content_block":{"type":"text", "text":""}}));
            events.push(json!({"type":"content_block_delta", "index":index,
                               "delta":{"type":"text_delta", "text":"x"}}));
            events.push(json!({"type":"content_block_stop", "index":index}));
        }
        events.push(
            json!({"type":"message_delta", "delta":{"stop_reason":"end_turn"},
                           "usage":{"output_tokens":1}}),
        );
        events.push(json!({"type":"message_stop"}));
        let result = decoded(&wire(&events)).0;
        if expected {
            assert!(result.is_ok());
        } else {
            assert_eq!(result, Err(Error::Limit));
        }
    }

    // Text, input, thinking and signatures share one output limit. Four
    // pieces fill it exactly, so what each fixture adds passes it.
    for (fixture, kind, field, index) in [
        (THINKING, "text_delta", "text", 2),
        (THINKING, "thinking_delta", "thinking", 0),
        (THINKING, "signature_delta", "signature", 0),
        (READ, "input_json_delta", "partial_json", 1),
    ] {
        let mut events = events(fixture);
        let piece = "y".repeat(64 * 1024);
        let at = events
            .iter()
            .position(|e| e["delta"]["type"] == kind)
            .unwrap();
        for _ in 0..4 {
            events.insert(
                at,
                json!({"type":"content_block_delta", "index":index,
                       "delta":{"type":kind, field:piece}}),
            );
        }
        assert_eq!(decoded(&wire(&events)).0, Err(Error::Limit), "{kind}");
        events.drain(at..at + 1);
        assert!(decoded(&wire(&events)).0.is_ok(), "{kind}");
    }

    // Comments count against the 4 MiB body limit.
    let comment = format!(": {}\n\n", " ".repeat(200 * 1024));
    let mut body = Vec::new();
    while body.len() <= 4 * 1024 * 1024 {
        body.extend_from_slice(comment.as_bytes());
    }
    assert_eq!(decoded(&body).0, Err(Error::Limit));
}

#[test]
fn a_stop_ends_decoding_before_the_next_event() {
    let (turn, cancel) = axio_core::turn();
    let mut outcome = None;
    let _ = turn.run_events(
        "prompt",
        |_, stream| {
            outcome = Some(decode(TEXT.chunks(5), stream));
            Ok(())
        },
        |event| {
            if let Event::ItemDelta { .. } = event {
                cancel.request();
            }
            Ok(())
        },
    );
    assert_eq!(outcome.unwrap(), Err(Error::Stopped(Stop::Cancelled)));
}

#[test]
fn a_rate_limit_or_overload_before_any_block_is_busy() {
    let start = events(ERROR)[0].clone();
    for (kind, busy) in [
        ("overloaded_error", Busy::Overloaded),
        ("rate_limit_error", Busy::RateLimit),
    ] {
        let error = json!({"type":"error", "error":{"type":kind, "message":"Synthetic."}});
        for stream in [vec![error.clone()], vec![start.clone(), error]] {
            assert_eq!(
                decoded(&wire(&stream)),
                (Err(Error::Busy(busy)), vec![]),
                "{kind}"
            );
        }
    }
    // An internal error breaks the reply off wherever it comes, and so
    // does an overload once a block has begun. A rate limit then, or any
    // other error, is a failure.
    let api = json!({"type":"error", "error":{"type":"api_error", "message":"Synthetic."}});
    assert_eq!(
        decoded(&wire(&[start.clone(), api])).0,
        Err(Error::Broken(Busy::Server))
    );
    let mut begun = events(ERROR);
    begun.remove(2);
    assert_eq!(
        decoded(&wire(&begun)),
        (Err(Error::Broken(Busy::Overloaded)), vec![message("")])
    );
    for kind in ["rate_limit_error", "invalid_request_error"] {
        let error = json!({"type":"error", "error":{"type":kind, "message":"Synthetic."}});
        let mut begun = events(ERROR);
        begun.remove(2);
        *begun.last_mut().unwrap() = error;
        assert_eq!(decoded(&wire(&begun)).0, Err(Error::Failed), "{kind}");
    }
    let other =
        json!({"type":"error", "error":{"type":"invalid_request_error", "message":"Synthetic."}});
    assert_eq!(decoded(&wire(&[start, other])).0, Err(Error::Failed));
}
