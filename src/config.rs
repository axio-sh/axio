//! `axio config`: the settings that apply in this folder, the layer and
//! file each comes from, the order of the layers and whether the
//! project's files apply. Only explicit user edits write a setting.
//! It reads no key and opens no connection. Endpoints and approval rules are
//! shown only as counts, since an endpoint names where requests and keys
//! go and a rule's pattern can name private paths.

use std::ffi::OsString;
use std::io::{self, Write};

use axio_runtime::places::Places;
use axio_runtime::settings::{Entry, Layer, Settings, Shape, supported};
use serde_json::{Value, json};

use crate::report;
use crate::settings::{Loaded, Standing};

const LAYERS: [Layer; 6] = [
    Layer::Flag,
    Layer::Environment,
    Layer::Local,
    Layer::Project,
    Layer::User,
    Layer::Default,
];

fn layer_name(layer: Layer) -> &'static str {
    match layer {
        Layer::Default => "default",
        Layer::User => "user",
        Layer::Project => "project",
        Layer::Local => "local",
        Layer::Environment => "environment",
        Layer::Flag => "flag",
    }
}

pub(crate) fn trust_name(loaded: &Loaded) -> &'static str {
    if loaded.found.waiting().next().is_none() {
        return "no project settings";
    }
    match loaded.standing {
        Standing::Trusted => "trusted",
        Standing::Declined => "declined",
        Standing::Changed => "changed since you decided",
        Standing::Unknown => "decided without recording the settings",
        Standing::Unusable => "no decision can be used",
        Standing::Undecided => "not trusted yet",
    }
}

/// One setting as it applies: a value with its origin, or for a list the
/// number of entries and the layers they come from.
fn setting(settings: &Settings, key: &str, shape: Shape) -> Value {
    let count = match shape {
        Shape::Value => None,
        // Endpoints count by name, as a later one replaces an earlier one.
        Shape::Endpoints => Some(settings.endpoints().len()),
        Shape::Rules | Shape::Thresholds => Some(settings.all(key).len()),
    };
    if let Some(count) = count {
        let mut layers: Vec<&str> = Vec::new();
        for entry in settings.all(key) {
            let name = layer_name(entry.layer);
            if !layers.contains(&name) {
                layers.push(name);
            }
        }
        return json!({ "key": key, "count": count, "layers": layers });
    }
    match settings.get(key) {
        Some(Entry {
            value, layer, file, ..
        }) if !value.is_null() => {
            let mut found = json!({ "key": key, "value": value, "layer": layer_name(*layer) });
            if let Some(file) = file {
                found["file"] = file.as_str().into();
            }
            found
        }
        _ => json!({ "key": key, "value": null }),
    }
}

/// One plain line for a setting from [`setting`].
fn line(setting: &Value, shape: Shape) -> String {
    let key = setting["key"].as_str().unwrap_or("");
    if let Some(count) = setting["count"].as_u64() {
        let noun = match (shape, count) {
            (Shape::Endpoints, _) => "defined",
            (Shape::Thresholds, 1) => "model",
            (Shape::Thresholds, _) => "models",
            (_, 1) => "rule",
            _ => "rules",
        };
        let layers: Vec<&str> = setting["layers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        return match layers.is_empty() {
            true => format!("{key}: none"),
            false => format!("{key}: {count} {noun} ({})", layers.join(", ")),
        };
    }
    let value = match &setting["value"] {
        Value::Null => return format!("{key}: not set"),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let layer = setting["layer"].as_str().unwrap_or("");
    match setting["file"].as_str() {
        Some(file) => format!("{key}: {value} ({layer}, {file})"),
        None => format!("{key}: {value} ({layer})"),
    }
}

fn applied(loaded: &Loaded) -> Settings {
    loaded.settings(loaded.trusted())
}

pub(crate) fn effective(settings: &Settings) -> Vec<String> {
    let precedence: Vec<&str> = LAYERS.iter().map(|layer| layer_name(*layer)).collect();
    let mut lines = vec![format!(
        "Precedence, highest first: {}.",
        precedence.join(", ")
    )];
    lines.extend(supported().map(|(key, shape)| line(&setting(settings, key, shape), shape)));
    lines
}

/// The plain report, one line each, for `axio config` and for showing
/// the same in a session.
pub(crate) fn lines(loaded: &Loaded) -> Vec<String> {
    let settings = applied(loaded);
    let mut lines = effective(&settings);
    lines.push(match &loaded.found.user {
        Some(file) => format!("User settings: {}", file.name),
        None => "User settings: none".into(),
    });
    let project: Vec<&str> = loaded
        .found
        .project
        .iter()
        .map(|file| file.name.as_str())
        .collect();
    lines.push(match project.is_empty() {
        true => "Project settings: none".into(),
        false => format!("Project settings: {}", project.join(", ")),
    });
    lines.push(format!("Project trust: {}", trust_name(loaded)));
    lines.extend(loaded.untrusted());
    lines.extend(loaded.notices.iter().cloned());
    lines
}

fn report_json(loaded: &Loaded) -> Value {
    let settings = applied(loaded);
    let files: Vec<Value> = loaded
        .found
        .user
        .iter()
        .chain(&loaded.found.project)
        .map(|file| json!({ "name": file.name, "layer": layer_name(file.layer) }))
        .collect();
    json!({
        "precedence": LAYERS.iter().map(|layer| layer_name(*layer)).collect::<Vec<_>>(),
        "files": files,
        "trust": trust_name(loaded),
        "settings": supported()
            .map(|(key, shape)| setting(&settings, key, shape))
            .collect::<Vec<_>>(),
        "not_applied": loaded.untrusted(),
        "notices": loaded.notices,
    })
}

/// The supported setting closest to `name`, within a few edits.
fn closest(name: &str) -> Option<&'static str> {
    let distance = |a: &str, b: &str| {
        let b: Vec<char> = b.chars().collect();
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, x) in a.chars().enumerate() {
            let mut previous = row[0];
            row[0] = i + 1;
            for (j, y) in b.iter().enumerate() {
                let current = row[j + 1];
                row[j + 1] = (previous + usize::from(x != *y))
                    .min(row[j] + 1)
                    .min(current + 1);
                previous = current;
            }
        }
        row[b.len()]
    };
    supported()
        .map(|(key, _)| (distance(name, key), key))
        .filter(|(edits, _)| *edits <= 3)
        .min()
        .map(|(_, key)| key)
}

