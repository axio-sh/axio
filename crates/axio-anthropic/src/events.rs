//! The event reducer: one Messages stream into Core items.

use std::borrow::Cow;
use std::ops::ControlFlow::{self, Break, Continue};

use axio_core::{Item as Core, ItemId};
use serde::Deserialize;

use super::fields::{Empty, Object, Str, get, optional};
use super::{Busy, Error, Reply, Stream, Thinking, Usage, valid_id, valid_name};

/// Streamed output of one reply, counting text, call input, thinking,
/// signatures and redacted thinking together.
const OUTPUT_LIMIT: usize = 256 * 1024;

/// The most content blocks in one reply.
const BLOCK_LIMIT: usize = 64;

#[derive(Deserialize)]
struct Event<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(borrow, default, deserialize_with = "optional")]
    message: Option<Message<'a>>,
    index: Option<usize>,
    #[serde(borrow, default, deserialize_with = "optional")]
    content_block: Option<Block<'a>>,
    #[serde(borrow, default, deserialize_with = "optional")]
    delta: Option<Delta<'a>>,
    #[serde(default, deserialize_with = "optional")]
    usage: Option<Tokens>,
}

#[derive(Deserialize)]
struct Message<'a> {
    #[serde(borrow)]
    id: Cow<'a, str>,
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(borrow)]
    role: Cow<'a, str>,
    #[allow(dead_code)]
    content: Empty,
    #[serde(borrow, default)]
    stop_reason: Option<Str<'a>>,
    #[serde(default, deserialize_with = "optional")]
    usage: Option<Tokens>,
}

#[derive(Deserialize)]
struct Block<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(borrow, default)]
    text: Option<Str<'a>>,
    #[serde(borrow, default)]
    thinking: Option<Str<'a>>,
    #[serde(borrow, default)]
    signature: Option<Str<'a>>,
    #[serde(borrow, default)]
    data: Option<Str<'a>>,
    #[serde(borrow, default)]
    id: Option<Str<'a>>,
    #[serde(borrow, default)]
    name: Option<Str<'a>>,
    input: Option<Empty>,
}

/// A content block's delta, or the message's stop reason.
#[derive(Deserialize)]
struct Delta<'a> {
    #[serde(rename = "type", borrow, default)]
    kind: Option<Str<'a>>,
    #[serde(borrow, default)]
    text: Option<Str<'a>>,
    #[serde(borrow, default)]
    partial_json: Option<Str<'a>>,
    #[serde(borrow, default)]
    thinking: Option<Str<'a>>,
    #[serde(borrow, default)]
    signature: Option<Str<'a>>,
    #[serde(borrow, default)]
    stop_reason: Option<Str<'a>>,
}

/// Counts as the API reports them. `message_start` carries the input and
/// a first output count; `message_delta` carries the final output and may
/// repeat the others.
#[derive(Clone, Copy, Default, Deserialize)]
struct Tokens {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
}

impl Tokens {
    fn update(&mut self, later: Tokens) {
        self.input_tokens = later.input_tokens.or(self.input_tokens);
        self.output_tokens = later.output_tokens.or(self.output_tokens);
        self.cache_creation_input_tokens = later
            .cache_creation_input_tokens
            .or(self.cache_creation_input_tokens);
        self.cache_read_input_tokens = later
            .cache_read_input_tokens
            .or(self.cache_read_input_tokens);
    }

    /// Usage with every input token counted in the input, or `None` when
    /// the reply did not report both input and output.
    fn usage(self) -> Result<Option<Usage>, Error> {
        let (Some(uncached), Some(output)) = (self.input_tokens, self.output_tokens) else {
            return Ok(None);
        };
        let written = self.cache_creation_input_tokens.unwrap_or(0);
        let read = self.cache_read_input_tokens.unwrap_or(0);
        let input = uncached
            .checked_add(written)
            .and_then(|n| n.checked_add(read))
            .ok_or(Error::Protocol)?;
        let total = input.checked_add(output).ok_or(Error::Protocol)?;
        Ok(Some(Usage {
            input,
            output,
            total,
            cached: self.cache_read_input_tokens,
            cache_write: self.cache_creation_input_tokens,
        }))
    }
}

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    Start,
    Streaming,
    /// `message_delta` gave a stop reason that completes the reply.
    Stopped,
}

