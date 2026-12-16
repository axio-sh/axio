//! `axio models`: the models the `/model` picker offers, from the model
//! registry and the user's endpoints, with whether each one's key is
//! set. It reports credential availability without printing values and
//! makes no request.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;

use axio_runtime::places::Places;
use axio_runtime::settings::Endpoint;
use serde_json::{Value, json};

use crate::interactive::models::{self, Row};
use crate::settings::Loaded;
use crate::{provider, report, stdio};

/// What the command line asked for.
pub(crate) struct Options {
    pub(crate) help: bool,
    pub(crate) json: bool,
    /// Words that every listed model's spec holds.
    pub(crate) words: Vec<String>,
    /// Only this provider's models.
    pub(crate) provider: Option<String>,
    /// Only models whose key is available or that need none.
    pub(crate) ready: bool,
}

/// Reads `--json`, `-h` or `--help` for `command`, and for `axio models`
/// also filter words, `--provider NAME` and `--ready`. An error never
/// repeats what was given.
pub(crate) fn parse(
    mut args: impl Iterator<Item = OsString>,
    command: &str,
) -> Result<Options, String> {
    let filters = command == "models";
    let unsupported = || {
        let launcher = crate::launcher::name();
        format!(
            "Unsupported arguments for {launcher} {command}. Run {launcher} {command} --help for its options."
        )
    };
    let mut options = Options {
        help: false,
        json: false,
        words: Vec::new(),
        provider: None,
        ready: false,
    };
    while let Some(arg) = args.next() {
        let Some(arg) = arg.to_str() else {
            return Err(unsupported());
        };
        match arg {
            "-h" | "--help" => options.help = true,
            "--json" => options.json = true,
            "--ready" if filters => options.ready = true,
            _ if filters && (arg == "--provider" || arg.starts_with("--provider=")) => {
                if options.provider.is_some() {
                    return Err(crate::launcher::hint(
                        "Give --provider once. Run axio models --help for its options.",
                    )
                    .into_owned());
                }
                let name = match arg.strip_prefix("--provider=") {
                    Some(name) => Some(name.to_owned()),
                    None => args.next().and_then(|name| name.into_string().ok()),
                };
                match name.filter(|name| !name.is_empty() && !name.starts_with('-')) {
                    Some(name) => options.provider = Some(name),
                    None => {
                        return Err(crate::launcher::hint(
                            "--provider needs a provider name, such as openai. Run axio \
                                    providers to list them.",
                        )
                        .into_owned());
                    }
                }
            }
            word if filters && !word.starts_with('-') => options.words.push(word.to_owned()),
            _ => return Err(unsupported()),
        }
    }
    Ok(options)
}

/// The settings for the working directory, with a project's only when
/// its folder is trusted, as `axio ask` applies them. Nothing is asked
/// or written.
pub(crate) fn load(places: &Places) -> Result<Loaded, String> {
    let workspace: PathBuf = std::env::current_dir()
        .and_then(std::fs::canonicalize)
        .map_err(|_| "Could not open the working directory.".to_owned())?;
    Ok(crate::settings::load(&workspace, places, Vec::new()))
}

