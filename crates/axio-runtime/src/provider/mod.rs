//! Providers for [`axio_core::Turn::run_steps`]: OpenAI Responses here,
//! [Anthropic Messages](anthropic) and [Chat Completions](chat).
//!
//! [`Responses::step`] encodes the turn's transcript and tool declarations,
//! sends them with [`Runtime::fetch`] and decodes the streamed reply into
//! Core items as the body arrives. Core's stop token cancels the request in
//! every phase. A rate limit, an overload, a server error or a lost
//! connection before any of the reply arrived sends the request again, as
//! [`retry`] plans, and so does a reply that breaks off part-way, once
//! what it streamed is discarded. The
//! key travels only in the authorization header of this provider's own
//! requests, and nothing it reports holds a key or a response body. Plain
//! HTTP reaches only loopback: the transport checks the address it
//! connects to, not just the name.

use std::ffi::OsString;
use std::fmt;
use std::net::IpAddr;
use std::time::{Duration, SystemTime};

use axio_core::{Entry, Item, Registration, Stop, StopToken, Stream};
use axio_openai::{
    Busy, Decoder, Error as Wire, Function, Input, Options, Reasoning, Usage, encode,
};

use crate::reasoning::Level;
use crate::{Bytes, Cancel, Error, Kind, Phase, Request, Response, Runtime};

pub mod anthropic;
pub mod chat;
pub mod chatgpt;
pub mod retry;

pub use retry::{Policy, Reason, Retry};

/// The environment variable that holds the API key. Only this provider
/// reads it, and child processes never inherit it.
pub const KEY_VARIABLE: &str = "OPENAI_API_KEY";

/// The variables that hold the cloud providers' keys. A local server never
/// receives them, whatever its configuration.
pub const CLOUD_KEYS: [&str; 3] = [KEY_VARIABLE, anthropic::KEY_VARIABLE, "OPENCODE_GO_API_KEY"];

/// The official endpoint, used unless another is configured.
pub const ENDPOINT: &str = "https://api.openai.com/v1/responses";

/// The default limit on output tokens per reply, reasoning included.
pub const MAX_OUTPUT_TOKENS: u32 = 32_768;

/// The most bytes of an error response read to classify it.
const ERROR_LIMIT: usize = 16 * 1024;

const USER_AGENT: &str = concat!("axio/", env!("CARGO_PKG_VERSION"));

/// An API key. It cannot be printed: its debug form hides the value.
pub struct Key(String);

impl Key {
    /// A key must be nonempty visible ASCII, at most 4 KiB, so it can only
    /// ever be sent as a header value.
    pub fn new(key: impl Into<String>) -> Result<Key, Failure> {
        let key = key.into();
        if key.is_empty() || key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Failure::Key);
        }
        Ok(Key(key))
    }

    /// Reads the key from [`KEY_VARIABLE`].
    pub fn from_env() -> Result<Key, Failure> {
        Self::from_variable(KEY_VARIABLE)
    }

    /// Reads the key from `name`, the variable its provider documents.
    pub fn from_variable(name: &str) -> Result<Key, Failure> {
        Self::named(name, |name| std::env::var_os(name))
    }

    fn named(name: &str, lookup: impl FnOnce(&str) -> Option<OsString>) -> Result<Key, Failure> {
        let value = lookup(name).ok_or(Failure::Key)?;
        Key::new(value.into_string().map_err(|_| Failure::Key)?)
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(hidden)")
    }
}

