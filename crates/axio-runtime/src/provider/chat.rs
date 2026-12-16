//! The Chat Completions provider for [`axio_core::Turn::run_steps`], for
//! endpoints the user defines: a hosted service over HTTPS, or a model
//! server on this machine.
//!
//! [`Chat::step`] encodes the turn's transcript and tool declarations like
//! the Responses provider, sends them with [`Runtime::fetch`] and decodes
//! the streamed chunks into Core items as the body arrives, sending a
//! request again as the Responses provider does. A key, when
//! the endpoint has one, travels only in the authorization header. A local
//! endpoint connects only to loopback addresses: the transport checks
//! every address its name resolves to and the peer of the connection.
//!
//! [`Chat::opencode_go`] reaches the OpenCode Go service at its one
//! official URL. Only its requests carry a session header, and only when
//! [`Chat::session`] gave one. Only they ask for an output limit, as the
//! other built-in providers' requests do. An endpoint the user defines
//! keeps its server's own, since its context may be smaller than any
//! limit Axio could pick. Only they send reasoning back, in
//! `reasoning_content`, as the DeepSeek and Kimi models Go serves require
//! in requests that declare tools. An endpoint the user defines may
//! refuse that field, so its requests never carry it.

use std::net::IpAddr;

use axio_core::{Stop, Stream};
use axio_openai::chat::{Decoder, Options, encode};
use sha2::{Digest as _, Sha256};

use super::{
    Failure, Key, MAX_OUTPUT_TOKENS, Outcome, Policy, Replay, Retry, checked_endpoint, decoded,
    functions, open, post, retry, settle, transcript,
};
use crate::reasoning::Level;
use crate::{Bytes, Request, Runtime};

pub use axio_openai::Usage;

/// The path the API adds to an endpoint's base URL.
const PATH: &str = "/chat/completions";

/// The OpenCode Go service's Chat Completions URL. Its requests go only
/// here, and a redirect is never followed.
pub const OPENCODE_GO: &str = "https://opencode.ai/inference/go/openai/v1/chat/completions";

/// The header that keeps a conversation's requests together, so the
/// service can route them alike and reuse their prompt cache.
const SESSION_HEADER: &str = "x-opencode-session";

/// Checks an endpoint's base URL and returns the URL requests go to, or
/// why it is refused, in words a settings notice can show. Every endpoint
/// needs an absolute URL without credentials, a query or a fragment. Only
/// a local one may use plain HTTP, and its host, when an address, must be
/// loopback. A local endpoint's name is checked where it connects.
pub fn checked_base(base: &str, local: bool) -> Result<String, &'static str> {
    const SHAPE: &str = "base_url must be an absolute http or https URL without credentials, \
                         a query or a fragment, such as https://models.example.test/v1";
    if base.contains(['?', '#']) {
        return Err(SHAPE);
    }
    let url = format!("{}{PATH}", base.trim_end_matches('/'));
    let request = Request::new("POST", &url).map_err(|_| SHAPE)?;
    if !request.https && !local {
        return Err(
            "base_url must use https, unless the endpoint is a model server on this machine \
             marked \"local\": true",
        );
    }
    let address = request.host.parse::<IpAddr>();
    if local && address.is_ok_and(|ip| !ip.is_loopback()) {
        return Err("a local endpoint's base_url must be a loopback address, such as 127.0.0.1");
    }
    Ok(url)
}

/// A provider for the steps of one turn at a time at one endpoint. It
/// keeps the usage each reply reported.
#[derive(Debug)]
pub struct Chat {
    url: String,
    /// Whether the endpoint is a model server on this machine, which every
    /// connection must reach on a loopback address.
    local: bool,
    key: Option<Key>,
    model: String,
    /// The value of the session header, which only OpenCode Go sends.
    session: Option<Session>,
    service: Service,
    effort: Option<Level>,
    /// The most output tokens a request asks for, sent as `max_tokens`,
    /// or `None` to leave it to the server.
    max_tokens: Option<u32>,
    usage: Vec<Option<Usage>>,
    failure: Option<Failure>,
    retry: Policy,
    /// The attempts the latest step made.
    attempts: u32,
}

/// Who serves an endpoint, for the headers only that service takes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Service {
    /// An endpoint the user defined.
    Endpoint,
    OpencodeGo,
}

/// A session's opaque id for the session header: the first 128 bits of a
/// SHA-256 digest, in hex. It stays the same for the same session, and
/// none of a session id, which may name a folder, leaves the machine.
struct Session(String);

impl Session {
    fn new(id: &str) -> Session {
        let mut hash = Sha256::new();
        hash.update(b"axio opencode-go session\0");
        hash.update(id.as_bytes());
        let digest = hash.finalize();
        let hex = digest[..16]
            .iter()
            .fold(String::with_capacity(32), |mut hex, byte| {
                use std::fmt::Write as _;
                let _ = write!(hex, "{byte:02x}");
                hex
            });
        Session(hex)
    }
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Session(hidden)")
    }
}

impl Chat {
    /// A provider for `model` at a hosted endpoint, which must use HTTPS.
    /// The caller approves the model and the key.
    pub fn remote(base: &str, model: impl Into<String>, key: Option<Key>) -> Result<Chat, Failure> {
        Chat::new(base, model.into(), key, false)
    }

    /// A provider for `model` at a model server on this machine, over
    /// plain HTTP or HTTPS, that connects only to loopback addresses. The
    /// key, if any, must be the one configured for this endpoint.
    pub fn local(base: &str, model: impl Into<String>, key: Option<Key>) -> Result<Chat, Failure> {
        Chat::new(base, model.into(), key, true)
    }

