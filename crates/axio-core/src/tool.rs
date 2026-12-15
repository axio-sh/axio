//! Tool declarations, argument validation and the pure call planner.

use serde_json::{Map, Value};

use crate::Reason;

/// Whether running a tool can change anything outside the turn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effect {
    /// Calls may be planned to run together.
    ReadOnly,
    /// Calls run one at a time, in reply order.
    Mutating,
}

/// A tool the model may call. Core checks only a small subset of JSON
/// Schema, so `new` refuses a parameter description that asks for more
/// than Core would check.
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    name: String,
    description: String,
    parameters: Value,
    effect: Effect,
    alternatives: &'static [&'static [&'static str]],
}

const TYPES: [&str; 7] = [
    "string", "number", "integer", "boolean", "object", "array", "null",
];

impl Tool {
    /// The parameters must be a JSON object with `"type": "object"`. It
    /// may also hold `description`, `properties`, `required` and a boolean
    /// `additionalProperties`. Each property may hold a `description` and
    /// one basic JSON `type`. Arrays may specify an object schema for `items`.
    /// Every required name must be a property.
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        parameters: Value,
        effect: Effect,
    ) -> Result<Tool, String> {
        let name = name.into();
        if name.is_empty() {
            return Err("A tool needs a name.".into());
        }
        check_schema(&parameters).map_err(|problem| format!("Tool \"{name}\": {problem}."))?;
        Ok(Tool {
            name,
            description: description.into(),
            parameters,
            effect,
            alternatives: &[],
        })
    }

    /// Require exactly one complete group of arguments before approval.
    /// Keep alternatives local so the wire schema remains a plain object.
    #[must_use]
    pub fn require_one_of(mut self, groups: &'static [&'static [&'static str]]) -> Self {
        self.alternatives = groups;
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn description(&self) -> &str {
        &self.description
    }

    /// The parameter description as given, for the provider to send.
    pub fn parameters(&self) -> &Value {
        &self.parameters
    }

    pub fn effect(&self) -> Effect {
        self.effect
    }

    /// The bytes of the declaration: its name, description and parameters
    /// as compact JSON.
    pub fn bytes(&self) -> usize {
        struct Count(usize);
        impl std::io::Write for Count {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0 += bytes.len();
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut count = Count(0);
        // Writing a `Value` to a sink that never fails cannot fail.
        let _ = serde_json::to_writer(&mut count, &self.parameters);
        self.name.len() + self.description.len() + count.0
    }

    /// Checks arguments against the parameters, naming the JSON pointer
    /// of each problem.
    pub fn validate(&self, arguments: &str) -> Result<(), String> {
        let value: Value = serde_json::from_str(arguments)
            .map_err(|error| format!("the arguments are not valid JSON ({error})"))?;
        let Value::Object(arguments) = value else {
            return Err(format!(
                "the arguments must be a JSON object, not {}",
                type_name(&value)
            ));
        };
        let mut problems = Vec::new();
        validate_object(&self.parameters, &arguments, "", &mut problems);
        if !self.alternatives.is_empty() {
            let mut complete = 0;
            let mut partial = false;
            for group in self.alternatives {
                let present = group
                    .iter()
                    .filter(|name| arguments.contains_key(**name))
                    .count();
                if present == group.len() {
                    complete += 1;
                } else if present > 0 {
                    partial = true;
                }
            }
            if complete != 1 || partial {
                let choices = self
                    .alternatives
                    .iter()
                    .map(|group| group.join(" and "))
                    .collect::<Vec<_>>();
                problems.push(format!("provide exactly one of {}", choices.join(" or ")));
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }
}

fn validate_object(
    schema: &Value,
    arguments: &Map<String, Value>,
    prefix: &str,
    problems: &mut Vec<String>,
) {
    let path = |name: &str| format!(r#""{prefix}/{}""#, escape(name));
    let empty = Map::new();
    let properties = match schema.get("properties") {
        Some(Value::Object(properties)) => properties,
        _ => &empty,
    };

    if let Some(Value::Array(required)) = schema.get("required") {
        for name in required.iter().filter_map(Value::as_str) {
            if !arguments.contains_key(name) {
                problems.push(format!("missing required property {}", path(name)));
            }
        }
    }
    let closed = schema.get("additionalProperties") == Some(&Value::Bool(false));
    for (name, value) in arguments {
        match properties.get(name) {
            Some(property) => {
                if let (Some(items), Some(values)) = (property.get("items"), value.as_array()) {
                    for (index, item) in values.iter().enumerate() {
                        let at = format!("{prefix}/{}/{index}", escape(name));
                        if let Some(object) = item.as_object() {
                            validate_object(items, object, &at, problems);
                        } else {
                            problems.push(format!(
                                r#""{at}" must be an object, not {}"#,
                                type_name(item)
                            ));
                        }
                    }
                }
                if let Some(Value::String(expected)) = property.get("type")
                    && !has_type(value, expected)
                {
                    problems.push(format!(
                        "{} must be {}, not {}",
                        path(name),
                        article(expected),
                        type_name(value)
                    ));
                }
            }
            None if closed => problems.push(format!("unexpected property {}", path(name))),
            None => {}
        }
    }
}

fn check_schema(parameters: &Value) -> Result<(), String> {
    let Value::Object(schema) = parameters else {
        return Err("parameters must be a JSON object".into());
    };
    if schema.get("type") != Some(&Value::String("object".into())) {
        return Err("parameters must have \"type\": \"object\"".into());
    }
    let mut names: &Map<String, Value> = &Map::new();
    for (key, value) in schema {
        match (key.as_str(), value) {
            ("type", _) | ("description", Value::String(_)) => {}
            ("additionalProperties", Value::Bool(_)) => {}
            ("properties", Value::Object(properties)) => {
                for (name, property) in properties {
                    check_property(property)
                        .map_err(|problem| format!("property {}: {problem}", pointer(name)))?;
                }
                names = properties;
            }
            ("required", Value::Array(_)) => {}
            _ => return Err(format!("unsupported parameter keyword \"{key}\"")),
        }
    }
    if let Some(Value::Array(required)) = schema.get("required") {
        for name in required {
            match name.as_str() {
                Some(name) if names.contains_key(name) => {}
                Some(name) => return Err(format!("required {} is not a property", pointer(name))),
                None => return Err("required names must be strings".into()),
            }
        }
    }
    Ok(())
}

fn check_property(property: &Value) -> Result<(), String> {
    let Value::Object(property) = property else {
        return Err("must be a JSON object".into());
    };
    for (key, value) in property {
        match (key.as_str(), value) {
            ("description", Value::String(_)) => {}
            ("items", items) if property.get("type").and_then(Value::as_str) == Some("array") => {
                check_schema(items)?
            }
            ("type", Value::String(kind)) if TYPES.contains(&kind.as_str()) => {}
            _ => return Err(format!("unsupported keyword \"{key}\"")),
        }
    }
    Ok(())
}

fn has_type(value: &Value, expected: &str) -> bool {
    match expected {
        "integer" => value.as_f64().is_some_and(|number| number.fract() == 0.0),
        "number" => value.is_number(),
        _ => type_name(value) == expected,
    }
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn article(kind: &str) -> String {
    match kind {
        "null" => "null".into(),
        "integer" | "object" | "array" => format!("an {kind}"),
        _ => format!("a {kind}"),
    }
}

/// A JSON pointer to a top-level property, escaped as RFC 6901 requires.
fn escape(name: &str) -> String {
    name.replace('~', "~0").replace('/', "~1")
}

fn pointer(name: &str) -> String {
    format!("\"/{}\"", escape(name))
}

/// A tool call from a completed reply, as the planner sees it.
pub(crate) struct Planned<'a> {
    pub name: &'a str,
    pub arguments: &'a str,
    pub cut: bool,
}

/// What happens to each call of a reply, in reply order.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Entry {
    /// Answer the call without running it.
    Refuse {
        call: usize,
        reason: Reason,
        message: String,
    },
    /// Hand these calls to the executor as one batch.
    Run(Vec<usize>),
}

/// Longest echo of the model's arguments in a validation error.
const ECHO: usize = 1024;

/// Validates every call before any runs. Adjacent read-only calls share
/// a batch; each mutating call gets a batch of its own.
pub(crate) fn plan(tools: &[Tool], calls: &[Planned<'_>]) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut reads: Vec<usize> = Vec::new();
    for (index, call) in calls.iter().enumerate() {
        let refusal = if call.cut {
            Some((
                Reason::Truncated,
                "The reply was cut off before this call's arguments were complete, so it was \
                 not run. Send a shorter call, or split the work into several smaller calls."
                    .to_string(),
            ))
        } else {
            match tools.iter().find(|tool| tool.name == call.name) {
                None => Some((
                    Reason::Unknown,
                    format!("No tool named \"{}\" is available.", call.name),
                )),
                Some(tool) => match tool.validate(call.arguments) {
                    Err(problem) => Some((
                        Reason::Invalid,
                        format!(
                            "Invalid arguments for {}: {problem}. Arguments received: {}",
                            call.name,
                            echo(call.arguments)
                        ),
                    )),
                    Ok(()) if tool.effect == Effect::ReadOnly => {
                        reads.push(index);
                        None
                    }
                    Ok(()) => {
                        flush(&mut reads, &mut entries);
                        entries.push(Entry::Run(vec![index]));
                        None
                    }
                },
            }
        };
        if let Some((reason, message)) = refusal {
            flush(&mut reads, &mut entries);
            entries.push(Entry::Refuse {
                call: index,
                reason,
                message,
            });
        }
    }
    flush(&mut reads, &mut entries);
    entries
}

fn flush(reads: &mut Vec<usize>, entries: &mut Vec<Entry>) {
    if !reads.is_empty() {
        entries.push(Entry::Run(std::mem::take(reads)));
    }
}

fn echo(arguments: &str) -> String {
    if arguments.len() <= ECHO {
        return arguments.to_string();
    }
    let mut end = ECHO;
    while !arguments.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… ({} bytes in all)", &arguments[..end], arguments.len())
}
