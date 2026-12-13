//! Allocation counts for decoding Responses streams. CI compares them with
//! the base revision; see the allocation counters in docs/performance.md.

#[path = "../../axio-core/tests/support/counter.rs"]
mod counter;

use std::hint::black_box;

use serde_json::{Value, json};

/// A complete synthetic Responses stream with `deltas` text deltas, as
/// server-sent events.
fn wire(deltas: usize) -> Vec<u8> {
    let pieces: Vec<String> = (0..deltas).map(|n| format!("word{n} ")).collect();
    let text = pieces.concat();
    let part = json!({"type": "output_text", "text": text});
    let item = |status, content: Value| {
        json!({"id": "msg_1", "type": "message", "role": "assistant",
               "status": status, "content": content})
    };
    let at = |kind: &str| json!({"type": kind, "output_index": 0, "item_id": "msg_1", "content_index": 0});
    let usage = json!({"input_tokens": 8, "output_tokens": deltas, "total_tokens": deltas + 8});

    let mut events = vec![
        json!({"type": "response.created",
               "response": {"id": "resp_1", "status": "in_progress", "output": []}}),
        json!({"type": "response.output_item.added", "output_index": 0,
               "item": item("in_progress", json!([]))}),
    ];
    let mut added = at("response.content_part.added");
    added["part"] = json!({"type": "output_text", "text": ""});
    events.push(added);
    for piece in &pieces {
        let mut delta = at("response.output_text.delta");
        delta["delta"] = json!(piece);
        events.push(delta);
    }
    let mut done = at("response.output_text.done");
    done["text"] = json!(text);
    events.push(done);
    let mut part_done = at("response.content_part.done");
    part_done["part"] = part.clone();
    events.push(part_done);
    let finished = item("completed", json!([part]));
    events.push(
        json!({"type": "response.output_item.done", "output_index": 0,
                       "item": finished}),
    );
    events.push(json!({"type": "response.completed",
                       "response": {"id": "resp_1", "status": "completed",
                                    "output": [finished], "usage": usage}}));

    let mut bytes = Vec::new();
    for (n, mut event) in events.into_iter().enumerate() {
        event["sequence_number"] = json!(n);
        bytes.extend_from_slice(b"event: ");
        bytes.extend_from_slice(event["type"].as_str().unwrap().as_bytes());
        bytes.extend_from_slice(b"\ndata: ");
        serde_json::to_writer(&mut bytes, &event).unwrap();
        bytes.extend_from_slice(b"\n\n");
    }
    bytes
}

/// Decodes the stream, in 512-byte chunks, into a turn whose sink
/// discards the output.
fn decode(deltas: usize) -> impl FnMut() {
    let bytes = wire(deltas);
    move || {
        let (turn, _cancel) = axio_core::turn();
        let mut usage = None;
        let result = turn.run(
            "prompt",
            |_, stream| {
                usage = Some(axio_openai::decode(bytes.chunks(512), stream));
                Ok(())
            },
            |text| {
                black_box(text);
                Ok(())
            },
        );
        assert_eq!(result, Ok(()));
        assert!(matches!(usage, Some(Ok(Some(_)))), "{usage:?}");
    }
}

#[test]
fn responses_decode() {
    let short = counter::measure("responses-decode-60", decode(60));
    let long = counter::measure("responses-decode-1000", decode(1_000));
    assert!(short.allocations > 0 && long.allocations >= short.allocations);
}
