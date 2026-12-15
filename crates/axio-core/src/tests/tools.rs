use crate::tool::{Entry, Planned, plan};
use crate::{Effect, Reason, Tool};
use serde_json::json;

pub(crate) fn read_tool() -> Tool {
    Tool::new(
        "read_file",
        "Read a file.",
        json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Relative path"},
                "limit": {"type": "integer"}
            },
            "required": ["path"]
        }),
        Effect::ReadOnly,
    )
    .unwrap()
}

pub(crate) fn write_tool() -> Tool {
    Tool::new(
        "write_file",
        "Replace a file.",
        json!({
            "type": "object",
            "properties": {"path": {"type": "string"}, "text": {"type": "string"}},
            "required": ["path", "text"],
            "additionalProperties": false
        }),
        Effect::Mutating,
    )
    .unwrap()
}

#[test]
fn validation_names_each_invalid_field_by_its_pointer() {
    let read = read_tool();
    assert_eq!(read.validate(r#"{"path":"a.txt"}"#), Ok(()));
    assert_eq!(
        read.validate(r#"{"path":"a","limit":2.0,"extra":1}"#),
        Ok(())
    );
    assert_eq!(
        read.validate(r#"{"limit":1.5}"#),
        Err(r#"missing required property "/path"; "/limit" must be an integer, not number"#.into())
    );
    assert_eq!(
        read.validate(r#"{"path":["a"]}"#),
        Err(r#""/path" must be a string, not array"#.into())
    );
    assert_eq!(
        write_tool().validate(r#"{"path":"a","text":"b","a/b~":0}"#),
        Err(r#"unexpected property "/a~1b~0""#.into())
    );
    assert_eq!(
        read.validate("[]"),
        Err("the arguments must be a JSON object, not array".into())
    );
    let error = read.validate(r#"{"path":"#).unwrap_err();
    assert!(
        error.starts_with("the arguments are not valid JSON ("),
        "{error}"
    );
}

#[test]
fn declarations_outside_the_checked_subset_are_refused() {
    let refused = [
        (json!([]), "parameters must be a JSON object"),
        (json!({}), "parameters must have \"type\": \"object\""),
        (
            json!({"type": "object", "properties": {"n": {"type": "number", "minimum": 0}}}),
            "property \"/n\": unsupported keyword \"minimum\"",
        ),
        (
            json!({"type": "object", "properties": {"n": {"type": "decimal"}}}),
            "property \"/n\": unsupported keyword \"type\"",
        ),
        (
            json!({"type": "object", "required": ["missing"]}),
            "required \"/missing\" is not a property",
        ),
        (
            json!({"type": "object", "oneOf": []}),
            "unsupported parameter keyword \"oneOf\"",
        ),
    ];
    for (parameters, problem) in refused {
        assert_eq!(
            Tool::new("t", "", parameters, Effect::ReadOnly),
            Err(format!("Tool \"t\": {problem}."))
        );
    }
    assert!(Tool::new("", "", json!({"type": "object"}), Effect::ReadOnly).is_err());
}

#[test]
fn planning_batches_adjacent_reads_and_isolates_each_mutation() {
    let tools = [read_tool(), write_tool()];
    let read = r#"{"path":"a"}"#;
    let write = r#"{"path":"a","text":"b"}"#;
    let call = |name, arguments, cut| Planned {
        name,
        arguments,
        cut,
    };
    let calls = [
        call("read_file", read, false),
        call("read_file", read, false),
        call("write_file", write, false),
        call("write_file", write, false),
        call("read_file", read, false),
        call("missing", "{}", false),
        call("read_file", read, false),
        call("read_file", r#"{"path":"#, true),
    ];
    let entries = plan(&tools, &calls);
    let shape: Vec<_> = entries
        .iter()
        .map(|entry| match entry {
            Entry::Run(calls) => format!("run {calls:?}"),
            Entry::Refuse { call, reason, .. } => format!("refuse {call} {reason:?}"),
        })
        .collect();
    assert_eq!(
        shape,
        [
            "run [0, 1]",
            "run [2]",
            "run [3]",
            "run [4]",
            "refuse 5 Unknown",
            "run [6]",
            "refuse 7 Truncated",
        ]
    );
    let Entry::Refuse { message, .. } = &entries[6] else {
        unreachable!()
    };
    assert!(message.contains("cut off") && message.contains("shorter call"));
    assert_eq!(
        plan(&tools, &[call("read_file", read, true)])[0],
        Entry::Refuse {
            call: 0,
            reason: Reason::Truncated,
            message: message.clone(),
        }
    );
}

#[test]
fn an_invalid_call_echoes_a_bounded_copy_of_its_arguments() {
    let tools = [read_tool()];
    let long = format!(r#"{{"limit":"{}"}}"#, "é".repeat(800));
    let entries = plan(
        &tools,
        &[Planned {
            name: "read_file",
            arguments: &long,
            cut: false,
        }],
    );
    let [
        Entry::Refuse {
            reason: Reason::Invalid,
            message,
            ..
        },
    ] = entries.as_slice()
    else {
        panic!("{entries:?}")
    };
    assert!(message.starts_with(
        r#"Invalid arguments for read_file: missing required property "/path"; "/limit" must be an integer, not string. Arguments received: {"limit":"éé"#
    ));
    assert!(message.ends_with(&format!("… ({} bytes in all)", long.len())));
    assert!(message.len() < 1200);
}

#[test]
fn batch_edit_schema_checks_each_object_by_index() {
    let tool=Tool::new("edit","Edit",json!({"type":"object","properties":{"edits":{"type":"array","items":{"type":"object","properties":{"old":{"type":"string"}},"required":["old"],"additionalProperties":false}}}}),Effect::Mutating).unwrap();
    tool.validate(r#"{"edits":[{"old":"a"}]}"#).unwrap();
    for bad in [
        r#"{"edits":[{}]}"#,
        r#"{"edits":[{"old":4}]}"#,
        r#"{"edits":[null]}"#,
        r#"{"edits":[{"old":"a","extra":1}]}"#,
    ] {
        assert!(tool.validate(bad).unwrap_err().contains("/edits/0"));
    }
}
