//! The Anthropic Messages provider for [`axio_core::Turn::run_steps`].
//!
//! [`Messages::step`] encodes the turn's transcript and tool declarations,
//! sends them with [`Runtime::fetch`] and decodes the streamed reply into
//! Core items as the body arrives, like the Responses provider. The key
//! travels only in the `x-api-key` header of this provider's own requests.

use axio_anthropic::{Decoder, Error as Wire, Input, Options, Thinking, Tool, encode};
use axio_core::{Item, Status, Stop, Stream};

use super::{Failure, Key, Outcome, USER_AGENT, checked_endpoint, open, settled};
use crate::{Request, Runtime};

pub use axio_anthropic::Usage;

/// The environment variable that holds the API key. Only this provider
/// reads it, and child processes never inherit it.
pub const KEY_VARIABLE: &str = "ANTHROPIC_API_KEY";

/// The official endpoint, used unless another is configured.
pub const ENDPOINT: &str = "https://api.anthropic.com/v1/messages";

/// The API version the codec speaks, sent with every request.
pub const VERSION: &str = "2023-06-01";

/// The default limit on output tokens per reply, thinking included.
pub const MAX_TOKENS: u32 = 32_768;

/// A provider for the steps of one turn at a time. It keeps the opaque
/// thinking of the current turn to send back with later steps, and the
/// usage each reply reported.
#[derive(Debug)]
pub struct Messages {
    endpoint: String,
    key: Key,
    model: String,
    system: Option<String>,
    max_tokens: u32,
    /// Thinking decoded in this turn, in transcript order.
    replay: Vec<Thinking>,
    usage: Vec<Option<Usage>>,
    failure: Option<Failure>,
}

impl Messages {
    /// A provider for `model` at the official endpoint. The caller approves
    /// the model.
    pub fn new(model: impl Into<String>, key: Key) -> Messages {
        Messages {
            endpoint: ENDPOINT.into(),
            key,
            model: model.into(),
            system: None,
            max_tokens: MAX_TOKENS,
            replay: Vec::new(),
            usage: Vec::new(),
            failure: None,
        }
    }

    /// Sends requests to a compatible server instead.
    pub fn endpoint(mut self, url: &str) -> Result<Messages, Failure> {
        self.endpoint = checked_endpoint(url)?;
        Ok(self)
    }

    /// Instructions sent before the messages of every request.
    pub fn system(mut self, text: impl Into<String>) -> Messages {
        self.system = Some(text.into());
        self
    }

    pub fn max_tokens(mut self, tokens: u32) -> Messages {
        self.max_tokens = tokens;
        self
    }

    /// Usage reported by each reply of the latest turn, in order. `None`
    /// for a reply that reported none.
    pub fn usage(&self) -> &[Option<Usage>] {
        &self.usage
    }

    /// Why the latest step failed, if it failed.
    pub fn failure(&self) -> Option<Failure> {
        self.failure
    }

    /// Runs one step of [`axio_core::Turn::run_steps`]: sends the request
    /// and streams the reply into Core. Step 1 starts a new turn. A failure
    /// ends the turn with [`Stop::Provider`] and is kept for
    /// [`Messages::failure`].
    pub fn step(
        &mut self,
        runtime: &Runtime,
        request: &axio_core::Request<'_>,
        stream: &mut Stream<'_>,
    ) -> Result<(), Stop> {
        if request.step == 1 {
            self.replay.clear();
            self.usage.clear();
        }
        self.failure = None;
        match self.exchange(runtime, request, stream) {
            Ok(()) => Ok(()),
            Err(Outcome::Stopped(stop)) => Err(stop),
            Err(Outcome::Failed(failure)) => {
                self.failure = Some(failure);
                Err(Stop::Provider)
            }
        }
    }