/// Why a step failed. None of these carries a response body, header or
/// key. A stop of the turn, such as cancellation, is not a failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Failure {
    /// No key in the provider's variable, or one that is not a usable
    /// header value.
    Key,
    /// A local account or plan error. Never contains provider-supplied text.
    ChatGpt(&'static str),
    /// The endpoint is not an absolute `https` URL, or a plain `http` URL
    /// whose host is not a loopback address. URLs with credentials are
    /// refused too.
    Endpoint,
    /// An endpoint limited to loopback resolved to another address, so
    /// nothing was sent.
    NotLoopback,
    /// The model, settings or transcript cannot be encoded, or the request
    /// would pass its size limit.
    Request,
    /// The connection failed or a deadline passed, in this phase.
    Transport { kind: Kind, phase: Option<Phase> },
    /// The server answered with a redirect, which a request carrying a key
    /// never follows.
    Redirect { status: u16 },
    /// The server answered with an error status.
    Status { status: u16, class: Class },
    /// A success status without an event stream.
    NotStream,
    /// A plan reply that could not carry events. Only local labels are used.
    PlanResponse { status: u16, kind: &'static str },
    /// A local label for a failed check in the ChatGPT event stream.
    PlanProtocol { check: &'static str },
    /// The model refused to answer.
    Refusal,
    /// The reply stopped before it was complete, for example at the output
    /// token limit.
    Incomplete,
    /// The stream reported an error, or the response failed.
    Failed,
    /// The stream reported a rate limit or an overload, in this class,
    /// before any of the reply arrived.
    Busy { class: Class },
    /// The stream reported an overload or a server error, in this class,
    /// which the provider documents as transient, once the reply may have
    /// begun.
    Broken { class: Class },
    /// The stream reported, before any of the reply arrived, that the
    /// request is too long for the model.
    ContextLength,
    /// The stream broke the protocol: unknown or out-of-order events,
    /// malformed frames or inconsistent snapshots.
    Protocol,
    /// The stream passed a body, frame or output limit.
    Limit,
    /// The body ended before the reply completed.
    Truncated,
}

/// What an error status means for the caller, from the status and the
/// error's structured code or type. The message is read only when no
/// structured field says more, and then only to recognise a request too
/// long for the model.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Class {
    /// 401 or 403: the key is missing, wrong or lacks access.
    Authentication,
    /// 429: too many requests for now.
    RateLimit,
    /// 429 with `insufficient_quota`, or a billing error: waiting will not
    /// help.
    Quota,
    /// The transcript is too long for the model.
    ContextLength,
    /// Another 4xx status, or a 5xx whose error blames the request: the
    /// request or model is not accepted.
    Invalid,
    /// 503 or 529: the service is overloaded.
    Overloaded,
    /// Another 5xx status. 500, 502 and 504 are sent again.
    Server,
    /// Any other status.
    Other,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::ChatGpt(message) => f.write_str(message),
            Failure::Key => f.write_str("no usable API key is set"),
            Failure::Endpoint => {
                f.write_str("the endpoint must be an https URL, or http only to a loopback address")
            }
            Failure::NotLoopback => f.write_str(
                "the endpoint resolved to an address that is not loopback, so nothing was sent",
            ),
            Failure::Request => f.write_str("the request could not be encoded within its limits"),
            Failure::Transport { kind, phase } => {
                write!(f, "the request failed ({kind:?}")?;
                match phase {
                    Some(phase) => write!(f, " during {phase:?})"),
                    None => f.write_str(")"),
                }
            }
            Failure::Redirect { status } => {
                write!(
                    f,
                    "the server redirected with status {status}, which is not followed"
                )
            }
            Failure::Status { status, class } => {
                write!(f, "the server answered with status {status} ({class:?})")
            }
            Failure::NotStream => f.write_str("the server did not answer with an event stream"),
            Failure::PlanResponse { status, kind } => {
                write!(
                    f,
                    "ChatGPT returned {kind} without a usable event stream (HTTP {status})"
                )
            }
            Failure::PlanProtocol { check } => {
                write!(f, "the ChatGPT reply failed validation ({check})")
            }
            Failure::Refusal => f.write_str("the model refused"),
            Failure::Incomplete => f.write_str("the reply was incomplete"),
            Failure::Failed => f.write_str("the provider reported a failure"),
            Failure::Busy {
                class: Class::RateLimit,
            } => f.write_str("the stream reported a rate limit"),
            Failure::Busy { .. } => f.write_str("the stream reported an overload"),
            Failure::Broken {
                class: Class::Overloaded,
            } => f.write_str("the stream reported an overload part-way through the reply"),
            Failure::Broken { .. } => {
                f.write_str("the stream reported a server error part-way through the reply")
            }
            Failure::ContextLength => f.write_str("the request is too long for the model"),
            Failure::Protocol => f.write_str("the reply broke the stream protocol"),
            Failure::Limit => f.write_str("the reply passed a size limit"),
            Failure::Truncated => f.write_str("the reply ended early"),
        }
    }
}

