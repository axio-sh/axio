//! The development-only scripted provider. It replays a script file of
//! replies, one per request in the order a session makes them, so
//! `axio ask` can run end to end without a live provider. It stays as a
//! regression fixture for the tests and the performance harness.
//!
//! A script is a JSON object with a `replies` array. Each reply is an
//! array of steps, each an object with one key: `text` or `reasoning`
//! with a string, `tool_call` with an `id`, a `name` and `arguments` (an
//! object, or its JSON text as a string), `pause_ms` with a number, or
//! `fail` with `true`.

use std::fs::File;
use std::io::Read;
use std::time::Duration;

use axio_core::script::Step;
use serde_json::Value;

/// Names the script file. A working name for development only.
pub(super) const VARIABLE: &str = "AXIO_DEV_SCRIPT";

const LIMIT: u64 = 1 << 20;

pub(super) type Replies = Vec<Vec<Step>>;

/// The replies of the script the variable names, or `None` when it is
/// unset or empty.
pub(super) fn load() -> Result<Option<Replies>, String> {
    let Some(path) = std::env::var_os(VARIABLE).filter(|path| !path.is_empty()) else {
        return Ok(None);
    };
    let invalid = |problem: String| format!("{VARIABLE} must name a script file, but {problem}.");
    let file =
        File::open(&path).map_err(|error| invalid(format!("it could not be opened ({error})")))?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| invalid(format!("it could not be read ({error})")))?;
    if bytes.len() as u64 > LIMIT {
        return Err(invalid("it is over 1 MiB".into()));
    }
    let script: Value = serde_json::from_slice(&bytes)
        .map_err(|error| invalid(format!("it is not JSON ({error})")))?;
    parse(&script).map(Some).map_err(invalid)
}

fn parse(script: &Value) -> Result<Replies, String> {
    let replies = script
        .get("replies")
        .and_then(Value::as_array)
        .ok_or("it has no \"replies\" array")?;
    replies
        .iter()
        .enumerate()
        .map(|(index, reply)| {
            let problem = || format!("reply {} is not an array of known steps", index + 1);
            reply
                .as_array()
                .ok_or_else(problem)?
                .iter()
                .map(|step| step_of(step).ok_or_else(problem))
                .collect()
        })
        .collect()
}

fn step_of(step: &Value) -> Option<Step> {
    let step = step.as_object().filter(|step| step.len() == 1)?;
    let (key, value) = step.iter().next()?;
    Some(match key.as_str() {
        "text" => Step::Text(value.as_str()?.into()),
        "reasoning" => Step::Reasoning(value.as_str()?.into()),
        "pause_ms" => Step::Pause(Duration::from_millis(value.as_u64()?)),
        "fail" if value == &Value::Bool(true) => Step::Fail,
        "tool_call" => {
            let call = value.as_object()?;
            let arguments = match call.get("arguments")? {
                Value::String(text) => text.clone(),
                arguments => arguments.to_string(),
            };
            Step::ToolCall {
                call_id: call.get("id")?.as_str()?.into(),
                name: call.get("name")?.as_str()?.into(),
                arguments,
            }
        }
        _ => return None,
    })
}
