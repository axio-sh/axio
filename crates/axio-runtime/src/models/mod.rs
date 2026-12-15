//! The model registry: a versioned catalogue of known models, bundled
//! with the binary, with each model's limits, input kinds and prices.
//! Lookups never touch the network. The catalogue is parsed the first
//! time a command asks for it, so commands that run no model never do.
//!
//! The catalogue is JSON: a `format` number and a list of `models`. Each
//! model names its `provider` and `id`, and may list `aliases`, a
//! `context_window`, `max_input` and `max_output` in tokens, its `input`
//! kinds and, with the page and date they were checked, its `limits` and
//! `prices`. Prices are US dollars per million tokens for `input`,
//! `output`, `cache_read` and `cache_write`, with `cache_write_minutes`
//! for the lifetime the write price buys. `tiers` replace them all for a
//! reply whose input is `above` a number of tokens. A field the catalogue
//! lacks is unknown, never zero, and so is any cost that needs it.
//!
//! `reasoning` lists, with its page and date, the reasoning `levels` the
//! model accepts in increasing order, empty for a model without any, the
//! `default` level it uses when a request names none, where documented,
//! and for an Anthropic model the way it `thinking`s: `adaptive`, steered
//! by an effort, or to a token `budget`. A model without `reasoning` has
//! levels that are unknown, so none is sent.

use std::fmt;
use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::Value;

use crate::reasoning::Level;
use crate::usage::Usage;

/// The catalogue format this build reads. A catalogue in a newer format
/// is refused.
pub const FORMAT: u32 = 1;

/// Input kinds a catalogue may list.
const KINDS: [&str; 5] = ["text", "image", "audio", "video", "pdf"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The catalogue's format is newer than [`FORMAT`].
    Newer { format: u32 },
    /// The catalogue is not well formed, for this reason.
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Newer { format } => write!(
                f,
                "it uses catalogue format {format}, newer than this version's format {FORMAT}"
            ),
            Error::Invalid(problem) => f.write_str(problem),
        }
    }
}

impl std::error::Error for Error {}

/// A parsed catalogue.
#[derive(Clone, Debug)]
pub struct Catalogue {
    pub models: Vec<Model>,
}

/// One model as the catalogue records it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub provider: String,
    pub id: String,
    pub aliases: Vec<String>,
    /// Input and output tokens together.
    pub context_window: Option<u64>,
    pub max_input: Option<u64>,
    pub max_output: Option<u64>,
    /// What the model reads, such as `text` and `image`.
    pub input: Option<Vec<String>>,
    /// Where the limits and input kinds were checked.
    pub limits: Option<Source>,
    pub prices: Option<Prices>,
    pub reasoning: Option<Reasoning>,
}

/// The reasoning levels a model accepts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reasoning {
    /// In increasing order, each once. Empty for a model without levels.
    pub levels: Vec<Level>,
    /// The level the model uses when a request names none, where its
    /// documentation says.
    pub default: Option<Level>,
    /// How an Anthropic model thinks at a level other than off.
    pub thinking: Option<Thinking>,
    pub source: Source,
}

/// How an Anthropic model thinks.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Thinking {
    /// When and how much it decides, steered by an effort.
    Adaptive,
    /// Up to a fixed number of tokens.
    Budget,
}

/// A page of the provider's documentation and the date it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub url: String,
    /// `YYYY-MM-DD`.
    pub checked: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prices {
    pub base: Rates,
    /// In increasing order of `above`.
    pub tiers: Vec<Tier>,
    /// How long a cache write at `cache_write` lasts.
    pub cache_write_minutes: Option<u32>,
    pub source: Source,
}

/// Prices in picodollars per token.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rates {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
}

/// Rates for every token of a reply whose input is over `above` tokens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tier {
    pub above: u64,
    pub rates: Rates,
}

static BUNDLED: OnceLock<Result<Catalogue, Error>> = OnceLock::new();

/// The catalogue built into this binary, parsed on first use.
pub fn bundled() -> Result<&'static Catalogue, &'static Error> {
    BUNDLED
        .get_or_init(|| Catalogue::parse(include_str!("catalogue.json")))
        .as_ref()
}

impl Catalogue {
    /// Parses a catalogue, refusing a newer format before reading
    /// anything else, and anything malformed.
    pub fn parse(text: &str) -> Result<Catalogue, Error> {
        let invalid = |problem: String| Error::Invalid(problem);
        let value: Value = serde_json::from_str(text)
            .map_err(|error| invalid(format!("it is not JSON ({error})")))?;
        let format = value
            .get("format")
            .and_then(Value::as_u64)
            .filter(|&format| format > 0)
            .ok_or_else(|| invalid("it has no format number".into()))?;
        if format > u64::from(FORMAT) {
            return Err(Error::Newer {
                format: u32::try_from(format).unwrap_or(u32::MAX),
            });
        }
        let file: File = serde_json::from_value(value)
            .map_err(|error| invalid(format!("it is malformed ({error})")))?;
        let mut models: Vec<Model> = Vec::with_capacity(file.models.len());
        for entry in file.models {
            let model = entry
                .check()
                .map_err(|problem| invalid(problem.to_owned()))?;
            let names = || std::iter::once(&model.id).chain(&model.aliases);
            if models.iter().any(|other| {
                other.provider == model.provider && names().any(|name| other.answers_to(name))
            }) {
                return Err(invalid(format!(
                    "{}:{} is listed twice",
                    model.provider, model.id
                )));
            }
            models.push(model);
        }
        Ok(Catalogue { models })
    }

