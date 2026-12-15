//! Requests built from transcripts: message grouping, thinking replay,
//! cache markers, byte-stable prefixes and refusals.

use super::*;

fn schema() -> Value {
    json!({"type":"object", "properties":{"path":{"type":"string"}}})
}

fn options(system: Option<&str>) -> Options<'_> {
    Options {
        model: "fixture-model",
        system,
        max_tokens: 1024,
        reasoning: None,
    }
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

#[test]
fn encodes_a_transcript_with_tools_in_order() {
    let schema = schema();
    let tools = [
        Tool {
            name: "read_file",
            description: "Read.",
            input_schema: &schema,
        },
        Tool {
            name: "edit_file",
            description: "Edit.",
            input_schema: &schema,
        },
    ];
    let read = signed("Reading.", "sig-1");
    let redacted = Thinking::Redacted {
        data: "opaque".into(),
    };
    let input = [
        Input::User("Change one to two."),
        Input::Thinking(&read),
        Input::Call {
            call_id: "toolu_read",
            name: "read_file",
            arguments: r#"{"path": "notes.txt"}"#,
        },
        Input::Output {
            call_id: "toolu_read",
            output: "1\tone",
            error: false,
        },
        Input::Thinking(&redacted),
        Input::Assistant("Editing."),
        Input::Call {
            call_id: "toolu_edit",
            name: "edit_file",
            arguments: r#"{"path": "notes.txt", "#,
        },
        Input::Output {
            call_id: "toolu_edit",
            output: "invalid arguments",
            error: true,
        },
    ];
    let bytes = encode(&options(None), &tools, &input).unwrap();
    let schema = r#"{"properties":{"path":{"type":"string"}},"type":"object"}"#;
    let expected = [
        r#"{"model":"fixture-model","max_tokens":1024,"stream":true,"cache_control":{"type":"ephemeral"},"#,
        &format!(r#""tools":[{{"name":"read_file","description":"Read.","input_schema":{schema}}},"#),
        &format!(r#"{{"name":"edit_file","description":"Edit.","input_schema":{schema},"cache_control":{{"type":"ephemeral"}}}}],"#),
        r#""messages":[{"role":"user","content":[{"type":"text","text":"Change one to two."}]},"#,
        r#"{"role":"assistant","content":[{"type":"thinking","thinking":"Reading.","signature":"sig-1"},"#,
        r#"{"type":"tool_use","id":"toolu_read","name":"read_file","input":{"path":"notes.txt"}}]},"#,
        r#"{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_read","content":"1\tone"}]},"#,
        r#"{"role":"assistant","content":[{"type":"redacted_thinking","data":"opaque"},"#,
        r#"{"type":"text","text":"Editing."},"#,
        // A call whose arguments never parsed is sent with an empty input.
        r#"{"type":"tool_use","id":"toolu_edit","name":"edit_file","input":{}}]},"#,
        r#"{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_edit","content":"invalid arguments","is_error":true}]}]}"#,
    ]
    .concat();
    assert_eq!(text(&bytes), expected);
}

#[test]
fn the_system_prompt_ends_the_stable_prefix() {
    let schema = schema();
    let tools = [Tool {
        name: "read_file",
        description: "Read.",
        input_schema: &schema,
    }];
    let input = [Input::User("Hi")];
    let marked: Value =
        serde_json::from_slice(&encode(&options(Some("Be brief.")), &tools, &input).unwrap())
            .unwrap();
    assert_eq!(
        marked["system"],
        json!([{"type":"text", "text":"Be brief.", "cache_control":{"type":"ephemeral"}}])
    );
    assert_eq!(marked["tools"][0].get("cache_control"), None);
    assert_eq!(marked["cache_control"], json!({"type":"ephemeral"}));

    // Without tools or a system prompt, only the automatic marker is left.
    let bare: Value =
        serde_json::from_slice(&encode(&options(None), &[], &input).unwrap()).unwrap();
    assert_eq!(
        bare,
        json!({"model":"fixture-model", "max_tokens":1024, "stream":true,
               "cache_control":{"type":"ephemeral"},
               "messages":[{"role":"user", "content":[{"type":"text", "text":"Hi"}]}]})
    );
}

#[test]
fn sends_the_thinking_settings_after_the_output_limit() {
    let cases = [
        (Reasoning::Off, r#""thinking":{"type":"disabled"},"#),
        (
            Reasoning::Adaptive { effort: "low" },
            r#""thinking":{"type":"adaptive"},"output_config":{"effort":"low"},"#,
        ),
        (
            Reasoning::Adaptive { effort: "max" },
            r#""thinking":{"type":"adaptive"},"output_config":{"effort":"max"},"#,
        ),
        (
            Reasoning::Budget { tokens: 1024 },
            r#""thinking":{"type":"enabled","budget_tokens":1024},"#,
        ),
    ];
    for (reasoning, expected) in cases {
        let options = Options {
            max_tokens: 2048,
            reasoning: Some(reasoning),
            ..options(Some("Be brief."))
        };
        let body = encode(&options, &[], &[Input::User("Hi")]).unwrap();
        let text = text(&body);
        assert!(
            text.starts_with(&format!(
                r#"{{"model":"fixture-model","max_tokens":2048,{expected}"stream":true,"cache_control":{{"type":"ephemeral"}},"system":["#
            )),
            "{text}"
        );
    }
    // A budget is at least 1,024 tokens and below the output limit, and an
    // effort is one lowercase word.
    for reasoning in [
        Reasoning::Budget { tokens: 1023 },
        Reasoning::Budget { tokens: 2048 },
        Reasoning::Adaptive { effort: "" },
        Reasoning::Adaptive { effort: "High" },
    ] {
        let options = Options {
            max_tokens: 2048,
            reasoning: Some(reasoning),
            ..options(None)
        };
        assert_eq!(
            encode(&options, &[], &[Input::User("Hi")]),
            Err(Error::Input),
            "{reasoning:?}"
        );
    }
}

#[test]
fn a_longer_transcript_extends_the_earlier_request_byte_for_byte() {
    let schema = schema();
    let tools = [Tool {
        name: "read_file",
        description: "Read.",
        input_schema: &schema,
    }];
    let thought = signed("", "sig-empty-text");
    let mut input = vec![Input::User("Read a.txt and b.txt.")];
    let mut earlier = encode(&options(Some("Be brief.")), &tools, &input).unwrap();
    for (n, id) in ["toolu_a", "toolu_b"].into_iter().enumerate() {
        input.extend([
            Input::Thinking(&thought),
            Input::Call {
                call_id: id,
                name: "read_file",
                arguments: if n == 0 {
                    r#"{"path":"a.txt"}"#
                } else {
                    r#"{"path":"b.txt"}"#
                },
            },
            Input::Output {
                call_id: id,
                output: "contents",
                error: false,
            },
        ]);
        let later = encode(&options(Some("Be brief.")), &tools, &input).unwrap();
        let prefix = &earlier[..earlier.len() - "]}".len()];
        assert!(later.starts_with(prefix), "{}", text(&later));
        assert_eq!(&later[prefix.len()..prefix.len() + 1], b",");
        earlier = later;
    }
}

#[test]
fn refuses_what_the_api_would_reject() {
    let schema = schema();
    let not_object = json!("string");
    let tool = |name, input_schema| Tool {
        name,
        description: "",
        input_schema,
    };
    let unsigned = signed("text", "");
    let empty = Thinking::Redacted { data: "".into() };
    let user = Input::User("Hi");
    let call = |call_id, name| Input::Call {
        call_id,
        name,
        arguments: "{}",
    };
    let cases: Vec<(Options<'_>, Vec<Tool<'_>>, Vec<Input<'_>>)> = vec![
        (options(None), vec![], vec![]),
        (options(None), vec![], vec![Input::User(" \n")]),
        (options(Some(" ")), vec![], vec![user]),
        (
            Options {
                model: "",
                ..options(None)
            },
            vec![],
            vec![user],
        ),
        (
            Options {
                model: "two words",
                ..options(None)
            },
            vec![],
            vec![user],
        ),
        (
            Options {
                max_tokens: 0,
                ..options(None)
            },
            vec![],
            vec![user],
        ),
        (options(None), vec![tool("bad name", &schema)], vec![user]),
        (options(None), vec![tool("", &schema)], vec![user]),
        (options(None), vec![tool("t", &not_object)], vec![user]),
        (
            options(None),
            vec![tool("t", &schema), tool("t", &schema)],
            vec![user],
        ),
        // The first and last messages must be the user's.
        (options(None), vec![], vec![Input::Assistant("Hi"), user]),
        (options(None), vec![], vec![user, Input::Assistant("Hi")]),
        (
            options(None),
            vec![],
            vec![user, Input::Assistant(" "), user],
        ),
        (
            options(None),
            vec![],
            vec![user, Input::Thinking(&unsigned), user],
        ),
        (
            options(None),
            vec![],
            vec![user, Input::Thinking(&empty), user],
        ),
        (
            options(None),
            vec![],
            vec![user, call("two words", "t"), user],
        ),
        (
            options(None),
            vec![],
            vec![user, call("toolu_1", "bad name"), user],
        ),
        (
            options(None),
            vec![],
            vec![
                user,
                call("toolu_1", "t"),
                Input::Output {
                    call_id: "",
                    output: "",
                    error: false,
                },
            ],
        ),
    ];
    for (n, (options, tools, input)) in cases.iter().enumerate() {
        assert_eq!(encode(options, tools, input), Err(Error::Input), "case {n}");
    }
    let long = "m".repeat(257);
    let long = Options {
        model: &long,
        ..options(None)
    };
    assert_eq!(encode(&long, &[], &[user]), Err(Error::Limit));
}

#[test]
fn refuses_a_body_past_the_request_limit() {
    let output = "\0".repeat(REQUEST_LIMIT / 6 + 1);
    let input = [
        Input::User("Hi"),
        Input::Call {
            call_id: "toolu_1",
            name: "t",
            arguments: "{}",
        },
        Input::Output {
            call_id: "toolu_1",
            output: &output,
            error: false,
        },
    ];
    assert_eq!(encode(&options(None), &[], &input), Err(Error::Limit));
    let fits = "a".repeat(REQUEST_LIMIT - 1024);
    let input = [Input::User(&fits)];
    assert!(encode(&options(None), &[], &input).is_ok());
}