/// Check the same provider and endpoint restrictions as a turn, offline.
fn model_allowed(model: &str, settings: &Settings) -> bool {
    match crate::provider::route(model, settings, "model") {
        Ok(crate::provider::Route::Endpoint { name, id }) => matches!(
            settings.endpoint(name),
            Some(Ok(endpoint)) if endpoint.models.iter().any(|model| model == id)
        ),
        Ok(_) => true,
        Err(_) => false,
    }
}

enum Action<'a> {
    Inspect,
    Write(Option<&'a str>),
}

pub(crate) fn main(args: impl Iterator<Item = OsString>) -> u8 {
    const UNSUPPORTED: &str = "Unsupported arguments for axio config. Run axio config --help for \
                               its options.";
    let mut json = false;
    let mut words: Vec<String> = Vec::new();
    for arg in args {
        match arg.to_str() {
            Some("-h" | "--help") => return crate::print_help(crate::help::CONFIG),
            Some("--json") => json = true,
            Some(word) if word == "--user" || !word.starts_with('-') => words.push(word.to_owned()),
            _ => return report(2, &crate::launcher::hint(UNSUPPORTED)),
        }
    }
    let words: Vec<_> = words.iter().map(String::as_str).collect();
    let (name, action) = match words.as_slice() {
        [] => (None, Action::Inspect),
        ["get", key] => (Some(*key), Action::Inspect),
        ["set", "--user", key, value] if *value != "--user" => {
            (Some(*key), Action::Write(Some(value)))
        }
        ["unset", "--user", key] => (Some(*key), Action::Write(None)),
        _ => return report(2, &crate::launcher::hint(UNSUPPORTED)),
    };
    let key = match name {
        None => None,
        Some(name) => match supported().find(|(key, _)| *key == name) {
            found @ Some(_) => found,
            None => {
                let hint = closest(name)
                    .map(|key| format!(" Did you mean {key}?"))
                    .unwrap_or_default();
                return report(
                    2,
                    &format!(
                        "No setting has that name.{hint} Run {} config to list them.",
                        crate::launcher::name()
                    ),
                );
            }
        },
    };
    let places = match Places::from_env() {
        Ok(places) => places,
        Err(error) => return report(1, &format!("{error}.")),
    };
    let mut loaded = match crate::models::load(&places) {
        Ok(loaded) => loaded,
        Err(message) => return report(1, &message),
    };
    let mut out = Vec::new();
    if let (Some((name, _)), Action::Write(value)) = (key, action) {
        let Some(config) = places.config.as_deref() else {
            return report(1, "There is no user configuration folder.");
        };
        if let ("model", Some(model)) = (name, value)
            && !model_allowed(model, &applied(&loaded))
        {
            return report(
                2,
                "Choose a built-in provider or a model listed by a configured endpoint. Use NAME:ID.",
            );
        }
        if let Err(error) = axio_runtime::settings::save_user(config, name, value) {
            let code = if error.kind() == io::ErrorKind::InvalidInput {
                2
            } else {
                1
            };
            return report(code, &format!("Could not update user settings: {error}."));
        }
        loaded = match crate::models::load(&places) {
            Ok(loaded) => loaded,
            Err(message) => return report(1, &format!("User settings updated. {message}")),
        };
        if !json {
            let verb = if value.is_some() { "Saved" } else { "Unset" };
            out.extend(format!("{verb} {name} in user settings.\n").into_bytes());
        }
    }
    match (key, json) {
        (Some((key, shape)), true) => {
            out.extend(crate::ask::json::line(&setting(
                &applied(&loaded),
                key,
                shape,
            )));
        }
        (Some((key, shape)), false) => {
            out.extend(line(&setting(&applied(&loaded), key, shape), shape).into_bytes());
            out.push(b'\n');
        }
        (None, true) => out.extend(crate::ask::json::line(&report_json(&loaded))),
        (None, false) => {
            for text in lines(&loaded) {
                out.extend(text.into_bytes());
                out.push(b'\n');
            }
        }
    }
    match io::stdout().lock().write_all(&out) {
        Ok(()) => 0,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => 0,
        Err(_) => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_misspelt_setting_names_the_closest() {
        assert_eq!(closest("modle"), Some("model"));
        assert_eq!(closest("permissions.alow"), Some("permissions.allow"));
        assert_eq!(closest("something else"), None);
    }
}
