//! The provider for a turn: the development script when one is named,
//! otherwise the provider of the configured model. A model id with the
//! prefix `anthropic:` runs on Anthropic Messages, and one with the prefix
//! `openai:` on OpenAI Responses. An id `NAME:MODEL` whose `NAME` is an
//! endpoint in the user's settings runs on Chat Completions at that
//! endpoint, and only for a model it lists. Any other id runs on OpenAI
//! Responses. [`choose`] is the one entry point, shared by every command
//! that runs turns. It reads only the settings and the environment, so a
//! command calls it before it reads or creates anything else.
//!
//! A built-in provider's key goes only to its official endpoint. The
//! development endpoints that replace them, for tests and local
//! development, take their key from [`DEV_KEY_VARIABLE`] alone, so no
//! cloud key reaches a test server.

use axio_core::{Request, Stop, Stream};
use axio_runtime::Runtime;
use axio_runtime::provider::anthropic::{self, Messages};
use axio_runtime::provider::chat::Chat;
use axio_runtime::provider::{Class, Failure, KEY_VARIABLE, Key, Responses, check_endpoint};
use axio_runtime::settings::{self, Endpoint, Layer, MODEL_LIMIT, Settings};
use axio_runtime::shell::Environment;

mod script;

/// Names the model over the settings files and below the flag. A working
/// name.
pub(crate) const MODEL_VARIABLE: &str = "AXIO_MODEL";
/// Names a compatible Responses endpoint instead of the official one, for
/// development. A working name.
const ENDPOINT_VARIABLE: &str = "AXIO_DEV_OPENAI_ENDPOINT";
/// Names a compatible Messages endpoint instead of the official one, for
/// development. A working name.
const ANTHROPIC_ENDPOINT_VARIABLE: &str = "AXIO_DEV_ANTHROPIC_ENDPOINT";
/// Holds the key for a development endpoint, which never receives a cloud
/// provider's key. A working name.
const DEV_KEY_VARIABLE: &str = "AXIO_DEV_KEY";

/// The model id prefix that selects Anthropic Messages.
const ANTHROPIC: &str = "anthropic:";
/// The model id prefix that selects OpenAI Responses, as no prefix does.
const OPENAI: &str = "openai:";