enum Body {
    Text,
    Call { arguments: usize },
    Thinking { text: String, signature: String },
    Redacted { data: String },
}

/// The content block that is streaming. Blocks never overlap.
struct Open {
    index: usize,
    core: ItemId,
    body: Body,
}

#[derive(Default)]
pub(super) struct State {
    phase: Phase,
    blocks: usize,
    open: Option<Open>,
    calls: bool,
    output: usize,
    tokens: Tokens,
    thinking: Vec<Thinking>,
}

impl State {
    pub(super) fn accept(
        &mut self,
        name: &str,
        data: &str,
        stream: &mut Stream<'_>,
    ) -> Result<ControlFlow<Reply>, Error> {
        use Phase::*;

        let Object(event): Object<Event<'_>> =
            serde_json::from_str(data).map_err(|_| Error::Protocol)?;
        if !name.is_empty() && name != event.kind {
            return Err(Error::Protocol);
        }
        let open = self.open.is_some();
        match event.kind.as_ref() {
            "error" => return Err(self.fault(data)),
            "message_start" if self.phase == Start => {
                let message = event.message.ok_or(Error::Protocol)?;
                if !valid_id(&message.id)
                    || message.kind != "message"
                    || message.role != "assistant"
                    || message.stop_reason.is_some()
                {
                    return Err(Error::Protocol);
                }
                if let Some(tokens) = message.usage {
                    self.tokens = tokens;
                }
                self.phase = Streaming;
            }
            "content_block_start" if self.phase == Streaming && !open => {
                self.start(event, stream)?
            }
            "content_block_delta" => self.delta(event, stream)?,
            "content_block_stop" => {
                let open = match self.open.take() {
                    Some(open) if event.index == Some(open.index) => open,
                    _ => return Err(Error::Protocol),
                };
                match open.body {
                    // A call without input deltas takes no input.
                    Body::Call { arguments: 0 } => {
                        stream.delta(open.core, "{}").map_err(Error::Stopped)?
                    }
                    Body::Call { .. } | Body::Text => {}
                    Body::Thinking { text, signature } => {
                        if signature.is_empty() {
                            return Err(Error::Protocol);
                        }
                        self.thinking.push(Thinking::Signed { text, signature });
                    }
                    Body::Redacted { data } => self.thinking.push(Thinking::Redacted { data }),
                }
                stream.complete(open.core).map_err(Error::Stopped)?;
            }
            "message_delta" if self.phase == Streaming && !open => {
                let delta = event.delta.ok_or(Error::Protocol)?;
                match (get(&delta.stop_reason), self.calls) {
                    (Some("end_turn" | "stop_sequence"), false) | (Some("tool_use"), true) => {}
                    (Some("max_tokens" | "model_context_window_exceeded" | "pause_turn"), _) => {
                        return Err(Error::Incomplete);
                    }
                    (Some("refusal"), _) => return Err(Error::Refusal),
                    _ => return Err(Error::Protocol),
                }
                if let Some(tokens) = event.usage {
                    self.tokens.update(tokens);
                }
                self.phase = Stopped;
            }
            "message_stop" if self.phase == Stopped => {
                return Ok(Break(Reply {
                    usage: self.tokens.usage()?,
                    thinking: std::mem::take(&mut self.thinking),
                }));
            }
            "message_start" | "content_block_start" | "message_delta" | "message_stop" => {
                return Err(Error::Protocol);
            }
            // `ping` and event types added after this decoder was written,
            // which the API's versioning policy allows.
            _ => {}
        }
        Ok(Continue(()))
    }

