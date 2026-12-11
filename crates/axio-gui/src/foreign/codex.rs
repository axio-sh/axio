//! Codex session logs are JSONL rollout files: each line has `type`,
//! `timestamp`, and `payload`. The shapes this reader accepts were checked
//! against Codex `24f95b8ce11b` (`session_meta`, `turn_context`, `event_msg`,
//! `response_item`). The same turn is often stored twice, once as an event
//! and once as a model item; the second copy is a duplicate.

use super::{
    Builder, Limits, Source, TextKind, Transcript, fill_started, json_str, set_title, timestamp,
    tool_output,
};
use serde_json::{Map, Value};
use std::path::Path;

pub fn read(path: &Path, limits: Limits) -> Result<Transcript, String> {
    let loaded = super::io::load(path, limits)?;
    let mut builder = Builder::new(Source::Codex, path, loaded.skipped, loaded.capped);
    for line in loaded.lines {
        if !builder.observe_line(&line) {
            builder.duplicate();
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            builder.malformed();
            continue;
        };
        if !value.is_object() {
            builder.malformed();
            continue;
        }
        if let Some(key) = ordinal_key(&value) {
            if !builder.observe_id(&key) {
                builder.duplicate();
                continue;
            }
        }
        peek(&value, &mut builder.transcript);
        match json_str(&value, "type") {
            Some("session_meta" | "turn_context") => {}
            Some("event_msg") => take_event(&mut builder, &value),
            Some("response_item") => take_item(&mut builder, &value),
            Some(kind) => builder.note(kind),
            None => builder.malformed(),
        }
    }
    Ok(builder.finish())
}

pub(crate) fn peek(value: &Value, transcript: &mut Transcript) {
    fill_started(&mut transcript.started, value);
    let payload = value.get("payload");
    if transcript.cwd.is_none() {
        if let Some(cwd) = payload.and_then(|payload| json_str(payload, "cwd")) {
            transcript.cwd = Some(cwd.to_string());
        }
    }
    match json_str(value, "type") {
        Some("turn_context") => {
            if transcript.model.is_none() {
                if let Some(model) = payload.and_then(|payload| json_str(payload, "model")) {
                    transcript.model = Some(model.to_string());
                }
            }
        }
        Some("event_msg") => {
            if payload.and_then(|payload| json_str(payload, "type")) == Some("user_message") {
                if let Some(text) = payload.and_then(|payload| json_str(payload, "message")) {
                    set_title(transcript, text, false);
                }
            }
        }
        Some("response_item") => {
            let user = payload.and_then(|payload| json_str(payload, "type")) == Some("message")
                && payload.and_then(|payload| json_str(payload, "role")) == Some("user");
            if user {
                let text = payload
                    .and_then(|payload| payload.get("content"))
                    .map(content_text)
                    .unwrap_or_default();
                set_title(transcript, &text, false);
            }
        }
        _ => {}
    }
}

fn ordinal_key(value: &Value) -> Option<String> {
    let ordinal = value.get("ordinal")?;
    let stamp = json_str(value, "timestamp").unwrap_or("");
    let number = ordinal
        .as_u64()
        .map(|n| n.to_string())
        .or_else(|| ordinal.as_str().map(str::to_string))
        .filter(|n| !n.is_empty())?;
    Some(format!("{stamp}#{number}"))
}

fn take_event(builder: &mut Builder, value: &Value) {
    let stamp = timestamp(value);
    let Some(payload) = value.get("payload").filter(|payload| payload.is_object()) else {
        builder.malformed();
        return;
    };
    match json_str(payload, "type").unwrap_or("") {
        "user_message" => {
            if let Some(text) = json_str(payload, "message") {
                builder.add_text(true, TextKind::User, text, stamp);
            }
        }
        "agent_message" => {
            if let Some(text) = json_str(payload, "message") {
                builder.add_text(true, TextKind::Assistant, text, stamp);
            }
        }
        "agent_reasoning" | "agent_reasoning_raw_content" => {
            if let Some(text) = json_str(payload, "text") {
                builder.add_text(true, TextKind::Thinking, text, stamp);
            }
        }
        "exec_command_begin" => {
            builder.begin_tool(
                call_id(payload),
                "shell".into(),
                command_input(payload),
                stamp,
            );
        }
        "exec_command_end" => {
            let id = call_id(payload).unwrap_or_default();
            let output = json_str(payload, "aggregated_output")
                .unwrap_or("")
                .to_string();
            builder.finish_tool(
                &id,
                output,
                exec_failed(payload),
                Some("shell".into()),
                Some(command_input(payload)),
                stamp,
            );
        }
        "mcp_tool_call_begin" => {
            let (name, input) = mcp_call(payload);
            builder.begin_tool(call_id(payload), name, input, stamp);
        }
        "mcp_tool_call_end" => {
            let id = call_id(payload).unwrap_or_default();
            let (name, input) = mcp_call(payload);
            let result = payload.get("result").cloned().unwrap_or(Value::Null);
            let (output, failed) = tool_output(&result);
            builder.finish_tool(&id, output, failed, Some(name), Some(input), stamp);
        }
        "" => builder.note("event_msg"),
        other => builder.note(&format!("event_msg/{other}")),
    }
}