impl Failure {
    /// Whether the provider refused the request, before any of the reply
    /// arrived, as too long for the model: by its status and structured
    /// fields, or by its message when no structured field says what
    /// failed. Compacting the conversation may let it through.
    pub fn is_context_length(self) -> bool {
        matches!(
            self,
            Failure::ContextLength
                | Failure::Status {
                    class: Class::ContextLength,
                    ..
                }
        )
    }
}

impl std::error::Error for Failure {}

/// A provider for the steps of one turn at a time. It keeps the opaque
/// reasoning of the current turn to send back with later steps, and the
/// usage each reply reported.
#[derive(Debug)]
pub struct Responses {
    endpoint: String,
    /// Whether every connection must reach a loopback address.
    loopback: bool,
    credential: Credential,
    model: String,
    cache_key: Option<String>,
    reasoning: bool,
    effort: Option<Level>,
    max_output_tokens: u32,
    /// Reasoning decoded in this turn, in transcript order.
    replay: Vec<Reasoning>,
    usage: Vec<Option<Usage>>,
    failure: Option<Failure>,
    retry: Policy,
    /// The attempts the latest step made.
    attempts: u32,
}

#[derive(Debug)]
enum Credential {
    Api(Key),
    Plan(Box<chatgpt::Session>),
}

enum Outcome {
    Stopped(Stop),
    Failed(Failure),
    /// An error status, with the wait its `Retry-After` asked for.
    Refused(Failure, Option<Duration>),
}

impl Responses {
    /// A provider for `model` at the official endpoint. The caller approves
    /// the model.
    pub fn new(model: impl Into<String>, key: Key) -> Responses {
        Self::with_credential(model.into(), Credential::Api(key))
    }

    pub fn chatgpt(session: chatgpt::Session) -> Self {
        let provider = Self::with_credential(
            session.model().to_owned(),
            Credential::Plan(Box::new(session)),
        );
        #[cfg(test)]
        if let Credential::Plan(plan) = &provider.credential
            && let Some(endpoint) = plan.fixture_url()
        {
            return Self {
                endpoint,
                loopback: true,
                ..provider
            };
        }
        provider
    }

    pub fn uses_plan(&self) -> bool {
        matches!(self.credential, Credential::Plan(_))
    }

    fn with_credential(model: String, credential: Credential) -> Self {
        Responses {
            endpoint: ENDPOINT.into(),
            loopback: false,
            credential,
            model,
            cache_key: None,
            reasoning: false,
            effort: None,
            max_output_tokens: MAX_OUTPUT_TOKENS,
            replay: Vec::new(),
            usage: Vec::new(),
            failure: None,
            retry: Policy::DEFAULT,
            attempts: 0,
        }
    }

    /// Sends requests to a compatible server instead.
    pub fn endpoint(mut self, url: &str) -> Result<Responses, Failure> {
        if self.uses_plan() {
            return Err(Failure::Endpoint);
        }
        (self.endpoint, self.loopback) = checked_endpoint(url)?;
        Ok(self)
    }

    /// A stable key, such as a session id, so requests that share a prefix
    /// can share the provider's prompt cache.
    pub fn cache_key(mut self, key: impl Into<String>) -> Responses {
        self.cache_key = Some(key.into());
        self
    }

    /// Ask for reasoning summaries and encrypted reasoning, which later
    /// steps of the turn send back. Only for models that reason.
    pub fn reasoning(mut self, on: bool) -> Responses {
        self.reasoning = on;
        self
    }

    pub fn max_output_tokens(mut self, tokens: u32) -> Responses {
        self.max_output_tokens = tokens;
        self
    }

    /// How a failed request is sent again; [`Policy::DEFAULT`] unless set.
    pub fn retries(mut self, policy: Policy) -> Responses {
        self.retry = policy;
        self
    }

    /// The attempts the latest step made: 1 unless it was sent again.
    pub fn attempts(&self) -> u32 {
        self.attempts
    }

    /// The reasoning level of later requests, or `None` for the model's
    /// own. Only a level the model accepts.
    pub fn set_effort(&mut self, level: Option<Level>) {
        self.effort = level;
    }

