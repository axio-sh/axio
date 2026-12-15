//! Request encoding for a whole transcript and its tool declarations.

use std::io;

use serde::Serialize;
use serde::ser::{SerializeSeq, Serializer};
use serde_json::{Map, Value};

use super::{Error, Thinking, valid_id, valid_name};

/// The largest encoded request body.
pub const REQUEST_LIMIT: usize = 16 * 1024 * 1024;

/// The smallest thinking budget the API accepts.
pub const MIN_BUDGET: u32 = 1024;

/// Request settings that stay the same for every step of a turn. Model
/// approval belongs to the caller.
#[derive(Clone, Copy, Debug)]
pub struct Options<'a> {
    pub model: &'a str,
    /// Instructions sent before the messages, when nonblank.
    pub system: Option<&'a str>,
    /// The most output tokens of one reply, thinking included. At least 1.
    pub max_tokens: u32,
    /// How the model may think, when the request says. Only a setting the
    /// model accepts.
    pub reasoning: Option<Reasoning<'a>>,
}

/// A request's thinking settings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reasoning<'a> {
    /// `thinking: {type: "disabled"}`.
    Off,
    /// `thinking: {type: "adaptive"}` steered by `output_config.effort`,
    /// one lowercase word such as `low` or `max`.
    Adaptive { effort: &'a str },
    /// `thinking: {type: "enabled", budget_tokens}`, from 1,024 tokens to
    /// fewer than `max_tokens`.
    Budget { tokens: u32 },
}

/// A tool the model may call. The input schema is a JSON Schema object.
#[derive(Clone, Copy, Debug)]
pub struct Tool<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub input_schema: &'a Value,
}

/// One item of the transcript, in order. Consecutive assistant items form
/// one assistant message and consecutive user items one user message.
#[derive(Clone, Copy, Debug)]
pub enum Input<'a> {
    User(&'a str),
    /// Assistant text. Blank text is refused, as the API refuses it.
    Assistant(&'a str),
    /// Thinking from an earlier reply of the same model, sent back as it
    /// came.
    Thinking(&'a Thinking),
    /// A tool call. Arguments that are not a JSON object are sent as an
    /// empty input: such a call never ran, and its result says why.
    Call {
        call_id: &'a str,
        name: &'a str,
        arguments: &'a str,
    },
    Output {
        call_id: &'a str,
        output: &'a str,
        /// The call failed or never ran.
        error: bool,
    },
}

impl Input<'_> {
    fn user(&self) -> bool {
        matches!(self, Input::User(_) | Input::Output { .. })
    }
}

/// Encodes a streaming request. Fields that stay the same across a turn
/// come first and the messages last, so each request of a turn begins with
/// the bytes of the one before, up to the end of its last message.
///
/// Caching uses two breakpoints: an explicit one at the end of the stable
/// prefix (the system prompt, or else the last tool), which no later
/// message moves, and the top-level automatic one, which follows the end
/// of the conversation as it grows.
pub fn encode(
    options: &Options<'_>,
    tools: &[Tool<'_>],
    input: &[Input<'_>],
) -> Result<Vec<u8>, Error> {
    check(options, tools, input)?;

    #[derive(Serialize)]
    struct Body<'a> {
        model: &'a str,
        max_tokens: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        thinking: Option<ThinkingWire>,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_config: Option<OutputConfig<'a>>,
        stream: bool,
        cache_control: Ephemeral,
        #[serde(skip_serializing_if = "Option::is_none")]
        tools: Option<Tools<'a>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        system: Option<[System<'a>; 1]>,
        messages: Messages<'a>,
    }

    #[derive(Serialize)]
    struct System<'a> {
        #[serde(rename = "type")]
        kind: &'static str,
        text: &'a str,
        cache_control: Ephemeral,
    }

    #[derive(Serialize)]
    struct ThinkingWire {
        #[serde(rename = "type")]
        kind: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        budget_tokens: Option<u32>,
    }

    #[derive(Serialize)]
    struct OutputConfig<'a> {
        effort: &'a str,
    }

    let thinking = |kind, budget_tokens| {
        Some(ThinkingWire {
            kind,
            budget_tokens,
        })
    };
    let (thinking, output_config) = match options.reasoning {
        None => (None, None),
        Some(Reasoning::Off) => (thinking("disabled", None), None),
        Some(Reasoning::Adaptive { effort }) => {
            (thinking("adaptive", None), Some(OutputConfig { effort }))
        }
        Some(Reasoning::Budget { tokens }) => (thinking("enabled", Some(tokens)), None),
    };
    let body = Body {
        model: options.model,
        max_tokens: options.max_tokens,
        thinking,
        output_config,
        stream: true,
        cache_control: Ephemeral,
        tools: (!tools.is_empty()).then_some(Tools {
            tools,
            marked: options.system.is_none(),
        }),
        system: options.system.map(|text| {
            [System {
                kind: "text",
                text,
                cache_control: Ephemeral,
            }]
        }),
        messages: Messages(input),
    };
    let mut writer = Bounded(Vec::new());
    match serde_json::to_writer(&mut writer, &body) {
        Ok(()) => Ok(writer.0),
        Err(error) if error.is_io() => Err(Error::Limit),
        Err(_) => Err(Error::Input),
    }
}

