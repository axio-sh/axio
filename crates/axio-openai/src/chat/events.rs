//! The chunk reducer: one Chat Completions stream into Core items.

use std::ops::ControlFlow::{self, Break, Continue};

use axio_core::{Item as Core, ItemId};
use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer};

use crate::fields::{ITEM_LIMIT, Object, Str, nullable, optional};
use crate::{Busy, Error, Reply, Stream, Usage, valid_id};

/// Streamed output of one reply, counting text, reasoning and call
/// arguments together.
const OUTPUT_LIMIT: usize = 256 * 1024;

#[derive(Deserialize)]
struct Chunk<'a> {
    #[serde(borrow, default, deserialize_with = "choices")]
    choices: Vec<Choice<'a>>,
    #[serde(default, deserialize_with = "optional")]
    usage: Option<Tokens>,
    #[serde(default)]
    error: Option<IgnoredAny>,
}

#[derive(Deserialize)]
struct Choice<'a> {
    index: usize,
    #[serde(borrow, default, deserialize_with = "optional")]
    delta: Option<Delta<'a>>,
    #[serde(borrow, default)]
    finish_reason: Option<Str<'a>>,
}

#[derive(Deserialize)]
struct Delta<'a> {
    #[serde(borrow, default)]
    role: Option<Str<'a>>,
    #[serde(borrow, default)]
    content: Option<Str<'a>>,
    /// The reasoning text that many local servers stream before the answer.
    #[serde(borrow, default)]
    reasoning_content: Option<Str<'a>>,
    #[serde(borrow, default)]
    refusal: Option<Str<'a>>,
    #[serde(borrow, default, deserialize_with = "calls")]
    tool_calls: Vec<CallDelta<'a>>,
}

#[derive(Deserialize)]
struct CallDelta<'a> {
    index: usize,
    #[serde(borrow, default)]
    id: Option<Str<'a>>,
    #[serde(rename = "type", borrow, default)]
    kind: Option<Str<'a>>,
    #[serde(borrow, default, deserialize_with = "optional")]
    function: Option<FunctionDelta<'a>>,
}

#[derive(Deserialize)]
struct FunctionDelta<'a> {
    #[serde(borrow, default)]
    name: Option<Str<'a>>,
    #[serde(borrow, default)]
    arguments: Option<Str<'a>>,
}

#[derive(Deserialize)]
struct Tokens {
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
    total_tokens: Option<u64>,
    #[serde(default, deserialize_with = "optional")]
    prompt_tokens_details: Option<PromptDetails>,
    #[serde(default, deserialize_with = "optional")]
    completion_tokens_details: Option<CompletionDetails>,
}

#[derive(Deserialize)]
struct PromptDetails {
    cached_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct CompletionDetails {
    reasoning_tokens: Option<u64>,
}

impl Tokens {
    /// Usage, or `None` when the server did not report both input and
    /// output. A missing total is their sum.
    fn usage(self) -> Result<Option<Usage>, Error> {
        let (Some(input), Some(output)) = (self.prompt_tokens, self.completion_tokens) else {
            return Ok(None);
        };
        let sum = input.checked_add(output).ok_or(Error::Protocol)?;
        let usage = Usage {
            input,
            output,
            total: self.total_tokens.unwrap_or(sum),
            cached: self.prompt_tokens_details.and_then(|d| d.cached_tokens),
            cache_write: None,
            reasoning: self
                .completion_tokens_details
                .and_then(|d| d.reasoning_tokens),
        };
        if usage.cached.is_some_and(|n| n > input) || usage.reasoning.is_some_and(|n| n > output) {
            return Err(Error::Protocol);
        }
        Ok(Some(usage))
    }
}

// A reply has one choice. Two leave room to reject the second after it is
// read.
fn choices<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    nullable::<2, _, _>(deserializer)
}

fn calls<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    nullable::<ITEM_LIMIT, _, _>(deserializer)
}

fn get<'b>(field: &'b Option<Str<'_>>) -> Option<&'b str> {
    field.as_ref().map(|value| value.0.as_ref())
}

/// A tool call, by its index in the reply.
struct Call {
    core: ItemId,
    id: String,
    name: String,
    /// Whether any argument text arrived.
    arguments: bool,
}