    /// The model `id` of `provider`, by id or alias.
    pub fn find(&self, provider: &str, id: &str) -> Option<&Model> {
        self.models
            .iter()
            .find(|model| model.provider == provider && model.answers_to(id))
    }
}

impl Model {
    fn answers_to(&self, name: &str) -> bool {
        self.id == name || self.aliases.iter().any(|alias| alias == name)
    }

    /// The estimated cost of one reply in picodollars, or `None` when a
    /// price it needs is unknown.
    pub fn cost(&self, usage: &Usage) -> Option<u64> {
        self.prices.as_ref()?.cost(usage)
    }

    /// The context use, in tokens, over which Axio compacts before a
    /// request, when a reply may use up to `reply` output tokens: nine
    /// tenths of the room for input. That room is the context window less
    /// the reply, the model's output limit or `reply`, whichever is less,
    /// and at most the model's input limit. A request at the threshold so
    /// has room for its whole reply, and the tenth left absorbs the error
    /// of the estimate and the step that crosses the threshold, so the
    /// summary request, which carries no more than what it replaces, fits
    /// too. `None` without a context window, or with no room left.
    pub fn threshold(&self, reply: u64) -> Option<u64> {
        let window = self.context_window?;
        let reply = self.max_output.map_or(reply, |most| most.min(reply));
        let mut room = window.saturating_sub(reply);
        if let Some(most) = self.max_input {
            room = room.min(most);
        }
        let threshold = (u128::from(room) * 9 / 10) as u64;
        (threshold > 0).then_some(threshold)
    }
}

impl Prices {
    /// The rates for a reply with `input` tokens of input, cache reads
    /// and writes included.
    pub fn rates(&self, input: u64) -> &Rates {
        self.tiers
            .iter()
            .rev()
            .find(|tier| input > tier.above)
            .map_or(&self.base, |tier| &tier.rates)
    }

