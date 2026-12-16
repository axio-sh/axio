//! The provider for a turn: the development script when one is named,
//! otherwise the provider of the configured model. A model id with the
//! prefix `anthropic:` runs on Anthropic Messages, and one with the prefix
//! `openai:` on OpenAI Responses. The explicit `chatgpt:` route uses a
//! signed-in plan. An id `NAME:MODEL` whose `NAME` is an
//! endpoint in the user's settings runs on Chat Completions at that
//! endpoint, and only for a model it lists. Any other `NAME:MODEL` is
//! refused before a key is read or a request sent, and an id without a
//! colon runs on OpenAI Responses. [`route`] is that reading, shared by
//! launch, `/model`, `axio models` and `axio doctor`. [`choose`] is the
//! one entry point, shared by every command that runs turns. It reads only the settings and the environment, so a
//! command calls it before it reads or creates anything else.
//!
//! A built-in provider's key goes only to its official endpoint. The
//! development endpoints that replace them, for tests and local
//! development, take their key from [`DEV_KEY_VARIABLE`] alone, so no
//! cloud key reaches a test server.
//!
//! A built-in provider's model is looked up in the model registry when it
//! is chosen, so its prices are at hand for every reply. An endpoint from
//! the user's settings has no registry entry: what its model costs is
//! unknown, as it may be any model.
//!
//! The reasoning level the settings choose is applied as the provider is
//! chosen, and again whenever the interactive session changes it. A level
//! is sent only to a model whose levels the registry records, or an
//! endpoint that lists them, clamped to the nearest it has.

use std::fs::File;
use std::io::Read;

use axio_core::{Request, Stop, Stream};
use axio_runtime::Runtime;
use axio_runtime::models::{self, Catalogue, Model};
use axio_runtime::provider::anthropic::{self, Messages};
use axio_runtime::provider::chat::Chat;
use axio_runtime::provider::{
    Class, Failure, KEY_VARIABLE, Key, MAX_OUTPUT_TOKENS, Responses, Retry, check_endpoint,
};
use axio_runtime::reasoning::{self, Applied, Level};
use axio_runtime::settings::{self, Endpoint, Entry, Layer, MODEL_LIMIT, Settings};
use axio_runtime::shell::Environment;
use axio_runtime::usage::{Spent, Usage};

mod retry;
mod script;

pub(crate) use retry::retrying;

/// Names the model over the settings files and below the flag. A working
/// name.
pub(crate) const MODEL_VARIABLE: &str = "AXIO_MODEL";
/// Names a compatible Responses endpoint instead of the official one, for
/// development. A working name.
const ENDPOINT_VARIABLE: &str = "AXIO_DEV_OPENAI_ENDPOINT";
/// Names a compatible Messages endpoint instead of the official one, for
/// development. A working name.
const ANTHROPIC_ENDPOINT_VARIABLE: &str = "AXIO_DEV_ANTHROPIC_ENDPOINT";
/// Names a compatible Chat Completions endpoint instead of OpenCode Go's,
/// for development. A working name.
const GO_ENDPOINT_VARIABLE: &str = "AXIO_DEV_OPENCODE_GO_ENDPOINT";
/// Holds the key for a development endpoint, which never receives a cloud
/// provider's key. A working name.
pub(crate) const DEV_KEY_VARIABLE: &str = "AXIO_DEV_KEY";
/// Names a model catalogue that replaces the bundled one, for tests and
/// development. A working name.
const MODELS_VARIABLE: &str = "AXIO_DEV_MODELS";

/// The model id prefix that selects Anthropic Messages.
const ANTHROPIC: &str = "anthropic:";
/// The model id prefix that selects OpenAI Responses, as no prefix does.
const OPENAI: &str = "openai:";
const CHATGPT: &str = "chatgpt:";
const GO: &str = "opencode-go:";
const GO_KEY: &str = "OPENCODE_GO_API_KEY";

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
        /// The key source, absent for ChatGPT plan access.
        variable: Option<&'static str>,
        /// The model's registry entry, if it has one.
        known: Option<Model>,
        applied: Applied,
    },
    Messages {
        provider: Messages,
        model: String,
        variable: &'static str,
        known: Option<Model>,
        applied: Applied,
    },
    Chat {
        provider: Chat,
        model: String,
        /// The endpoint's name in the user's settings.
        endpoint: String,
        /// The variable the key came from, if the endpoint has one.
        variable: Option<String>,
        /// The reasoning levels the endpoint lists, if it lists them.
        levels: Option<Vec<Level>>,
        /// The context window the user gave the model, if any.
        window: Option<u64>,
        applied: Applied,
    },
}

