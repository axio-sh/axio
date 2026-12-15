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

use std::net::IpAddr;

use axio_core::{Stop, Stream};
use axio_openai::chat::{Decoder, Options, encode};

use super::{
    Failure, Key, Outcome, Policy, Retry, decoded, functions, open, post, retry, settle, transcript,
};
use crate::reasoning::Level;
use crate::{Bytes, Request, Runtime};

pub use axio_openai::Usage;

/// The path the API adds to an endpoint's base URL.
const PATH: &str = "/chat/completions";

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
/// keeps the usage each reply reported. Reasoning is never sent back, as
/// the API has no place for it.
#[derive(Debug)]
pub struct Chat {
    url: String,
    /// Whether the endpoint is a model server on this machine, which every
    /// connection must reach on a loopback address.
    local: bool,
    key: Option<Key>,
    model: String,
    effort: Option<Level>,
    usage: Vec<Option<Usage>>,
    failure: Option<Failure>,
    retry: Policy,
    /// The attempts the latest step made.
    attempts: u32,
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

    fn new(base: &str, model: String, key: Option<Key>, local: bool) -> Result<Chat, Failure> {
        Ok(Chat {
            url: checked_base(base, local).map_err(|_| Failure::Endpoint)?,
            local,
            key,
            model,
            effort: None,
            usage: Vec::new(),
            failure: None,
            retry: Policy::DEFAULT,
            attempts: 0,
        })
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
            max_tokens: None,
            reasoning_effort: self.effort.map(super::effort),
            instructions: Some(request.instructions).filter(|text| !text.trim().is_empty()),
        };
        let outcome = encode(&options, &functions(request), &transcript(request, None))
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

        let (bridge, mut response) = open(runtime, http.body(body.clone()), stream)?;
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
