//! `axio doctor`: whether Axio can run here, from its folders, the model
//! catalogue, the settings files, the project's trust, the default model
//! and the user's endpoints. Each finding passes, warns or fails, and
//! every one that does not pass says how to fix it. It reads settings and
//! credential sources without printing keys, writes nothing and makes no
//! request.

use std::ffi::OsString;
use std::io::{self, Write};

use axio_runtime::models::Catalogue;
use axio_runtime::places::Places;
use axio_runtime::settings::{self, MODEL_LIMIT, Settings};
use serde_json::json;

use crate::provider;
use crate::report;
use crate::settings::Loaded;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Status {
    Pass,
    Warning,
    Failure,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Status::Pass => "pass",
            Status::Warning => "warning",
            Status::Failure => "failure",
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Finding {
    /// What was checked: `places`, `catalogue`, `settings`, `trust`,
    /// `model` or `endpoint`.
    pub(crate) check: &'static str,
    pub(crate) status: Status,
    pub(crate) message: String,
    /// How to fix it, for every finding that does not pass.
    pub(crate) fix: Option<String>,
}

impl Finding {
    fn pass(check: &'static str, message: impl Into<String>) -> Finding {
        Finding {
            check,
            status: Status::Pass,
            message: message.into(),
            fix: None,
        }
    }

    fn warning(check: &'static str, message: impl Into<String>, fix: impl Into<String>) -> Finding {
        Finding {
            check,
            status: Status::Warning,
            message: message.into(),
            fix: Some(fix.into()),
        }
    }

    fn failure(check: &'static str, message: impl Into<String>, fix: impl Into<String>) -> Finding {
        Finding {
            check,
            status: Status::Failure,
            message: message.into(),
            fix: Some(fix.into()),
        }
    }
}

const CHOOSE: &str = "Choose one with axio --model ID or /model in a session, where Ctrl+S saves \
                      it as your default, or set AXIO_MODEL or model in user-settings.json. axio \
                      models lists the models Axio knows.";

pub(crate) fn main(args: impl Iterator<Item = OsString>) -> u8 {
    let options = match crate::models::parse(args, "doctor") {
        Ok(options) if options.help => return crate::print_help(crate::help::DOCTOR),
        Ok(options) => options,
        Err(message) => return report(2, &message),
    };
    let mut found = Vec::new();
    let places = match Places::from_env() {
        Ok(places) => {
            found.push(folders(&places));
            places
        }
        Err(error) => {
            found.push(Finding::failure(
                "places",
                format!("{error}."),
                "Set AXIO_DIR to an absolute path, or unset it to use the usual folders.",
            ));
            Places::default()
        }
    };
    let catalogue = match provider::catalogue() {
        Ok(catalogue) => {
            let from = if provider::is_set("AXIO_DEV_MODELS") {
                " from AXIO_DEV_MODELS"
            } else {
                ""
            };
            found.push(Finding::pass(
                "catalogue",
                format!(
                    "The model catalogue{from} lists {} models.",
                    catalogue.models.len()
                ),
            ));
            Some(catalogue)
        }
        Err(message) => {
            found.push(Finding::failure(
                "catalogue",
                message,
                "Unset AXIO_DEV_MODELS to use the bundled catalogue, or name a valid one.",
            ));
            None
        }
    };
    let loaded = match crate::models::load(&places) {
        Ok(loaded) => loaded,
        Err(message) => return report(1, &message),
    };
    found.extend(settings_files(&loaded));
    let applied = loaded.settings(loaded.trusted());
    found.extend(model(&applied, catalogue.as_ref()));
    found.extend(endpoints(&applied));

    let mut out = Vec::new();
    for finding in &found {
        if options.json {
            out.extend(crate::ask::json::line(&json!({
                "check": finding.check,
                "status": finding.status.name(),
                "message": finding.message,
                "fix": finding.fix,
            })));
            continue;
        }
        out.extend(format!("{:<7}  {}\n", finding.status.name(), finding.message).as_bytes());
        if let Some(fix) = &finding.fix {
            out.extend(format!("         Fix: {fix}\n").as_bytes());
        }
    }
    let failed = found
        .iter()
        .any(|finding| finding.status == Status::Failure);
    match io::stdout().lock().write_all(&out) {
        Ok(()) if failed => 1,
        Ok(()) => 0,
        Err(_) => 1,
    }
}

/// Whether Axio has folders for its settings and its data.
fn folders(places: &Places) -> Finding {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    match (&places.config, &places.data) {
        (Some(_), Some(_)) => Finding::pass("places", "Axio has a settings and a data folder."),
        _ => Finding::warning(
            "places",
            "Axio has no settings or data folder, so it reads no user settings and keeps no \
             sessions or trust decisions.",
            format!("Set {home}, or AXIO_DIR to an absolute path."),
        ),
    }
}

/// Problems with the settings files, and project settings that wait for
/// trust.
pub(crate) fn settings_files(loaded: &Loaded) -> Vec<Finding> {
    let mut found: Vec<Finding> = loaded
        .notices
        .iter()
        .map(|notice| {
            Finding::warning(
                "settings",
                notice.clone(),
                "Correct the setting it names. Until then Axio ignores it.",
            )
        })
        .collect();
    if found.is_empty() {
        let files = usize::from(loaded.found.user.is_some()) + loaded.found.project.len();
        let read = match files {
            0 => "No settings files were found.".to_owned(),
            1 => "One settings file was read without problems.".to_owned(),
            files => format!("{files} settings files were read without problems."),
        };
        found.push(Finding::pass("settings", read));
    }
    if let Some(untrusted) = loaded.untrusted() {
        found.push(Finding::warning(
            "trust",
            untrusted,
            crate::launcher::hint(
                "Run axio in this folder to review the project's settings and trust it, or remove \
             the settings you do not want.",
            ),
        ));
    } else if loaded.trusted() {
        found.push(Finding::pass(
            "trust",
            "This folder is trusted, so its project settings apply.",
        ));
    }
    found
}

/// Whether the default model can answer: it is set and valid, its
/// endpoint lists it and its key is set. A model the catalogue lacks
/// also warns, since its window and prices are unknown.
pub(crate) fn model(settings: &Settings, catalogue: Option<&Catalogue>) -> Vec<Finding> {
    const CHECK: &str = "model";
    let launcher = crate::launcher::name();
    if provider::scripted() {
        return vec![Finding::warning(
            CHECK,
            format!(
                "{} is set, so a development script answers every request.",
                provider::SCRIPT_VARIABLE
            ),
            format!("Unset {} to use a model.", provider::SCRIPT_VARIABLE),
        )];
    }
    let Some(entry) = settings.model() else {
        return vec![Finding::failure(
            CHECK,
            "No model is configured.",
            crate::launcher::hint(CHOOSE),
        )];
    };
    let source = provider::source(entry);
    let given = entry.value.as_str().unwrap_or("");
    if !settings::valid_model(given) {
        return vec![Finding::failure(
            CHECK,
            format!("Invalid {source}: a model id is 1 to {MODEL_LIMIT} visible ASCII characters."),
            format!("Correct {source}. {}", crate::launcher::hint(CHOOSE)),
        )];
    }
    // Checked before the catalogue, so an unknown provider is not reported
    // as an OpenAI model the catalogue lacks.
    let route = match provider::route(given, settings, &source) {
        Ok(route) => route,
        Err(problem) => {
            return vec![Finding::failure(
                CHECK,
                problem,
                format!(
                    "Correct {source} as the message shows, or add the endpoint to your user \
                     settings."
                ),
            )];
        }
    };
    let spec = route.spec();
    let (name, id) = (route.provider(), route.id());
    if name == "chatgpt" {
        return vec![match crate::saved::chatgpt()
            .and_then(|store| store.session(id).map_err(str::to_owned))
        {
            Ok(_) => Finding::pass(
                CHECK,
                format!("{spec} is listed by the active ChatGPT account. Access is unchecked."),
            ),
            Err(problem) => Finding::failure(
                CHECK,
                problem,
                format!("Run {launcher} auth login chatgpt and choose a listed model."),
            ),
        }];
    }
    let mut found = Vec::new();
    let key = match settings.endpoint(name) {
        Some(Err(file)) => {
            return vec![Finding::failure(
                CHECK,
                format!(
                    "The default model {spec}, from {source}, names endpoint {name}, which was \
                     ignored for a mistake in {file}."
                ),
                format!("Correct endpoint {name} in {file}, or choose another model."),
            )];
        }
        Some(Ok(endpoint)) => {
            if !endpoint.models.iter().any(|model| model == id) {
                return vec![Finding::failure(
                    CHECK,
                    format!(
                        "The default model {spec}, from {source}, is one that endpoint {name} \
                         does not list in its models."
                    ),
                    format!(
                        "Add {id} to the models of endpoint {name}, or choose one it lists with \
                         {launcher} models {name}."
                    ),
                )];
            }
            endpoint.key_variable
        }
        None => {
            let known = catalogue.and_then(|catalogue| catalogue.find(name, id));
            if catalogue.is_some() && known.is_none() {
                found.push(Finding::warning(
                    CHECK,
                    format!(
                        "The default model {spec} is not in the model catalogue, so its context \
                         window and prices are unknown, and Axio neither compacts near its \
                         limit nor estimates its cost."
                    ),
                    crate::launcher::hint(
                        "Check the id against axio models. Keep it if your provider serves it.",
                    ),
                ));
            }
            provider::key_variable(name).map(str::to_owned)
        }
    };
    let saved = provider::has_saved_key(name);
    if let Some(variable) = key
        .as_deref()
        .filter(|variable| !saved && !provider::is_set(variable))
    {
        found.insert(
            0,
            Finding::failure(
                CHECK,
                format!("The default model {spec} needs a key in {variable}, which is not set."),
                // Only a built-in provider's key can be saved.
                match settings.endpoint(name) {
                    None => format!(
                        "Run {launcher} auth set {name} to save a key at a hidden prompt, or set \
                         {variable} in the environment {launcher} starts from. Axio never prints it."
                    ),
                    Some(_) => format!(
                        "Set {variable} in the environment {launcher} starts from. Axio \
                         never prints it."
                    ),
                },
            ),
        );
        return found;
    }
    // The checks above cover what choosing the model needs; this catches
    // whatever they miss, such as a key that is not a usable value.
    if let Err(problem) = provider::choose(settings) {
        found.insert(
            0,
            Finding::failure(
                CHECK,
                problem,
                crate::launcher::hint(
                    "Correct what the message names, then run axio doctor again.",
                ),
            ),
        );
        return found;
    }
    let keyed = match &key {
        Some(_) if saved => "it uses a saved key".to_owned(),
        Some(variable) => format!("its key is set in {variable}"),
        None => "it needs no key".to_owned(),
    };
    let mut message = format!("The default model is {spec}, from {source}, and {keyed}.");
    if key.is_some() {
        message.push_str(" Provider access was not checked.");
    }
    found.insert(0, Finding::pass(CHECK, message));
    found
}

/// Whether each of the user's endpoints has its key. An endpoint with a
/// mistake is a settings finding.
pub(crate) fn endpoints(settings: &Settings) -> Vec<Finding> {
    const CHECK: &str = "endpoint";
    settings
        .endpoints()
        .into_iter()
        .map(|endpoint| {
            let name = &endpoint.name;
            let models = match endpoint.models.len() {
                1 => "1 model".to_owned(),
                count => format!("{count} models"),
            };
            match endpoint.key_variable.as_deref() {
                Some(variable) if !provider::is_set(variable) => Finding::warning(
                    CHECK,
                    format!(
                        "Endpoint {name} lists {models} but takes its key from {variable}, \
                         which is not set."
                    ),
                    format!(
                        "Set {variable} before choosing one of its models, or remove its \
                         key_variable if its server needs no key."
                    ),
                ),
                Some(variable) => Finding::pass(
                    CHECK,
                    format!("Endpoint {name} lists {models}, and {variable} is set."),
                ),
                None => Finding::pass(
                    CHECK,
                    format!("Endpoint {name} lists {models} and needs no key."),
                ),
            }
        })
        .collect()
}