/// No level asked for and none sent.
const UNSET: Applied = Applied {
    requested: None,
    sent: None,
};
/// The output limit at the two highest levels, where reasoning can take
/// much of the reply, when the model allows that many.
const REASONING_OUTPUT: u32 = 65_536;

/// The provider for a turn, for the model setting that applies, from the
/// highest layer that sets one, at the reasoning level the settings
/// choose. The script named by its variable wins over any model. Every
/// error is one line for stderr and means exit code 2: no model, an
/// invalid setting or no usable key.
pub(crate) fn choose(settings: &Settings) -> Result<Provider, String> {
    select(settings).map_err(|e| e.message())
}

/// Only an absent official key can be supplied in the interactive picker.
/// Malformed keys and store failures must still stop startup.
pub(crate) enum SelectionError {
    MissingKey(&'static str, &'static str),
    Other(String),
}

impl From<String> for SelectionError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

impl SelectionError {
    fn message(self) -> String {
        match self {
            Self::MissingKey(provider, variable) => format!(
                "{variable} is not set to a usable API key. Run {} auth set {provider} in your shell.",
                crate::launcher::name()
            ),
            Self::Other(message) => message,
        }
    }
}

pub(crate) fn select(settings: &Settings) -> Result<Provider, SelectionError> {
    let mut provider = pick(settings)?;
    provider.set_reasoning(settings.reasoning());
    Ok(provider)
}

fn pick(settings: &Settings) -> Result<Provider, SelectionError> {
    if let Some(replies) = script::load()? {
        return Ok(Provider::Script {
            replies,
            next: 0,
            missing: None,
        });
    }
    let Some(model) = settings.model() else {
        return Err(NO_MODEL.to_owned().into());
    };
    // A file's model was checked when it was read; a flag or variable is
    // checked here, so the error names it. The value is not repeated, in
    // case it was meant as the prompt.
    let given = model.value.as_str().unwrap_or("");
    let source = source(model);
    if !settings::valid_model(given) {
        return Err(format!(
            "Invalid {source}: a model id is 1 to {MODEL_LIMIT} visible ASCII characters."
        )
        .into());
    }
    match route(given, settings, &source)? {
        Route::OpenAi(id) => openai(id),
        Route::ChatGpt(id) => {
            let session = crate::saved::chatgpt()?
                .session(id)
                .map_err(str::to_owned)?;
            Ok(Provider::Responses {
                provider: Responses::chatgpt(session),
                model: id.to_owned(),
                variable: None,
                known: None,
                applied: UNSET,
            })
        }
        Route::Anthropic(id) => anthropic(id),
        Route::Go(id) => go(id),
        Route::Endpoint { name, id } => {
            let endpoint = settings
                .endpoint(name)
                .ok_or_else(|| unknown(name, given, &source))?;
            chat(endpoint, name, id, &source).map_err(Into::into)
        }
    }
}

fn go(id: &str) -> Result<Provider, SelectionError> {
    let (key, variable, url) = built_in(PROVIDER_GO, GO_KEY, GO_ENDPOINT_VARIABLE)?;
    let mut provider = Chat::opencode_go(id, key)
        .map_err(|failure| format!("Invalid OpenCode Go model: {failure}."))?;
    if let Some(url) = url {
        provider = provider
            .endpoint(&url)
            .map_err(|failure| format!("Invalid {GO_ENDPOINT_VARIABLE}: {failure}."))?;
    }
    Ok(Provider::Chat {
        provider,
        model: id.to_owned(),
        endpoint: PROVIDER_GO.to_owned(),
        variable: Some(variable.to_owned()),
        levels: None,
        window: None,
        applied: UNSET,
    })
}

fn anthropic(id: &str) -> Result<Provider, SelectionError> {
    let model = id.to_owned();
    let (key, variable, url) = built_in(
        PROVIDER_ANTHROPIC,
        anthropic::KEY_VARIABLE,
        ANTHROPIC_ENDPOINT_VARIABLE,
    )?;
    let mut provider = Messages::new(model.clone(), key);
    if let Some(url) = url {
        provider = provider
            .endpoint(&url)
            .map_err(|failure| format!("Invalid {ANTHROPIC_ENDPOINT_VARIABLE}: {failure}."))?;
    }
    Ok(Provider::Messages {
        known: lookup(PROVIDER_ANTHROPIC, &model)?,
        provider,
        model,
        variable,
        applied: UNSET,
    })
}

