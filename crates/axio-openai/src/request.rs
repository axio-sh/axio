//! Request encoding for a whole transcript and its tool declarations.

use std::io;

use serde::Serialize;
use serde::ser::{SerializeSeq, Serializer};
use serde_json::Value;

use super::{Error, Reasoning, TOOL_NAMESPACE, valid_id};

/// The largest encoded request body.
pub const REQUEST_LIMIT: usize = 16 * 1024 * 1024;

/// Request settings that stay the same for every step of a turn. Model
/// approval belongs to the caller.
#[derive(Clone, Copy, Debug)]
pub struct Options<'a> {
    pub model: &'a str,
    /// Sent as `prompt_cache_key`, so requests that share a prefix can
    /// share the provider's cache.
    pub cache_key: Option<&'a str>,
    /// At least 16, the smallest limit the API accepts.
    pub max_output_tokens: u32,
    /// Ask for reasoning summaries and the encrypted reasoning needed to
    /// replay reasoning without server-side storage. Only for models that
    /// reason.
    pub reasoning: bool,
    /// Sent as `reasoning.effort`, such as `none`, `low` or `max`. One
    /// lowercase word, and only one the model accepts.
    pub effort: Option<&'a str>,
    /// Standing instructions, sent before the tools and input so every
    /// request of a session shares them as a prefix. Not blank.
    pub instructions: Option<&'a str>,
}

/// A tool the model may call. The parameters are a JSON Schema object.
#[derive(Clone, Copy, Debug)]
pub struct Function<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub parameters: &'a Value,
}

/// One item of the transcript, in order.
#[derive(Clone, Copy, Debug)]
pub enum Input<'a> {
    User(&'a str),
    Assistant(&'a str),
    /// Reasoning from an earlier reply of the same model, replayed with
    /// its encrypted content.
    Reasoning(&'a Reasoning),
    /// The text of an earlier reply's reasoning, which a Chat Completions
    /// request can send back on the assistant message that follows it.
    /// The Responses encoder refuses it.
    Thought(&'a str),
    Call {
        call_id: &'a str,
        name: &'a str,
        arguments: &'a str,
    },
    Output {
        call_id: &'a str,
        output: &'a str,
    },
}

/// Encodes a streaming request with storage off. Fields that stay the same
/// across a turn come first and the input last, so each request of a turn
/// begins with the bytes of the one before, up to its last input item.
pub fn encode(
    options: &Options<'_>,
    tools: &[Function<'_>],
    input: &[Input<'_>],
) -> Result<Vec<u8>, Error> {
    encode_body(options, tools, input, false)
}

/// A ChatGPT plan request leaves output limits to the server and declares
/// local tools under one namespace. API key requests keep the flat format.
pub fn encode_chatgpt(
    options: &Options<'_>,
    tools: &[Function<'_>],
    input: &[Input<'_>],
) -> Result<Vec<u8>, Error> {
    encode_body(options, tools, input, true)
}

fn encode_body(
    options: &Options<'_>,
    tools: &[Function<'_>],
    input: &[Input<'_>],
    plan: bool,
) -> Result<Vec<u8>, Error> {
    check(options, tools, input)?;

    #[derive(Serialize)]
    struct Namespace<'a> {
        #[serde(rename = "type")]
        kind: &'static str,
        name: &'static str,
        description: &'static str,
        tools: &'a [Function<'a>],
    }

    #[derive(Serialize)]
    #[serde(untagged)]
    enum Tools<'a> {
        Flat(&'a [Function<'a>]),
        Grouped([Namespace<'a>; 1]),
    }

    #[derive(Serialize)]
    struct Body<'a> {
        model: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        prompt_cache_key: Option<&'a str>,
        store: bool,
        stream: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        max_output_tokens: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reasoning: Option<Reasoning<'a>>,
        #[serde(skip_serializing_if = "<[_]>::is_empty")]
        include: &'a [&'a str],
        #[serde(skip_serializing_if = "Option::is_none")]
        instructions: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        tools: Option<Tools<'a>>,
        input: Transcript<'a>,
    }

    #[derive(Serialize)]
    struct Reasoning<'a> {
        #[serde(skip_serializing_if = "Option::is_none")]
        effort: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        summary: Option<&'static str>,
    }

    let body = Body {
        model: options.model,
        prompt_cache_key: options.cache_key,
        store: false,
        stream: true,
        max_output_tokens: (!plan).then_some(options.max_output_tokens),
        reasoning: (options.reasoning || options.effort.is_some()).then_some(Reasoning {
            effort: options.effort,
            summary: options.reasoning.then_some("auto"),
        }),
        include: if options.reasoning {
            &["reasoning.encrypted_content"]
        } else {
            &[]
        },
        instructions: options.instructions,
        tools: if tools.is_empty() {
            None
        } else if plan {
            Some(Tools::Grouped([Namespace {
                kind: "namespace",
                name: TOOL_NAMESPACE,
                description: "Axio workspace tools",
                tools,
            }]))
        } else {
            Some(Tools::Flat(tools))
        },
        input: Transcript(input, plan),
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
        && options.cache_key.is_none_or(valid_id)
        && options.max_output_tokens >= 16
        && options.effort.is_none_or(word)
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
            Input::Assistant(_) => true,
            Input::Reasoning(reasoning) => valid_id(&reasoning.id) && reasoning.encrypted.is_some(),
            Input::Thought(_) => false,
            Input::Call { call_id, name, .. } => valid_id(call_id) && valid_id(name),
            Input::Output { call_id, .. } => valid_id(call_id),
        };
        if !fine {
            return Err(Error::Input);
        }
    }
    Ok(())
}

/// The API's rule for function names.
pub(super) fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

impl Serialize for Function<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            #[serde(rename = "type")]
            kind: &'static str,
            name: &'a str,
            description: &'a str,
            parameters: &'a Value,
            // Axio validates arguments itself, and its schemas leave
            // optional properties out of `required`, which strict mode
            // does not allow.
            strict: bool,
        }
        Wire {
            kind: "function",
            name: self.name,
            description: self.description,
            parameters: self.parameters,
            strict: false,
        }
        .serialize(serializer)
    }
}

