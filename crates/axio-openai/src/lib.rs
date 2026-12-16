//! Encoding and decoding of the Responses API stream, without I/O, and of
//! Chat Completions streams in [`chat`].
//!
//! [`encode`] builds a request from a transcript and tool declarations.
//! [`Decoder`] reads a response stream chunk by chunk into a Core turn,
//! starting an item for each reasoning summary, assistant message and
//! function call, and returns what Core has no place for: usage and the
//! opaque reasoning needed to send reasoning back in the next request.

use std::ops::ControlFlow;

use axio_core::{Stop, Stream};

pub mod chat;
mod events;
mod fields;
mod request;
mod sse;

pub use request::{Function, Input, Options, REQUEST_LIMIT, encode, encode_chatgpt};

const TOOL_NAMESPACE: &str = "axio";

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The request cannot be encoded as given.
    Input,
    /// The request, the body, a frame or the output passed its limit.
    Limit,
    /// The stream broke the protocol: an unknown event, an event out of
    /// order or with the wrong identity, a malformed frame or snapshot.
    Protocol,
    /// A failed plan-stream check. The label is local, never wire data.
    PlanProtocol(&'static str),
    /// The model refused to answer.
    Refusal,
    /// The stream reported an error, or the response failed.
    Failed,
    /// The plan or this app has reached its usage limit.
    PlanLimit,
    /// The stream reported a rate limit or an overload before any item
    /// began, so nothing reached Core and the request can be sent again.
    Busy(Busy),
    /// The stream reported, before any item began, that the request is too
    /// long for the model, so nothing reached Core.
    ContextLength,
    /// The response ended before it was complete, for example at the
    /// output limit.
    Incomplete,
    /// The body ended before the terminal event.
    EarlyEof,
    /// The stream reported an overload or a server error, which the
    /// provider documents as transient, once the reply may have begun.
    /// What reached Core is incomplete; once it is discarded, the request
    /// can be sent again.
    Broken(Busy),
    /// The turn stopped.
    Stopped(Stop),
}

/// Why the provider could not take the request for now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    RateLimit,
    Overloaded,
    /// An error of the provider's own, such as an internal server error.
    Server,
}

impl From<Error> for Stop {
    fn from(error: Error) -> Self {
        match error {
            Error::Stopped(stop) => stop,
            _ => Stop::Provider,
        }
    }
}

/// Token counts of one reply. Cached and written tokens are subsets of
/// the input, and reasoning tokens of the output. A count the reply did
/// not report is `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub total: u64,
    /// Input tokens read from the cache.
    pub cached: Option<u64>,
    /// Input tokens written to the cache.
    pub cache_write: Option<u64>,
    pub reasoning: Option<u64>,
}

/// One reasoning item of a reply, kept opaque so it can be sent back.
/// Core receives its summary parts joined by blank lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reasoning {
    pub id: String,
    pub summary: Vec<String>,
    /// Present when the request asked for it. Reasoning without it cannot
    /// be replayed while storage is off.
    pub encrypted: Option<String>,
}

impl Reasoning {
    /// Whether `text` is this item's summary as Core received it.
    pub fn matches(&self, text: &str) -> bool {
        let mut rest = text;
        for (index, part) in self.summary.iter().enumerate() {
            if index > 0 {
                let Some(after) = rest.strip_prefix(SEPARATOR) else {
                    return false;
                };
                rest = after;
            }
            let Some(after) = rest.strip_prefix(part.as_str()) else {
                return false;
            };
            rest = after;
        }
        rest.is_empty()
    }
}

/// Between the summary parts of one reasoning item.
const SEPARATOR: &str = "\n\n";

/// What a completed reply reports besides its items.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Reply {
    pub usage: Option<Usage>,
    /// Each reasoning item, in the order its Core item started.
    pub reasoning: Vec<Reasoning>,
}

/// The most consumed body bytes of one response.
const BODY_LIMIT: usize = 4 * 1024 * 1024;

/// Reads one response stream into a turn. Feed it the body's chunks as
/// they arrive, and stop reading once it returns the reply.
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

    /// ChatGPT plan streams can include extra notifications and complete
    /// without repeating the output already checked at each output_item.done.
    pub fn chatgpt() -> Self {
        Self {
            state: events::State::chatgpt(),
            ..Self::default()
        }
    }

    /// Decodes one chunk, returning the reply at the terminal event. It
    /// checks for a stop during long chunks and before each event. Items
    /// still open after an error are Core's to complete. Discard usage if
    /// Core rejects the turn.
    pub fn push(&mut self, chunk: &[u8], stream: &mut Stream<'_>) -> Result<Option<Reply>, Error> {
        let state = &mut self.state;
        feed(
            &mut self.frame,
            &mut self.remaining,
            chunk,
            stream,
            |name, data, stream| state.accept(name, data, stream),
        )
    }
}

/// Frames one chunk of a body and hands each event to `accept`, within the
/// body limit, until `accept` returns the reply. It checks for a stop
/// during long chunks and before each event.
fn feed<R>(
    frame: &mut sse::Frame,
    remaining: &mut usize,
    chunk: &[u8],
    stream: &mut Stream<'_>,
    mut accept: impl FnMut(&str, &str, &mut Stream<'_>) -> Result<ControlFlow<R>, Error>,
) -> Result<Option<R>, Error> {
    // Even a large comment-only chunk must yield to a pending stop.
    for block in chunk.chunks(8192) {
        stream.check().map_err(Error::Stopped)?;
        for &byte in block {
            if *remaining == 0 {
                return Err(Error::Limit);
            }
            *remaining -= 1;
            if let Some((name, data)) = frame.push(byte)? {
                stream.check().map_err(Error::Stopped)?;
                if let ControlFlow::Break(reply) = accept(name, data, stream)? {
                    return Ok(Some(reply));
                }
            }
        }
    }
    Ok(None)
}

/// Encode a single bounded text request. Model approval belongs to the caller.
pub fn request(model: &str, prompt: &str) -> Result<Vec<u8>, Error> {
    #[derive(serde::Serialize)]
    struct Request<'a> {
        model: &'a str,
        input: &'a str,
        stream: bool,
        store: bool,
        max_output_tokens: u32,
    }

    if prompt.len() > 65_536 || model.len() > 256 {
        return Err(Error::Limit);
    }
    if prompt.trim().is_empty() || model.is_empty() || !model.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(Error::Input);
    }

    // Even six bytes per input byte (JSON control escapes) plus the fixed
    // envelope fits below 512 KiB. No unbounded field reaches the encoder.
    serde_json::to_vec(&Request {
        model,
        input: prompt,
        stream: true,
        store: false,
        max_output_tokens: 1024,
    })
    .map_err(|_| Error::Input)
}

/// Replay available chunks synchronously, returning at the terminal event.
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

/// Response, item and call identifiers: nonempty, at most 256 visible
/// ASCII bytes.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && id.bytes().all(|byte| byte.is_ascii_graphic())
}

#[cfg(test)]
mod tests;