fn openai(id: &str) -> Result<Provider, SelectionError> {
    let model = id.to_owned();
    let (key, variable, url) = built_in(PROVIDER_OPENAI, KEY_VARIABLE, ENDPOINT_VARIABLE)?;
    let mut provider = Responses::new(model.clone(), key);
    if let Some(url) = url {
        provider = provider
            .endpoint(&url)
            .map_err(|failure| format!("Invalid {ENDPOINT_VARIABLE}: {failure}."))?;
    }
    Ok(Provider::Responses {
        known: lookup(PROVIDER_OPENAI, &model)?,
        provider,
        model,
        variable: Some(variable),
        applied: UNSET,
    })
}

/// The registry entry for `id` of a built-in provider.
fn lookup(provider: &str, id: &str) -> Result<Option<Model>, String> {
    if !is_set(MODELS_VARIABLE) {
        let catalogue = models::bundled()
            .map_err(|error| format!("The bundled model catalogue is invalid: {error}."))?;
        return Ok(catalogue.find(provider, id).cloned());
    }
    Ok(catalogue()?.find(provider, id).cloned())
}

/// The model registry: the bundled catalogue unless [`MODELS_VARIABLE`]
/// names another, which must be one this version can read.
pub(crate) fn catalogue() -> Result<Catalogue, String> {
    let Some(path) = std::env::var_os(MODELS_VARIABLE).filter(|path| !path.is_empty()) else {
        let catalogue = models::bundled()
            .cloned()
            .map_err(|error| format!("The bundled model catalogue is invalid: {error}."))?;
        return Ok(with_go(catalogue));
    };
    let invalid =
        |problem: String| format!("{MODELS_VARIABLE} must name a model catalogue, but {problem}.");
    let file =
        File::open(&path).map_err(|error| invalid(format!("it could not be opened ({error})")))?;
    let mut text = String::new();
    file.take(CATALOGUE_LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(|error| invalid(format!("it could not be read ({error})")))?;
    if text.len() as u64 > CATALOGUE_LIMIT {
        return Err(invalid("it is over 1 MiB".into()));
    }
    Catalogue::parse(&text).map_err(|error| invalid(error.to_string()))
}

/// OpenCode Go models the picker offers, as Go's own model list names
/// them. Other Go ids work by name. Their windows and prices are not
/// recorded, so none is given.
const GO_MODELS: [&str; 3] = ["kimi-k3", "deepseek-v4.1-flash", "deepseek-v4-pro"];

/// `catalogue` with each of [`GO_MODELS`] it does not already list.
fn with_go(mut catalogue: Catalogue) -> Catalogue {
    for id in GO_MODELS {
        if catalogue.find("opencode-go", id).is_some() {
            continue;
        }
        catalogue.models.push(Model {
            provider: "opencode-go".into(),
            id: id.into(),
            aliases: vec![],
            context_window: None,
            max_input: None,
            max_output: None,
            input: None,
            limits: None,
            prices: None,
            reasoning: None,
        });
    }
    catalogue
}

/// The variable a built-in provider's key comes from: its own, or the
/// development key while its development endpoint is set. Only whether
/// that endpoint is set is read.
pub(crate) fn key_variable(provider: &str) -> Option<&'static str> {
    let (variable, endpoint) = match provider {
        PROVIDER_GO => (GO_KEY, GO_ENDPOINT_VARIABLE),
        PROVIDER_OPENAI => (KEY_VARIABLE, ENDPOINT_VARIABLE),
        PROVIDER_ANTHROPIC => (anthropic::KEY_VARIABLE, ANTHROPIC_ENDPOINT_VARIABLE),
        _ => return None,
    };
    Some(if is_set(endpoint) {
        DEV_KEY_VARIABLE
    } else {
        variable
    })
}