#[derive(Default)]
pub(super) struct State {
    reasoning: Option<ItemId>,
    message: Option<ItemId>,
    calls: Vec<Call>,
    output: usize,
    finished: bool,
    usage: Option<Usage>,
}

impl State {
    /// Accepts one event's data. Chunks carry no event names; the stream
    /// ends with `[DONE]`, which must follow the finish.
    pub(super) fn accept(
        &mut self,
        data: &str,
        stream: &mut Stream<'_>,
    ) -> Result<ControlFlow<Reply>, Error> {
        if data.is_empty() {
            return Ok(Continue(()));
        }
        if data == "[DONE]" {
            if !self.finished {
                return Err(Error::EarlyEof);
            }
            return Ok(Break(Reply {
                usage: self.usage,
                reasoning: Vec::new(),
            }));
        }
        let Object(chunk) =
            serde_json::from_str::<Object<Chunk<'_>>>(data).map_err(|_| Error::Protocol)?;
        if chunk.error.is_some() {
            return Err(self.fault(data));
        }
        if let Some(usage) = chunk.usage.map(Tokens::usage).transpose()?.flatten() {
            self.usage = Some(usage);
        }
        let choice = match &chunk.choices[..] {
            [] => return Ok(Continue(())),
            [choice] if choice.index == 0 => choice,
            _ => return Err(Error::Protocol),
        };
        if self.finished {
            // Some servers repeat an empty choice after the finish.
            let empty = choice.delta.as_ref().is_none_or(Delta::is_empty);
            return if empty && choice.finish_reason.is_none() {
                Ok(Continue(()))
            } else {
                Err(Error::Protocol)
            };
        }
        if let Some(delta) = &choice.delta {
            self.delta(delta, stream)?;
        }
        if let Some(reason) = get(&choice.finish_reason) {
            self.finish(reason, stream)?;
        }
        Ok(Continue(()))
    }

    /// An error chunk. A rate limit or an overload before any delta left
    /// nothing in Core, so the request can be sent again, and an overflow
    /// of the context then can be sent once compacted. An overload later,
    /// or a server error at any point, broke the reply off. Anything else
    /// is a failure. The error's string code is read, or else its type, and
    /// a numeric code as the status some servers give; never its message.
    fn fault(&self, data: &str) -> Error {
        #[derive(Deserialize)]
        struct Reported {
            error: Option<Fault>,
        }
        #[derive(Deserialize)]
        struct Fault {
            #[serde(default)]
            code: Option<serde_json::Value>,
            #[serde(rename = "type", default)]
            kind: Option<serde_json::Value>,
        }
        let fault = serde_json::from_str::<Reported>(data)
            .ok()
            .and_then(|reported| reported.error);
        let (code, kind) = fault.map_or((None, None), |fault| (fault.code, fault.kind));
        let status = code.as_ref().and_then(serde_json::Value::as_u64);
        let name = code
            .as_ref()
            .and_then(serde_json::Value::as_str)
            .or(kind.as_ref().and_then(serde_json::Value::as_str));
        let begun = self.reasoning.is_some() || self.message.is_some() || !self.calls.is_empty();
        if !begun
            && matches!(
                name,
                Some("context_length_exceeded" | "exceed_context_size_error")
            )
        {
            return Error::ContextLength;
        }
        let busy = match (status, name) {
            (Some(429), _) | (_, Some("rate_limit_exceeded" | "rate_limit_error")) => {
                Busy::RateLimit
            }
            (Some(503 | 529), _) | (_, Some("overloaded_error")) => Busy::Overloaded,
            (Some(500 | 502 | 504), _) | (_, Some("server_error" | "api_error")) => Busy::Server,
            _ => return Error::Failed,
        };
        match (begun, busy) {
            (false, Busy::RateLimit | Busy::Overloaded) => Error::Busy(busy),
            (true, Busy::RateLimit) => Error::Failed,
            _ => Error::Broken(busy),
        }
    }