    pub fn set_max_output_tokens(&mut self, tokens: u32) {
        self.max_output_tokens = tokens;
    }

    /// The most output tokens later requests ask for.
    pub fn output_limit(&self) -> u32 {
        self.max_output_tokens
    }

    /// Usage reported by each reply of the latest turn, in order. `None`
    /// for a reply that reported none. Core has no place for usage yet.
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
    /// [`Responses::failure`].
    pub fn step(
        &mut self,
        runtime: &Runtime,
        request: &axio_core::Request<'_>,
        stream: &mut Stream<'_>,
    ) -> Result<(), Stop> {
        self.step_with(runtime, request, stream, &mut |_| {})
    }

    /// [`Responses::step`], telling `notice` before each wait to send the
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
        let mut refreshed = false;
        let outcome = outcome.and_then(|body| {
            retry::retried(&policy, &mut made, stream, notice, |stream| {
                self.exchange(runtime, &body, stream, &mut refreshed)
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
        refreshed: &mut bool,
    ) -> Result<(), Outcome> {
        let mut rejected = None;
        let (bridge, mut response) = loop {
            let token = match &self.credential {
                Credential::Api(key) => key.0.clone(),
                Credential::Plan(plan) => {
                    let bridge = Bridge {
                        token: stream.stop_token(),
                        cancel: Cancel::new(),
                    };
                    let wake = bridge.arm()?;
                    let result = plan.access(runtime, &bridge.cancel, rejected.as_deref());
                    drop(wake);
                    result.map_err(|message| settled(stream, Failure::ChatGpt(message)))?
                }
            };
            let http = post(&self.endpoint, self.loopback)?
                .header("authorization", &format!("Bearer {token}"))
                .map_err(|_| Outcome::Failed(Failure::Key))?
                .body(body.clone());
            match open(runtime, http, stream, self.uses_plan()) {
                Err(Outcome::Refused(Failure::Status { status: 401, .. }, _))
                    if self.uses_plan() && !*refreshed =>
                {
                    *refreshed = true;
                    rejected = Some(token);
                }
                other => break other?,
            }
        };
        let (mut first, mut decoder) = if self.uses_plan() {
            (
                plan_prefix(&bridge, &mut response, stream)?,
                Decoder::chatgpt(),
            )
        } else {
            (None, Decoder::new())
        };
        loop {
            let chunk = match first.take() {
                Some(chunk) => chunk,
                None => bridge.chunk(&mut response, stream)?,
            };
            match decoder.push(&chunk, stream) {
                Ok(None) => {}
                // Returning drops the response, which closes the connection
                // without reading to its end.
                Ok(Some(reply)) => {
                    self.usage.push(reply.usage);
                    self.replay.extend(reply.reasoning);
                    return Ok(());
                }
                Err(error) => return Err(decoded(stream, error)),
            }
        }
    }

    /// Encodes the request: the instructions, then the conversation before
    /// the turn, the prompt and the turn's items. Prompts and summaries go
    /// as user messages. Reasoning from earlier turns is left out, as its
    /// encrypted content is not kept. The n-th reasoning item of the turn
    /// is the n-th this provider decoded in it; it is sent back only while
    /// its text is unchanged and it carries encrypted content.
    fn body(&self, request: &axio_core::Request<'_>) -> Result<Vec<u8>, Failure> {
        let tools = functions(request);
        let input = transcript(request, Replay::Encrypted(self.replay.iter()));
        let options = Options {
            model: &self.model,
            cache_key: self.cache_key.as_deref(),
            max_output_tokens: self.max_output_tokens,
            reasoning: self.reasoning,
            effort: self.effort.map(effort),
            instructions: Some(request.instructions).filter(|text| !text.trim().is_empty()),
        };
        let encoder = if self.uses_plan() {
            axio_openai::encode_chatgpt
        } else {
            encode
        };
        encoder(&options, &tools, &input).map_err(|_| Failure::Request)
    }
}

/// A level as the OpenAI APIs name it.
fn effort(level: Level) -> &'static str {
    match level {
        Level::Off => "none",
        other => other.name(),
    }
}

/// The tool declarations as the OpenAI codecs take them.
fn functions<'a>(request: &'a axio_core::Request<'_>) -> Vec<Function<'a>> {
    request
        .tools
        .iter()
        .map(|tool| Function {
            name: tool.name(),
            description: tool.description(),
            parameters: tool.parameters(),
        })
        .collect()
}

/// Which reasoning a transcript carries.
enum Replay<'a> {
    /// The reasoning decoded in this turn, in order, sent back with its
    /// encrypted content, and none from earlier turns.
    Encrypted(std::slice::Iter<'a, Reasoning>),
    /// The text of every reasoning item, earlier turns' included, for the
    /// Chat Completions encoder to send back or leave out.
    Text,
}

/// The conversation before the turn, the prompt and the turn's items, as
/// the OpenAI codecs take them. Prompts and summaries go as user messages.
fn transcript<'a>(request: &'a axio_core::Request<'_>, mut replay: Replay<'a>) -> Vec<Input<'a>> {
    let mut input = Vec::with_capacity(request.history.len() + request.items.len() + 1);
    let mut earlier = match replay {
        Replay::Encrypted(_) => Replay::Encrypted([].iter()),
        Replay::Text => Replay::Text,
    };
    for entry in request.history {
        match entry {
            Entry::Prompt(text) | Entry::Summary(text) => input.push(Input::User(text)),
            Entry::Item(item) => push(&mut input, item, &mut earlier),
            _ => {}
        }
    }
    input.push(Input::User(request.prompt));
    for item in request.items {
        push(&mut input, item, &mut replay);
    }
    input
}