struct Transcript<'a>(&'a [Input<'a>], bool);

impl Serialize for Transcript<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for item in self.0 {
            seq.serialize_element(&WireInput(*item, self.1))?;
        }
        seq.end()
    }
}

struct WireInput<'a>(Input<'a>, bool);

impl Serialize for Input<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        WireInput(*self, false).serialize(serializer)
    }
}

impl Serialize for WireInput<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum Wire<'a> {
            Message {
                role: &'static str,
                content: &'a str,
            },
            Reasoning {
                id: &'a str,
                encrypted_content: Option<&'a str>,
                summary: Parts<'a>,
            },
            FunctionCall {
                #[serde(skip_serializing_if = "Option::is_none")]
                namespace: Option<&'static str>,
                call_id: &'a str,
                name: &'a str,
                arguments: &'a str,
            },
            FunctionCallOutput {
                call_id: &'a str,
                output: &'a str,
            },
        }
        match self.0 {
            Input::User(content) => Wire::Message {
                role: "user",
                content,
            },
            Input::Assistant(content) => Wire::Message {
                role: "assistant",
                content,
            },
            Input::Reasoning(reasoning) => Wire::Reasoning {
                id: &reasoning.id,
                encrypted_content: reasoning.encrypted.as_deref(),
                summary: Parts(&reasoning.summary),
            },
            Input::Call {
                call_id,
                name,
                arguments,
            } => Wire::FunctionCall {
                namespace: self.1.then_some(TOOL_NAMESPACE),
                call_id,
                name,
                arguments,
            },
            Input::Output { call_id, output } => Wire::FunctionCallOutput { call_id, output },
            // Refused before encoding.
            Input::Thought(_) => {
                return Err(<S::Error as serde::ser::Error>::custom("reasoning text"));
            }
        }
        .serialize(serializer)
    }
}

struct Parts<'a>(&'a [String]);

impl Serialize for Parts<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Part<'a> {
            #[serde(rename = "type")]
            kind: &'static str,
            text: &'a str,
        }
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for text in self.0 {
            seq.serialize_element(&Part {
                kind: "summary_text",
                text,
            })?;
        }
        seq.end()
    }
}

/// Fails the write that would pass the request limit, so an oversized
/// transcript is refused without building the whole body.
pub(super) struct Bounded(pub(super) Vec<u8>);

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

/// Whether `text` is one lowercase word, as reasoning efforts are.
pub(crate) fn word(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_lowercase())
}