    fn delta(&mut self, delta: &Delta<'_>, stream: &mut Stream<'_>) -> Result<(), Error> {
        if get(&delta.role).is_some_and(|role| role != "assistant") {
            return Err(Error::Protocol);
        }
        if get(&delta.refusal).is_some_and(|text| !text.is_empty()) {
            return Err(Error::Refusal);
        }
        if let Some(text) = get(&delta.reasoning_content).filter(|text| !text.is_empty()) {
            admit(&mut self.output, text)?;
            let core = open(&mut self.reasoning, Core::reasoning(), stream)?;
            stream.delta(core, text).map_err(Error::Stopped)?;
        }
        if let Some(text) = get(&delta.content).filter(|text| !text.is_empty()) {
            admit(&mut self.output, text)?;
            let core = open(&mut self.message, Core::message(), stream)?;
            stream.delta(core, text).map_err(Error::Stopped)?;
        }
        for piece in &delta.tool_calls {
            self.call(piece, stream)?;
        }
        Ok(())
    }

    /// One piece of a call. The first piece at the next index starts it
    /// with its id and name; later pieces add arguments and may repeat the
    /// id and name, or send them empty.
    fn call(&mut self, piece: &CallDelta<'_>, stream: &mut Stream<'_>) -> Result<(), Error> {
        if get(&piece.kind).is_some_and(|kind| kind != "function") {
            return Err(Error::Protocol);
        }
        let function = piece.function.as_ref();
        let id = get(&piece.id).filter(|id| !id.is_empty());
        let name = function
            .and_then(|f| get(&f.name))
            .filter(|name| !name.is_empty());
        let arguments = function
            .and_then(|f| get(&f.arguments))
            .filter(|text| !text.is_empty());
        let index = piece.index;
        if index == self.calls.len() {
            if self.calls.len() == ITEM_LIMIT {
                return Err(Error::Limit);
            }
            let (Some(id), Some(name)) = (id, name) else {
                return Err(Error::Protocol);
            };
            if !valid_id(id) || !valid_id(name) {
                return Err(Error::Protocol);
            }
            let core = stream
                .start(Core::tool_call(id, name))
                .map_err(Error::Stopped)?;
            self.calls.push(Call {
                core,
                id: id.into(),
                name: name.into(),
                arguments: false,
            });
        }
        let call = self.calls.get_mut(index).ok_or(Error::Protocol)?;
        if id.is_some_and(|id| id != call.id) || name.is_some_and(|name| name != call.name) {
            return Err(Error::Protocol);
        }
        if let Some(text) = arguments {
            admit(&mut self.output, text)?;
            call.arguments = true;
            stream.delta(call.core, text).map_err(Error::Stopped)?;
        }
        Ok(())
    }

    /// Ends the reply's content. Its items complete in the order they
    /// started; a call that sent no arguments gets an empty object.
    fn finish(&mut self, reason: &str, stream: &mut Stream<'_>) -> Result<(), Error> {
        match reason {
            // Some servers finish a reply with calls as `stop`.
            "stop" => {}
            "tool_calls" if !self.calls.is_empty() => {}
            "length" => return Err(Error::Incomplete),
            "content_filter" => return Err(Error::Refusal),
            _ => return Err(Error::Protocol),
        }
        for call in &self.calls {
            if !call.arguments {
                stream.delta(call.core, "{}").map_err(Error::Stopped)?;
            }
        }
        let mut open: Vec<ItemId> = self
            .reasoning
            .iter()
            .chain(&self.message)
            .copied()
            .collect();
        open.extend(self.calls.iter().map(|call| call.core));
        open.sort();
        for core in open {
            stream.complete(core).map_err(Error::Stopped)?;
        }
        self.finished = true;
        Ok(())
    }
}

impl Delta<'_> {
    fn is_empty(&self) -> bool {
        let blank = |field: &Option<Str<'_>>| get(field).is_none_or(str::is_empty);
        blank(&self.content)
            && blank(&self.reasoning_content)
            && blank(&self.refusal)
            && self.tool_calls.is_empty()
    }
}

/// The open item in `slot`, starting `item` there if there is none.
fn open(slot: &mut Option<ItemId>, item: Core, stream: &mut Stream<'_>) -> Result<ItemId, Error> {
    match slot {
        Some(core) => Ok(*core),
        None => {
            let core = stream.start(item).map_err(Error::Stopped)?;
            Ok(*slot.insert(core))
        }
    }
}

fn admit(output: &mut usize, delta: &str) -> Result<(), Error> {
    if delta.len() > OUTPUT_LIMIT - *output {
        return Err(Error::Limit);
    }
    *output += delta.len();
    Ok(())
}