/// Where a model setting sends its requests, and the model id there.
#[derive(Debug, PartialEq)]
pub(crate) enum Route<'a> {
    OpenAi(&'a str),
    ChatGpt(&'a str),
    Anthropic(&'a str),
    Go(&'a str),
    /// One of the user's endpoints, by name, which may have been ignored
    /// for a mistake.
    Endpoint {
        name: &'a str,
        id: &'a str,
    },
}

impl Route<'_> {
    /// The provider's name: a built-in one or the endpoint's.
    pub(crate) fn provider(&self) -> &str {
        match self {
            Route::OpenAi(_) => PROVIDER_OPENAI,
            Route::ChatGpt(_) => "chatgpt",
            Route::Anthropic(_) => PROVIDER_ANTHROPIC,
            Route::Go(_) => PROVIDER_GO,
            Route::Endpoint { name, .. } => name,
        }
    }

    pub(crate) fn id(&self) -> &str {
        match self {
            Route::OpenAi(id) | Route::ChatGpt(id) | Route::Anthropic(id) | Route::Go(id) => id,
            Route::Endpoint { id, .. } => id,
        }
    }

    /// The model as `PROVIDER:ID`.
    pub(crate) fn spec(&self) -> String {
        format!("{}:{}", self.provider(), self.id())
    }
}

/// Reads the model setting `given`, from `source`: `openai:`,
/// `anthropic:` or `opencode-go:` and an id, which may itself hold a
/// colon, `NAME:ID` for an endpoint in the user's settings, or an id
/// without a colon for OpenAI. Any other `NAME:ID` is refused, so a
/// mistyped or unconfigured provider never sends its id to OpenAI.
pub(crate) fn route<'a>(
    given: &'a str,
    settings: &Settings,
    source: &str,
) -> Result<Route<'a>, String> {
    route_with(given, source, |name| settings.endpoint(name).is_some())
}

pub(crate) fn route_with<'a>(
    given: &'a str,
    source: &str,
    has_endpoint: impl FnOnce(&str) -> bool,
) -> Result<Route<'a>, String> {
    if given.starts_with(':') {
        return Err(format!("{source} has a missing provider before the colon."));
    }
    if let Some((_, "")) = given.split_once(':') {
        return Err(format!("{source} needs a model id after the colon."));
    }
    if let Some(id) = given.strip_prefix(OPENAI) {
        return Ok(Route::OpenAi(id));
    }
    if let Some(id) = given.strip_prefix(ANTHROPIC) {
        return Ok(Route::Anthropic(id));
    }
    if let Some(id) = given.strip_prefix(GO) {
        return Ok(Route::Go(id));
    }
    match given.split_once(':') {
        None => Ok(Route::OpenAi(given)),
        Some(("chatgpt", id)) => {
            if has_endpoint("chatgpt") {
                return Err("A custom endpoint named chatgpt conflicts with ChatGPT sign-in. Rename it before choosing a chatgpt: model.".into());
            }
            Ok(Route::ChatGpt(id))
        }
        Some((name, id)) if has_endpoint(name) => Ok(Route::Endpoint { name, id }),
        Some((name, _)) => Err(unknown(name, given, source)),
    }
}

/// The refusal of `given`, from `source`, whose provider `name` is
/// neither built in nor one of the user's endpoints. Model ids are not
/// secret, so it shows how to keep `given` as an OpenAI id.
fn unknown(name: &str, given: &str, source: &str) -> String {
    format!(
        "{source} names an unknown provider, {name}. Use openai:, anthropic:, opencode-go: or \
         an endpoint from your user settings. To keep a model ID that contains a colon, write \
         {OPENAI}{given}."
    )
}

/// Where a model setting came from, as its errors name it.
pub(crate) fn source(entry: &Entry) -> String {
    match (entry.layer, &entry.file) {
        (Layer::Flag, _) => "--model".to_owned(),
        (Layer::Environment, _) => MODEL_VARIABLE.to_owned(),
        (_, Some(file)) => format!("model in {file}"),
        (_, None) => "model".to_owned(),
    }
}

/// The variable for the development script that answers every request.
pub(crate) const SCRIPT_VARIABLE: &str = script::VARIABLE;

/// Whether the environment variable `name` is set and not empty.
pub(crate) fn is_set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| !value.is_empty())
}

/// Whether the development script answers every request, whatever the
/// model.
pub(crate) fn scripted() -> bool {
    is_set(script::VARIABLE)
}

const CATALOGUE_LIMIT: u64 = 1 << 20;
pub(crate) const PROVIDER_OPENAI: &str = "openai";
pub(crate) const PROVIDER_ANTHROPIC: &str = "anthropic";
const PROVIDER_GO: &str = "opencode-go";