fn check(options: &Options<'_>, tools: &[Tool<'_>], input: &[Input<'_>]) -> Result<(), Error> {
    let model = options.model;
    if model.len() > 256 {
        return Err(Error::Limit);
    }
    // The API needs a user message first, and one last: a request that
    // ends with assistant content would ask the model to continue it.
    let fine = !model.is_empty()
        && model.bytes().all(|b| b.is_ascii_graphic())
        && options.system.is_none_or(|text| !text.trim().is_empty())
        && options.max_tokens >= 1
        && match options.reasoning {
            None | Some(Reasoning::Off) => true,
            Some(Reasoning::Adaptive { effort }) => {
                !effort.is_empty() && effort.bytes().all(|byte| byte.is_ascii_lowercase())
            }
            Some(Reasoning::Budget { tokens }) => {
                (MIN_BUDGET..options.max_tokens).contains(&tokens)
            }
        }
        && input.first().is_some_and(Input::user)
        && input.last().is_some_and(Input::user);
    if !fine {
        return Err(Error::Input);
    }
    for (index, tool) in tools.iter().enumerate() {
        if !valid_name(tool.name)
            || !tool.input_schema.is_object()
            || tools[..index].iter().any(|t| t.name == tool.name)
        {
            return Err(Error::Input);
        }
    }
    for item in input {
        let fine = match *item {
            Input::User(text) | Input::Assistant(text) => !text.trim().is_empty(),
            Input::Thinking(Thinking::Signed { signature, .. }) => !signature.is_empty(),
            Input::Thinking(Thinking::Redacted { data }) => !data.is_empty(),
            Input::Call { call_id, name, .. } => valid_id(call_id) && valid_name(name),
            Input::Output { call_id, .. } => valid_id(call_id),
        };
        if !fine {
            return Err(Error::Input);
        }
    }
    Ok(())
}

/// `{"type":"ephemeral"}`, the default five-minute cache.
struct Ephemeral;

impl Serialize for Ephemeral {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire {
            #[serde(rename = "type")]
            kind: &'static str,
        }
        Wire { kind: "ephemeral" }.serialize(serializer)
    }
}

struct Tools<'a> {
    tools: &'a [Tool<'a>],
    /// Whether the last tool ends the stable prefix.
    marked: bool,
}

impl Serialize for Tools<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            name: &'a str,
            description: &'a str,
            input_schema: &'a Value,
            #[serde(skip_serializing_if = "Option::is_none")]
            cache_control: Option<Ephemeral>,
        }
        let mut seq = serializer.serialize_seq(Some(self.tools.len()))?;
        for (index, tool) in self.tools.iter().enumerate() {
            let last = index + 1 == self.tools.len();
            seq.serialize_element(&Wire {
                name: tool.name,
                description: tool.description,
                input_schema: tool.input_schema,
                cache_control: (self.marked && last).then_some(Ephemeral),
            })?;
        }
        seq.end()
    }
}

/// The transcript as alternating user and assistant messages.
struct Messages<'a>(&'a [Input<'a>]);

impl Serialize for Messages<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Message<'a> {
            role: &'static str,
            content: Blocks<'a>,
        }
        let mut seq = serializer.serialize_seq(None)?;
        let mut rest = self.0;
        while let Some(first) = rest.first() {
            let user = first.user();
            let length = rest.iter().take_while(|item| item.user() == user).count();
            let (group, after) = rest.split_at(length);
            rest = after;
            seq.serialize_element(&Message {
                role: if user { "user" } else { "assistant" },
                content: Blocks(group),
            })?;
        }
        seq.end()
    }
}

struct Blocks<'a>(&'a [Input<'a>]);

impl Serialize for Blocks<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum Wire<'a> {
            Text {
                text: &'a str,
            },
            Thinking {
                thinking: &'a str,
                signature: &'a str,
            },
            RedactedThinking {
                data: &'a str,
            },
            ToolUse {
                id: &'a str,
                name: &'a str,
                input: &'a Value,
            },
            ToolResult {
                tool_use_id: &'a str,
                content: &'a str,
                #[serde(skip_serializing_if = "std::ops::Not::not")]
                is_error: bool,
            },
        }
        let empty = Value::Object(Map::new());
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for item in self.0 {
            match *item {
                Input::User(text) | Input::Assistant(text) => {
                    seq.serialize_element(&Wire::Text { text })?
                }
                Input::Thinking(Thinking::Signed { text, signature }) => {
                    seq.serialize_element(&Wire::Thinking {
                        thinking: text,
                        signature,
                    })?
                }
                Input::Thinking(Thinking::Redacted { data }) => {
                    seq.serialize_element(&Wire::RedactedThinking { data })?
                }
                Input::Call {
                    call_id,
                    name,
                    arguments,
                } => {
                    // Parsed afresh for each request; the same text always
                    // encodes to the same bytes.
                    let parsed = serde_json::from_str::<Value>(arguments)
                        .ok()
                        .filter(Value::is_object);
                    seq.serialize_element(&Wire::ToolUse {
                        id: call_id,
                        name,
                        input: parsed.as_ref().unwrap_or(&empty),
                    })?
                }
                Input::Output {
                    call_id,
                    output,
                    error,
                } => seq.serialize_element(&Wire::ToolResult {
                    tool_use_id: call_id,
                    content: output,
                    is_error: error,
                })?,
            }
        }
        seq.end()
    }
}

/// Fails the write that would pass the request limit, so an oversized
/// transcript is refused without building the whole body.
struct Bounded(Vec<u8>);

impl io::Write for Bounded {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > REQUEST_LIMIT - self.0.len() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
