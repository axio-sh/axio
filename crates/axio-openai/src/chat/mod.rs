//! Encoding and decoding of Chat Completions streams, without I/O.
//!
//! Many hosted gateways and local model servers speak this format. [`encode`]
//! builds a streaming request from the same transcript and tool
//! declarations the Responses encoder takes. [`Decoder`] reads the stream
//! chunk by chunk into a Core turn, starting an item for reasoning text,
//! the assistant message and each tool call, and returns the reply's usage.
//! A provider that wants reasoning back gets it in `reasoning_content`, a
//! field the API itself does not define.

use serde::Serialize;
use serde::ser::{SerializeSeq, Serializer};
use serde_json::Value;

use crate::request::{Bounded, valid_name};
use crate::{BODY_LIMIT, Error, Function, Input, Reply, Stream, Usage, feed, sse, valid_id};

mod events;

/// Request settings that stay the same for every step of a turn. Model
/// approval belongs to the caller.
#[derive(Clone, Copy, Debug)]
pub struct Options<'a> {
    pub model: &'a str,
    /// Sent as `max_tokens` when set. Otherwise the server's own limit
    /// applies, which suits servers whose context is smaller than any
    /// default Axio could pick.
    pub max_tokens: Option<u32>,
    /// Sent as `reasoning_effort`, such as `none`, `low` or `high`, for an
    /// endpoint that accepts it. One lowercase word.
    pub reasoning_effort: Option<&'a str>,
    /// Standing instructions, sent as the first message so every request
    /// of a session shares them as a prefix. Not blank.
    pub instructions: Option<&'a str>,
    /// Sends the reasoning text of each earlier reply back, in the
    /// `reasoning_content` of its assistant message, for a provider that
    /// documents that it wants it. Only a request that declares tools
    /// carries it, since such a provider ignores it otherwise. Without
    /// this, reasoning in the input is left out, as an endpoint may
    /// refuse the field.
    pub reasoning_content: bool,
}

/// Encodes a streaming request that asks for usage. Fields that stay the
/// same across a turn come first and the messages last. Consecutive
/// reasoning, assistant text and calls form one assistant message, each
/// output one tool message, so each request of a turn begins with the bytes
/// of the one before, up to its last message. Reasoning goes back only as
/// [`Options::reasoning_content`] allows, and reasoning without text or
/// calls after it, from a reply cut short, never does.
pub fn encode(
    options: &Options<'_>,
    tools: &[Function<'_>],
    input: &[Input<'_>],
) -> Result<Vec<u8>, Error> {
    check(options, tools, input)?;

    #[derive(Serialize)]
    struct Body<'a> {
        model: &'a str,
        stream: bool,
        stream_options: StreamOptions,
        #[serde(skip_serializing_if = "Option::is_none")]
        max_tokens: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reasoning_effort: Option<&'a str>,
        #[serde(skip_serializing_if = "Tools::is_empty")]
        tools: Tools<'a>,
        messages: Messages<'a>,
    }

    #[derive(Serialize)]
    struct StreamOptions {
        include_usage: bool,
    }

    let body = Body {
        model: options.model,
        stream: true,
        stream_options: StreamOptions {
            include_usage: true,
        },
        max_tokens: options.max_tokens,
        reasoning_effort: options.reasoning_effort,
        tools: Tools(tools),
        messages: Messages {
            instructions: options.instructions,
            input,
            reasoning: options.reasoning_content && !tools.is_empty(),
        },
    };
    let mut writer = Bounded(Vec::new());
    match serde_json::to_writer(&mut writer, &body) {
        Ok(()) => Ok(writer.0),
        Err(error) if error.is_io() => Err(Error::Limit),
        Err(_) => Err(Error::Input),
    }
}

fn check(options: &Options<'_>, tools: &[Function<'_>], input: &[Input<'_>]) -> Result<(), Error> {
    let model = options.model;
    if model.len() > 256 {
        return Err(Error::Limit);
    }
    let fine = !model.is_empty()
        && model.bytes().all(|b| b.is_ascii_graphic())
        && options.max_tokens.is_none_or(|tokens| tokens > 0)
        && options.reasoning_effort.is_none_or(crate::request::word)
        && options
            .instructions
            .is_none_or(|text| !text.trim().is_empty())
        && !input.is_empty();
    if !fine {
        return Err(Error::Input);
    }
    for (index, tool) in tools.iter().enumerate() {
        if !valid_name(tool.name)
            || !tool.parameters.is_object()
            || tools[..index].iter().any(|t| t.name == tool.name)
        {
            return Err(Error::Input);
        }
    }
    for item in input {
        let fine = match *item {
            Input::User(text) => !text.trim().is_empty(),
            Input::Assistant(_) | Input::Thought(_) => true,
            Input::Reasoning(_) => false,
            Input::Call { call_id, name, .. } => valid_id(call_id) && valid_id(name),
            Input::Output { call_id, .. } => valid_id(call_id),
        };
        if !fine {
            return Err(Error::Input);
        }
    }
    Ok(())
}

struct Tools<'a>(&'a [Function<'a>]);

impl Tools<'_> {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Serialize for Tools<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Tool<'a> {
            #[serde(rename = "type")]
            kind: &'static str,
            function: Declared<'a>,
        }
        #[derive(Serialize)]
        struct Declared<'a> {
            name: &'a str,
            description: &'a str,
            parameters: &'a Value,
        }
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for tool in self.0 {
            seq.serialize_element(&Tool {
                kind: "function",
                function: Declared {
                    name: tool.name,
                    description: tool.description,
                    parameters: tool.parameters,
                },
            })?;
        }
        seq.end()
    }
}

