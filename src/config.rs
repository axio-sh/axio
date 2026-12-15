//! `axio config`: the settings that apply in this folder, the layer and
//! file each comes from, the order of the layers and whether the
//! project's files apply. It reads what a run would load, writes nothing,
//! reads no key and opens no connection. Endpoints and approval rules are
//! shown only as counts, since an endpoint names where requests and keys
//! go and a rule's pattern can name private paths.

use std::ffi::OsString;
use std::io::{self, Write};

use axio_runtime::places::Places;
use axio_runtime::settings::{Entry, Layer, Settings};
use serde_json::{Value, json};

use crate::report;
use crate::settings::{Loaded, Standing};

/// The settings Axio supports, in the order they are listed.
const KEYS: [&str; 9] = [
    "model",
    "reasoning",
    "endpoints",
    "permissions.allow",
    "permissions.ask",
    "permissions.deny",
    "instructions.max_file_bytes",
    "instructions.max_total_bytes",
    "compaction.thresholds",
];

/// Settings whose values are lists, shown as counts.
const LISTS: [&str; 5] = [
    "endpoints",
    "permissions.allow",
    "permissions.ask",
    "permissions.deny",
    "compaction.thresholds",
];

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
fn setting(settings: &Settings, key: &str) -> Value {
    if LISTS.contains(&key) {
        let entries = settings.all(key);
        let mut layers: Vec<&str> = Vec::new();
        for entry in &entries {
            let name = layer_name(entry.layer);
            if !layers.contains(&name) {
                layers.push(name);
            }
        }
        // Endpoints count by name, as a later one replaces an earlier one.
        let count = if key == "endpoints" {
            settings.endpoints().len()
        } else {
            entries.len()
        };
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
fn line(setting: &Value) -> String {
    let key = setting["key"].as_str().unwrap_or("");
    if let Some(count) = setting["count"].as_u64() {
        let noun = match (key, count) {
            ("endpoints", _) => "defined",
            ("compaction.thresholds", 1) => "model",
            ("compaction.thresholds", _) => "models",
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
    lines.extend(KEYS.iter().map(|key| line(&setting(settings, key))));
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
        "settings": KEYS.iter().map(|key| setting(&settings, key)).collect::<Vec<_>>(),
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
    KEYS.iter()
        .map(|key| (distance(name, key), *key))
        .filter(|(edits, _)| *edits <= 3)
        .min()
        .map(|(_, key)| key)
}

pub(crate) fn main(args: impl Iterator<Item = OsString>) -> u8 {
    const UNSUPPORTED: &str = "Unsupported arguments for axio config. Run axio config --help for \
                               its options.";
    let mut json = false;
    let mut words: Vec<String> = Vec::new();
    for arg in args {
        match arg.to_str() {
            Some("-h" | "--help") => return crate::print(crate::help::CONFIG),
            Some("--json") => json = true,
            Some(word) if !word.starts_with('-') => words.push(word.to_owned()),
            _ => return report(2, UNSUPPORTED),
        }
    }
    let key = match words.as_slice() {
        [] => None,
        [get, name] if get == "get" => match KEYS.iter().find(|key| *key == name) {
            Some(key) => Some(*key),
            None => {
                let hint = closest(name)
                    .map(|key| format!(" Did you mean {key}?"))
                    .unwrap_or_default();
                return report(
                    2,
                    &format!("No setting has that name.{hint} Run axio config to list them."),
                );
            }
        },
        _ => return report(2, UNSUPPORTED),
    };
    let places = match Places::from_env() {
        Ok(places) => places,
        Err(error) => return report(1, &format!("{error}.")),
    };
    let loaded = match crate::models::load(&places) {
        Ok(loaded) => loaded,
        Err(message) => return report(1, &message),
    };
    let mut out = Vec::new();
    match (key, json) {
        (Some(key), true) => out.extend(crate::ask::json::line(&setting(&applied(&loaded), key))),
        (Some(key), false) => {
            out.extend(line(&setting(&applied(&loaded), key)).into_bytes());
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
    fn the_listed_settings_are_every_setting_a_file_accepts() {
        for key in KEYS {
            let (head, tail) = key.split_once('.').unwrap_or((key, ""));
            let text = match tail {
                "" => format!(r#"{{ "{head}": 1 }}"#),
                tail => format!(r#"{{ "{head}": {{ "{tail}": 1 }} }}"#),
            };
            let file = axio_runtime::settings::File::parse(&text, "f", Layer::User);
            assert!(
                file.problems
                    .iter()
                    .all(|problem| !problem.contains("no such setting")
                        && !problem.contains("an object of settings")),
                "{key}: {:?}",
                file.problems
            );
        }
    }

    #[test]
    fn a_misspelt_setting_names_the_closest() {
        assert_eq!(closest("modle"), Some("model"));
        assert_eq!(closest("permissions.alow"), Some("permissions.allow"));
        assert_eq!(closest("something else"), None);
    }
}
