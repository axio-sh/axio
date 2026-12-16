//! The Anthropic Messages provider for [`axio_core::Turn::run_steps`].
//!
//! [`Messages::step`] encodes the turn's transcript and tool declarations,
//! sends them with [`Runtime::fetch`] and decodes the streamed reply into
//! Core items as the body arrives, like the Responses provider, and sends a
//! request again as it does. The key travels only in the `x-api-key`
//! header of this provider's own requests.

use axio_anthropic::{
    Busy, Decoder, Error as Wire, Input, MIN_BUDGET, Options, Reasoning, Thinking, Tool, encode,
};
use axio_core::{Entry, Item, Status, Stop, Stream};

use super::{
    Class, Failure, Key, Outcome, Policy, Retry, checked_endpoint, open, post, retry, settle,
    settled,
};
use crate::models;
use crate::reasoning::Level;
use crate::{Bytes, Runtime};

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
    /// Whether every connection must reach a loopback address.
    loopback: bool,
    key: Key,
    model: String,
    max_tokens: u32,
    /// The reasoning level of later requests and how the model thinks.
    level: Option<(Level, models::Thinking)>,
    /// Thinking decoded in this turn, in transcript order.
    replay: Vec<Thinking>,
    usage: Vec<Option<Usage>>,
    failure: Option<Failure>,
    retry: Policy,
    /// The attempts the latest step made.
    attempts: u32,
}

impl Messages {
    /// A provider for `model` at the official endpoint. The caller approves
    /// the model.
    pub fn new(model: impl Into<String>, key: Key) -> Messages {
        Messages {
            endpoint: ENDPOINT.into(),
            loopback: false,
            key,
            model: model.into(),
            max_tokens: MAX_TOKENS,
            level: None,
            replay: Vec::new(),
            usage: Vec::new(),
            failure: None,
            retry: Policy::DEFAULT,
            attempts: 0,
        }
    }

    /// Sends requests to a compatible server instead.
    pub fn endpoint(mut self, url: &str) -> Result<Messages, Failure> {
        (self.endpoint, self.loopback) = checked_endpoint(url)?;
        Ok(self)
    }

    pub fn max_tokens(mut self, tokens: u32) -> Messages {
        self.max_tokens = tokens;
        self
    }

    /// How a failed request is sent again; [`Policy::DEFAULT`] unless set.
    pub fn retries(mut self, policy: Policy) -> Messages {
        self.retry = policy;
        self
    }

    /// The attempts the latest step made: 1 unless it was sent again.
    pub fn attempts(&self) -> u32 {
        self.attempts
    }

    /// The reasoning level of later requests and how the model thinks, or
    /// `None` for the model's own. Only a level the model accepts: off
    /// turns thinking off, and any other level is an effort for adaptive
    /// thinking or a [token budget](budget).
    pub fn set_level(&mut self, level: Option<(Level, models::Thinking)>) {
        self.level = level;
    }

    pub fn set_max_tokens(&mut self, tokens: u32) {
        self.max_tokens = tokens;
    }

    /// The most output tokens later requests ask for, thinking included.
    pub fn output_limit(&self) -> u32 {
        self.max_tokens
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
        self.step_with(runtime, request, stream, &mut |_| {})
    }

    /// [`Messages::step`], telling `notice` before each wait to send the
    /// request again.
    pub fn step_with(
        &mut self,
        runtime: &Runtime,
        request: &axio_core::Request<'_>,
        stream: &mut Stream<'_>,
        notice: &mut dyn FnMut(&Retry),
    ) -> Result<(), Stop> {
        if request.step == 1 {
            self.replay.clear();
            self.usage.clear();
        }
        let outcome = self.body(request).map(Bytes::from).map_err(Outcome::Failed);
        let (policy, mut made) = (self.retry, 0);
        let outcome = outcome.and_then(|body| {
            retry::retried(&policy, &mut made, stream, notice, |stream| {
                self.exchange(runtime, &body, stream)
            })
        });
        self.attempts = made;
        settle(outcome, &mut self.failure)
    }

