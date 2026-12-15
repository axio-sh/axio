//! The Chat Completions codec against the synthetic streams in
//! `tests/fixtures/chat`, split at every chunk size and byte boundary,
//! variations on them, and request encoding.

use axio_core::{Event, Item};
use serde_json::{Value, json};

use super::*;
use crate::{Busy, Error, Function, Input, Reasoning, Usage};

const TEXT: &[u8] = include_bytes!("../../tests/fixtures/chat/text.sse");
const REASONING: &[u8] = include_bytes!("../../tests/fixtures/chat/reasoning.sse");
const READ: &[u8] = include_bytes!("../../tests/fixtures/chat/read-call.sse");
const EDIT: &[u8] = include_bytes!("../../tests/fixtures/chat/edit-call.sse");
const ANSWER: &[u8] = include_bytes!("../../tests/fixtures/chat/answer.sse");
const CALLS: &[u8] = include_bytes!("../../tests/fixtures/chat/calls.sse");
const ERROR: &[u8] = include_bytes!("../../tests/fixtures/chat/error.sse");
const LENGTH: &[u8] = include_bytes!("../../tests/fixtures/chat/length.sse");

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

/// A stream of these data lines, each its own event.
fn frames(data: &[String]) -> Vec<u8> {
    data.iter()
        .flat_map(|data| format!("data: {data}\n\n").into_bytes())
        .collect()
}

fn delta(delta: Value) -> String {
    json!({"choices": [{"index": 0, "delta": delta, "finish_reason": null}]}).to_string()
}

fn finish(reason: &str) -> String {
    json!({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}]}).to_string()
}

fn start_call(index: usize, id: &str, name: &str, arguments: &str) -> Value {
    json!({"tool_calls": [{"index": index, "id": id, "type": "function",
                           "function": {"name": name, "arguments": arguments}}]})
}

fn done() -> String {
    "[DONE]".into()
}