/// Adds one finished item to the input, with its reasoning as `replay`
/// allows.
fn push<'a>(input: &mut Vec<Input<'a>>, item: &'a Item, replay: &mut Replay<'a>) {
    match item {
        Item::Steer { text } => input.push(Input::User(text)),
        Item::Message { text } if !text.is_empty() => input.push(Input::Assistant(text)),
        Item::Reasoning { text } => match replay {
            Replay::Encrypted(replay) => {
                if let Some(reasoning) = replay.next()
                    && reasoning.encrypted.is_some()
                    && reasoning.matches(text)
                {
                    input.push(Input::Reasoning(reasoning));
                }
            }
            Replay::Text if !text.is_empty() => input.push(Input::Thought(text)),
            Replay::Text => {}
        },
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
            call_id, output, ..
        } => input.push(Input::Output { call_id, output }),
        _ => {}
    }
}

/// Sends a request whose reply streams and waits for the response head.
/// Plan replies also pass through `plan_prefix` before decoding.
fn open(
    runtime: &Runtime,
    http: Request,
    stream: &Stream<'_>,
    plan: bool,
) -> Result<(Bridge, Response), Outcome> {
    let bridge = Bridge {
        token: stream.stop_token(),
        cancel: Cancel::new(),
    };
    let wake = bridge.arm()?;
    let response = runtime.fetch(http, &bridge.cancel);
    drop(wake);
    let mut response = response.map_err(|error| bridge.transport(stream, error))?;

    let status = response.status();
    if (300..400).contains(&status) {
        return Err(bridge.fail(stream, Failure::Redirect { status }));
    }
    if !(200..300).contains(&status) {
        let hint = response
            .header("retry-after")
            .and_then(|value| retry::retry_after(value, SystemTime::now()));
        let error = error_fields(&mut response, &bridge, &[]);
        if plan && let Some(failure) = plan_rejection(&error) {
            return Err(bridge.fail(stream, failure));
        }
        let class = classify(status, &error);
        return Err(
            match bridge.fail(stream, Failure::Status { status, class }) {
                Outcome::Failed(failure) => Outcome::Refused(failure, hint),
                outcome => outcome,
            },
        );
    }
    let streamed = response.header("content-type").is_some_and(|kind| {
        kind.get(..17)
            .is_some_and(|kind| kind.eq_ignore_ascii_case("text/event-stream"))
    });
    if !plan && (status != 200 || !streamed) {
        return Err(bridge.fail(stream, Failure::NotStream));
    }
    Ok((bridge, response))
}