    fn exchange(
        &mut self,
        runtime: &Runtime,
        request: &axio_core::Request<'_>,
        stream: &mut Stream<'_>,
    ) -> Result<(), Outcome> {
        let body = self.body(request).map_err(Outcome::Failed)?;
        let http = Request::new("POST", &self.endpoint)
            .and_then(|http| http.header("content-type", "application/json"))
            .and_then(|http| http.header("accept", "text/event-stream"))
            .and_then(|http| http.header("user-agent", USER_AGENT))
            .and_then(|http| http.header("anthropic-version", VERSION))
            .map_err(|_| Outcome::Failed(Failure::Endpoint))?
            .header("x-api-key", &self.key.0)
            .map_err(|_| Outcome::Failed(Failure::Key))?
            .body(body);

        let (bridge, mut response) = open(runtime, http, stream)?;
        let mut decoder = Decoder::new();
        loop {
            let chunk = bridge.chunk(&mut response, stream)?;
            match decoder.push(&chunk, stream) {
                Ok(None) => {}
                // Returning drops the response, which closes the connection
                // without reading to its end.
                Ok(Some(reply)) => {
                    self.usage.push(reply.usage);
                    self.replay.extend(reply.thinking);
                    return Ok(());
                }
                Err(error) => return Err(decoded(stream, error)),
            }
        }
    }

    /// Encodes the request: the earlier turns, the prompt, then this turn's
    /// items. The n-th reasoning item of the turn is the n-th thinking
    /// block this provider decoded in it; it is sent back only while its
    /// text is unchanged. Earlier turns' thinking is left out, as its
    /// signature is not kept. Blank messages are left out, since the API
    /// refuses blank text.
    fn body(&self, request: &axio_core::Request<'_>) -> Result<Vec<u8>, Failure> {
        let tools: Vec<Tool<'_>> = request
            .tools
            .iter()
            .map(|tool| Tool {
                name: tool.name(),
                description: tool.description(),
                input_schema: tool.parameters(),
            })
            .collect();
        let mut input = Vec::new();
        for earlier in request.history {
            input.push(Input::User(&earlier.prompt));
            push_items(&mut input, &earlier.items, None);
        }
        input.push(Input::User(request.prompt));
        push_items(&mut input, request.items, Some(&mut self.replay.iter()));
        let options = Options {
            model: &self.model,
            system: self.system.as_deref(),
            max_tokens: self.max_tokens,
        };
        encode(&options, &tools, &input).map_err(|_| Failure::Request)
    }
}

/// Appends a turn's items as input. Thinking is sent only from `replay`.
fn push_items<'a>(
    input: &mut Vec<Input<'a>>,
    items: &'a [Item],
    mut replay: Option<&mut std::slice::Iter<'a, Thinking>>,
) {
    for item in items {
        match item {
            Item::Message { text } if !text.trim().is_empty() => input.push(Input::Assistant(text)),
            Item::Reasoning { text } => {
                if let Some(thinking) = replay.as_mut().and_then(|replay| replay.next())
                    && thinking.matches(text)
                {
                    input.push(Input::Thinking(thinking));
                }
            }
            Item::ToolCall {
                call_id,
                name,
                arguments,
            } => input.push(Input::Call {
                call_id,
                name,
                arguments,
            }),
            Item::ToolResult {
                call_id,
                status,
                output,
            } => input.push(Input::Output {
                call_id,
                output,
                error: *status != Status::Done,
            }),
            _ => {}
        }
    }
}

fn decoded(stream: &Stream<'_>, error: Wire) -> Outcome {
    let failure = match error {
        Wire::Stopped(stop) => return Outcome::Stopped(stop),
        Wire::Refusal => Failure::Refusal,
        Wire::Incomplete => Failure::Incomplete,
        Wire::Failed => Failure::Failed,
        Wire::Limit => Failure::Limit,
        Wire::EarlyEof => Failure::Truncated,
        Wire::Input | Wire::Protocol => Failure::Protocol,
    };
    settled(stream, failure)
}