/// The key for a built-in `provider`, the variable it came from and the
/// development endpoint, if one is set. With a development endpoint, which
/// is checked first, the key comes only from [`DEV_KEY_VARIABLE`];
/// otherwise from the provider's own variable, for its official endpoint.
fn built_in(
    provider: &'static str,
    variable: &'static str,
    endpoint_variable: &str,
) -> Result<(Key, &'static str, Option<String>), SelectionError> {
    let Some(url) = endpoint(endpoint_variable)? else {
        let (key, source) = official_key(provider, variable)?;
        return Ok((key, source, None));
    };
    check_endpoint(&url).map_err(|failure| format!("Invalid {endpoint_variable}: {failure}."))?;
    Ok((key(DEV_KEY_VARIABLE)?, DEV_KEY_VARIABLE, Some(url)))
}

/// A malformed explicit key must not silently switch accounts.
fn official_key(
    provider: &'static str,
    variable: &'static str,
) -> Result<(Key, &'static str), SelectionError> {
    if is_set(variable) {
        return Ok((key(variable)?, variable));
    }
    let Some(value) = crate::saved::get(provider)? else {
        return Err(SelectionError::MissingKey(provider, variable));
    };
    let key = Key::new(value).map_err(|_| format!("The saved {provider} key is unusable."))?;
    Ok((key, "the saved credentials"))
}