/// The ChatGPT route is fixed. When a successful response has a generic
/// media type, check for SSE framing before feeding the *same* bytes to
/// the normal decoder. Never replay a request to negotiate another type.
fn plan_prefix(
    bridge: &Bridge,
    response: &mut Response,
    stream: &Stream<'_>,
) -> Result<Option<Bytes>, Outcome> {
    let status = response.status();
    let reject = |kind| bridge.fail(stream, Failure::PlanResponse { status, kind });
    match status {
        200..=202 => {}
        204 | 205 => return Err(reject("an empty response")),
        206 => return Err(reject("a partial response")),
        _ => return Err(reject("an unexpected status")),
    }
    let media = response
        .header("content-type")
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim();
    let kind = match media.to_ascii_lowercase().as_str() {
        "text/event-stream" => return Ok(None),
        "application/json" | "application/problem+json" => "JSON",
        "application/octet-stream" => "binary data",
        "text/plain" => "plain text",
        "" => "an unlabelled response",
        "text/html" => return Err(reject("HTML")),
        _ => return Err(reject("an unknown media type")),
    };
    // Inspect only the first field, even if the BOM, field name or
    // leading blank lines cross chunk boundaries.
    let mut prefix = Vec::new();
    const FIELDS: [&[u8]; 5] = [b"event:", b"data:", b":", b"id:", b"retry:"];
    const BOM: &[u8] = b"\xef\xbb\xbf";
    while prefix.len() < 64 {
        let Some(chunk) = bridge.read(response, stream)? else {
            return Err(reject(if prefix.is_empty() {
                "an empty response"
            } else {
                kind
            }));
        };
        prefix.extend_from_slice(&chunk);
        let start = &prefix[..prefix.len().min(64)];
        if BOM.starts_with(start) {
            continue;
        }
        let start = start.strip_prefix(BOM).unwrap_or(start).trim_ascii_start();
        if FIELDS.iter().any(|field| start.starts_with(field)) {
            return Ok(Some(Bytes::from(prefix)));
        }
        if start.starts_with(b"{") {
            let error = error_fields(response, bridge, &prefix);
            if let Some(failure) = plan_rejection(&error) {
                return Err(bridge.fail(stream, failure));
            }
            return Err(reject("JSON"));
        }
        if !FIELDS.iter().any(|field| field.starts_with(start)) {
            break;
        }
    }
    Err(reject(kind))
}

/// Checks an endpoint as [`Responses::endpoint`] and
/// [`Messages::endpoint`](anthropic::Messages::endpoint) do, before a key
/// is read for it.
pub fn check_endpoint(url: &str) -> Result<(), Failure> {
    checked_endpoint(url).map(|_| ())
}

/// An endpoint must use HTTPS, or plain HTTP only to a loopback address.
/// It returns the URL and whether requests are limited to loopback, which
/// a plain HTTP endpoint always is: the transport then checks the address
/// it connects to as well as the name.
fn checked_endpoint(url: &str) -> Result<(String, bool), Failure> {
    let request = Request::new("POST", url).map_err(|_| Failure::Endpoint)?;
    if !request.https && !loopback(&request.host) {
        return Err(Failure::Endpoint);
    }
    Ok((url.into(), !request.https))
}

/// A streaming JSON request to `url`, limited to loopback addresses when
/// `loopback` is set. The caller adds its own headers and body.
fn post(url: &str, loopback: bool) -> Result<Request, Outcome> {
    let http = Request::new("POST", url)
        .and_then(|http| http.header("content-type", "application/json"))
        .and_then(|http| http.header("accept", "text/event-stream"))
        .and_then(|http| http.header("user-agent", USER_AGENT))
        .map_err(|_| Outcome::Failed(Failure::Endpoint))?;
    Ok(if loopback { http.loopback() } else { http })
}

/// Settles a step: a failure is kept for the provider's `failure` and ends
/// the turn with [`Stop::Provider`].
fn settle(outcome: Result<(), Outcome>, failure: &mut Option<Failure>) -> Result<(), Stop> {
    *failure = None;
    match outcome {
        Ok(()) => Ok(()),
        Err(Outcome::Stopped(stop)) => Err(stop),
        Err(Outcome::Failed(failed) | Outcome::Refused(failed, _)) => {
            *failure = Some(failed);
            Err(Stop::Provider)
        }
    }
}

