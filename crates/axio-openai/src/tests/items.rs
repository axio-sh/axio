//! Streams with several output items: reasoning summaries, messages and
//! function calls, from the synthetic fixtures and variations on them.

use super::*;
use axio_core::{Event, Item};
use serde_json::{Value, json};

const TEXT: &[u8] = include_bytes!("../../tests/fixtures/text.sse");
const REASONING: &[u8] = include_bytes!("../../tests/fixtures/reasoning.sse");
const READ: &[u8] = include_bytes!("../../tests/fixtures/read-call.sse");
const EDIT: &[u8] = include_bytes!("../../tests/fixtures/edit-call.sse");
const ANSWER: &[u8] = include_bytes!("../../tests/fixtures/answer.sse");
const CALLS: &[u8] = include_bytes!("../../tests/fixtures/calls.sse");
const ERROR: &[u8] = include_bytes!("../../tests/fixtures/error.sse");
const INCOMPLETE: &[u8] = include_bytes!("../../tests/fixtures/incomplete.sse");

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

/// Decodes the chunks into a turn and returns the result with every item
/// the turn reported, in start order.
fn decoded<'a>(
    chunks: impl IntoIterator<Item = &'a [u8]>,
) -> (Result<Option<Usage>, Error>, Vec<Item>) {
    let (turn, _) = axio_core::turn();
    let mut outcome = None;
    let mut items = Vec::new();
    let _ = turn.run_events(
        "prompt",
        |_, stream| {
            outcome = Some(decode(chunks, stream));
            Ok(())
        },
        |event| {
            if let Event::ItemCompleted { id, item, .. } = event {
                items.push((id, item.clone()));
            }
            Ok(())
        },
    );
    items.sort_by_key(|(id, _)| *id);
    (
        outcome.unwrap(),
        items.into_iter().map(|(_, i)| i).collect(),
    )
}

/// The fixture's events as JSON, without their sequence numbers.
fn events(fixture: &[u8]) -> Vec<Value> {
    std::str::from_utf8(fixture)
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .map(|data| {
            let mut event: Value = serde_json::from_str(data).unwrap();
            event.as_object_mut().unwrap().remove("sequence_number");
            event
        })
        .collect()
}

fn wire(events: &[Value]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (n, event) in events.iter().enumerate() {
        let mut event = event.clone();
        event["sequence_number"] = json!(n);
        bytes.extend_from_slice(b"data: ");
        serde_json::to_writer(&mut bytes, &event).unwrap();
        bytes.extend_from_slice(b"\n\n");
    }
    bytes
}

fn usage(input: u64, output: u64, cached: u64, reasoning: u64) -> Usage {
    Usage {
        input,
        output,
        total: input + output,
        cached: Some(cached),
        cache_write: None,
        reasoning: Some(reasoning),
    }
}