    pub fn cost(&self, usage: &Usage) -> Option<u64> {
        let rates = self.rates(usage.input);
        // A count the reply did not report is zero only when it could not
        // have been priced differently from plain input.
        let cached = |count: Option<u64>, rate: Option<u64>| match count {
            Some(count) => Some(count),
            None if rate.is_some() && rate != rates.input => None,
            None => Some(0),
        };
        let read = cached(usage.cache_read, rates.cache_read)?;
        let written = cached(usage.cache_write, rates.cache_write)?;
        let plain = usage.input.checked_sub(read)?.checked_sub(written)?;
        let mut sum = 0u128;
        for (count, rate) in [
            (plain, rates.input),
            (read, rates.cache_read),
            (written, rates.cache_write),
            (usage.output, rates.output),
        ] {
            if count > 0 {
                sum += u128::from(count) * u128::from(rate?);
            }
        }
        u64::try_from(sum).ok()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(rename = "format")]
    _format: u32,
    models: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    provider: String,
    id: String,
    #[serde(default)]
    aliases: Vec<String>,
    context_window: Option<u64>,
    max_input: Option<u64>,
    max_output: Option<u64>,
    input: Option<Vec<String>>,
    limits: Option<SourceEntry>,
    prices: Option<PricesEntry>,
    reasoning: Option<ReasoningEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReasoningEntry {
    levels: Vec<String>,
    default: Option<String>,
    thinking: Option<Thinking>,
    source: String,
    checked: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceEntry {
    source: String,
    checked: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PricesEntry {
    input: Option<f64>,
    output: Option<f64>,
    cache_read: Option<f64>,
    cache_write: Option<f64>,
    #[serde(default)]
    tiers: Vec<TierEntry>,
    cache_write_minutes: Option<u32>,
    source: String,
    checked: String,
}

struct RatesEntry {
    input: Option<f64>,
    output: Option<f64>,
    cache_read: Option<f64>,
    cache_write: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TierEntry {
    above: u64,
    input: Option<f64>,
    output: Option<f64>,
    cache_read: Option<f64>,
    cache_write: Option<f64>,
}

impl Entry {
    fn check(self) -> Result<Model, &'static str> {
        let name = |text: &str| {
            !text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic() && b != b':')
        };
        if !name(&self.provider) || !name(&self.id) || !self.aliases.iter().all(|a| name(a)) {
            return Err("a model has an empty or invalid provider, id or alias");
        }
        let limits = [self.context_window, self.max_input, self.max_output];
        if limits.contains(&Some(0)) {
            return Err("a model has a limit of zero tokens");
        }
        if let Some(kinds) = &self.input
            && (kinds.is_empty() || !kinds.iter().all(|kind| KINDS.contains(&kind.as_str())))
        {
            return Err("a model lists an unknown input kind");
        }
        let limited = limits.iter().any(Option::is_some) || self.input.is_some();
        let limits = match (self.limits, limited) {
            (Some(source), _) => Some(source.check()?),
            (None, true) => return Err("a model's limits have no source"),
            (None, false) => None,
        };
        Ok(Model {
            provider: self.provider,
            id: self.id,
            aliases: self.aliases,
            context_window: self.context_window,
            max_input: self.max_input,
            max_output: self.max_output,
            input: self.input,
            limits,
            prices: self.prices.map(PricesEntry::check).transpose()?,
            reasoning: self.reasoning.map(ReasoningEntry::check).transpose()?,
        })
    }
}

impl ReasoningEntry {
    fn check(self) -> Result<Reasoning, &'static str> {
        let levels = self
            .levels
            .iter()
            .map(|name| Level::parse(name))
            .collect::<Option<Vec<Level>>>()
            .ok_or("a model lists an unknown reasoning level")?;
        if !levels.windows(2).all(|pair| pair[0] < pair[1]) {
            return Err("reasoning levels are not in increasing order, each once");
        }
        let default = match self.default {
            Some(name) => Some(
                Level::parse(&name)
                    .filter(|level| levels.contains(level))
                    .ok_or("a default reasoning level is not one of the model's levels")?,
            ),
            None => None,
        };
        if levels.is_empty() && self.thinking.is_some() {
            return Err("a model without reasoning levels has a way of thinking");
        }
        let source = SourceEntry {
            source: self.source,
            checked: self.checked,
        }
        .check()?;
        Ok(Reasoning {
            levels,
            default,
            thinking: self.thinking,
            source,
        })
    }
}

impl SourceEntry {
    fn check(self) -> Result<Source, &'static str> {
        let host = self.source.strip_prefix("https://").unwrap_or("");
        if host.is_empty() || host.starts_with('/') || self.source.contains(char::is_whitespace) {
            return Err("a source is not an https URL");
        }
        let date = self.checked.as_bytes();
        let digits = |range: std::ops::Range<usize>| date[range].iter().all(u8::is_ascii_digit);
        if date.len() != 10
            || date[4] != b'-'
            || date[7] != b'-'
            || !digits(0..4)
            || !digits(5..7)
            || !digits(8..10)
        {
            return Err("a checked date is not YYYY-MM-DD");
        }
        Ok(Source {
            url: self.source,
            checked: self.checked,
        })
    }
}

impl PricesEntry {
    fn check(self) -> Result<Prices, &'static str> {
        let base = RatesEntry {
            input: self.input,
            output: self.output,
            cache_read: self.cache_read,
            cache_write: self.cache_write,
        }
        .check()?;
        if self.cache_write_minutes.is_some() && base.cache_write.is_none() {
            return Err("a cache write lifetime has no cache write price");
        }
        let mut tiers: Vec<Tier> = Vec::with_capacity(self.tiers.len());
        for tier in self.tiers {
            let floor = tiers.last().map_or(0, |last| last.above);
            if tier.above <= floor {
                return Err("price tiers are not in increasing order above zero");
            }
            tiers.push(Tier {
                above: tier.above,
                rates: RatesEntry {
                    input: tier.input,
                    output: tier.output,
                    cache_read: tier.cache_read,
                    cache_write: tier.cache_write,
                }
                .check()?,
            });
        }
        let source = SourceEntry {
            source: self.source,
            checked: self.checked,
        }
        .check()?;
        Ok(Prices {
            base,
            tiers,
            cache_write_minutes: self.cache_write_minutes,
            source,
        })
    }
}

impl RatesEntry {
    fn check(self) -> Result<Rates, &'static str> {
        Ok(Rates {
            input: self.input.map(rate).transpose()?,
            output: self.output.map(rate).transpose()?,
            cache_read: self.cache_read.map(rate).transpose()?,
            cache_write: self.cache_write.map(rate).transpose()?,
        })
    }
}

/// Dollars per million tokens as picodollars per token, which is exact
/// for up to six decimal places.
fn rate(dollars: f64) -> Result<u64, &'static str> {
    let picodollars = dollars * 1e6;
    let whole = picodollars.round();
    if !dollars.is_finite() || dollars < 0.0 || whole > 1e15 || (picodollars - whole).abs() > 1e-6 {
        return Err("a price is negative, too large or finer than a millionth of a dollar");
    }
    Ok(whole as u64)
}

#[cfg(test)]
mod tests;