fn take_item(builder: &mut Builder, value: &Value) {
    let stamp = timestamp(value);
    let Some(payload) = value.get("payload").filter(|payload| payload.is_object()) else {
        builder.malformed();
        return;
    };
    match json_str(payload, "type").unwrap_or("") {
        "message" => take_model_message(builder, payload, stamp),
        "reasoning" => {
            let text = reasoning_text(payload);
            if !text.is_empty() {
                builder.add_text(false, TextKind::Thinking, &text, stamp);
            }
        }
        "function_call" => {
            let name = json_str(payload, "name").unwrap_or("tool");
            builder.begin_tool(
                call_id(payload),
                name.to_string(),
                payload_input(payload, "arguments"),
                stamp,
            );
        }
        "function_call_output" => finish_output(builder, payload, stamp),
        "custom_tool_call" => {
            let name = json_str(payload, "name").unwrap_or("tool");
            builder.begin_tool(
                call_id(payload),
                name.to_string(),
                payload_input(payload, "input"),
                stamp,
            );
        }
        "custom_tool_call_output" => finish_output(builder, payload, stamp),
        "local_shell_call" => {
            let input = payload.get("action").cloned().unwrap_or(Value::Null);
            builder.begin_tool(call_id(payload), "shell".into(), input, stamp);
        }
        "" => builder.note("response_item"),
        other => builder.note(&format!("response_item/{other}")),
    }
}

fn take_model_message(builder: &mut Builder, payload: &Value, stamp: Option<String>) {
    let text = payload.get("content").map(content_text).unwrap_or_default();
    if text.trim().is_empty() {
        return;
    }
    match json_str(payload, "role") {
        Some("user") => builder.add_text(false, TextKind::User, &text, stamp),
        Some("assistant") => builder.add_text(false, TextKind::Assistant, &text, stamp),
        Some(role) => builder.note(&format!("response_item/{role}")),
        None => builder.note("response_item/message"),
    }
}

fn finish_output(builder: &mut Builder, payload: &Value, stamp: Option<String>) {
    let Some(output) = payload.get("output") else {
        return;
    };
    let id = call_id(payload).unwrap_or_default();
    let (text, failed) = tool_output(output);
    let name = json_str(payload, "name").map(str::to_string);
    builder.finish_tool(&id, text, failed, name, None, stamp);
}

fn content_text(content: &Value) -> String {
    let Some(items) = content.as_array() else {
        return content.as_str().unwrap_or("").to_string();
    };
    items
        .iter()
        .filter_map(|item| item.get("text").and_then(Value::as_str))
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn reasoning_text(payload: &Value) -> String {
    let summary = join_text(payload.get("summary"));
    if !summary.is_empty() {
        return summary;
    }
    join_text(payload.get("content"))
}

fn join_text(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("text").and_then(Value::as_str))
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn payload_input(payload: &Value, key: &str) -> Value {
    match payload.get(key) {
        Some(Value::String(text)) => {
            serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.clone()))
        }
        Some(other) => other.clone(),
        None => Value::Null,
    }
}

fn command_input(payload: &Value) -> Value {
    let mut map = Map::new();
    map.insert(
        "command".into(),
        payload
            .get("command")
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new())),
    );
    if let Some(cwd) = payload.get("cwd").filter(|cwd| !cwd.is_null()) {
        map.insert("cwd".into(), cwd.clone());
    }
    Value::Object(map)
}

fn exec_failed(payload: &Value) -> bool {
    let status = json_str(payload, "status").unwrap_or("completed");
    let code = payload
        .get("exit_code")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    status != "completed" || code != 0
}

fn mcp_call(payload: &Value) -> (String, Value) {
    let invocation = payload.get("invocation");
    let server = invocation
        .and_then(|value| json_str(value, "server"))
        .unwrap_or("mcp");
    let tool = invocation
        .and_then(|value| json_str(value, "tool"))
        .unwrap_or("tool");
    let input = invocation
        .and_then(|value| value.get("arguments"))
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    (format!("{server}/{tool}"), input)
}