#[test]
fn decodes_every_fixture_at_every_chunk_size() {
    let cases = [
        (TEXT, vec![message("Hello, world. 雪🌱")], (12, 6, 0, 0)),
        (
            REASONING,
            vec![
                reasoning("Weighing the question.\n\nAnswering briefly."),
                message("Short answer."),
            ],
            (20, 30, 8, 24),
        ),
        (
            READ,
            vec![
                reasoning("Reading the file first."),
                call("call_read", "read_file", r#"{"path":"notes.txt"}"#),
            ],
            (310, 40, 0, 18),
        ),
        (
            EDIT,
            vec![
                reasoning("Changing one to two."),
                message("Editing notes.txt."),
                call(
                    "call_edit",
                    "edit_file",
                    r#"{"path":"notes.txt","old_text":"one","new_text":"two"}"#,
                ),
            ],
            (420, 52, 310, 20),
        ),
        (
            ANSWER,
            vec![message("notes.txt now says two.")],
            (520, 9, 420, 0),
        ),
        (
            CALLS,
            vec![
                message("Reading both files."),
                call("call_a", "read_file", r#"{"path":"a.txt"}"#),
                call("call_b", "read_file", r#"{"path":"b.txt","limit":5}"#),
            ],
            (300, 45, 0, 0),
        ),
    ];
    for (fixture, expected, reported) in cases {
        for size in [1, 2, 3, 7, 64, 4096, fixture.len()] {
            let (result, items) = decoded(fixture.chunks(size));
            let (input, output, cached, thinking) = reported;
            let reported = usage(input, output, cached, thinking);
            assert_eq!(result, Ok(Some(reported)), "chunks of {size}");
            assert_eq!(items, expected, "chunks of {size}");
        }
    }
}

#[test]
fn tool_call_arguments_survive_every_split() {
    let expected = vec![
        reasoning("Changing one to two."),
        message("Editing notes.txt."),
        call(
            "call_edit",
            "edit_file",
            r#"{"path":"notes.txt","old_text":"one","new_text":"two"}"#,
        ),
    ];
    for n in 0..=EDIT.len() {
        let (result, items) = decoded([&EDIT[..n], &EDIT[n..]]);
        assert!(result.is_ok(), "split at {n}: {result:?}");
        assert_eq!(items, expected, "split at {n}");
    }
}

#[test]
fn reports_stream_errors_and_incomplete_replies_after_their_prefix() {
    let (result, items) = decoded([ERROR]);
    assert_eq!(result, Err(Error::Broken(Busy::Server)));
    assert_eq!(items, [message("Partial ")]);
    let (result, items) = decoded([INCOMPLETE]);
    assert_eq!(result, Err(Error::Incomplete));
    assert_eq!(items, [message("Cut off")]);
}

#[test]
fn interleaved_items_keep_their_start_order() {
    let all = events(CALLS);
    let kind = |event: &Value| event["type"].as_str().unwrap().to_owned();
    // Both calls start before either streams, and the second finishes first.
    let (head, rest): (Vec<_>, Vec<_>) = all.iter().cloned().enumerate().partition(|(n, e)| {
        *n < 2 || e["output_index"] == json!(0) || kind(e) == "response.completed"
    });
    let mut head: Vec<Value> = head.into_iter().map(|(_, e)| e).collect();
    let completed = head.pop().unwrap();
    let rest: Vec<Value> = rest.into_iter().map(|(_, e)| e).collect();
    let of = |index: usize| -> Vec<Value> {
        rest.iter()
            .filter(|e| e["output_index"] == json!(index))
            .cloned()
            .collect()
    };
    let (a, b) = (of(1), of(2));
    assert_eq!((a.len(), b.len()), (5, 5));
    let mut order = head;
    order.extend([a[0].clone(), b[0].clone()]);
    order.extend([b[1].clone(), a[1].clone(), b[2].clone(), a[2].clone()]);
    order.extend([
        b[3].clone(),
        b[4].clone(),
        a[3].clone(),
        a[4].clone(),
        completed,
    ]);
    let (result, items) = decoded([wire(&order).as_slice()]);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(
        items,
        [
            message("Reading both files."),
            call("call_a", "read_file", r#"{"path":"a.txt"}"#),
            call("call_b", "read_file", r#"{"path":"b.txt","limit":5}"#),
        ]
    );
}

#[test]
fn flat_api_tools_reject_namespaced_calls() {
    let mut entries = events(READ);
    entries[9]["item"]["namespace"] = json!("axio");
    entries[14]["item"]["namespace"] = json!("axio");
    entries[15]["response"]["output"][1]["namespace"] = json!("axio");
    assert_eq!(decoded([wire(&entries).as_slice()]).0, Err(Error::Protocol));
}

#[test]
fn rejects_inconsistent_calls_and_reasoning() {
    // Event indexes in the read fixture: 2 reasoning added, 3 summary part
    // added, 4-5 summary deltas, 6 summary done, 7 part done, 8 reasoning
    // done, 9 call added, 10-12 argument deltas, 13 arguments done, 14 call
    // done, 15 completed.
    let bad = [
        (9, "/item/call_id", Value::Null),
        (9, "/item/name", json!("")),
        (9, "/item/arguments", json!("{")),
        (9, "/item/id", json!("rs_read")),
        (9, "/output_index", json!(2)),
        (10, "/item_id", json!("rs_read")),
        (11, "/output_index", json!(0)),
        (13, "/arguments", json!(r#"{"path":"other.txt"}"#)),
        (14, "/item/arguments", json!(r#"{"path":"other.txt"}"#)),
        (14, "/item/call_id", json!("call_other")),
        (14, "/item/name", json!("write_file")),
        (14, "/item/status", json!("in_progress")),
        (15, "/response/output/1/arguments", json!("{}")),
        (15, "/response/output/0/encrypted_content", json!("changed")),
        (15, "/response/output/0/summary/0/text", json!("changed")),
        (3, "/summary_index", json!(1)),
        (3, "/part/text", json!("early")),
        (4, "/summary_index", json!(1)),
        (6, "/text", json!("changed")),
        (7, "/part/text", json!("changed")),
        (8, "/item/summary", json!([])),
        (8, "/item/type", json!("message")),
    ];
    for (index, path, value) in bad {
        let mut events = events(READ);
        *events[index].pointer_mut(path).unwrap() = value;
        assert_eq!(
            decoded([wire(&events).as_slice()]).0,
            Err(Error::Protocol),
            "{index} {path}"
        );
    }

    let mut failed = events(READ);
    failed[8]["item"]["status"] = json!("incomplete");
    assert_eq!(decoded([wire(&failed).as_slice()]).0, Err(Error::Protocol));
    let mut early = events(READ);
    early.remove(13);
    assert_eq!(decoded([wire(&early).as_slice()]).0, Err(Error::Protocol));
    let mut missing = events(READ);
    missing[15]["response"]["output"]
        .as_array_mut()
        .unwrap()
        .pop();
    assert_eq!(decoded([wire(&missing).as_slice()]).0, Err(Error::Protocol));
    let mut only_reasoning = events(READ);
    only_reasoning.drain(9..15);
    only_reasoning[9]["response"]["output"]
        .as_array_mut()
        .unwrap()
        .pop();
    assert_eq!(
        decoded([wire(&only_reasoning).as_slice()]).0,
        Err(Error::Protocol)
    );
}

#[test]
fn a_call_cut_off_by_the_end_of_the_body_stays_open() {
    let events = events(READ);
    let (result, items) = decoded([wire(&events[..12]).as_slice()]);
    assert_eq!(result, Err(Error::EarlyEof));
    assert_eq!(
        items,
        [
            reasoning("Reading the file first."),
            call("call_read", "read_file", r#"{"path":"no"#),
        ]
    );
}

#[test]
fn bounds_items_and_counts_arguments_against_the_output_limit() {
    let all = events(CALLS);
    let mut many = all[..2].to_vec();
    for index in 0..=64 {
        let mut added = all[9].clone();
        added["output_index"] = json!(index);
        added["item"]["id"] = json!(format!("fc_{index}"));
        many.push(added);
    }
    assert_eq!(decoded([wire(&many).as_slice()]).0, Err(Error::Protocol));

    // Each delta fits in its frame; together they reach the output limit.
    let mut large = all[..10].to_vec();
    let half = 128 * 1024;
    for len in [half, half - "Reading both files.".len()] {
        let mut delta = all[10].clone();
        delta["delta"] = json!("x".repeat(len));
        large.push(delta);
    }
    let (result, _) = decoded([wire(&large).as_slice()]);
    assert_eq!(result, Err(Error::EarlyEof));
    let mut over = large;
    over.push(all[11].clone());
    let (result, items) = decoded([wire(&over).as_slice()]);
    assert_eq!(result, Err(Error::Limit));
    let Item::ToolCall { arguments, .. } = &items[1] else {
        panic!("{items:?}");
    };
    assert_eq!(arguments.len(), 256 * 1024 - "Reading both files.".len());
}

#[test]
fn the_reply_returns_opaque_reasoning_for_replay() {
    let (turn, _) = axio_core::turn();
    let mut texts = Vec::new();
    let mut reply = None;
    let outcome = turn.run_events(
        "prompt",
        |_, stream| {
            let mut decoder = Decoder::new();
            for chunk in REASONING.chunks(5) {
                if let Some(done) = decoder.push(chunk, stream).map_err(Stop::from)? {
                    reply = Some(done);
                    return Ok(());
                }
            }
            Err(Stop::Provider)
        },
        |event| {
            if let Event::ItemCompleted {
                item: Item::Reasoning { text },
                ..
            } = event
            {
                texts.push(text.clone());
            }
            Ok(())
        },
    );
    assert_eq!(outcome, Ok(()));
    let reply = reply.unwrap();
    assert_eq!(reply.usage, Some(usage(20, 30, 8, 24)));
    let expected = Reasoning {
        id: "rs_reasoning".into(),
        summary: vec!["Weighing the question.".into(), "Answering briefly.".into()],
        encrypted: Some("synthetic-encrypted-reasoning-1".into()),
    };
    assert_eq!(reply.reasoning, std::slice::from_ref(&expected));
    assert!(expected.matches(&texts[0]));
    for other in [
        "",
        "Weighing the question.",
        "Weighing the question.\n\nAnswering",
    ] {
        assert!(!expected.matches(other));
    }
}