/// Carries a stop of the turn to the request's [`Cancel`].
struct Bridge {
    token: StopToken,
    cancel: Cancel,
}

impl Bridge {
    /// Registers the wake for the next blocking call, or reports the stop
    /// that already happened.
    fn arm(&self) -> Result<Registration, Outcome> {
        let cancel = self.cancel.clone();
        self.token
            .register(move || cancel.cancel())
            .map_err(Outcome::Stopped)
    }

    fn fail(&self, stream: &Stream<'_>, failure: Failure) -> Outcome {
        settled(stream, failure)
    }

    /// The next chunk of the body. The body ending first is a failure,
    /// since every caller is still waiting for its reply's terminal event.
    fn chunk(&self, response: &mut Response, stream: &Stream<'_>) -> Result<Bytes, Outcome> {
        self.read(response, stream)?
            .ok_or_else(|| self.fail(stream, Failure::Truncated))
    }

    fn read(&self, response: &mut Response, stream: &Stream<'_>) -> Result<Option<Bytes>, Outcome> {
        // The sink may have replaced this wake while it wrote.
        let wake = self.arm()?;
        let chunk = response.chunk();
        drop(wake);
        chunk.map_err(|error| self.transport(stream, error))
    }

    fn transport(&self, stream: &Stream<'_>, error: Error) -> Outcome {
        let failure = match error.kind() {
            Kind::NotLoopback => Failure::NotLoopback,
            kind => Failure::Transport {
                kind,
                phase: error.phase(),
            },
        };
        self.fail(stream, failure)
    }
}

const PLAN_LIMIT: Failure = Failure::ChatGpt(
    "ChatGPT usage limit reached. Manage usage at https://chatgpt.com/settings/usage",
);

/// Only explicit codes can override the normal HTTP handling. Never
/// include arbitrary error messages or parameter names in diagnostics.
fn plan_rejection(error: &Fields) -> Option<Failure> {
    match error.code.as_deref()? {
        "subscription_sharing_usage_limit_exceeded" => Some(PLAN_LIMIT),
        "subscription_sharing_unsupported_capability" => Some(Failure::ChatGpt(
            "This request uses a model or feature unsupported by the ChatGPT plan. Try another ChatGPT model with /model.",
        )),
        _ => None,
    }
}

fn decoded(stream: &Stream<'_>, error: Wire) -> Outcome {
    let failure = match error {
        Wire::Stopped(stop) => return Outcome::Stopped(stop),
        Wire::Refusal => Failure::Refusal,
        Wire::Incomplete => Failure::Incomplete,
        Wire::Failed => Failure::Failed,
        Wire::PlanLimit => PLAN_LIMIT,
        Wire::PlanProtocol(check) => Failure::PlanProtocol { check },
        Wire::Busy(busy) => Failure::Busy {
            class: busy_class(busy),
        },
        Wire::Broken(busy) => Failure::Broken {
            class: busy_class(busy),
        },
        Wire::ContextLength => Failure::ContextLength,
        Wire::Limit => Failure::Limit,
        Wire::EarlyEof => Failure::Truncated,
        Wire::Input | Wire::Protocol => Failure::Protocol,
    };
    settled(stream, failure)
}

fn busy_class(busy: Busy) -> Class {
    match busy {
        Busy::RateLimit => Class::RateLimit,
        Busy::Overloaded => Class::Overloaded,
        Busy::Server => Class::Server,
    }
}

/// A stop of the turn wins over the failure it caused.
fn settled(stream: &Stream<'_>, failure: Failure) -> Outcome {
    match stream.check() {
        Err(stop) => Outcome::Stopped(stop),
        Ok(()) => Outcome::Failed(failure),
    }
}

/// Plain HTTP is allowed only where the key cannot leave the machine.
fn loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// What an error response says about itself: its structured `code` and
/// `type`, and whether its message names an overflow of the context.
#[derive(Debug, Default)]
struct Fields {
    code: Option<String>,
    kind: Option<String>,
    /// Whether the message says the request is too long for the model.
    /// The message itself is dropped once read.
    overflow: bool,
}