    fn exchange(
        &mut self,
        runtime: &Runtime,
        body: &Bytes,
        stream: &mut Stream<'_>,
    ) -> Result<(), Outcome> {
        let http = post(&self.endpoint, self.loopback)?
            .header("anthropic-version", VERSION)
            .map_err(|_| Outcome::Failed(Failure::Endpoint))?
            .header("x-api-key", &self.key.0)
            .map_err(|_| Outcome::Failed(Failure::Key))?
            .body(body.clone());

        let (bridge, mut response) = open(runtime, http, stream, false)?;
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

    /// Encodes the request: the instructions as the system prompt, then
    /// the conversation before the turn, the prompt and the turn's items.
    /// Prompts and summaries go as user text; one that follows tool results
    /// joins their user message, after them. The n-th reasoning item of the turn is the
    /// n-th thinking block this provider decoded in it; it is sent back only
    /// while its text is unchanged. Earlier turns' thinking is left out, as
    /// its signature is not kept. Blank messages are left out, since the
    /// API refuses blank text.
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
        let mut input = Vec::with_capacity(request.history.len() + request.items.len() + 1);
        for entry in request.history {
            match entry {
                Entry::Prompt(text) | Entry::Summary(text) => input.push(Input::User(text)),
                Entry::Item(item) => push(&mut input, item, None),
                _ => {}
            }
        }
        input.push(Input::User(request.prompt));
        let mut replay = self.replay.iter();
        for item in request.items {
            push(&mut input, item, Some(&mut replay));
        }
        let options = Options {
            model: &self.model,
            system: Some(request.instructions).filter(|text| !text.trim().is_empty()),
            max_tokens: self.max_tokens,
            reasoning: self.level.map(|(level, thinking)| match (level, thinking) {
                (Level::Off, _) => Reasoning::Off,
                (level, models::Thinking::Adaptive) => Reasoning::Adaptive {
                    effort: level.name(),
                },
                (level, models::Thinking::Budget) => Reasoning::Budget {
                    tokens: budget(level).min(self.max_tokens.saturating_sub(1)),
                },
            }),
        };
        encode(&options, &tools, &input).map_err(|_| Failure::Request)
    }
}

/// The thinking budget for a level, below the output limit in use.
pub fn budget(level: Level) -> u32 {
    match level {
        Level::Off | Level::Minimal => MIN_BUDGET,
        Level::Low => 2_048,
        Level::Medium => 8_192,
        Level::High => 16_384,
        Level::Xhigh => 24_576,
        Level::Max => 32_000,
    }
}

/// Adds one finished item to the input. Thinking is sent back only from
/// `replay`, the thinking decoded in this turn, in order.
fn push<'a>(
    input: &mut Vec<Input<'a>>,
    item: &'a Item,
    replay: Option<&mut std::slice::Iter<'a, Thinking>>,
) {
    match item {
        Item::Steer { text } => input.push(Input::User(text)),
        Item::Message { text } if !text.trim().is_empty() => input.push(Input::Assistant(text)),
        Item::Reasoning { text } => {
            if let Some(thinking) = replay.and_then(Iterator::next)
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

fn decoded(stream: &Stream<'_>, error: Wire) -> Outcome {
    let failure = match error {
        Wire::Stopped(stop) => return Outcome::Stopped(stop),
        Wire::Refusal => Failure::Refusal,
        Wire::Incomplete => Failure::Incomplete,
        Wire::Failed => Failure::Failed,
        Wire::Busy(Busy::RateLimit) => Failure::Busy {
            class: Class::RateLimit,
        },
        Wire::Busy(Busy::Overloaded) => Failure::Busy {
            class: Class::Overloaded,
        },
        Wire::Busy(Busy::Server) => Failure::Busy {
            class: Class::Server,
        },
        Wire::Broken(Busy::Overloaded) => Failure::Broken {
            class: Class::Overloaded,
        },
        Wire::Broken(Busy::RateLimit) => Failure::Broken {
            class: Class::RateLimit,
        },
        Wire::Broken(Busy::Server) => Failure::Broken {
            class: Class::Server,
        },
        Wire::Limit => Failure::Limit,
        Wire::EarlyEof => Failure::Truncated,
        Wire::Input | Wire::Protocol => Failure::Protocol,
    };
    settled(stream, failure)
}