pub(crate) fn main(args: impl Iterator<Item = OsString>) -> u8 {
    let options = match parse(args, "models") {
        Ok(options) if options.help => return crate::print_help(crate::help::MODELS),
        Ok(options) => options,
        Err(message) => return report(2, &message),
    };
    let Listing {
        endpoints,
        mut rows,
        default,
        ..
    } = match listing(options.provider.as_deref()) {
        Ok(listing) => listing,
        Err(code) => return code,
    };
    if let Some(name) = &options.provider
        && !providers(&endpoints).contains(&name.as_str())
        && !rows.iter().any(|row| row.provider == *name && row.key_set)
    {
        return report(
            2,
            &crate::launcher::hint(if name == "chatgpt" {
                "Run axio auth login chatgpt to load eligible models."
            } else {
                "No provider has that name. Run axio providers to list them."
            }),
        );
    }
    models::order(&mut rows, default.as_deref());
    let shown: Vec<&Row> = models::filter(&rows, &options.words.join(" "))
        .into_iter()
        .map(|index| &rows[index])
        .filter(|row| {
            options
                .provider
                .as_ref()
                .is_none_or(|name| &row.provider == name)
        })
        .filter(|row| !options.ready || row.key_set)
        .collect();
    if shown.is_empty() && options.ready {
        return report(
            1,
            &crate::launcher::hint(
                "No ready model matches the filter. Run axio providers to see which keys are missing.",
            ),
        );
    }
    if shown.is_empty() {
        return report(
            1,
            &crate::launcher::hint(
                "No model matches the filter. Run axio models to list them all.",
            ),
        );
    }
    let mut out = Vec::new();
    let width = shown
        .iter()
        .map(|row| row.spec.chars().count())
        .max()
        .unwrap_or(0);
    for row in shown {
        let chosen = default.as_deref() == Some(&row.spec);
        if options.json {
            out.extend(crate::ask::json::line(&object(row, chosen)));
            continue;
        }
        let mut facts: Vec<&str> = Vec::new();
        if chosen {
            facts.push("default");
        }
        facts.extend(row.note.as_deref());
        if !row.details.is_empty() {
            facts.push(&row.details);
        }
        let line = format!("{:width$}  {}", row.spec, facts.join(" · "));
        out.extend(line.trim_end().as_bytes());
        out.push(b'\n');
    }
    match io::stdout().lock().write_all(&out) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

use axio_runtime::credentials::PROVIDERS as BUILT_IN;

/// The providers Axio can use: the built-in ones, then the user's
/// endpoints in their listed order.
pub(crate) fn providers(endpoints: &[Endpoint]) -> Vec<&str> {
    BUILT_IN
        .iter()
        .copied()
        .chain(endpoints.iter().map(|endpoint| endpoint.name.as_str()))
        .collect()
}

/// What `axio models` and `axio providers` list, from local settings and
/// the environment alone.
struct Listing {
    endpoints: Vec<Endpoint>,
    rows: Vec<Row>,
    /// How many of `rows` the registry and endpoints list; a default
    /// model they lack follows them.
    listed: usize,
    /// The default model's spec, if one is chosen.
    default: Option<String>,
}

/// Loads the settings and catalogue, reporting a failure as its exit
/// status.
fn listing(provider_filter: Option<&str>) -> Result<Listing, u8> {
    let places = Places::from_env().map_err(|error| report(2, &format!("{error}.")))?;
    let loaded = load(&places).map_err(|message| report(1, &message))?;
    for notice in &loaded.notices {
        stdio::diagnostic(notice);
    }
    let settings = loaded.settings(loaded.trusted());
    let catalogue = provider::catalogue().map_err(|message| report(1, &message))?;
    let endpoints = settings.endpoints();
    let requested = |name: &str| provider_filter.is_none_or(|filter| name == filter);
    let saved = |name: &str| requested(name) && provider::has_saved_key(name);
    let mut rows = models::rows(
        &catalogue.models,
        &endpoints,
        &provider::key_variable,
        &provider::is_set,
        &saved,
    );
    if requested("chatgpt") {
        models::add_plan(&mut rows);
    }
    let listed = rows.len();
    // A default with an unknown provider is reported, not listed as an
    // OpenAI model.
    let default = settings.model().and_then(|entry| {
        let given = entry.value.as_str()?;
        provider::route(given, &settings, &provider::source(entry))
            .map(|route| route.spec())
            .map_err(|problem| stdio::diagnostic(&problem))
            .ok()
    });
    if let Some(spec) = &default {
        models::with_active(&mut rows, spec);
        // No other row gave it a key state, so it is read here.
        if let Some(row) = rows
            .iter_mut()
            .find(|row| &row.spec == spec && row.key.is_none())
            && let Some(variable) = provider::key_variable(&row.provider)
        {
            let configured = provider::is_set(variable);
            row.saved_key = !configured && saved(&row.provider);
            row.key_set = configured || row.saved_key;
            row.key = Some(variable.to_owned());
            row.note = (!row.key_set).then(|| models::needs(variable, &row.provider));
        }
    }
    Ok(Listing {
        endpoints,
        rows,
        listed,
        default,
    })
}

/// `axio providers`: each provider once, with whether its key is
/// available, how many models it lists and the default model if it is
/// the default's provider. Reads only whether keys are set.
pub(crate) fn providers_main(args: impl Iterator<Item = OsString>) -> u8 {
    let options = match parse(args, "providers") {
        Ok(options) if options.help => return crate::print_help(crate::help::PROVIDERS),
        Ok(options) => options,
        Err(message) => return report(2, &message),
    };
    let listing = match listing(None) {
        Ok(listing) => listing,
        Err(code) => return code,
    };
    let mut names = providers(&listing.endpoints);
    if !names.contains(&"chatgpt")
        && listing.rows[..listing.listed]
            .iter()
            .any(|row| row.provider == "chatgpt")
    {
        names.push("chatgpt");
    }
    let width = names
        .iter()
        .map(|name| name.chars().count())
        .max()
        .unwrap_or(0);
    let mut out = Vec::new();
    for name in names {
        let endpoint = listing
            .endpoints
            .iter()
            .find(|endpoint| endpoint.name == name);
        let (variable, key_set) = match (
            endpoint,
            listing.rows.iter().find(|row| row.provider == name),
        ) {
            (Some(endpoint), _) => (
                endpoint.key_variable.clone(),
                endpoint
                    .key_variable
                    .as_deref()
                    .is_none_or(provider::is_set),
            ),
            (None, Some(row)) => (row.key.clone(), row.key_set),
            (None, None) => {
                let variable = provider::key_variable(name);
                let set = variable.is_none_or(|variable| {
                    provider::is_set(variable) || provider::has_saved_key(name)
                });
                (variable.map(str::to_owned), set)
            }
        };
        let availability = match (endpoint.is_some_and(|endpoint| endpoint.local), &variable) {
            _ if name == "chatgpt" && endpoint.is_some() => "unavailable",
            (true, _) if key_set => "local",
            _ if name == "chatgpt" && endpoint.is_none() => "authenticated",
            (_, None) => "no key",
            (_, Some(_)) if key_set => "authenticated",
            (_, Some(_)) => "needs key",
        };
        let count = listing.rows[..listing.listed]
            .iter()
            .filter(|row| row.provider == name)
            .count();
        let default = listing
            .default
            .as_deref()
            .filter(|spec| spec.split_once(':').is_some_and(|(owner, _)| owner == name));
        if options.json {
            out.extend(crate::ask::json::line(&json!({
                "provider": name,
                "kind": if endpoint.is_some() { "endpoint" } else { "built-in" },
                "availability": availability,
                "key_variable": variable,
                "models": count,
                "default": default,
            })));
            continue;
        }
        let mut facts = vec![match &variable {
            _ if availability == "unavailable" => "unavailable (rename this endpoint)".into(),
            Some(variable) if availability == "needs key" => {
                let fix = models::needs(variable, name);
                format!("needs key ({})", fix.trim_start_matches("needs "))
            }
            Some(_) if availability == "authenticated" => "authenticated (access unchecked)".into(),
            _ => availability.to_owned(),
        }];
        facts.push(match count {
            0 => "no models listed".to_owned(),
            1 => "1 model".to_owned(),
            count => format!("{count} models"),
        });
        facts.extend(default.map(|spec| format!("default {spec}")));
        out.extend(format!("{name:width$}  {}\n", facts.join(" · ")).as_bytes());
    }
    match io::stdout().lock().write_all(&out) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

/// One model as a JSON object. Prices are US dollars per million tokens.
fn object(row: &Row, chosen: bool) -> Value {
    let per_million = |picodollars: u64| picodollars as f64 / 1e6;
    let credentials = match (&row.key, row.key_set) {
        (None, true) if row.provider == "chatgpt" => "set",
        (None, false) if row.provider == "chatgpt" => "missing",
        (None, _) => "none",
        (Some(_), true) => "set",
        (Some(_), false) => "missing",
    };
    json!({
        "spec": row.spec,
        "provider": row.provider,
        "id": row.id,
        "aliases": row.aliases,
        "context_window": row.window,
        "prices": row.prices.map(|(input, output)| json!({
            "input": per_million(input),
            "output": per_million(output),
        })),
        "reasoning": row.levels.as_ref().map(|levels| {
            levels.iter().map(|level| level.name()).collect::<Vec<_>>()
        }),
        "key_variable": row.key,
        "credentials": credentials,
        "default": chosen,
    })
}
