//! Transcript and tool encoding.

use super::*;
use serde_json::{Value, json};

fn options(cache_key: Option<&str>, reasoning: bool) -> Options<'_> {
    Options {
        model: "fixture",
        cache_key,
        max_output_tokens: 4096,
        reasoning,
        effort: None,
        instructions: None,
    }
}

fn parameters() -> Value {
    json!({"type":"object", "properties":{"path":{"type":"string"}}, "required":["path"]})
}

fn replayed() -> Reasoning {
    Reasoning {
        id: "rs_1".into(),
        summary: vec!["Plan.".into(), "Then act.".into()],
        encrypted: Some("opaque==".into()),
    }
}

#[test]
fn encodes_a_transcript_with_tools_in_order() {
    let parameters = parameters();
    let tools = [Function {
        name: "read_file",
        description: "Read a file.",
        parameters: &parameters,
    }];
    let reasoning = replayed();
    let input = [
        Input::User("Read a.txt"),
        Input::Reasoning(&reasoning),
        Input::Call {
            call_id: "call_1",
            name: "read_file",
            arguments: r#"{"path":"a.txt"}"#,
        },
        Input::Output {
            call_id: "call_1",
            output: "1\thello",
        },
        Input::Assistant("It says hello."),
    ];
    let bytes = encode(&options(Some("session-1"), true), &tools, &input).unwrap();
    let actual: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        actual,
        json!({
            "model":"fixture", "prompt_cache_key":"session-1", "store":false, "stream":true,
            "max_output_tokens":4096, "reasoning":{"summary":"auto"},
            "include":["reasoning.encrypted_content"],
            "tools":[{"type":"function", "name":"read_file", "description":"Read a file.",
                      "parameters":parameters, "strict":false}],
            "input":[
                {"type":"message", "role":"user", "content":"Read a.txt"},
                {"type":"reasoning", "id":"rs_1", "encrypted_content":"opaque==",
                 "summary":[{"type":"summary_text", "text":"Plan."},
                            {"type":"summary_text", "text":"Then act."}]},
                {"type":"function_call", "call_id":"call_1", "name":"read_file",
                 "arguments":"{\"path\":\"a.txt\"}"},
                {"type":"function_call_output", "call_id":"call_1", "output":"1\thello"},
                {"type":"message", "role":"assistant", "content":"It says hello."},
            ],
        })
    );
    // The input comes last, so fields that never change lead the body.
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.starts_with(r#"{"model":"fixture","prompt_cache_key":"session-1","#));
    assert!(text.ends_with(r#""content":"It says hello."}]}"#));
}

#[test]
fn omits_optional_fields_when_unused() {
    let bytes = encode(&options(None, false), &[], &[Input::User("hi")]).unwrap();
    let actual: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        actual,
        json!({"model":"fixture", "store":false, "stream":true, "max_output_tokens":4096,
               "input":[{"type":"message", "role":"user", "content":"hi"}]})
    );
}

#[test]
fn sends_the_reasoning_effort_with_the_settings_of_the_turn() {
    for effort in ["none", "minimal", "low", "medium", "high", "xhigh", "max"] {
        let options = Options {
            effort: Some(effort),
            instructions: Some("Be brief."),
            ..options(None, false)
        };
        let bytes = encode(&options, &[], &[Input::User("hi")]).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(
            text.starts_with(&format!(
                r#"{{"model":"fixture","store":false,"stream":true,"max_output_tokens":4096,"reasoning":{{"effort":"{effort}"}},"instructions":"Be brief.","input":["#
            )),
            "{text}"
        );
    }
    // Summaries share the reasoning object with the effort.
    let both = Options {
        effort: Some("high"),
        ..options(None, true)
    };
    let actual: Value =
        serde_json::from_slice(&encode(&both, &[], &[Input::User("hi")]).unwrap()).unwrap();
    assert_eq!(
        actual["reasoning"],
        json!({"effort":"high", "summary":"auto"})
    );
    // An effort that is not one lowercase word is refused, not sent.
    for bad in ["", "High", "x high", "-"] {
        let options = Options {
            effort: Some(bad),
            ..options(None, false)
        };
        assert_eq!(
            encode(&options, &[], &[Input::User("hi")]),
            Err(Error::Input),
            "{bad}"
        );
    }
}

#[test]
fn standing_instructions_lead_the_tools_and_input() {
    let parameters = parameters();
    let tools = [Function {
        name: "read_file",
        description: "Read a file.",
        parameters: &parameters,
    }];
    let options = Options {
        instructions: Some("Follow AGENTS.md."),
        ..options(Some("session-1"), false)
    };
    let first = encode(&options, &tools, &[Input::User("hi")]).unwrap();
    let text = String::from_utf8(first.clone()).unwrap();
    assert!(
        text.starts_with(
            r#"{"model":"fixture","prompt_cache_key":"session-1","store":false,"stream":true,"max_output_tokens":4096,"instructions":"Follow AGENTS.md.","tools":["#
        ),
        "{text}"
    );
    // Later requests of the session extend the same prefix.
    let second = encode(
        &options,
        &tools,
        &[Input::User("hi"), Input::Assistant("Hello.")],
    )
    .unwrap();
    assert!(second.starts_with(&first[..first.len() - "]}".len()]));
    // Blank instructions are refused rather than sent.
    let blank = Options {
        instructions: Some(" "),
        ..options
    };
    assert_eq!(
        encode(&blank, &tools, &[Input::User("hi")]),
        Err(Error::Input)
    );
}

#[test]
fn a_longer_transcript_extends_the_earlier_request_byte_for_byte() {
    let parameters = parameters();
    let tools = [Function {
        name: "read_file",
        description: "Read a file.",
        parameters: &parameters,
    }];
    let options = options(Some("session-1"), true);
    let reasoning = replayed();
    let mut input = vec![
        Input::User("Read a.txt"),
        Input::Reasoning(&reasoning),
        Input::Call {
            call_id: "call_1",
            name: "read_file",
            arguments: r#"{"path":"a.txt"}"#,
        },
    ];
    let first = encode(&options, &tools, &input).unwrap();
    input.push(Input::Output {
        call_id: "call_1",
        output: "1\thello",
    });
    let second = encode(&options, &tools, &input).unwrap();
    let prefix = &first[..first.len() - "]}".len()];
    assert!(second.starts_with(prefix));
    assert_eq!(second[prefix.len()], b',');
    assert_eq!(encode(&options, &tools, &input).unwrap(), second);
}

#[test]
fn refuses_invalid_requests_before_encoding() {
    let parameters = parameters();
    let tool = |name| Function {
        name,
        description: "",
        parameters: &parameters,
    };
    let user = [Input::User("hi")];
    let bad: [(Options<'_>, Vec<Function<'_>>, Vec<Input<'_>>); 9] = [
        (options(None, false), vec![], vec![]),
        (options(None, false), vec![], vec![Input::User(" \n")]),
        (options(Some(""), false), vec![], user.to_vec()),
        (options(Some("two words"), false), vec![], user.to_vec()),
        (
            Options {
                max_output_tokens: 15,
                ..options(None, false)
            },
            vec![],
            user.to_vec(),
        ),
        (options(None, false), vec![tool("read file")], user.to_vec()),
        (
            options(None, false),
            vec![tool("read_file"), tool("read_file")],
            user.to_vec(),
        ),
        (
            options(None, false),
            vec![],
            vec![Input::Output {
                call_id: "",
                output: "x",
            }],
        ),
        (
            options(None, false),
            vec![],
            vec![Input::Call {
                call_id: "call_1",
                name: "",
                arguments: "{}",
            }],
        ),
    ];
    for (options, tools, input) in bad {
        assert_eq!(encode(&options, &tools, &input), Err(Error::Input));
    }

    let array = json!(["not", "an", "object"]);
    let tools = [Function {
        name: "read_file",
        description: "",
        parameters: &array,
    }];
    assert_eq!(
        encode(&options(None, false), &tools, &user),
        Err(Error::Input)
    );
    let mut hidden = replayed();
    hidden.encrypted = None;
    assert_eq!(
        encode(
            &options(None, true),
            &[],
            &[Input::User("hi"), Input::Reasoning(&hidden)]
        ),
        Err(Error::Input)
    );
    // Reasoning in plain text is for Chat Completions alone.
    assert_eq!(
        encode(
            &options(None, true),
            &[],
            &[Input::User("hi"), Input::Thought("Plan.")]
        ),
        Err(Error::Input)
    );
}

#[test]
fn bounds_the_encoded_body() {
    let output = "\0".repeat(REQUEST_LIMIT / 6);
    let input = [
        Input::User("hi"),
        Input::Output {
            call_id: "call_1",
            output: &output,
        },
    ];
    assert_eq!(
        encode(&options(None, false), &[], &input),
        Err(Error::Limit)
    );
    let output = "x".repeat(REQUEST_LIMIT / 2);
    let input = [
        Input::User("hi"),
        Input::Output {
            call_id: "call_1",
            output: &output,
        },
    ];
    let bytes = encode(&options(None, false), &[], &input).unwrap();
    assert!(bytes.len() <= REQUEST_LIMIT);
}