/// A development endpoint and a custom endpoint never use a stored key.
pub(crate) fn has_saved_key(provider: &str) -> bool {
    key_variable(provider).is_some_and(|variable| variable != DEV_KEY_VARIABLE && !is_set(variable))
        && crate::saved::contains(provider)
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
        window: endpoint.window(id),
        endpoint: endpoint.name,
        variable: endpoint.key_variable,
        levels: endpoint.reasoning,
        applied: UNSET,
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
                known,
                applied,
            } => Provider::Responses {
                provider: provider.cache_key(id),
                model,
                variable,
                known,
                applied,
            },
            Provider::Chat {
                provider,
                model,
                endpoint,
                variable,
                levels,
                window,
                applied,
            } => Provider::Chat {
                provider: provider.session(id),
                model,
                endpoint,
                variable,
                levels,
                window,
                applied,
            },
            // The Messages API has no cache key;
            // a cache follows the request prefix alone.
            other => other,
        }
    }

    /// Runs one step of `Turn::run_steps`, telling `notice` before each
    /// wait to send its request again.
    pub(crate) fn step(
        &mut self,
        runtime: &Runtime,
        request: &Request<'_>,
        stream: &mut Stream<'_>,
        notice: &mut dyn FnMut(&Retry),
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
            Provider::Responses { provider, .. } => {
                provider.step_with(runtime, request, stream, notice)
            }
            Provider::Messages { provider, .. } => {
                provider.step_with(runtime, request, stream, notice)
            }
            Provider::Chat { provider, .. } => provider.step_with(runtime, request, stream, notice),
        }
    }

    /// The built-in provider's name, or the endpoint's.
    pub(crate) fn name(&self) -> &str {
        match self {
            Provider::Script { .. } => "script",
            Provider::Responses { provider, .. } if provider.uses_plan() => "chatgpt",
            Provider::Responses { .. } => PROVIDER_OPENAI,
            Provider::Messages { .. } => PROVIDER_ANTHROPIC,
            Provider::Chat { endpoint, .. } => endpoint,
        }
    }

    /// The model as the model setting names it: `openai:ID`,
    /// `anthropic:ID` or `NAME:ID` for an endpoint. `None` for the script.
    pub(crate) fn spec(&self) -> Option<String> {
        Some(format!("{}:{}", self.name(), self.model()?))
    }

    pub(crate) fn model(&self) -> Option<&str> {
        match self {
            Provider::Script { .. } => None,
            Provider::Responses { model, .. }
            | Provider::Messages { model, .. }
            | Provider::Chat { model, .. } => Some(model),
        }
    }

    /// The model's registry entry: its limits, input kinds and prices.
    /// `None` for the script, an endpoint's model and a model the registry
    /// does not know.
    pub(crate) fn known(&self) -> Option<&Model> {
        match self {
            Provider::Responses { known, .. } | Provider::Messages { known, .. } => known.as_ref(),
            Provider::Script { .. } | Provider::Chat { .. } => None,
        }
    }

    /// The reasoning levels the model accepts, in increasing order, as the
    /// registry records them for a built-in provider's model or the
    /// endpoint lists them. `None` when they are unknown, as they are for
    /// an Anthropic model whose way of thinking the registry lacks.
    pub(crate) fn levels(&self) -> Option<&[Level]> {
        match self {
            Provider::Script { .. } => None,
            Provider::Responses { known, .. } => Some(&known.as_ref()?.reasoning.as_ref()?.levels),
            Provider::Messages { known, .. } => {
                let recorded = known.as_ref()?.reasoning.as_ref()?;
                (recorded.levels.is_empty() || recorded.thinking.is_some())
                    .then_some(&recorded.levels)
            }
            Provider::Chat { levels, .. } => levels.as_deref(),
        }
    }

    /// The level the model uses when a request sends none, where the
    /// registry records it.
    pub(crate) fn default_level(&self) -> Option<Level> {
        self.levels()?;
        self.known()?.reasoning.as_ref()?.default
    }

    /// The level asked for and the level requests carry.
    pub(crate) fn applied(&self) -> Applied {
        match self {
            Provider::Script { .. } => UNSET,
            Provider::Responses { applied, .. }
            | Provider::Messages { applied, .. }
            | Provider::Chat { applied, .. } => *applied,
        }
    }

    /// Asks for `requested` from the next request on, or the model's own
    /// level with `None`, and returns what applies.
    pub(crate) fn set_reasoning(&mut self, requested: Option<Level>) -> Applied {
        let applied = reasoning::apply(requested, self.levels());
        self.send(applied.sent);
        match self {
            Provider::Script { .. } => {}
            Provider::Responses { applied: slot, .. }
            | Provider::Messages { applied: slot, .. }
            | Provider::Chat { applied: slot, .. } => *slot = applied,
        }
        applied
    }

    /// Sends later requests at `sent`, a level the model accepts, or at
    /// the model's own with `None`. At the two highest levels the output
    /// limit grows, since reasoning counts toward it.
    fn send(&mut self, sent: Option<Level>) {
        let raised = sent >= Some(Level::Xhigh);
        let limit = |default: u32, known: &Option<Model>| match known {
            Some(known) if raised => {
                let most = known
                    .max_output
                    .map_or(u64::from(REASONING_OUTPUT), |most| {
                        most.min(u64::from(REASONING_OUTPUT))
                    });
                default.max(most as u32)
            }
            _ => default,
        };
        match self {
            Provider::Script { .. } => {}
            Provider::Responses {
                provider, known, ..
            } => {
                provider.set_effort(sent);
                provider.set_max_output_tokens(limit(MAX_OUTPUT_TOKENS, known));
            }
            Provider::Messages {
                provider, known, ..
            } => {
                let thinking = known
                    .as_ref()
                    .and_then(|known| known.reasoning.as_ref()?.thinking);
                provider.set_level(sent.zip(thinking));
                provider.set_max_tokens(limit(anthropic::MAX_TOKENS, known));
            }
            Provider::Chat { provider, .. } => {
                provider.set_effort(sent);
                // Only OpenCode Go's requests carry one. Every model Go
                // lists accepts the raised limit.
                provider.set_output_limit(if raised {
                    REASONING_OUTPUT
                } else {
                    MAX_OUTPUT_TOKENS
                });
            }
        }
    }

    /// Sends the next requests as a compaction's summary request with
    /// `true`, and as the turn's again with `false`. A summary request
    /// reasons at the turn's level up to high: the highest level the model
    /// has at or below both. A summary is bounded writing, so the two
    /// highest levels, and the larger output limit they bring, would make
    /// every compaction dearer for little gain.
    pub(crate) fn summarising(&mut self, on: bool) {
        let sent = self.applied().sent;
        let level = match (on, self.levels()) {
            (true, Some(levels)) => sent.and_then(|sent| {
                let most = sent.min(Level::High);
                levels.iter().copied().filter(|level| *level <= most).max()
            }),
            _ => sent,
        };
        self.send(level);
    }

    /// The most output tokens the next request asks for, or `None` where
    /// the server decides.
    fn output_limit(&self) -> Option<u32> {
        match self {
            Provider::Responses { provider, .. } => {
                (!provider.uses_plan()).then(|| provider.output_limit())
            }
            Provider::Messages { provider, .. } => Some(provider.output_limit()),
            Provider::Chat { provider, .. } => provider.output_limit(),
            Provider::Script { .. } => None,
        }
    }

    /// The user's compaction threshold for the model, from the highest
    /// layer that sets one.
    pub(crate) fn threshold_setting(&self, settings: &Settings) -> Option<u64> {
        settings
            .thresholds()
            .into_iter()
            .rev()
            .find(|(id, _)| self.named(id))
            .map(|(_, tokens)| tokens)
    }

    /// The context use over which a turn compacts before its next
    /// request: `setting`, the user's threshold for the model, or else the
    /// registry's for the output limit the turn's requests ask for at their
    /// reasoning level, or for an endpoint's model the one its window
    /// gives. A summary request asks for no more. `None` for a model with
    /// none of these, which never compacts on its own.
    pub(crate) fn threshold(&self, setting: Option<u64>) -> Option<u64> {
        if setting.is_some() {
            return setting;
        }
        if let Provider::Chat { window, .. } = self {
            return window_threshold((*window)?);
        }
        let reply = self.output_limit()?;
        self.known()?.threshold(u64::from(reply))
    }

    /// The model's context window in tokens: the registry's for a
    /// built-in provider's model, or the one the user gave an endpoint's
    /// model. `None` when neither knows it.
    pub(crate) fn window(&self) -> Option<u64> {
        match self {
            Provider::Script { .. } => None,
            Provider::Responses { known, .. } | Provider::Messages { known, .. } => {
                known.as_ref()?.context_window
            }
            Provider::Chat { window, .. } => *window,
        }
    }

    /// The latest step's failure when the provider refused its request as
    /// too long for the model before any of the reply arrived.
    pub(crate) fn too_long(&self) -> Option<Failure> {
        let failure = match self {
            Provider::Script { .. } => None,
            Provider::Responses { provider, .. } => provider.failure(),
            Provider::Messages { provider, .. } => provider.failure(),
            Provider::Chat { provider, .. } => provider.failure(),
        };
        failure.filter(|failure| failure.is_context_length())
    }

    /// Whether `id`, as the model setting takes it, names this model.
    fn named(&self, id: &str) -> bool {
        let (provider, id) = if let Some(id) = id.strip_prefix(ANTHROPIC) {
            (PROVIDER_ANTHROPIC, id)
        } else if let Some(id) = id.strip_prefix(CHATGPT) {
            ("chatgpt", id)
        } else if let Some(id) = id.strip_prefix(OPENAI) {
            (PROVIDER_OPENAI, id)
        } else {
            match (self, id.split_once(':')) {
                (Provider::Chat { endpoint, .. }, Some((name, id))) if name == endpoint => {
                    (name, id)
                }
                _ => (PROVIDER_OPENAI, id),
            }
        };
        provider == self.name()
            && (self.model() == Some(id)
                || self.known().is_some_and(|known| {
                    known.id == id || known.aliases.iter().any(|alias| alias == id)
                }))
    }

    /// The latest reply, for `purpose`: the usage it reported and its
    /// estimated cost. Call it after a step that returned `Ok`. `None` for
    /// the script, which has no model.
    pub(crate) fn spent(&self, purpose: &str) -> Option<Spent> {
        let usage = match self {
            Provider::Script { .. } => return None,
            Provider::Responses { provider, .. } => {
                provider.usage().last().copied().flatten().map(Usage::from)
            }
            Provider::Messages { provider, .. } => {
                provider.usage().last().copied().flatten().map(Usage::from)
            }
            Provider::Chat { provider, .. } => {
                provider.usage().last().copied().flatten().map(Usage::from)
            }
        };
        Some(Spent {
            purpose: purpose.into(),
            provider: self.name().into(),
            model: self.model()?.into(),
            cost: usage
                .zip(self.known())
                .and_then(|(usage, known)| known.cost(&usage)),
            usage,
        })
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
            } => provider.failure().map(|failure| {
                if provider.uses_plan() {
                    explain_plan(failure, provider.attempts())
                } else {
                    explain(failure, *variable, provider.attempts())
                }
            }),
            Provider::Messages {
                provider, variable, ..
            } => (provider.failure()).map(|f| explain(f, Some(variable), provider.attempts())),
            Provider::Chat {
                provider, variable, ..
            } => (provider.failure()).map(|f| explain(f, variable.as_deref(), provider.attempts())),
        }
    }
}

