//! `axio models`: the models the `/model` picker offers, from the model
//! registry and the user's endpoints, with whether each one's key is
//! set. It reports credential availability without printing values and
//! makes no request.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;

use axio_runtime::places::Places;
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
}

/// Reads `--json`, `-h` or `--help` and, when `words` allows, filter
/// words. An error never repeats what was given.
pub(crate) fn parse(args: impl Iterator<Item = OsString>, words: bool) -> Result<Options, String> {
    let mut options = Options {
        help: false,
        json: false,
        words: Vec::new(),
    };
    for arg in args {
        match arg.to_str() {
            Some("-h" | "--help") => options.help = true,
            Some("--json") => options.json = true,
            Some(word) if words && !word.starts_with('-') => options.words.push(word.to_owned()),
            _ => return Err("Unsupported arguments. Run axio --help for usage.".into()),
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
    let options = match parse(args, true) {
        Ok(options) if options.help => return crate::print(crate::help::MODELS),
        Ok(options) => options,
        Err(message) => return report(2, &message),
    };
    let places = match Places::from_env() {
        Ok(places) => places,
        Err(error) => return report(2, &format!("{error}.")),
    };
    let loaded = match load(&places) {
        Ok(loaded) => loaded,
        Err(message) => return report(1, &message),
    };
    for notice in &loaded.notices {
        stdio::diagnostic(notice);
    }
    let settings = loaded.settings(loaded.trusted());
    let catalogue = match provider::catalogue() {
        Ok(catalogue) => catalogue,
        Err(message) => return report(1, &message),
    };
    let mut rows = models::rows(
        &catalogue.models,
        &settings.endpoints(),
        &provider::key_variable,
        &provider::is_set,
        &provider::has_saved_key,
    );
    let default = settings
        .model()
        .and_then(|entry| entry.value.as_str())
        .map(|given| provider::spec_of(given, &settings));
    if let Some(spec) = &default {
        models::with_active(&mut rows, spec);
        // No other row gave it a key state, so it is read here.
        if let Some(row) = rows
            .iter_mut()
            .find(|row| &row.spec == spec && row.key.is_none())
            && let Some(variable) = provider::key_variable(&row.provider)
        {
            row.key_set = provider::is_set(variable) || provider::has_saved_key(&row.provider);
            row.key = Some(variable.to_owned());
            row.note = (!row.key_set).then(|| models::needs(variable, &row.provider));
        }
    }
    models::order(&mut rows, default.as_deref());
    let shown: Vec<&Row> = models::filter(&rows, &options.words.join(" "))
        .into_iter()
        .map(|index| &rows[index])
        .collect();
    if shown.is_empty() {
        return report(
            1,
            "No model matches the filter. Run axio models to list them all.",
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

/// One model as a JSON object. Prices are US dollars per million tokens.
fn object(row: &Row, chosen: bool) -> Value {
    let per_million = |picodollars: u64| picodollars as f64 / 1e6;
    let credentials = match (&row.key, row.key_set) {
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