#[test]
fn decodes_every_fixture_at_every_chunk_size() {
    let cases = [
        (
            TEXT,
            vec![message("Hello, world. 雪🌱")],
            usage(12, 6, 0, 0),
        ),
        (
            REASONING,
            vec![
                reasoning("Weighing the question."),
                message("Short answer."),
            ],
            usage(20, 30, 8, 24),
        ),
        (
            READ,
            vec![call("call_read", "read_file", r#"{"path":"notes.txt"}"#)],
            usage(310, 40, 0, 0),
        ),
        (
            EDIT,
            vec![
                message("Editing notes.txt."),
                call(
                    "call_edit",
                    "edit_file",
                    r#"{"path":"notes.txt","old_text":"one","new_text":"two"}"#,
                ),
            ],
            usage(420, 52, 310, 0),
        ),
        (
            ANSWER,
            vec![message("notes.txt now says two.")],
            usage(520, 9, 420, 0),
        ),
        (
            CALLS,
            vec![
                message("Reading both."),
                call("call_a", "read_file", r#"{"path":"a.txt"}"#),
                call("call_b", "read_file", r#"{"path":"b.txt","limit":5}"#),
            ],
            usage(90, 30, 0, 0),
        ),
    ];
    for (fixture, items, expected) in cases {
        for size in 1..=fixture.len() {
            let (result, decoded) = decoded(fixture.chunks(size));
            assert_eq!(result, Ok(Some(expected)), "chunk size {size}");
            assert_eq!(decoded, items, "chunk size {size}");
        }
    }
}

#[test]
fn a_split_at_every_byte_boundary_reports_the_same_events() {
    for fixture in [TEXT, CALLS] {
        let (whole, items) = decoded([fixture]);
        assert!(whole.is_ok());
        for at in 0..=fixture.len() {
            let (result, split) = decoded([&fixture[..at], &fixture[at..]]);
            assert_eq!(result, whole, "split at {at}");
            assert_eq!(split, items, "split at {at}");
        }
    }
}

#[test]
fn returns_at_done_without_reading_further() {
    let rest = b"data: not json\n\n".as_slice();
    let mut joined = READ.to_vec();
    joined.extend_from_slice(rest);
    for chunks in [vec![READ, rest], vec![&joined[..]]] {
        let (result, items) = decoded(chunks);
        assert!(matches!(result, Ok(Some(_))), "{result:?}");
        assert_eq!(items.len(), 1);
    }
}

#[test]
fn usage_is_optional_and_may_come_with_the_finish() {
    let stream = frames(&[
        delta(json!({"role": "assistant", "content": "Hi"})),
        finish("stop"),
        done(),
    ]);
    assert_eq!(decoded([&stream[..]]), (Ok(None), vec![message("Hi")]));
    // Without details, cached and reasoning tokens are unknown, and a
    // missing total is the sum.
    let stream = frames(&[
        delta(json!({"content": "Hi"})),
        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
               "usage": {"prompt_tokens": 7, "completion_tokens": 2}})
        .to_string(),
        done(),
    ]);
    let expected = Usage {
        input: 7,
        output: 2,
        total: 9,
        cached: None,
        cache_write: None,
        reasoning: None,
    };
    assert_eq!(decoded([&stream[..]]).0, Ok(Some(expected)));
}

#[test]
fn a_call_without_arguments_gets_an_empty_object() {
    let stream = frames(&[
        delta(start_call(0, "call_a", "list_files", "")),
        finish("tool_calls"),
        done(),
    ]);
    assert_eq!(
        decoded([&stream[..]]),
        (Ok(None), vec![call("call_a", "list_files", "{}")])
    );
}

#[test]
fn later_pieces_of_a_call_may_repeat_its_id_and_name() {
    let stream = frames(&[
        delta(start_call(0, "call_a", "read_file", "{\"path\"")),
        delta(start_call(0, "call_a", "read_file", ":\"a.txt\"}")),
        delta(
            json!({"tool_calls": [{"index": 0, "id": "", "function": {"name": "", "arguments": ""}}]}),
        ),
        finish("stop"),
        done(),
    ]);
    // Some servers finish a reply with calls as `stop`.
    assert_eq!(
        decoded([&stream[..]]),
        (
            Ok(None),
            vec![call("call_a", "read_file", r#"{"path":"a.txt"}"#)]
        )
    );
}

#[test]
fn reports_failures_after_what_they_follow() {
    let hello = || delta(json!({"role": "assistant", "content": "Hello"}));
    let cut = std::str::from_utf8(TEXT).unwrap().find("🌱").unwrap();
    let cases: Vec<(Vec<u8>, Error, Vec<Item>)> = vec![
        (
            ERROR.to_vec(),
            Error::Broken(Busy::Server),
            vec![message("Hel")],
        ),
        (LENGTH.to_vec(), Error::Incomplete, vec![message("Hello")]),
        (
            frames(&[hello(), finish("content_filter"), done()]),
            Error::Refusal,
            vec![message("Hello")],
        ),
        (
            frames(&[delta(json!({"content": null, "refusal": "No."}))]),
            Error::Refusal,
            vec![],
        ),
        // The body or the stream ends before the reply finished.
        (
            frames(&[hello(), done()]),
            Error::EarlyEof,
            vec![message("Hello")],
        ),
        (
            TEXT[..cut].to_vec(),
            Error::EarlyEof,
            vec![message("Hello, world. 雪")],
        ),
        (frames(&[hello()]), Error::EarlyEof, vec![message("Hello")]),
    ];
    for (stream, error, items) in cases {
        let (result, decoded) = decoded([&stream[..]]);
        assert_eq!(decoded, items, "{error:?}");
        assert_eq!(result, Err(error));
    }
}

#[test]
fn rejects_chunks_out_of_shape_or_order() {
    let hello = || delta(json!({"content": "Hello"}));
    let streams = [
        vec![hello(), finish("function_call"), done()],
        vec![hello(), finish("tool_calls"), done()],
        vec![delta(json!({"role": "user", "content": "Hi"}))],
        vec![json!({"choices": [{"index": 1, "delta": {"content": "Hi"}}]}).to_string()],
        vec![
            json!({"choices": [{"index": 0, "delta": {}}, {"index": 0, "delta": {}}]}).to_string(),
        ],
        // Calls start at consecutive indexes, with an id and a name.
        vec![delta(start_call(1, "call_a", "read_file", "{}"))],
        vec![delta(
            json!({"tool_calls": [{"index": 0, "type": "function",
                                          "function": {"name": "read_file"}}]}),
        )],
        vec![delta(
            json!({"tool_calls": [{"index": 0, "id": "call_a", "type": "function",
                                          "function": {"arguments": "{}"}}]}),
        )],
        vec![delta(start_call(0, "call a", "read_file", "{}"))],
        vec![delta(
            json!({"tool_calls": [{"index": 0, "id": "call_a", "type": "custom",
                                          "function": {"name": "read_file"}}]}),
        )],
        // A later piece that names another call.
        vec![
            delta(start_call(0, "call_a", "read_file", "{")),
            delta(start_call(0, "call_b", "read_file", "}")),
        ],
        vec![
            delta(start_call(0, "call_a", "read_file", "{")),
            delta(start_call(0, "call_a", "write_file", "}")),
        ],
        // Content after the finish, and data that is not a chunk.
        vec![hello(), finish("stop"), hello(), done()],
        vec!["not json".into()],
        vec!["[1, 2]".into()],
        vec![json!({"choices": {"index": 0}}).to_string()],
    ];
    for data in streams {
        let stream = frames(&data);
        let (result, _) = decoded([&stream[..]]);
        assert_eq!(result, Err(Error::Protocol), "{data:?}");
    }
}

#[test]
fn ignores_comments_empty_deltas_and_extra_fields() {
    let stream = [
        b": keep-alive\n\n".to_vec(),
        frames(&[
            json!({"id": "x", "object": "chat.completion.chunk", "choices": [],
                   "timings": {"prompt_n": 3}})
            .to_string(),
            delta(json!({"role": "assistant", "content": "", "extra": true})),
            delta(json!({"content": "Hi", "tool_calls": null, "reasoning_content": null})),
            finish("stop"),
            // A trailing chunk with an empty delta after the finish.
            json!({"choices": [{"index": 0, "delta": {}, "finish_reason": null}]}).to_string(),
            done(),
        ]),
    ]
    .concat();
    assert_eq!(decoded([&stream[..]]), (Ok(None), vec![message("Hi")]));
}

#[test]
fn bounds_the_output_and_the_number_of_calls() {
    const LIMIT: usize = 256 * 1024;
    for size in [LIMIT, LIMIT + 1] {
        let piece = "x".repeat(size / 4);
        let mut data: Vec<String> = (0..4).map(|_| delta(json!({"content": piece}))).collect();
        data.push(delta(json!({"content": "y".repeat(size % 4)})));
        data.extend([finish("stop"), done()]);
        let stream = frames(&data);
        let (result, _) = decoded(stream.chunks(64 * 1024));
        if size == LIMIT {
            assert_eq!(result, Ok(None));
        } else {
            assert_eq!(result, Err(Error::Limit));
        }
    }
    for count in [64, 65] {
        let mut data: Vec<String> = (0..count)
            .map(|n| delta(start_call(n, &format!("call_{n}"), "read_file", "{}")))
            .collect();
        data.extend([finish("tool_calls"), done()]);
        let (result, items) = decoded([&frames(&data)[..]]);
        if count == 64 {
            assert_eq!(result, Ok(None));
            assert_eq!(items.len(), 64);
        } else {
            assert_eq!(result, Err(Error::Limit));
        }
    }
}

fn read_tool(parameters: &Value) -> [Function<'_>; 1] {
    [Function {
        name: "read_file",
        description: "Read a file.",
        parameters,
    }]
}

fn options() -> Options<'static> {
    Options {
        model: "fixture-model",
        max_tokens: None,
        reasoning_effort: None,
        instructions: Some("Follow AGENTS.md."),
        reasoning_content: false,
    }
}

const TRANSCRIPT: [Input<'static>; 10] = [
    Input::User("Read a.txt and b.txt."),
    Input::Assistant("Reading both."),
    Input::Call {
        call_id: "call_a",
        name: "read_file",
        arguments: r#"{"path":"a.txt"}"#,
    },
    // Cut off with its reply, so it never ran.
    Input::Call {
        call_id: "call_b",
        name: "read_file",
        arguments: r#"{"path":"b.t"#,
    },
    Input::Output {
        call_id: "call_a",
        output: "1\talpha",
    },
    Input::Output {
        call_id: "call_b",
        output: "Not run: the reply was cut off.",
    },
    Input::Call {
        call_id: "call_c",
        name: "read_file",
        arguments: r#"{"path":"c.txt"}"#,
    },
    Input::Output {
        call_id: "call_c",
        output: "1\tgamma",
    },
    Input::Assistant("Done."),
    Input::User("Thanks."),
];

#[test]
fn encodes_a_transcript_with_tools_in_order() {
    let parameters = json!({"type": "object", "properties": {"path": {"type": "string"}}});
    let body = encode(&options(), &read_tool(&parameters), &TRANSCRIPT).unwrap();
    let text = std::str::from_utf8(&body).unwrap();
    assert!(
        text.starts_with(
            r#"{"model":"fixture-model","stream":true,"stream_options":{"include_usage":true},"tools":[{"type":"function","function":{"name":"read_file","#
        ),
        "{text}"
    );
    let value: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        value,
        json!({
            "model": "fixture-model",
            "stream": true,
            "stream_options": {"include_usage": true},
            "tools": [{"type": "function", "function": {
                "name": "read_file", "description": "Read a file.", "parameters": parameters}}],
            "messages": [
                {"role": "system", "content": "Follow AGENTS.md."},
                {"role": "user", "content": "Read a.txt and b.txt."},
                {"role": "assistant", "content": "Reading both.", "tool_calls": [
                    {"id": "call_a", "type": "function",
                     "function": {"name": "read_file", "arguments": "{\"path\":\"a.txt\"}"}},
                    {"id": "call_b", "type": "function",
                     "function": {"name": "read_file", "arguments": "{}"}},
                ]},
                {"role": "tool", "tool_call_id": "call_a", "content": "1\talpha"},
                {"role": "tool", "tool_call_id": "call_b", "content": "Not run: the reply was cut off."},
                {"role": "assistant", "content": null, "tool_calls": [
                    {"id": "call_c", "type": "function",
                     "function": {"name": "read_file", "arguments": "{\"path\":\"c.txt\"}"}},
                ]},
                {"role": "tool", "tool_call_id": "call_c", "content": "1\tgamma"},
                {"role": "assistant", "content": "Done."},
                {"role": "user", "content": "Thanks."},
            ],
        })
    );
    // An output limit and no instructions or tools.
    let options = Options {
        max_tokens: Some(1024),
        instructions: None,
        ..options()
    };
    let body = encode(&options, &[], &[Input::User("Hi")]).unwrap();
    assert_eq!(
        std::str::from_utf8(&body).unwrap(),
        r#"{"model":"fixture-model","stream":true,"stream_options":{"include_usage":true},"max_tokens":1024,"messages":[{"role":"user","content":"Hi"}]}"#
    );
}

#[test]
fn sends_the_reasoning_effort_before_the_tools_and_messages() {
    for effort in ["none", "minimal", "low", "medium", "high", "xhigh", "max"] {
        let options = Options {
            max_tokens: Some(1024),
            reasoning_effort: Some(effort),
            instructions: None,
            ..options()
        };
        let body = encode(&options, &[], &[Input::User("Hi")]).unwrap();
        assert_eq!(
            std::str::from_utf8(&body).unwrap(),
            format!(
                r#"{{"model":"fixture-model","stream":true,"stream_options":{{"include_usage":true}},"max_tokens":1024,"reasoning_effort":"{effort}","messages":[{{"role":"user","content":"Hi"}}]}}"#
            )
        );
    }
    for bad in ["", "High", "x high"] {
        let options = Options {
            reasoning_effort: Some(bad),
            ..options()
        };
        assert_eq!(
            encode(&options, &[], &[Input::User("Hi")]),
            Err(Error::Input),
            "{bad}"
        );
    }
}

#[test]
fn a_longer_transcript_extends_the_earlier_request_byte_for_byte() {
    let parameters = json!({"type": "object"});
    let tools = read_tool(&parameters);
    // Each step's request ends after the user's prompt or a tool's output.
    let ends = [1, 6, 8];
    let bodies: Vec<Vec<u8>> = ends
        .iter()
        .map(|&end| encode(&options(), &tools, &TRANSCRIPT[..end]).unwrap())
        .collect();
    for pair in bodies.windows(2) {
        let earlier = &pair[0][..pair[0].len() - "]}".len()];
        assert!(pair[1].starts_with(earlier));
    }
}

/// A turn whose replies reasoned before their call and their answer,
/// with reasoning that a reply cut short left alone.
const THOUGHTFUL: [Input<'static>; 9] = [
    Input::User("Read a.txt."),
    Input::Thought("Read it first."),
    Input::Call {
        call_id: "call_a",
        name: "read_file",
        arguments: r#"{"path":"a.txt"}"#,
    },
    Input::Output {
        call_id: "call_a",
        output: "1\talpha",
    },
    Input::Thought("It says alpha."),
    Input::Assistant("a.txt says alpha."),
    Input::User("And b.txt?"),
    Input::Thought("Cut off before any answer."),
    Input::User("Go on."),
];

#[test]
fn sends_reasoning_back_on_its_assistant_message_when_asked_and_with_tools() {
    let parameters = json!({"type": "object"});
    let tools = read_tool(&parameters);
    let asked = Options {
        instructions: None,
        reasoning_content: true,
        ..options()
    };
    let body = encode(&asked, &tools, &THOUGHTFUL).unwrap();
    let value: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        value["messages"],
        json!([
            {"role": "user", "content": "Read a.txt."},
            {"role": "assistant", "content": null, "reasoning_content": "Read it first.",
             "tool_calls": [{"id": "call_a", "type": "function",
                 "function": {"name": "read_file", "arguments": "{\"path\":\"a.txt\"}"}}]},
            {"role": "tool", "tool_call_id": "call_a", "content": "1\talpha"},
            {"role": "assistant", "content": "a.txt says alpha.",
             "reasoning_content": "It says alpha."},
            {"role": "user", "content": "And b.txt?"},
            {"role": "user", "content": "Go on."},
        ])
    );
    // The field follows the content, before the calls.
    let text = std::str::from_utf8(&body).unwrap();
    assert!(
        text.contains(r#"{"role":"assistant","content":null,"reasoning_content":"Read it first.","tool_calls":["#),
        "{text}"
    );

    // Without tools the model does not use it, and without the switch
    // the endpoint may refuse it, so neither sends it.
    let plain = |value: Value| {
        let mut messages = value["messages"].as_array().unwrap().clone();
        for message in &mut messages {
            message.as_object_mut().unwrap().remove("reasoning_content");
        }
        messages
    };
    let expected = plain(value);
    for (options, tools) in [
        (asked, &[][..]),
        (
            Options {
                reasoning_content: false,
                ..asked
            },
            &tools[..],
        ),
    ] {
        let body = encode(&options, tools, &THOUGHTFUL).unwrap();
        let text = std::str::from_utf8(&body).unwrap();
        assert!(!text.contains("reasoning_content"), "{text}");
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(plain(value), expected);
    }
}

#[test]
fn a_longer_transcript_with_reasoning_extends_the_earlier_request_byte_for_byte() {
    let parameters = json!({"type": "object"});
    let tools = read_tool(&parameters);
    let options = Options {
        reasoning_content: true,
        ..options()
    };
    let bodies: Vec<Vec<u8>> = [1, 4, 7, 9]
        .iter()
        .map(|&end| encode(&options, &tools, &THOUGHTFUL[..end]).unwrap())
        .collect();
    for pair in bodies.windows(2) {
        let earlier = &pair[0][..pair[0].len() - "]}".len()];
        assert!(pair[1].starts_with(earlier));
    }
}

#[test]
fn refuses_requests_it_cannot_encode() {
    let object = json!({"type": "object"});
    let list = json!([]);
    let user = [Input::User("Hi")];
    let reasoning = Reasoning {
        id: "rs_1".into(),
        summary: vec![],
        encrypted: Some("opaque".into()),
    };
    let refused = |options: Options<'_>, tools: &[Function<'_>], input: &[Input<'_>]| {
        encode(&options, tools, input).err()
    };
    let long = "m".repeat(257);
    for (options, error) in [
        (
            Options {
                model: "",
                ..options()
            },
            Error::Input,
        ),
        (
            Options {
                model: "two words",
                ..options()
            },
            Error::Input,
        ),
        (
            Options {
                model: &long,
                ..options()
            },
            Error::Limit,
        ),
        (
            Options {
                max_tokens: Some(0),
                ..options()
            },
            Error::Input,
        ),
        (
            Options {
                instructions: Some(" \n"),
                ..options()
            },
            Error::Input,
        ),
    ] {
        assert_eq!(refused(options, &[], &user), Some(error));
    }
    let tool = |name, parameters| Function {
        name,
        description: "",
        parameters,
    };
    for tools in [
        vec![tool("read file", &object)],
        vec![tool("", &object)],
        vec![tool("read_file", &list)],
        vec![tool("read_file", &object), tool("read_file", &object)],
    ] {
        assert_eq!(refused(options(), &tools, &user), Some(Error::Input));
    }
    for input in [
        vec![],
        vec![Input::User(" ")],
        vec![Input::User("Hi"), Input::Reasoning(&reasoning)],
        vec![
            Input::User("Hi"),
            Input::Call {
                call_id: "call a",
                name: "read_file",
                arguments: "{}",
            },
        ],
        vec![
            Input::User("Hi"),
            Input::Output {
                call_id: "",
                output: "",
            },
        ],
    ] {
        assert_eq!(refused(options(), &[], &input), Some(Error::Input));
    }
    let big = "x".repeat(16 * 1024 * 1024);
    assert_eq!(
        refused(options(), &[], &[Input::User(&big)]),
        Some(Error::Limit)
    );
}

#[test]
fn a_rate_limit_or_overload_before_any_delta_is_busy() {
    let error = |error: Value| json!({"error": error}).to_string();
    for (body, busy) in [
        (
            json!({"message":"synthetic", "type":"requests", "code":"rate_limit_exceeded"}),
            Busy::RateLimit,
        ),
        (
            json!({"message":"synthetic", "type":"rate_limit_error"}),
            Busy::RateLimit,
        ),
        (
            json!({"message":"synthetic", "type":"overloaded_error"}),
            Busy::Overloaded,
        ),
        // Some servers give the status as a numeric code.
        (json!({"message":"synthetic", "code":429}), Busy::RateLimit),
        (json!({"message":"synthetic", "code":503}), Busy::Overloaded),
        (json!({"message":"synthetic", "code":529}), Busy::Overloaded),
    ] {
        let stream = frames(&[error(body.clone())]);
        assert_eq!(
            decoded([&stream[..]]),
            (Err(Error::Busy(busy)), vec![]),
            "{body}"
        );
    }
    // A server error breaks the reply off wherever it comes, and so does
    // an overload once a delta has arrived. A rate limit then, or any
    // other error, is a failure.
    for body in [
        json!({"message":"synthetic", "type":"server_error"}),
        json!({"message":"synthetic", "code":502}),
    ] {
        let server = frames(&[error(body.clone())]);
        assert_eq!(
            decoded([&server[..]]).0,
            Err(Error::Broken(Busy::Server)),
            "{body}"
        );
    }
    let hel = || delta(json!({"role": "assistant", "content": "Hel"}));
    for (body, expected) in [
        (
            json!({"message":"synthetic", "type":"overloaded_error"}),
            Error::Broken(Busy::Overloaded),
        ),
        (
            json!({"message":"synthetic", "code":"rate_limit_exceeded"}),
            Error::Failed,
        ),
        (
            json!({"message":"synthetic", "type":"invalid_request_error"}),
            Error::Failed,
        ),
    ] {
        let late = frames(&[hel(), error(body.clone())]);
        assert_eq!(
            decoded([&late[..]]),
            (Err(expected), vec![message("Hel")]),
            "{body}"
        );
    }
    let other = frames(&[error(
        json!({"message":"synthetic", "type":"invalid_request_error"}),
    )]);
    assert_eq!(decoded([&other[..]]).0, Err(Error::Failed));
}