fn call_id(payload: &Value) -> Option<String> {
    json_str(payload, "call_id")
        .or_else(|| json_str(payload, "id"))
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::foreign::{Message, Skipped, Temp, Unsupported, link_file};
    use serde_json::json;

    fn body(values: &[Value]) -> String {
        let mut out = String::new();
        for value in values {
            out.push_str(&value.to_string());
            out.push('\n');
        }
        out
    }

    #[test]
    fn reads_a_rollout_without_doubling_the_user_text() {
        let tmp = Temp::new();
        let token = json!({
            "timestamp": "2026-04-03T10:30:11Z",
            "ordinal": 11,
            "type": "event_msg",
            "payload": {"type": "token_count"}
        });
        let mut values = vec![
            json!({
                "timestamp": "2026-04-03T10:30:00Z",
                "ordinal": 1,
                "type": "session_meta",
                "payload": {
                    "timestamp": "2026-04-03T10:30:00Z",
                    "cwd": "/repo",
                    "id": "abc",
                    "session_id": "abc"
                }
            }),
            json!({
                "timestamp": "2026-04-03T10:30:01Z",
                "ordinal": 2,
                "type": "turn_context",
                "payload": {"cwd": "/repo", "model": "gpt-5.2"}
            }),
            json!({
                "timestamp": "2026-04-03T10:30:02Z",
                "ordinal": 3,
                "type": "event_msg",
                "payload": {"type": "user_message", "message": "Ship it"}
            }),
            json!({
                "timestamp": "2026-04-03T10:30:03Z",
                "ordinal": 4,
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "user",
                    "content": [{"type": "input_text", "text": "Ship it"}]
                }
            }),
            json!({
                "timestamp": "2026-04-03T10:30:04Z",
                "ordinal": 5,
                "type": "event_msg",
                "payload": {"type": "agent_reasoning", "text": "checking"}
            }),
            json!({
                "timestamp": "2026-04-03T10:30:05Z",
                "ordinal": 6,
                "type": "event_msg",
                "payload": {"type": "agent_reasoning_raw_content", "text": "raw thought"}
            }),
            json!({
                "timestamp": "2026-04-03T10:30:06Z",
                "ordinal": 7,
                "type": "response_item",
                "payload": {
                    "type": "function_call",
                    "name": "shell",
                    "arguments": "{\"cmd\":\"ls\"}",
                    "call_id": "call-1"
                }
            }),
            json!({
                "timestamp": "2026-04-03T10:30:07Z",
                "ordinal": 8,
                "type": "event_msg",
                "payload": {
                    "type": "exec_command_begin",
                    "call_id": "call-1",
                    "command": ["ls"],
                    "cwd": "/repo",
                    "turn_id": "t"
                }
            }),
            json!({
                "timestamp": "2026-04-03T10:30:08Z",
                "ordinal": 9,
                "type": "response_item",
                "payload": {
                    "type": "function_call_output",
                    "call_id": "call-1",
                    "output": "src"
                }
            }),
            json!({
                "timestamp": "2026-04-03T10:30:09Z",
                "ordinal": 10,
                "type": "event_msg",
                "payload": {"type": "agent_message", "message": "Done"}
            }),
            token.clone(),
        ];
        values.push(token);
        let path = tmp.file("rollout-test.jsonl", &body(&values));
        let transcript = read(&path, Limits::default()).unwrap();
        assert_eq!(transcript.source, Source::Codex);
        assert_eq!(transcript.title.as_deref(), Some("Ship it"));
        assert_eq!(transcript.cwd.as_deref(), Some("/repo"));
        assert_eq!(transcript.model.as_deref(), Some("gpt-5.2"));
        assert_eq!(transcript.started.as_deref(), Some("2026-04-03T10:30:00Z"));
        assert!(!transcript.capped);
        assert_eq!(
            transcript.skipped,
            Skipped {
                malformed: 0,
                truncated: 0,
                duplicate: 3
            }
        );
        assert_eq!(
            transcript.unsupported,
            vec![Unsupported {
                kind: "event_msg/token_count".into(),
                count: 1
            }]
        );
        assert_eq!(transcript.messages.len(), 5);
        match &transcript.messages[0] {
            Message::User { text, .. } => assert_eq!(text, "Ship it"),
            other => panic!("{other:?}"),
        }
        match &transcript.messages[1] {
            Message::Thinking { text, .. } => assert_eq!(text, "checking"),
            other => panic!("{other:?}"),
        }
        match &transcript.messages[2] {
            Message::Thinking { text, .. } => assert_eq!(text, "raw thought"),
            other => panic!("{other:?}"),
        }
        match &transcript.messages[3] {
            Message::Tool(call) => {
                assert_eq!(call.name, "shell");
                assert_eq!(call.input["cmd"], "ls");
                assert_eq!(call.output.as_deref(), Some("src"));
                assert!(!call.is_error);
            }
            other => panic!("{other:?}"),
        }
        match &transcript.messages[4] {
            Message::Assistant { text, .. } => assert_eq!(text, "Done"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn reads_shell_patch_and_mcp_calls() {
        let tmp = Temp::new();
        let path = tmp.file(
            "tools.jsonl",
            &body(&[
                json!({
                    "timestamp": "t1",
                    "ordinal": 1,
                    "type": "response_item",
                    "payload": {
                        "type": "local_shell_call",
                        "call_id": "l1",
                        "status": "completed",
                        "action": {"type": "exec", "command": ["pwd"]}
                    }
                }),
                json!({
                    "timestamp": "t2",
                    "ordinal": 2,
                    "type": "response_item",
                    "payload": {
                        "type": "custom_tool_call",
                        "call_id": "p1",
                        "name": "apply_patch",
                        "input": "diff"
                    }
                }),
                json!({
                    "timestamp": "t3",
                    "ordinal": 3,
                    "type": "response_item",
                    "payload": {
                        "type": "custom_tool_call_output",
                        "call_id": "p1",
                        "output": "ok"
                    }
                }),
                json!({
                    "timestamp": "t4",
                    "ordinal": 4,
                    "type": "event_msg",
                    "payload": {
                        "type": "mcp_tool_call_begin",
                        "call_id": "m1",
                        "invocation": {
                            "server": "fs",
                            "tool": "read",
                            "arguments": {"path": "a"}
                        }
                    }
                }),
                json!({
                    "timestamp": "t5",
                    "ordinal": 5,
                    "type": "event_msg",
                    "payload": {
                        "type": "mcp_tool_call_end",
                        "call_id": "m1",
                        "invocation": {"server": "fs", "tool": "read"},
                        "result": {"Ok": "data"}
                    }
                }),
                json!({
                    "timestamp": "t6",
                    "ordinal": 6,
                    "type": "response_item",
                    "payload": {"type": "message", "role": "developer", "content": "hidden"}
                }),
                json!("not-an-object"),
            ]),
        );
        let transcript = read(&path, Limits::default()).unwrap();
        assert_eq!(transcript.messages.len(), 3);
        match &transcript.messages[0] {
            Message::Tool(call) => {
                assert_eq!(call.name, "shell");
                assert_eq!(call.input["command"], json!(["pwd"]));
            }
            other => panic!("{other:?}"),
        }
        match &transcript.messages[1] {
            Message::Tool(call) => {
                assert_eq!(call.name, "apply_patch");
                assert_eq!(call.input, json!("diff"));
                assert_eq!(call.output.as_deref(), Some("ok"));
            }
            other => panic!("{other:?}"),
        }
        match &transcript.messages[2] {
            Message::Tool(call) => {
                assert_eq!(call.name, "fs/read");
                assert_eq!(call.input["path"], "a");
                assert_eq!(call.output.as_deref(), Some("data"));
                assert!(!call.is_error);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(transcript.skipped.malformed, 1);
        assert_eq!(
            transcript.unsupported,
            vec![Unsupported {
                kind: "response_item/developer".into(),
                count: 1
            }]
        );
    }

    #[test]
    fn a_failed_command_is_marked_and_a_link_is_refused() {
        let tmp = Temp::new();
        let path = tmp.file(
            "fail.jsonl",
            &body(&[json!({
                "timestamp": "t",
                "ordinal": 1,
                "type": "event_msg",
                "payload": {
                    "type": "exec_command_end",
                    "call_id": "c",
                    "command": ["false"],
                    "aggregated_output": "no",
                    "exit_code": 1,
                    "status": "failed"
                }
            })]),
        );
        let transcript = read(&path, Limits::default()).unwrap();
        match &transcript.messages[0] {
            Message::Tool(call) => {
                assert!(call.is_error);
                assert_eq!(call.output.as_deref(), Some("no"));
            }
            other => panic!("{other:?}"),
        }
        let link = tmp.path.join("link.jsonl");
        link_file(&path, &link);
        let err = read(&link, Limits::default()).unwrap_err();
        assert!(err.contains("not following a link"), "{err}");
    }
}
