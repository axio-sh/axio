//! The provider for a turn: the development script when one is named,
//! otherwise the OpenAI Responses provider when a model is configured.
//! [`choose`] is the one entry point, shared by every command that runs
//! turns. It reads only the environment, so a command calls it before it
//! reads or creates anything else.

use axio_core::{Request, Stop, Stream};
use axio_runtime::Runtime;
use axio_runtime::provider::{Class, Failure, KEY_VARIABLE, Key, Responses};

mod script;

/// Names the model when no flag does. A working name.
const MODEL_VARIABLE: &str = "AXIO_MODEL";
/// Names a compatible Responses endpoint instead of the official one. A
/// working name.
const ENDPOINT_VARIABLE: &str = "AXIO_OPENAI_ENDPOINT";

pub(crate) const NO_MODEL: &str = "No model is configured. Choose one with --model or AXIO_MODEL, and put \
                        an API key in OPENAI_API_KEY.";

/// The longest model id accepted.
const MODEL_LIMIT: usize = 256;

pub(crate) enum Provider {
    Script {
        replies: script::Replies,
        /// How many requests the session has made, across its turns, so
        /// each gets the next reply.
        next: usize,
        /// The request the script had no reply for.
        missing: Option<usize>,
    },
    Responses {
        provider: Responses,
        model: String,
    },
}

/// Token counts summed over the replies of the latest turn that reported
/// usage. Cached and reasoning tokens are subsets of input and output.
#[derive(Clone, Copy, Default)]
pub(crate) struct Usage {
    pub(crate) input: u64,
    pub(crate) output: u64,
    pub(crate) total: u64,
    pub(crate) cached: Option<u64>,
    pub(crate) reasoning: Option<u64>,
}

/// The provider for a turn. `model` is a command-line choice, which wins
/// over [`MODEL_VARIABLE`]. The script named by its variable wins over
/// both. Every error is one line for stderr and means exit code 2: no
/// model, an invalid setting or no usable key.
pub(crate) fn choose(model: Option<&str>) -> Result<Provider, String> {
    if let Some(replies) = script::load()? {
        return Ok(Provider::Script {
            replies,
            next: 0,
            missing: None,
        });
    }
    let model = match model {
        Some(model) => checked(model, "--model")?,
        None => match std::env::var_os(MODEL_VARIABLE).filter(|model| !model.is_empty()) {
            Some(model) => checked(model.to_str().unwrap_or(""), MODEL_VARIABLE)?,
            None => return Err(NO_MODEL.into()),
        },
    };
    let key = Key::from_env().map_err(|failure| format!("{failure}."))?;
    let mut provider = Responses::new(model.clone(), key);
    if let Some(endpoint) = std::env::var_os(ENDPOINT_VARIABLE).filter(|url| !url.is_empty()) {
        provider = endpoint
            .to_str()
            .ok_or(Failure::Endpoint)
            .and_then(|url| provider.endpoint(url))
            .map_err(|failure| format!("Invalid {ENDPOINT_VARIABLE}: {failure}."))?;
    }
    Ok(Provider::Responses { provider, model })
}

/// A model id is 1 to [`MODEL_LIMIT`] visible ASCII characters. The
/// rejected value is not repeated, in case it was meant as the prompt.
fn checked(model: &str, source: &str) -> Result<String, String> {
    if model.is_empty()
        || model.len() > MODEL_LIMIT
        || !model.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(format!(
            "Invalid {source}: a model id is 1 to {MODEL_LIMIT} visible ASCII characters."
        ));
    }
    Ok(model.to_owned())
}

impl Provider {
    /// Ties requests to a session, so a provider can reuse its cache for
    /// the shared prefix.
    pub(crate) fn session(self, id: &str) -> Provider {
        match self {
            Provider::Responses { provider, model } => Provider::Responses {
                provider: provider.cache_key(id),
                model,
            },
            script => script,
        }
    }

    /// Runs one step of `Turn::run_steps`.
    pub(crate) fn step(
        &mut self,
        runtime: &Runtime,
        request: &Request<'_>,
        stream: &mut Stream<'_>,
    ) -> Result<(), Stop> {
        match self {
            Provider::Script {
                replies,
                next,
                missing,
            } => {
                *missing = None;
                *next += 1;
                match replies.get(*next - 1) {
                    Some(steps) => axio_core::script::play(steps, stream),
                    None => {
                        *missing = Some(*next);
                        Err(Stop::Provider)
                    }
                }
            }
            Provider::Responses { provider, .. } => provider.step(runtime, request, stream),
        }
    }

    pub(crate) fn name(&self) -> &'static str {
        match self {
            Provider::Script { .. } => "script",
            Provider::Responses { .. } => "openai",
        }
    }

    pub(crate) fn model(&self) -> Option<&str> {
        match self {
            Provider::Script { .. } => None,
            Provider::Responses { model, .. } => Some(model),
        }
    }

    /// Usage of the latest turn, or `None` when no reply reported any.
    pub(crate) fn usage(&self) -> Option<Usage> {
        let Provider::Responses { provider, .. } = self else {
            return None;
        };
        let add = |sum: Option<u64>, part: Option<u64>| match (sum, part) {
            (Some(sum), Some(part)) => Some(sum.saturating_add(part)),
            (sum, part) => sum.or(part),
        };
        provider
            .usage()
            .iter()
            .flatten()
            .fold(None, |sum: Option<Usage>, reply| {
                let sum = sum.unwrap_or_default();
                Some(Usage {
                    input: sum.input.saturating_add(reply.input),
                    output: sum.output.saturating_add(reply.output),
                    total: sum.total.saturating_add(reply.total),
                    cached: add(sum.cached, reply.cached),
                    reasoning: add(sum.reasoning, reply.reasoning),
                })
            })
    }

    /// Why the latest step ended the turn with `Stop::Provider`, as one
    /// line for the user. It never holds a key, header or response body.
    pub(crate) fn failure(&self) -> Option<String> {
        match self {
            Provider::Script { missing, .. } => {
                missing.map(|step| format!("The script has no reply for request {step}."))
            }
            Provider::Responses { provider, .. } => provider.failure().map(explain),
        }
    }
}

fn explain(failure: Failure) -> String {
    let Failure::Status { status, class } = failure else {
        return format!("The provider failed: {failure}.");
    };
    match class {
        Class::Authentication => {
            format!("The provider refused the API key in {KEY_VARIABLE} (status {status}).")
        }
        Class::RateLimit => {
            format!("The provider's rate limit was reached (status {status}). Try again later.")
        }
        Class::Quota => format!("The provider account has no quota left (status {status})."),
        Class::ContextLength => {
            format!("The conversation is too long for the model (status {status}).")
        }
        Class::Invalid => format!(
            "The provider rejected the request (status {status}). Check that the model id is \
             right."
        ),
        Class::Overloaded => {
            format!("The provider is overloaded (status {status}). Try again later.")
        }
        Class::Server => {
            format!("The provider had a server error (status {status}). Try again later.")
        }
        _ => format!("The provider answered with status {status}."),
    }
}