    /// An error event. A rate limit or an overload before any block began
    /// left nothing in Core, so the request can be sent again. An overload
    /// or an internal error (`api_error`) later, which the API documents as
    /// transient, broke the reply off. Anything else is a failure. Only the
    /// error's type is read, never its message.
    fn fault(&self, data: &str) -> Error {
        #[derive(Deserialize)]
        struct Reported<'a> {
            #[serde(borrow)]
            error: Option<Fault<'a>>,
        }
        #[derive(Deserialize)]
        struct Fault<'a> {
            #[serde(rename = "type", borrow)]
            kind: Option<Str<'a>>,
        }
        let reported = serde_json::from_str::<Reported<'_>>(data).ok();
        let kind = reported.and_then(|reported| reported.error?.kind);
        match (self.blocks, kind.as_ref().map(|kind| kind.0.as_ref())) {
            (0, Some("overloaded_error")) => Error::Busy(Busy::Overloaded),
            (0, Some("rate_limit_error")) => Error::Busy(Busy::RateLimit),
            (_, Some("overloaded_error")) => Error::Broken(Busy::Overloaded),
            (_, Some("api_error")) => Error::Broken(Busy::Server),
            _ => Error::Failed,
        }
    }

    fn start(&mut self, event: Event<'_>, stream: &mut Stream<'_>) -> Result<(), Error> {
        let block = event.content_block.ok_or(Error::Protocol)?;
        if event.index != Some(self.blocks) {
            return Err(Error::Protocol);
        }
        if self.blocks == BLOCK_LIMIT {
            return Err(Error::Limit);
        }
        let empty = |field: &Option<Str<'_>>| get(field).is_none_or(str::is_empty);
        let (body, core) = match block.kind.as_ref() {
            "text" if get(&block.text) == Some("") => (Body::Text, Core::message()),
            "thinking" if get(&block.thinking) == Some("") && empty(&block.signature) => {
                let body = Body::Thinking {
                    text: String::new(),
                    signature: String::new(),
                };
                (body, Core::reasoning())
            }
            "redacted_thinking" => {
                let data = get(&block.data).ok_or(Error::Protocol)?;
                if data.is_empty() {
                    return Err(Error::Protocol);
                }
                admit(&mut self.output, data)?;
                let body = Body::Redacted { data: data.into() };
                (body, Core::reasoning())
            }
            "tool_use" if block.input.is_some() => {
                let (Some(id), Some(name)) = (get(&block.id), get(&block.name)) else {
                    return Err(Error::Protocol);
                };
                if !valid_id(id) || !valid_name(name) {
                    return Err(Error::Protocol);
                }
                self.calls = true;
                (Body::Call { arguments: 0 }, Core::tool_call(id, name))
            }
            _ => return Err(Error::Protocol),
        };
        let core = stream.start(core).map_err(Error::Stopped)?;
        self.blocks += 1;
        self.open = Some(Open {
            index: self.blocks - 1,
            core,
            body,
        });
        Ok(())
    }

    fn delta(&mut self, event: Event<'_>, stream: &mut Stream<'_>) -> Result<(), Error> {
        let delta = event.delta.ok_or(Error::Protocol)?;
        let open = match &mut self.open {
            Some(open) if event.index == Some(open.index) => open,
            _ => return Err(Error::Protocol),
        };
        let core = open.core;
        let output = &mut self.output;
        match (get(&delta.kind), &mut open.body) {
            (Some("text_delta"), Body::Text) => {
                show(output, stream, core, get(&delta.text))?;
            }
            (Some("input_json_delta"), Body::Call { arguments }) => {
                *arguments += show(output, stream, core, get(&delta.partial_json))?.len();
            }
            // Thinking after its signature would not be what was signed.
            (Some("thinking_delta"), Body::Thinking { text, signature })
                if signature.is_empty() =>
            {
                text.push_str(show(output, stream, core, get(&delta.thinking))?);
            }
            // The signature is kept for replay; Core never sees it.
            (Some("signature_delta"), Body::Thinking { signature, .. }) => {
                let piece = get(&delta.signature).ok_or(Error::Protocol)?;
                admit(output, piece)?;
                signature.push_str(piece);
            }
            _ => return Err(Error::Protocol),
        }
        Ok(())
    }
}

/// Admits a piece and sends it to Core. The API may send an empty piece,
/// such as the first piece of a call's input; Core gets only the others.
fn show<'p>(
    output: &mut usize,
    stream: &mut Stream<'_>,
    core: ItemId,
    piece: Option<&'p str>,
) -> Result<&'p str, Error> {
    let piece = piece.ok_or(Error::Protocol)?;
    admit(output, piece)?;
    if !piece.is_empty() {
        stream.delta(core, piece).map_err(Error::Stopped)?;
    }
    Ok(piece)
}

/// Counts a piece against the output limit before any of it is used.
fn admit(output: &mut usize, piece: &str) -> Result<(), Error> {
    if piece.len() > OUTPUT_LIMIT - *output {
        return Err(Error::Limit);
    }
    *output += piece.len();
    Ok(())
}