/// The fields of an error body, from at most [`ERROR_LIMIT`] bytes of it.
/// The error is under `error`, as every format Axio speaks puts it, or at
/// the top level, as some compatible servers do. The body is dropped here.
fn error_fields(response: &mut Response, bridge: &Bridge, prefix: &[u8]) -> Fields {
    #[derive(serde::Deserialize)]
    struct Body {
        error: Option<Detail>,
        #[serde(flatten)]
        top: Detail,
    }
    #[derive(serde::Deserialize)]
    struct Detail {
        // Some compatible servers send the status as a numeric code.
        code: Option<serde_json::Value>,
        #[serde(rename = "type")]
        kind: Option<serde_json::Value>,
        message: Option<serde_json::Value>,
    }

    let mut body = prefix[..prefix.len().min(ERROR_LIMIT)].to_vec();
    while body.len() < ERROR_LIMIT {
        let Ok(wake) = bridge.arm() else {
            return Fields::default();
        };
        let chunk = response.chunk();
        drop(wake);
        let Ok(Some(chunk)) = chunk else { break };
        let room = ERROR_LIMIT - body.len();
        body.extend_from_slice(&chunk[..chunk.len().min(room)]);
    }
    let Ok(body) = serde_json::from_slice::<Body>(&body) else {
        return Fields::default();
    };
    let detail = match body.error {
        Some(error) => error,
        None => body.top,
    };
    let text = |value: &Option<serde_json::Value>| {
        value
            .as_ref()
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    Fields {
        code: text(&detail.code),
        kind: text(&detail.kind),
        overflow: text(&detail.message).is_some_and(|message| overflow_message(&message)),
    }
}

/// The codes and types that say the request is too long for the model:
/// the OpenAI APIs' code, and a local server's type.
const OVERFLOWS: [&str; 2] = ["context_length_exceeded", "exceed_context_size_error"];

/// Phrases of the messages providers and compatible servers give for a
/// request too long for the model, when no structured field says so:
/// Anthropic's `prompt is too long`, and the context length, window or
/// size that others name.
const OVERFLOW_PHRASES: [&str; 4] = [
    "prompt is too long",
    "context length",
    "context window",
    "context size",
];

fn overflow_message(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    OVERFLOW_PHRASES
        .iter()
        .any(|phrase| message.contains(phrase))
}

/// Error types that say only that the request was refused, so its message
/// may say why: the Messages and Responses type, and a compatible
/// server's.
const GENERIC: [&str; 2] = ["invalid_request_error", "BadRequestError"];

/// Error types that blame the request itself in the formats Axio speaks:
/// the Messages types, the Responses `type`, and the types compatible
/// servers send. A server error that names one would fail again.
const BLAMED: [&str; 6] = [
    "invalid_request_error",
    "authentication_error",
    "permission_error",
    "not_found_error",
    "request_too_large",
    "not_supported_error",
];

/// The class of an error status, from the error's structured `code`, or
/// its `type` when it has none. A server error whose code or type blames
/// the request is an invalid request. Only a request refused with status
/// 400 or 413, no structured code and at most a [`GENERIC`] type is
/// classed by its message, and then only as too long for the model: a
/// structured field that says more always decides.
fn classify(status: u16, fields: &Fields) -> Class {
    let (code, kind) = (fields.code.as_deref(), fields.kind.as_deref());
    let named = code.or(kind);
    let blamed = [code, kind]
        .into_iter()
        .flatten()
        .any(|name| BLAMED.contains(&name));
    let overflow = [code, kind]
        .into_iter()
        .flatten()
        .any(|name| OVERFLOWS.contains(&name));
    let generic = kind.is_none_or(|kind| GENERIC.contains(&kind));
    match (status, named) {
        (401 | 403, _) => Class::Authentication,
        (429, Some("insufficient_quota")) | (_, Some("billing_error")) => Class::Quota,
        (429, _) => Class::RateLimit,
        (400..=599, _) if overflow => Class::ContextLength,
        (400 | 413, _) if code.is_none() && generic && fields.overflow => Class::ContextLength,
        (400..=499, _) => Class::Invalid,
        (500..=599, _) if blamed => Class::Invalid,
        (503 | 529, _) => Class::Overloaded,
        (500..=599, _) => Class::Server,
        _ => Class::Other,
    }
}

#[cfg(test)]
mod tests;
