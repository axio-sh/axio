//! The reasoning level in words and records: one wording for `axio ask`,
//! its JSON result and the interactive session, and the session record
//! of each change.

use axio_runtime::reasoning::{self, Applied, Level};
use axio_runtime::session::{self, Writer};
use serde_json::{Value, json};

use crate::provider::Provider;

/// What `--reasoning` and `/reasoning` take besides a level.
const DEFAULT: &str = "default";

/// The values `--reasoning` and `/reasoning` take, for messages.
pub(crate) fn choices() -> String {
    format!(
        "{}, or {DEFAULT} for the model's own",
        reasoning::listed(&Level::ALL)
    )
}

/// A level, or `default` for the model's own as `None`.
pub(crate) fn parse(text: &str) -> Option<Option<Level>> {
    match text {
        DEFAULT => Some(None),
        text => Level::parse(text).map(Some),
    }
}

/// Where a model's levels come from.
#[derive(Clone, Debug)]
enum Origin {
    Script,
    Registry,
    Endpoint(String),
}

/// What the reasoning level comes to for one provider, kept where the
/// provider itself is out of reach.
#[derive(Clone, Debug)]
pub(crate) struct View {
    model: String,
    origin: Origin,
    levels: Option<Vec<Level>>,
    default: Option<Level>,
    applied: Applied,
}

impl View {
    pub(crate) fn of(provider: &Provider) -> View {
        let origin = match provider {
            Provider::Script { .. } => Origin::Script,
            Provider::Chat { endpoint, .. } => Origin::Endpoint(endpoint.clone()),
            Provider::Responses { .. } | Provider::Messages { .. } => Origin::Registry,
        };
        View {
            model: provider.model().unwrap_or_default().to_owned(),
            origin,
            levels: provider.levels().map(<[Level]>::to_vec),
            default: provider.default_level(),
            applied: provider.applied(),
        }
    }

    /// The view after asking for `requested`, as
    /// [`Provider::set_reasoning`] applies it.
    pub(crate) fn with(&self, requested: Option<Level>) -> View {
        View {
            applied: reasoning::apply(requested, self.levels.as_deref()),
            ..self.clone()
        }
    }

    /// The level asked for, if any.
    pub(crate) fn requested(&self) -> Option<Level> {
        self.applied.requested
    }

    /// The level in effect: the one sent, or else the model's default
    /// where the registry records it.
    fn level(&self) -> Option<Level> {
        self.applied.sent.or(self.default)
    }

    /// Why the level asked for is not the one sent, or `None` when it is
    /// or none was asked for.
    pub(crate) fn notice(&self) -> Option<String> {
        let Applied { requested, sent } = self.applied;
        let requested = requested?;
        let model = &self.model;
        match (&self.origin, self.levels.as_deref(), sent) {
            (_, _, Some(sent)) if sent == requested => None,
            (_, _, Some(sent)) => Some(format!(
                "{model} has no reasoning level {requested}, so it uses {sent}, the nearest it has."
            )),
            (Origin::Script, ..) => None,
            (_, Some([]), None) => Some(format!(
                "{model} has no reasoning levels, so {requested} is not sent."
            )),
            (Origin::Endpoint(name), ..) => Some(format!(
                "Endpoint {name} does not list the reasoning levels it accepts, so {requested} is \
                 not sent and the model uses its default."
            )),
            (Origin::Registry, ..) => Some(format!(
                "The model registry does not say which reasoning levels {model} has, so \
                 {requested} is not sent and the model uses its default."
            )),
        }
    }

    /// The level in effect and the levels the model has, for `/reasoning`.
    pub(crate) fn status(&self) -> String {
        let model = &self.model;
        let levels = match (&self.origin, self.levels.as_deref()) {
            (Origin::Script, _) => return "Reasoning: none. The script has no model.".into(),
            (_, Some([])) => {
                return format!("Reasoning: none. {model} has no reasoning levels.");
            }
            (_, Some(levels)) => levels,
            (Origin::Endpoint(name), None) => {
                return format!(
                    "Reasoning: the model's default. Endpoint {name} does not list the reasoning \
                     levels it accepts."
                );
            }
            (Origin::Registry, None) => {
                return format!(
                    "Reasoning: the model's default. The model registry does not say which \
                     reasoning levels {model} has."
                );
            }
        };
        let level = match self.applied {
            Applied {
                requested: Some(requested),
                sent: Some(sent),
            } if requested != sent => format!("{sent}, the nearest to {requested}"),
            Applied {
                sent: Some(sent), ..
            } => sent.to_string(),
            _ => match self.default {
                Some(default) => format!("{default}, the model's default"),
                None => "the model's default".into(),
            },
        };
        format!(
            "Reasoning: {level}. {model} has {}.",
            reasoning::listed(levels)
        )
    }

    /// What `/reasoning LEVEL` says once it applies.
    pub(crate) fn changed(&self) -> String {
        if let Some(notice) = self.notice() {
            return notice;
        }
        match self.applied.sent {
            Some(level) => format!("Reasoning: {level} from the next request."),
            None => "Reasoning: the model's default from the next request.".into(),
        }
    }

    /// The result's `reasoning`: the level asked for, the level in effect
    /// and the levels the model has, each null where unknown.
    pub(crate) fn json(&self) -> Value {
        let name = |level: Option<Level>| level.map(Level::name);
        json!({
            "requested": name(self.applied.requested),
            "level": name(self.level()),
            "levels": self
                .levels
                .as_ref()
                .map(|levels| levels.iter().map(|level| level.name()).collect::<Vec<_>>()),
        })
    }
}

/// Records the level in effect before the request it first applies to,
/// when it differs from `latest`, the branch's latest record.
pub(crate) fn record(
    provider: &Provider,
    writer: &mut Writer,
    latest: &mut session::Reasoning,
) -> Result<(), session::Error> {
    let applied = provider.applied();
    let now = session::Reasoning {
        requested: applied.requested,
        level: applied.sent,
    };
    if now != *latest {
        writer.reasoning(now)?;
        *latest = now;
    }
    Ok(())
}