fn explain_plan(failure: Failure, attempts: u32) -> String {
    match failure {
        Failure::PlanResponse { .. } => {
            format!("{failure}. Try another ChatGPT model with /model or try again later.")
        }
        Failure::ChatGpt(message) => crate::launcher::hint(message).into_owned(),
        Failure::Status { status: 401, .. } => {
            crate::launcher::hint("ChatGPT authentication failed. Run axio auth login chatgpt.")
                .into_owned()
        }
        Failure::Status { status: 403, .. } => {
            "ChatGPT plan access is unavailable for this account, workspace or policy.".into()
        }
        Failure::Status { status: 429, .. }
        | Failure::Busy {
            class: Class::RateLimit,
        } => "Review your ChatGPT plan and app limits at https://chatgpt.com/settings/usage".into(),
        _ => explain(failure, None, attempts),
    }
}

/// The threshold for an endpoint's model with a `window` the user gave:
/// nine tenths of the window less room for a reply. The endpoint's server
/// decides how long a reply may be, so the room is a quarter of the
/// window, at most the output limit the built-in providers ask for.
fn window_threshold(window: u64) -> Option<u64> {
    let reply = (window / 4).min(u64::from(MAX_OUTPUT_TOKENS));
    let threshold = (u128::from(window - reply) * 9 / 10) as u64;
    (threshold > 0).then_some(threshold)
}