    /// A provider for `id`, an OpenCode Go model that speaks Chat
    /// Completions or that the service translates, at [`OPENCODE_GO`]. The
    /// caller approves the model and the key.
    pub fn opencode_go(id: &str, key: Key) -> Result<Chat, Failure> {
        if id.trim().is_empty() {
            return Err(Failure::Request);
        }
        let mut chat = Chat::new(
            OPENCODE_GO.trim_end_matches(PATH),
            id.into(),
            Some(key),
            false,
        )?;
        chat.service = Service::OpencodeGo;
        chat.max_tokens = Some(MAX_OUTPUT_TOKENS);
        Ok(chat)
    }

    fn new(base: &str, model: String, key: Option<Key>, local: bool) -> Result<Chat, Failure> {
        Ok(Chat {
            url: checked_base(base, local).map_err(|_| Failure::Endpoint)?,
            local,
            key,
            model,
            session: None,
            service: Service::Endpoint,
            effort: None,
            max_tokens: None,
            usage: Vec::new(),
            failure: None,
            retry: Policy::DEFAULT,
            attempts: 0,
        })
    }

    /// Sends requests to a compatible server at `url` instead, keeping the
    /// service and its headers, under the providers' rule: HTTPS, or plain
    /// HTTP only to loopback.
    pub fn endpoint(mut self, url: &str) -> Result<Chat, Failure> {
        (self.url, self.local) = checked_endpoint(url)?;
        Ok(self)
    }

    /// The conversation `id` belongs to, such as an Axio session id. Every
    /// provider takes it, and only OpenCode Go sends it: as an opaque
    /// digest in its session header on every request.
    pub fn session(mut self, id: &str) -> Chat {
        self.session = match self.service {
            Service::OpencodeGo => Some(Session::new(id)),
            Service::Endpoint => None,
        };
        self
    }

    /// Sends this provider's requests to a loopback test server instead,
    /// keeping its service and headers.
    #[cfg(test)]
    pub(crate) fn through(mut self, base: &str) -> Chat {
        self.url = checked_base(base, true).expect("a loopback base");
        self.local = true;
        self
    }

    /// How a failed request is sent again; [`Policy::DEFAULT`] unless set.
    pub fn retries(mut self, policy: Policy) -> Chat {
        self.retry = policy;
        self
    }

    /// The attempts the latest step made: 1 unless it was sent again.
    pub fn attempts(&self) -> u32 {
        self.attempts
    }

    /// The URL requests go to.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The reasoning level of later requests, sent as `reasoning_effort`,
    /// or `None` to send none. Only a level the endpoint accepts.
    pub fn set_effort(&mut self, level: Option<Level>) {
        self.effort = level;
    }

    /// The most output tokens later requests ask for, or `None` where the
    /// server decides.
    pub fn output_limit(&self) -> Option<u32> {
        self.max_tokens
    }

    /// Asks later requests for at most `tokens` output tokens, reasoning
    /// included. Only OpenCode Go's requests carry a limit, so an endpoint
    /// the user defines keeps its server's own.
    pub fn set_output_limit(&mut self, tokens: u32) {
        if self.service == Service::OpencodeGo {
            self.max_tokens = Some(tokens);
        }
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
    /// [`Chat::failure`].
    pub fn step(
        &mut self,
        runtime: &Runtime,
        request: &axio_core::Request<'_>,
        stream: &mut Stream<'_>,
    ) -> Result<(), Stop> {
        self.step_with(runtime, request, stream, &mut |_| {})
    }

    /// [`Chat::step`], telling `notice` before each wait to send the
    /// request again.
    pub fn step_with(
        &mut self,
        runtime: &Runtime,
        request: &axio_core::Request<'_>,
        stream: &mut Stream<'_>,
        notice: &mut dyn FnMut(&Retry),
    ) -> Result<(), Stop> {
        if request.step == 1 {
            self.usage.clear();
        }
        let options = Options {
            model: &self.model,
            max_tokens: self.max_tokens,
            reasoning_effort: self.effort.map(super::effort),
            instructions: Some(request.instructions).filter(|text| !text.trim().is_empty()),
            reasoning_content: self.service == Service::OpencodeGo,
        };
        let outcome = encode(
            &options,
            &functions(request),
            &transcript(request, Replay::Text),
        )
        .map(Bytes::from)
        .map_err(|_| Outcome::Failed(Failure::Request));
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
        let mut http = post(&self.url, self.local)?;
        if let Some(key) = &self.key {
            http = http
                .header("authorization", &format!("Bearer {}", key.0))
                .map_err(|_| Outcome::Failed(Failure::Key))?;
        }
        if let Some(Session(session)) = &self.session {
            http = http
                .header(SESSION_HEADER, session)
                .map_err(|_| Outcome::Failed(Failure::Request))?;
        }

        let (bridge, mut response) = open(runtime, http.body(body.clone()), stream, false)?;
        let mut decoder = Decoder::new();
        loop {
            let chunk = bridge.chunk(&mut response, stream)?;
            match decoder.push(&chunk, stream) {
                Ok(None) => {}
                // Returning drops the response, which closes the connection
                // without reading to its end.
                Ok(Some(reply)) => {
                    self.usage.push(reply.usage);
                    return Ok(());
                }
                Err(error) => return Err(decoded(stream, error)),
            }
        }
    }
}