struct Messages<'a> {
    instructions: Option<&'a str>,
    input: &'a [Input<'a>],
    /// Whether assistant messages carry their reasoning.
    reasoning: bool,
}

#[derive(Serialize)]
#[serde(tag = "role", rename_all = "lowercase")]
enum Message<'a> {
    System {
        content: &'a str,
    },
    User {
        content: &'a str,
    },
    Assistant {
        content: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reasoning_content: Option<&'a str>,
        #[serde(skip_serializing_if = "Calls::is_empty")]
        tool_calls: Calls<'a>,
    },
    Tool {
        tool_call_id: &'a str,
        content: &'a str,
    },
}

impl Serialize for Messages<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(None)?;
        if let Some(content) = self.instructions {
            seq.serialize_element(&Message::System { content })?;
        }
        let mut rest = self.input;
        while let Some(first) = rest.first() {
            let taken = match *first {
                Input::User(content) => {
                    seq.serialize_element(&Message::User { content })?;
                    1
                }
                Input::Output { call_id, output } => {
                    seq.serialize_element(&Message::Tool {
                        tool_call_id: call_id,
                        content: output,
                    })?;
                    1
                }
                Input::Assistant(_) | Input::Call { .. } | Input::Thought(_) => {
                    let (taken, thought, content) = assistant(rest);
                    let tool_calls = Calls(&rest[..taken]);
                    if content.is_some() || !tool_calls.is_empty() {
                        seq.serialize_element(&Message::Assistant {
                            content,
                            reasoning_content: thought.filter(|_| self.reasoning),
                            tool_calls,
                        })?;
                    }
                    taken
                }
                // Refused before encoding.
                Input::Reasoning(_) => 1,
            };
            rest = &rest[taken..];
        }
        seq.end()
    }
}

/// How many items from the start of `input` form one assistant message,
/// its reasoning and its text: at most one reasoning, at most one text and
/// any number of calls.
fn assistant<'a>(input: &[Input<'a>]) -> (usize, Option<&'a str>, Option<&'a str>) {
    let (mut thought, mut content) = (None, None);
    let mut taken = 0;
    for item in input {
        match *item {
            Input::Call { .. } => {}
            Input::Thought(text) if thought.is_none() => thought = Some(text),
            Input::Assistant(text) if content.is_none() => content = Some(text),
            _ => break,
        }
        taken += 1;
    }
    (taken, thought, content)
}

/// The calls among one assistant message's items.
struct Calls<'a>(&'a [Input<'a>]);

impl Calls<'_> {
    fn is_empty(&self) -> bool {
        !self.0.iter().any(|item| matches!(item, Input::Call { .. }))
    }
}

impl Serialize for Calls<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Call<'a> {
            id: &'a str,
            #[serde(rename = "type")]
            kind: &'static str,
            function: Called<'a>,
        }
        #[derive(Serialize)]
        struct Called<'a> {
            name: &'a str,
            arguments: &'a str,
        }
        let mut seq = serializer.serialize_seq(None)?;
        for item in self.0 {
            if let Input::Call {
                call_id,
                name,
                arguments,
            } = *item
            {
                seq.serialize_element(&Call {
                    id: call_id,
                    kind: "function",
                    function: Called {
                        name,
                        arguments: object_or_empty(arguments),
                    },
                })?;
            }
        }
        seq.end()
    }
}

/// Arguments that never parsed as a JSON object belong to a call that
/// never ran, and whose result says why. Servers that render the
/// conversation through a template parse each call's arguments, so such a
/// call is sent with an empty object instead.
fn object_or_empty(arguments: &str) -> &str {
    let object = arguments.trim_start().starts_with('{')
        && serde_json::from_str::<serde::de::IgnoredAny>(arguments).is_ok();
    if object { arguments } else { "{}" }
}

/// Reads one Chat Completions stream into a turn. Feed it the body's
/// chunks as they arrive, and stop reading once it returns the reply.
pub struct Decoder {
    frame: sse::Frame,
    state: events::State,
    remaining: usize,
}

impl Default for Decoder {
    fn default() -> Self {
        Self {
            frame: sse::Frame::default(),
            state: events::State::default(),
            remaining: BODY_LIMIT,
        }
    }
}

impl Decoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Decodes one chunk, returning the reply at the stream's `[DONE]`
    /// after its finish. It checks for a stop during long chunks and before
    /// each event. Items still open after an error are Core's to complete.
    /// Discard usage if Core rejects the turn.
    pub fn push(&mut self, chunk: &[u8], stream: &mut Stream<'_>) -> Result<Option<Reply>, Error> {
        let state = &mut self.state;
        feed(
            &mut self.frame,
            &mut self.remaining,
            chunk,
            stream,
            |_, data, stream| state.accept(data, stream),
        )
    }
}

/// Replay available chunks synchronously, returning at the reply's end.
/// The iterator must not block. Discard usage if Core rejects the turn.
pub fn decode<'a>(
    chunks: impl IntoIterator<Item = &'a [u8]>,
    stream: &mut Stream<'_>,
) -> Result<Option<Usage>, Error> {
    let mut decoder = Decoder::new();
    let mut chunks = chunks.into_iter();
    loop {
        stream.check().map_err(Error::Stopped)?;
        let chunk = chunks.next().ok_or(Error::EarlyEof)?;
        if let Some(reply) = decoder.push(chunk, stream)? {
            return Ok(reply.usage);
        }
    }
}

#[cfg(test)]
mod tests;