/// One line for a failure. `variable` holds the provider's key, if any,
/// and `attempts` how often the request was sent.
fn explain(failure: Failure, variable: Option<&str>, attempts: u32) -> String {
    let after = match attempts {
        0 | 1 => String::new(),
        attempts => format!(" after {attempts} attempts"),
    };
    let (code, class) = match failure {
        Failure::Status { status, class } => (status, class),
        // A limit the stream reported has no status to name.
        Failure::Busy {
            class: Class::RateLimit,
        } => return format!("The provider's rate limit was reached{after}. Try again later."),
        Failure::Busy { .. } => {
            return format!("The provider is overloaded{after}. Try again later.");
        }
        Failure::ContextLength => {
            return "The conversation is too long for the model.".into();
        }
        _ => return format!("The provider failed{after}: {failure}."),
    };
    let status = format!("(status {code}){after}");
    match class {
        Class::Authentication => match variable {
            Some(variable) => format!("The provider refused the API key in {variable} {status}."),
            None => {
                format!("The provider refused the request, which carried no API key {status}.")
            }
        },
        Class::RateLimit => {
            format!("The provider's rate limit was reached {status}. Try again later.")
        }
        Class::Quota => format!("The provider account has no quota left {status}."),
        Class::ContextLength => format!("The conversation is too long for the model {status}."),
        Class::Invalid => {
            format!("The provider rejected the request {status}. Check that the model id is right.")
        }
        Class::Overloaded => format!("The provider is overloaded {status}. Try again later."),
        Class::Server => format!("The provider had a server error {status}. Try again later."),
        _ => format!("The provider answered with status {code}{after}."),
    }
}

#[cfg(test)]
mod tests {
    use axio_runtime::models::Catalogue;

    use super::with_go;

    #[test]
    fn a_non_stream_plan_reply_says_what_came_back_and_keeps_sign_in() {
        let message = super::explain_plan(
            super::Failure::PlanResponse {
                status: 200,
                kind: "JSON",
            },
            1,
        );
        assert!(message.contains("HTTP 200") && message.contains("JSON"));
        assert!(
            message.contains("/model") && !message.contains("auth login"),
            "{message}"
        );
    }

    #[test]
    fn the_picker_offers_the_checked_go_models_once() {
        let bundled = Catalogue::parse(
            r#"{"format": 1, "models": [{"provider": "opencode-go", "id": "kimi-k3"}]}"#,
        )
        .unwrap();
        let catalogue = with_go(bundled);
        let go: Vec<&str> = catalogue
            .models
            .iter()
            .filter(|model| model.provider == "opencode-go")
            .map(|model| model.id.as_str())
            .collect();
        assert_eq!(go, ["kimi-k3", "deepseek-v4.1-flash", "deepseek-v4-pro"]);
        assert!(
            catalogue
                .models
                .iter()
                .all(|model| model.context_window.is_none() && model.prices.is_none())
        );
    }
}