pub(crate) const NO_MODEL: &str = "No model is configured. Choose one with --model, AXIO_MODEL or the model \
                        setting, and put an API key in OPENAI_API_KEY, or in ANTHROPIC_API_KEY for \
                        an anthropic: model.";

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
        /// The variable the key came from.
        variable: &'static str,
    },
    Messages {
        provider: Messages,
        model: String,
        variable: &'static str,
    },
    Chat {
        provider: Chat,
        model: String,
        /// The endpoint's name in the user's settings.
        endpoint: String,
        /// The variable the key came from, if the endpoint has one.
        variable: Option<String>,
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

/// The provider for a turn, for the model setting that applies, from the
/// highest layer that sets one. The script named by its variable wins over
/// any model. Every error is one line for stderr and means exit code 2: no
/// model, an invalid setting or no usable key.
pub(crate) fn choose(settings: &Settings) -> Result<Provider, String> {
    if let Some(replies) = script::load()? {
        return Ok(Provider::Script {
            replies,
            next: 0,
            missing: None,
        });
    }
    let Some(model) = settings.model() else {
        return Err(NO_MODEL.into());
    };
    // A file's model was checked when it was read; a flag or variable is
    // checked here, so the error names it. The value is not repeated, in
    // case it was meant as the prompt.
    let given = model.value.as_str().unwrap_or("");
    let source = match (model.layer, &model.file) {
        (Layer::Flag, _) => "--model".to_owned(),
        (Layer::Environment, _) => MODEL_VARIABLE.to_owned(),
        (_, Some(file)) => format!("model in {file}"),
        (_, None) => "model".to_owned(),
    };
    if !settings::valid_model(given) {
        return Err(format!(
            "Invalid {source}: a model id is 1 to {MODEL_LIMIT} visible ASCII characters."
        ));
    }
    if let Some(id) = given.strip_prefix(ANTHROPIC) {
        let model = id.to_owned();
        let (key, variable, url) = built_in(anthropic::KEY_VARIABLE, ANTHROPIC_ENDPOINT_VARIABLE)?;
        let mut provider = Messages::new(model.clone(), key);
        if let Some(url) = url {
            provider = provider
                .endpoint(&url)
                .map_err(|failure| format!("Invalid {ANTHROPIC_ENDPOINT_VARIABLE}: {failure}."))?;
        }
        return Ok(Provider::Messages {
            provider,
            model,
            variable,
        });
    }
    if !given.starts_with(OPENAI)
        && let Some((name, id)) = given.split_once(':')
        && let Some(endpoint) = settings.endpoint(name)
    {
        return chat(endpoint, name, id, &source);
    }
    let model = given.strip_prefix(OPENAI).unwrap_or(given).to_owned();
    let (key, variable, url) = built_in(KEY_VARIABLE, ENDPOINT_VARIABLE)?;
    let mut provider = Responses::new(model.clone(), key);
    if let Some(url) = url {
        provider = provider
            .endpoint(&url)
            .map_err(|failure| format!("Invalid {ENDPOINT_VARIABLE}: {failure}."))?;
    }
    Ok(Provider::Responses {
        provider,
        model,
        variable,
    })
}

/// The key for a built-in provider, the variable it came from and the
/// development endpoint, if one is set. With a development endpoint, which
/// is checked first, the key comes only from [`DEV_KEY_VARIABLE`];
/// otherwise from the provider's own variable, for its official endpoint.
fn built_in(
    variable: &'static str,
    endpoint_variable: &str,
) -> Result<(Key, &'static str, Option<String>), String> {
    let Some(url) = endpoint(endpoint_variable)? else {
        return Ok((key(variable)?, variable, None));
    };
    check_endpoint(&url).map_err(|failure| format!("Invalid {endpoint_variable}: {failure}."))?;
    Ok((key(DEV_KEY_VARIABLE)?, DEV_KEY_VARIABLE, Some(url)))
}

/// The Chat Completions provider for model `id` at the user's endpoint
/// `name`. `source` names where the model was chosen. An endpoint left
/// out for a mistake is refused, not replaced by another provider.
fn chat(
    endpoint: Result<Endpoint, String>,
    name: &str,
    id: &str,
    source: &str,
) -> Result<Provider, String> {
    let endpoint = endpoint.map_err(|file| {
        format!("{source} names endpoint {name}, which was ignored for a mistake in {file}.")
    })?;
    if !endpoint.models.iter().any(|model| model == id) {
        return Err(format!(
            "{source} names a model that endpoint {name} does not list in its models."
        ));
    }
    let key = endpoint.key_variable.as_deref().map(key).transpose()?;
    let provider = match endpoint.local {
        true => Chat::local(&endpoint.base_url, id, key),
        false => Chat::remote(&endpoint.base_url, id, key),
    }
    .map_err(|failure| format!("Invalid endpoint {name}: {failure}."))?;
    Ok(Provider::Chat {
        provider,
        model: id.to_owned(),
        endpoint: endpoint.name,
        variable: endpoint.key_variable,
    })
}

/// The environment for commands: Axio's own without the variables any
/// provider, endpoint or development endpoint takes a key from.
pub(crate) fn environment(settings: &Settings) -> Environment {
    let mut withheld = settings.key_variables();
    withheld.push(DEV_KEY_VARIABLE);
    Environment::inherit(&[]).withhold(&withheld)
}

/// The key in `variable`. The message names the variable, never the value.
fn key(variable: &str) -> Result<Key, String> {
    Key::from_variable(variable).map_err(|_| format!("{variable} is not set to a usable API key."))
}

/// The endpoint in `variable`, when it is set.
fn endpoint(variable: &str) -> Result<Option<String>, String> {
    match std::env::var_os(variable).filter(|url| !url.is_empty()) {
        None => Ok(None),
        Some(url) => url
            .into_string()
            .map(Some)
            .map_err(|_| format!("Invalid {variable}: {}.", Failure::Endpoint)),
    }
}

impl Provider {
    /// Ties requests to a session, so a provider can reuse its cache for
    /// the shared prefix.
    pub(crate) fn session(self, id: &str) -> Provider {
        match self {
            Provider::Responses {
                provider,
                model,
                variable,
            } => Provider::Responses {
                provider: provider.cache_key(id),
                model,
                variable,
            },
            // The Messages and Chat Completions APIs have no cache key;
            // a cache follows the request prefix alone.
            other => other,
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
            Provider::Messages { provider, .. } => provider.step(runtime, request, stream),
            Provider::Chat { provider, .. } => provider.step(runtime, request, stream),
        }
    }

    /// The built-in provider's name, or the endpoint's.
    pub(crate) fn name(&self) -> &str {
        match self {
            Provider::Script { .. } => "script",
            Provider::Responses { .. } => "openai",
            Provider::Messages { .. } => "anthropic",
            Provider::Chat { endpoint, .. } => endpoint,
        }
    }

    pub(crate) fn model(&self) -> Option<&str> {
        match self {
            Provider::Script { .. } => None,
            Provider::Responses { model, .. }
            | Provider::Messages { model, .. }
            | Provider::Chat { model, .. } => Some(model),
        }
    }

    /// Usage of the latest turn, or `None` when no reply reported any.
    pub(crate) fn usage(&self) -> Option<Usage> {
        match self {
            Provider::Script { .. } => None,
            Provider::Responses { provider, .. } => {
                sum(provider.usage().iter().flatten().map(|reply| Usage {
                    input: reply.input,
                    output: reply.output,
                    total: reply.total,
                    cached: reply.cached,
                    reasoning: reply.reasoning,
                }))
            }
            Provider::Messages { provider, .. } => {
                sum(provider.usage().iter().flatten().map(|reply| Usage {
                    input: reply.input,
                    output: reply.output,
                    total: reply.total,
                    cached: reply.cached,
                    reasoning: None,
                }))
            }
            Provider::Chat { provider, .. } => {
                sum(provider.usage().iter().flatten().map(|reply| Usage {
                    input: reply.input,
                    output: reply.output,
                    total: reply.total,
                    cached: reply.cached,
                    reasoning: reply.reasoning,
                }))
            }
        }
    }

    /// Why the latest step ended the turn with `Stop::Provider`, as one
    /// line for the user. It never holds a key, header or response body.
    pub(crate) fn failure(&self) -> Option<String> {
        match self {
            Provider::Script { missing, .. } => {
                missing.map(|step| format!("The script has no reply for request {step}."))
            }
            Provider::Responses {
                provider, variable, ..
            } => provider.failure().map(|f| explain(f, Some(variable))),
            Provider::Messages {
                provider, variable, ..
            } => provider.failure().map(|f| explain(f, Some(variable))),
            Provider::Chat {
                provider, variable, ..
            } => provider.failure().map(|f| explain(f, variable.as_deref())),
        }
    }
}

fn sum(replies: impl Iterator<Item = Usage>) -> Option<Usage> {
    let add = |sum: Option<u64>, part: Option<u64>| match (sum, part) {
        (Some(sum), Some(part)) => Some(sum.saturating_add(part)),
        (sum, part) => sum.or(part),
    };
    replies.fold(None, |sum: Option<Usage>, reply| {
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

/// One line for a failure. `variable` holds the provider's key, if any.
fn explain(failure: Failure, variable: Option<&str>) -> String {
    let Failure::Status { status, class } = failure else {
        return format!("The provider failed: {failure}.");
    };
    match class {
        Class::Authentication => match variable {
            Some(variable) => {
                format!("The provider refused the API key in {variable} (status {status}).")
            }
            None => format!(
                "The provider refused the request, which carried no API key (status {status})."
            ),
        },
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
