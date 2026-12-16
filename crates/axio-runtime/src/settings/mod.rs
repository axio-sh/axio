//! Settings: one schema, files in layers, and trust for a project's files.
//!
//! Settings combine from lowest to highest: built-in defaults, the user's
//! file, the project's shared file, its local overrides, the
//! environment and command-line flags ([`Layer`]). The highest layer's
//! value of a setting applies. Objects merge key by key, and rule lists
//! combine, each entry keeping the layer it came from.
//!
//! [`Found::find`] reads the user's file from the configuration folder and
//! the project's files from `.axio/` in the project folder, which is never
//! the home folder. The schema says which settings exist and which a
//! project may set: none that could widen what Axio may do or change the
//! user's own instructions. A project's
//! files apply only once the user trusts its folder, and [`Trust`] keeps
//! those decisions in the data folder, outside every repository, each with
//! the [`Found::digest`] of the project settings it was made for. The file
//! names are working names.
//!
//! Model endpoints, and the variables their keys come from, are the user's
//! alone ([`Settings::endpoint`]). A trusted project may choose a model
//! an endpoint lists, but never where a request goes or which key it
//! carries.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path};

use axio_core::STEP_LIMIT;
use axio_core::permission::{Decision, Rule};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::instructions::Limits;
use crate::places::Places;
use crate::provider::{CLOUD_KEYS, chat};
use crate::reasoning::{self, Level};
use crate::session::storage::{self, Access};
use crate::{background, files, outputs, shell};

mod save;

#[cfg(test)]
mod tests;
mod trust;

pub use save::{
    appearance, save_appearance, save_model, save_user, save_workspace_appearance, themes,
    workspace_appearance, workspace_key,
};
pub use trust::{Recorded, TRUST_FILE, Trust};

/// Only the user's configuration folder supplies keyboard shortcuts.
pub fn keybindings(config: &Path) -> io::Result<String> {
    let path = config.join("keybindings.conf");
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => return Err(e),
        Ok(meta) if !meta.is_file() => return Err(io::ErrorKind::InvalidData.into()),
        Ok(_) => {}
    }
    let mut text = String::new();
    storage::open(&path, Access::Read)?
        .take(FILE_LIMIT + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > FILE_LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(text)
}

/// The user's settings, in the configuration folder.
pub const USER_FILE: &str = "user-settings.json";
/// The folder of a project's settings.
pub const PROJECT_FOLDER: &str = ".axio";
/// A project's shared settings, inside [`PROJECT_FOLDER`].
pub const PROJECT_FILE: &str = "project-settings.json";
/// A project's local, untracked overrides, beside [`PROJECT_FILE`].
pub const LOCAL_FILE: &str = "local-settings.json";
/// An earlier release's project settings, which are never read.
const EARLIER_FILE: &str = "settings.json";

/// The most bytes a settings file may hold.
const FILE_LIMIT: u64 = 256 * 1024;
/// The largest instruction limit a setting may choose.
const BYTES_LIMIT: u64 = 1024 * 1024;
/// The longest model id, without its provider prefix.
pub const MODEL_LIMIT: usize = 256;
/// The most characters of a name from a file that a notice shows.
const NAME_LIMIT: usize = 64;
/// The most mistakes listed for one file.
const PROBLEM_LIMIT: usize = 20;
/// The largest edit distance at which an unknown key names a setting.
const CLOSE: usize = 3;
/// The most models one endpoint may list.
const MODELS_LIMIT: usize = 64;
/// The longest name of a key's environment variable.
const VARIABLE_LIMIT: usize = 128;
/// The largest compaction threshold, in tokens.
const THRESHOLD_LIMIT: u64 = 100_000_000;
/// The largest step limit: the most requests one turn may send. Token and
/// cost allowances, interruption and compaction bound a long turn, so this
/// only keeps a mistyped value from letting a looping turn run for hours.
pub const MAX_STEPS: u32 = 1_000;
/// Why a step limit was refused, for a file or a flag.
const STEPS_RANGE: &str = "it is a whole number of requests from 1 to 1,000";
/// The fields of an endpoint.
const FIELDS: [&str; 6] = [
    "base_url",
    "models",
    "key_variable",
    "local",
    "reasoning",
    "context_windows",
];
/// The tools a rule may name.
pub const TOOLS: [&str; 9] = [
    files::READ,
    files::EDIT,
    files::WRITE,
    files::FIND,
    files::SEARCH,
    shell::NAME,
    background::NAME,
    outputs::NAME,
    crate::tasks::NAME,
];

/// Where a value comes from, lowest first. A higher layer wins.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Layer {
    Default,
    User,
    Project,
    Local,
    Environment,
    Flag,
}

#[derive(Clone, Copy)]
enum Kind {
    Model,
    Level,
    Rules(Decision),
    Bytes,
    Endpoints,
    Thresholds,
    Steps,
}

struct Key {
    name: &'static str,
    kind: Kind,
    /// Whether a project may set it. Settings that could widen what Axio
    /// may do, or change what the user's own files say, are the user's
    /// alone.
    shared: bool,
}

const MODEL: &str = "model";
const REASONING: &str = "reasoning";
const ENDPOINTS: &str = "endpoints";
const FILE_BYTES: &str = "instructions.max_file_bytes";
const TOTAL_BYTES: &str = "instructions.max_total_bytes";
const THRESHOLDS: &str = "compaction.thresholds";
const MAX_STEPS_KEY: &str = "turn.max_steps";

/// Every setting there is. Approval rules that allow are the user's
/// alone; those that ask or deny only narrow what Axio may do. Instruction
/// limits are the user's too, since they also cut the personal
/// instruction file and set what every request costs. Endpoints say where
/// requests and keys go, so they are the user's alone. So are compaction
/// thresholds: a low one would compact before every request, which costs
/// a summary request each time and loses detail. The step limit is the
/// user's too, since it bounds how many requests one turn may cost. A
/// project may choose the reasoning level, as it may choose the model:
/// neither widens what Axio may do or where a request goes.
const SCHEMA: [Key; 10] = [
    Key {
        name: MODEL,
        kind: Kind::Model,
        shared: true,
    },
    Key {
        name: REASONING,
        kind: Kind::Level,
        shared: true,
    },
    Key {
        name: ENDPOINTS,
        kind: Kind::Endpoints,
        shared: false,
    },
    Key {
        name: "permissions.allow",
        kind: Kind::Rules(Decision::Allow),
        shared: false,
    },
    Key {
        name: "permissions.ask",
        kind: Kind::Rules(Decision::Ask),
        shared: true,
    },
    Key {
        name: "permissions.deny",
        kind: Kind::Rules(Decision::Deny),
        shared: true,
    },
    Key {
        name: FILE_BYTES,
        kind: Kind::Bytes,
        shared: false,
    },
    Key {
        name: TOTAL_BYTES,
        kind: Kind::Bytes,
        shared: false,
    },
    Key {
        name: THRESHOLDS,
        kind: Kind::Thresholds,
        shared: false,
    },
    Key {
        name: MAX_STEPS_KEY,
        kind: Kind::Steps,
        shared: false,
    },
];

fn schema(name: &str) -> Option<&'static Key> {
    SCHEMA.iter().find(|key| key.name == name)
}

/// How a setting's values combine across layers, which says how a report
/// shows it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Shape {
    /// One value: the highest layer's applies.
    Value,
    /// Approval rules: every layer's entries apply together.
    Rules,
    /// Endpoints by name: a later one replaces an earlier one of the same
    /// name.
    Endpoints,
    /// Compaction thresholds: one entry per model, a later one winning.
    Thresholds,
}

/// Every supported setting, in the order the schema lists them, with how
/// its values combine. Files accept exactly these names.
pub fn supported() -> impl Iterator<Item = (&'static str, Shape)> {
    SCHEMA.iter().map(|key| {
        let shape = match key.kind {
            Kind::Model | Kind::Level | Kind::Bytes | Kind::Steps => Shape::Value,
            Kind::Rules(_) => Shape::Rules,
            Kind::Endpoints => Shape::Endpoints,
            Kind::Thresholds => Shape::Thresholds,
        };
        (key.name, shape)
    })
}

/// The first setting inside `name` when it names an object of settings.
fn group(name: &str) -> Option<&'static str> {
    SCHEMA.iter().map(|key| key.name).find(|key| {
        key.strip_prefix(name)
            .is_some_and(|rest| rest.starts_with('.'))
    })
}

/// Checks a rule as a flag or a file writes it: `TOOL` or `TOOL:PATTERN`
/// for one of the [`TOOLS`].
pub fn rule(decision: Decision, text: &str) -> Result<Rule, String> {
    let rule = Rule::parse(decision, text)?;
    if !TOOLS.contains(&rule.tool()) {
        return Err(
            "the tool must be read_file, edit_file, write_file, find_files, search_files, \
             shell, process, read_output or update_tasks"
                .into(),
        );
    }
    // Rules judge these tools' calls by name alone, so a pattern would
    // never match and a rule with one would restrict nothing.
    let tool = rule.tool();
    if [outputs::NAME, background::NAME, crate::tasks::NAME].contains(&tool)
        && rule.pattern().is_some()
    {
        return Err(format!("{tool} does not take a pattern, use {tool} alone"));
    }
    Ok(rule)
}

/// Checks a step limit as a flag writes it: digits for a whole number
/// from 1 to [`MAX_STEPS`].
pub fn steps(text: &str) -> Result<u32, String> {
    Some(text)
        .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|text| text.parse().ok())
        .filter(|steps| (1..=MAX_STEPS).contains(steps))
        .ok_or_else(|| STEPS_RANGE.to_owned())
}

/// Whether `id`, after an optional `anthropic:` or `openai:` prefix, is 1
/// to [`MODEL_LIMIT`] visible ASCII characters.
pub fn valid_model(id: &str) -> bool {
    let id = ["anthropic:", "openai:", "opencode-go:"]
        .iter()
        .find_map(|prefix| id.strip_prefix(prefix))
        .unwrap_or(id);
    !id.is_empty() && id.len() <= MODEL_LIMIT && id.bytes().all(|byte| byte.is_ascii_graphic())
}

/// One setting's value, or one entry of a rule list, and where it came
/// from.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: &'static str,
    pub value: Value,
    pub layer: Layer,
    /// The file it came from, named as people read it.
    pub file: Option<String>,
}

impl Entry {
    /// A model chosen outside a file. Its form is checked where the
    /// provider is chosen, so the error can name the flag or variable.
    pub fn model(id: &str, layer: Layer) -> Entry {
        Entry {
            key: MODEL,
            value: id.into(),
            layer,
            file: None,
        }
    }

    /// A reasoning level chosen outside a file, or `None` to leave it to
    /// the model whatever a lower layer chose.
    pub fn reasoning(level: Option<Level>, layer: Layer) -> Entry {
        Entry {
            key: REASONING,
            value: level.map_or(Value::Null, |level| level.name().into()),
            layer,
            file: None,
        }
    }

    /// A step limit chosen outside a file, already checked with [`steps`].
    pub fn max_steps(steps: u32, layer: Layer) -> Entry {
        Entry {
            key: MAX_STEPS_KEY,
            value: steps.into(),
            layer,
            file: None,
        }
    }

    /// A rule given outside a file, already checked with [`rule`].
    pub fn rule(decision: Decision, text: &str, layer: Layer) -> Entry {
        let key = SCHEMA
            .iter()
            .find(|key| matches!(key.kind, Kind::Rules(kind) if kind == decision))
            .expect("a list for every decision");
        Entry {
            key: key.name,
            value: text.into(),
            layer,
            file: None,
        }
    }
}

/// A settings file, checked against the schema.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    /// The file's name as people read it.
    pub name: String,
    pub layer: Layer,
    /// The values the file sets that its layer may set.
    pub entries: Vec<Entry>,
    /// Settings this project file sets that only the user may set.
    pub user_only: Vec<&'static str>,
    /// One line for each part of the file that was ignored, and why.
    pub problems: Vec<String>,
}

impl File {
    fn new(name: &str, layer: Layer) -> File {
        File {
            name: name.into(),
            layer,
            entries: Vec::new(),
            user_only: Vec::new(),
            problems: Vec::new(),
        }
    }

    /// Checks the text of a file at `layer`. An unknown key, or an invalid
    /// value, is left out with a problem naming its line, so the layer
    /// below applies.
    pub fn parse(text: &str, name: &str, layer: Layer) -> File {
        let mut file = File::new(name, layer);
        let top = match serde_json::from_str(text) {
            Ok(Value::Object(top)) => top,
            Ok(_) => {
                file.problems.push(format!(
                    "Ignored {name}: settings are a JSON object, with a key for each setting."
                ));
                return file;
            }
            Err(error) => {
                file.problems
                    .push(format!("Ignored {name}: it is not valid JSON: {error}."));
                return file;
            }
        };
        // A repeated key's last line, as the parser keeps its last value.
        let lines: HashMap<String, usize> = lines(text).into_iter().collect();
        let mut problems = Vec::new();
        for (key, value) in top {
            match value {
                Value::Object(inner) if group(&key).is_some() => {
                    for (leaf, value) in inner {
                        file.set(format!("{key}.{leaf}"), value, &lines, &mut problems);
                    }
                }
                value => file.set(key, value, &lines, &mut problems),
            }
        }
        problems.sort_by_key(|(line, _)| *line);
        let more = problems.len().saturating_sub(PROBLEM_LIMIT);
        problems.truncate(PROBLEM_LIMIT);
        file.problems = problems.into_iter().map(|(_, problem)| problem).collect();
        if more > 0 {
            file.problems
                .push(format!("Ignored {more} more mistakes in {name}."));
        }
        file
    }

    fn set(
        &mut self,
        name: String,
        value: Value,
        lines: &HashMap<String, usize>,
        problems: &mut Vec<(usize, String)>,
    ) {
        let line = lines.get(&name).copied().unwrap_or(0);
        let shown = shown(&name);
        let place = match line {
            0 => self.name.clone(),
            line => format!("{}, line {line}", self.name),
        };
        let mut problem = |why: String| problems.push((line, format!("Ignored {why}.")));
        let Some(key) = schema(&name) else {
            match (group(&name), closest(&name)) {
                (Some(first), _) => problem(format!(
                    "{shown} in {place}: it is an object of settings, such as {first}"
                )),
                (None, Some(closest)) => problem(format!(
                    "{shown} in {place}: there is no such setting; the closest is {closest}"
                )),
                (None, None) => problem(format!("{shown} in {place}: there is no such setting")),
            }
            return;
        };
        if self.layer >= Layer::Project && !key.shared {
            self.user_only.push(key.name);
            return;
        }
        let mut keep = |value: Value| {
            self.entries.push(Entry {
                key: key.name,
                value,
                layer: self.layer,
                file: Some(self.name.clone()),
            })
        };
        match key.kind {
            Kind::Model if value.as_str().is_some_and(valid_model) => keep(value),
            Kind::Model => problem(format!(
                "{name} in {place}: a model id is 1 to {MODEL_LIMIT} visible ASCII characters, \
                 after an optional anthropic: or openai: prefix"
            )),
            Kind::Level if value.as_str().and_then(Level::parse).is_some() => keep(value),
            Kind::Level => problem(format!(
                "{name} in {place}: it is one of {}",
                reasoning::listed(&Level::ALL)
            )),
            Kind::Bytes
                if value
                    .as_u64()
                    .is_some_and(|n| (1..=BYTES_LIMIT).contains(&n)) =>
            {
                keep(value);
            }
            Kind::Bytes => problem(format!(
                "{name} in {place}: it is a whole number of bytes from 1 to 1,048,576"
            )),
            Kind::Steps
                if value
                    .as_u64()
                    .is_some_and(|n| (1..=u64::from(MAX_STEPS)).contains(&n)) =>
            {
                keep(value);
            }
            Kind::Steps => problem(format!("{name} in {place}: {STEPS_RANGE}")),
            Kind::Rules(decision) => {
                let Value::Array(items) = value else {
                    problem(format!(
                        "{name} in {place}: it is a list of rules, such as [\"shell:cargo test *\"]"
                    ));
                    return;
                };
                for item in items {
                    let checked = match item.as_str() {
                        Some(text) => rule(decision, text).map(|_| ()),
                        None => Err("a rule is text, such as \"edit_file:src/**\"".into()),
                    };
                    match checked {
                        Ok(()) => keep(item),
                        // Settings errors are normally ignored. Dropping a restriction
                        // would instead allow the read, so retain it for all handles.
                        Err(_)
                            if decision != Decision::Allow
                                && item
                                    .as_str()
                                    .and_then(|s| s.split_once(':'))
                                    .is_some_and(|(tool, _)| tool == outputs::NAME) =>
                        {
                            keep(Value::String(outputs::NAME.to_owned()));
                            problem(format!(
                                "a pattern on read_output in {name} in {place}. The rule applies to all saved output"
                            ));
                        }
                        Err(_)
                            if decision != Decision::Allow
                                && item
                                    .as_str()
                                    .and_then(|s| s.split_once(':'))
                                    .is_some_and(|(tool, _)| tool == crate::tasks::NAME) =>
                        {
                            keep(Value::String(crate::tasks::NAME.to_owned()));
                            problem(format!(
                                "a pattern on update_tasks in {name} in {place}. The rule applies to all task updates"
                            ));
                        }
                        Err(why) => problem(format!("a rule in {name} in {place}: {why}")),
                    }
                }
            }
            Kind::Endpoints => self.endpoints(value, &place, lines, problems),
            Kind::Thresholds => self.thresholds(value, &place, lines, problems),
        }
    }

    /// Checks the user's compaction thresholds: an object of model ids,
    /// each with the context use in tokens at which that model compacts.
    /// One with a mistake is left out with a problem naming its line.
    fn thresholds(
        &mut self,
        value: Value,
        place: &str,
        lines: &HashMap<String, usize>,
        problems: &mut Vec<(usize, String)>,
    ) {
        let Value::Object(thresholds) = value else {
            let line = lines.get(THRESHOLDS).copied().unwrap_or(0);
            problems.push((
                line,
                format!(
                    "Ignored {THRESHOLDS} in {place}: it is an object of model ids and token \
                     counts, such as {{\"anthropic:example-model\": 150000}}."
                ),
            ));
            return;
        };
        for (model, tokens) in thresholds {
            let line = lines
                .get(&format!("{THRESHOLDS}.{model}"))
                .copied()
                .unwrap_or(0);
            let place = match line {
                0 => self.name.clone(),
                line => format!("{}, line {line}", self.name),
            };
            let shown = shown(&model);
            if !valid_model(&model) {
                problems.push((
                    line,
                    format!(
                        "Ignored the threshold for {shown} in {place}: a model id is 1 to \
                         {MODEL_LIMIT} visible ASCII characters, as the model setting takes it."
                    ),
                ));
                continue;
            }
            match tokens
                .as_u64()
                .filter(|n| (1..=THRESHOLD_LIMIT).contains(n))
            {
                Some(tokens) => self.entries.push(Entry {
                    key: THRESHOLDS,
                    value: json!({ "model": model, "tokens": tokens }),
                    layer: self.layer,
                    file: Some(self.name.clone()),
                }),
                None => problems.push((
                    line,
                    format!(
                        "Ignored the threshold for {shown} in {place}: it is a whole number of \
                         tokens from 1 to 100,000,000."
                    ),
                )),
            }
        }
    }

    /// Checks the user's endpoints, each named by its key. One with a
    /// mistake is left out with a problem naming its line, and its name is
    /// kept, so a model that names it is refused rather than sent to
    /// another provider.
    fn endpoints(
        &mut self,
        value: Value,
        place: &str,
        lines: &HashMap<String, usize>,
        problems: &mut Vec<(usize, String)>,
    ) {
        let Value::Object(endpoints) = value else {
            let line = lines.get(ENDPOINTS).copied().unwrap_or(0);
            problems.push((
                line,
                format!(
                    "Ignored endpoints in {place}: it is an object of named endpoints, such as \
                     {{\"local\": {{\"base_url\": \"http://127.0.0.1:8080/v1\", \
                     \"models\": [\"coder\"], \"local\": true}}}}."
                ),
            ));
            return;
        };
        // The variables of endpoints not marked local, which hold keys for
        // services elsewhere, even those of endpoints with a mistake.
        let elsewhere: Vec<(&str, &str)> = endpoints
            .iter()
            .filter(|(_, spec)| spec.get("local") != Some(&Value::Bool(true)))
            .filter_map(|(name, spec)| Some((spec.get("key_variable")?.as_str()?, name.as_str())))
            .collect();
        for (name, spec) in &endpoints {
            let line = lines
                .get(&format!("{ENDPOINTS}.{name}"))
                .copied()
                .unwrap_or(0);
            let value = endpoint(name, spec, &elsewhere).unwrap_or_else(|why| {
                let place = match line {
                    0 => self.name.clone(),
                    line => format!("{}, line {line}", self.name),
                };
                let shown = shown(name);
                problems.push((line, format!("Ignored endpoint {shown} in {place}: {why}.")));
                json!({ "name": name })
            });
            self.entries.push(Entry {
                key: ENDPOINTS,
                value,
                layer: self.layer,
                file: Some(self.name.clone()),
            });
        }
    }
}

/// Checks one endpoint and returns the value kept for it, or why it was
/// left out. `elsewhere` holds each variable a remote endpoint takes its
/// key from, and that endpoint's name.
fn endpoint(name: &str, spec: &Value, elsewhere: &[(&str, &str)]) -> Result<Value, String> {
    let Value::Object(spec) = spec else {
        return Err("an endpoint is an object with base_url and models".into());
    };
    if let Some(field) = spec.keys().find(|field| !FIELDS.contains(&field.as_str())) {
        return Err(format!(
            "there is no field {}; an endpoint has base_url, models, key_variable, local, \
             reasoning and context_windows",
            shown(field)
        ));
    }
    if ["openai", "anthropic", "opencode-go"]
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(name))
    {
        return Err("openai, anthropic and opencode-go name the built-in providers".into());
    }
    let named = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
    if name.is_empty() || name.len() > NAME_LIMIT || !name.bytes().all(named) {
        return Err(format!(
            "a name is 1 to {NAME_LIMIT} letters, digits, '-', '_' or '.'"
        ));
    }
    let local = match spec.get("local") {
        None => false,
        Some(Value::Bool(local)) => *local,
        Some(_) => return Err("local is true or false".into()),
    };
    let base = spec.get("base_url").and_then(Value::as_str).ok_or(
        "base_url is the URL the endpoint's API starts at, such as https://models.example.test/v1",
    )?;
    chat::checked_base(base, local)?;
    let models = spec
        .get("models")
        .and_then(Value::as_array)
        .filter(|models| (1..=MODELS_LIMIT).contains(&models.len()))
        .and_then(|models| {
            let id = |id: &&str| {
                !id.is_empty()
                    && id.len() <= MODEL_LIMIT
                    && id.bytes().all(|byte| byte.is_ascii_graphic())
            };
            let ids = models.iter().map(|model| model.as_str().filter(id));
            ids.collect::<Option<Vec<_>>>()
        })
        .ok_or(format!(
            "models is a list of 1 to {MODELS_LIMIT} model ids the endpoint serves, each 1 to \
             {MODEL_LIMIT} visible ASCII characters"
        ))?;
    let variable = match spec.get("key_variable") {
        None | Some(Value::Null) => None,
        Some(variable) => Some(variable.as_str().filter(|name| variable_name(name)).ok_or(
            "key_variable is the name of the environment variable that holds the endpoint's \
             key, such as LOCAL_SERVER_KEY",
        )?),
    };
    if let Some(variable) = variable.filter(|_| local) {
        if CLOUD_KEYS.contains(&variable) {
            return Err(format!(
                "{variable} holds a cloud provider's key, which a local endpoint never \
                 receives; give the endpoint a variable of its own"
            ));
        }
        if let Some((_, other)) = elsewhere.iter().find(|(taken, _)| *taken == variable) {
            return Err(format!(
                "{variable} holds the key of endpoint {}, which a local endpoint never \
                 receives; give the endpoint a variable of its own",
                shown(other)
            ));
        }
    }
    let levels = match spec.get("reasoning") {
        None => None,
        Some(levels) => Some(endpoint_levels(levels).ok_or(format!(
            "reasoning is a list of the levels the endpoint accepts, from {}",
            reasoning::listed(&Level::ALL)
        ))?),
    };
    let windows = match spec.get("context_windows") {
        None => serde_json::Map::new(),
        Some(windows) => endpoint_windows(windows, &models).ok_or(
            "context_windows is an object of the endpoint's model ids and each one's context \
             window, a whole number of tokens from 1 to 100,000,000",
        )?,
    };
    Ok(json!({
        "name": name,
        "base_url": base,
        "models": models,
        "key_variable": variable,
        "local": local,
        "reasoning": levels,
        "context_windows": windows,
    }))
}

/// The context windows of an endpoint's `models`, each 1 to
/// [`THRESHOLD_LIMIT`] tokens, for models it lists.
fn endpoint_windows(value: &Value, models: &[&str]) -> Option<serde_json::Map<String, Value>> {
    let windows = value.as_object()?;
    let valid = windows.iter().all(|(model, tokens)| {
        models.contains(&model.as_str())
            && tokens
                .as_u64()
                .is_some_and(|tokens| (1..=THRESHOLD_LIMIT).contains(&tokens))
    });
    valid.then(|| windows.clone())
}

/// The level names of a list, in increasing order and each once.
fn endpoint_levels(value: &Value) -> Option<Vec<&'static str>> {
    let mut levels = value
        .as_array()?
        .iter()
        .map(|name| Level::parse(name.as_str()?))
        .collect::<Option<Vec<Level>>>()?;
    levels.sort_unstable();
    levels.dedup();
    Some(levels.into_iter().map(Level::name).collect())
}

/// Whether `name` can name an environment variable: a letter or `_`, then
/// letters, digits and `_`.
fn variable_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && name.len() <= VARIABLE_LIMIT
}

/// The setting or group whose name is closest to `name`, by edit
/// distance over the whole name or its last part, when one is close.
fn closest(name: &str) -> Option<&'static str> {
    let last = |name: &str| name.rsplit('.').next().unwrap_or("").to_owned();
    let groups = SCHEMA
        .iter()
        .filter_map(|key| key.name.split_once('.').map(|(group, _)| group));
    let candidates = SCHEMA.iter().map(|key| key.name).chain(groups);
    candidates
        .map(|candidate| {
            let apart = distance(name, candidate).min(distance(&last(name), &last(candidate)));
            (apart, candidate)
        })
        .min_by_key(|(apart, _)| *apart)
        .filter(|(apart, _)| *apart <= CLOSE)
        .map(|(_, candidate)| candidate)
}

/// A name from a file as a notice shows it: control characters escaped,
/// so a file cannot drive the terminal, and at most [`NAME_LIMIT`]
/// characters.
fn shown(name: &str) -> String {
    let mut shown = String::new();
    for (count, c) in name.chars().enumerate() {
        if count == NAME_LIMIT {
            shown.push('…');
            break;
        }
        if c.is_control() {
            shown.extend(c.escape_unicode());
        } else {
            shown.push(c);
        }
    }
    shown
}

/// The Levenshtein distance between two names.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, &y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(x != y))
                .min(row[j] + 1)
                .min(above + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}

/// The line of each key of an object nested at most three deep, by its
/// dotted name. The text has already parsed as JSON.
fn lines(text: &str) -> Vec<(String, usize)> {
    // Each open container: whether it is an object, its latest key and
    // whether a key comes next.
    let mut stack: Vec<(bool, Option<String>, bool)> = Vec::new();
    let mut found = Vec::new();
    let mut line = 1;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\n' => line += 1,
            '{' => stack.push((true, None, true)),
            '[' => stack.push((false, None, false)),
            '}' | ']' => {
                stack.pop();
            }
            ',' | ':' => {
                if let Some(top) = stack.last_mut() {
                    top.2 = top.0 && c == ',';
                }
            }
            '"' => {
                let mut text = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => text.extend(chars.next()),
                        c => text.push(c),
                    }
                }
                let Some(top) = stack.last_mut().filter(|top| top.0 && top.2) else {
                    continue;
                };
                top.1 = Some(text);
                if stack.len() <= 3 && stack.iter().all(|frame| frame.0) {
                    let names: Vec<&str> = stack
                        .iter()
                        .filter_map(|frame| frame.1.as_deref())
                        .collect();
                    found.push((names.join("."), line));
                }
            }
            _ => {}
        }
    }
    found
}

/// Reads the settings file at `path`, or returns `None` when there is
/// none. A project's file must be a regular file inside it; the user's may
/// be a link to one.
fn read(path: &Path, name: String, layer: Layer) -> Option<File> {
    let metadata = if layer >= Layer::Project {
        fs::symlink_metadata(path)
    } else {
        fs::metadata(path)
    };
    let text = match metadata {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(_) => Err("it could not be read"),
        Ok(metadata) if metadata.file_type().is_symlink() => {
            Err("it is a symbolic link, which a project's settings file may not be")
        }
        Ok(metadata) if !metadata.is_file() => Err("it is not a regular file"),
        Ok(metadata) if metadata.len() > FILE_LIMIT => Err("it is larger than 256 KiB"),
        Ok(_) => {
            let mut text = String::new();
            // A project's file could become a link after the check above.
            let file = if layer >= Layer::Project {
                storage::open(path, Access::Read)
            } else {
                fs::File::open(path)
            };
            file.and_then(|file| file.take(FILE_LIMIT).read_to_string(&mut text))
                .map(|_| text)
                .map_err(|_| "it could not be read as UTF-8 text")
        }
    };
    Some(match text {
        Ok(text) => File::parse(&text, &name, layer),
        Err(why) => {
            let mut file = File::new(&name, layer);
            file.problems.push(format!("Ignored {name}: {why}."));
            file
        }
    })
}

/// The settings files for a working directory.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub user: Option<File>,
    /// The project folder, canonical, or `None` in the home folder.
    pub folder: Option<std::path::PathBuf>,
    /// The project's shared file, then its local overrides, those that
    /// exist.
    pub project: Vec<File>,
    /// Notices about the project's settings folder itself.
    notes: Vec<String>,
}

impl Found {
    /// Reads the user's file and the project's files for `workspace`, a
    /// canonical path. An earlier release's `.axio/settings.json` is
    /// noticed and never read.
    pub fn find(workspace: &Path, places: &Places) -> Found {
        let home = places
            .home
            .as_deref()
            .and_then(|home| fs::canonicalize(home).ok());
        let user = places.config.as_ref().and_then(|config| {
            let shown = fs::canonicalize(config)
                .unwrap_or_else(|_| config.clone())
                .join(USER_FILE);
            let name = match home
                .as_deref()
                .and_then(|home| shown.strip_prefix(home).ok())
            {
                Some(rest) => format!("~/{}", slashes(rest)),
                None => shown.display().to_string(),
            };
            read(&config.join(USER_FILE), name, Layer::User)
        });
        let mut found = Found {
            user,
            folder: places.project(workspace),
            project: Vec::new(),
            notes: Vec::new(),
        };
        let Some(folder) = &found.folder else {
            return found;
        };
        let depth = workspace.components().count() - folder.components().count();
        let shown = format!("{}{PROJECT_FOLDER}", "../".repeat(depth));
        let dir = folder.join(PROJECT_FOLDER);
        match fs::symlink_metadata(&dir) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                found.notes.push(format!(
                    "Ignored {shown}: it is a symbolic link, and a project's settings must be \
                     inside the project."
                ));
                return found;
            }
            Ok(metadata) if metadata.is_dir() => {}
            _ => return found,
        }
        if fs::symlink_metadata(dir.join(EARLIER_FILE)).is_ok() {
            found.notes.push(format!(
                "Ignored {shown}/{EARLIER_FILE}: it belongs to an earlier release of Axio, which \
                 this version does not read. Project settings go in {shown}/{PROJECT_FILE}."
            ));
        }
        for (file, layer) in [(PROJECT_FILE, Layer::Project), (LOCAL_FILE, Layer::Local)] {
            let name = format!("{shown}/{file}");
            found.project.extend(read(&dir.join(file), name, layer));
        }
        found
    }

    /// The settings from every file, the project's only when `trusted`,
    /// below `more` from the environment and flags.
    pub fn settings(&self, trusted: bool, more: impl IntoIterator<Item = Entry>) -> Settings {
        let project = self.project.iter().filter(|_| trusted);
        let files = self.user.iter().chain(project);
        Settings::new(
            files
                .flat_map(|file| file.entries.iter().cloned())
                .chain(more),
        )
    }

    /// The digest of what the project's files would apply, as the trust
    /// question lists it: each value they set that a project may set, with
    /// the file it comes from, in order. A trust decision records it and
    /// holds only while it is unchanged. Both the shared file and the local
    /// overrides count, whether or not version control tracks them, since
    /// a file inside a repository may have come with it. Ignored keys,
    /// layout and the order of keys within a file do not count, and a
    /// missing file counts as an empty one.
    pub fn digest(&self) -> String {
        let applied: Vec<(&str, &str, &Value)> = self
            .waiting()
            // The layer names the file without the working directory's
            // path to it, which notices include.
            .map(|entry| {
                let file = match entry.layer {
                    Layer::Local => LOCAL_FILE,
                    _ => PROJECT_FILE,
                };
                (file, entry.key, &entry.value)
            })
            .collect();
        let text = serde_json::to_vec(&applied).expect("settings serialize");
        let mut hash = Sha256::new();
        hash.update(b"axio project settings 2\n");
        hash.update(&text);
        let mut digest = String::from("sha256:");
        for byte in hash.finalize() {
            digest.push_str(&format!("{byte:02x}"));
        }
        digest
    }

    /// What trusting the folder would apply: every value its files set
    /// that a project may set.
    pub fn waiting(&self) -> impl Iterator<Item = &Entry> {
        self.project.iter().flat_map(|file| file.entries.iter())
    }

    /// One line for each problem with the files, and one naming every
    /// setting a project file sets that only the user may set.
    pub fn notices(&self) -> Vec<String> {
        let files = self.user.iter().chain(&self.project);
        let mut notices: Vec<String> = self
            .notes
            .iter()
            .chain(files.flat_map(|file| &file.problems))
            .cloned()
            .collect();
        let user_only: Vec<String> = self
            .project
            .iter()
            .flat_map(|file| {
                file.user_only
                    .iter()
                    .map(move |key| format!("{key} in {}", file.name))
            })
            .collect();
        if let Some((last, rest)) = user_only.split_last() {
            let (named, these) = match rest {
                [] => (last.clone(), "this"),
                rest => (format!("{} and {last}", rest.join(", ")), "these"),
            };
            notices.push(format!(
                "Ignored {named}: only your user settings may set {these}."
            ));
        }
        notices
    }
}

/// A model endpoint from the user's settings. Requests to it use the
/// Chat Completions API at its base URL.
#[derive(Clone, Debug, PartialEq)]
pub struct Endpoint {
    pub name: String,
    pub base_url: String,
    /// The models it serves. Only these may be chosen for it.
    pub models: Vec<String>,
    /// The environment variable its key comes from, or `None` for no key.
    pub key_variable: Option<String>,
    /// A model server on this machine, which may use plain HTTP and is
    /// reached only on loopback addresses.
    pub local: bool,
    /// The reasoning levels its models accept, in increasing order, or
    /// `None` when the user's settings do not say.
    pub reasoning: Option<Vec<Level>>,
    /// The context window, in tokens, the user gave each model that has
    /// one.
    pub context_windows: Vec<(String, u64)>,
    /// The file it came from, named as people read it.
    pub file: Option<String>,
}

impl Endpoint {
    /// The context window the user gave `model`, in tokens, if any.
    pub fn window(&self, model: &str) -> Option<u64> {
        self.context_windows
            .iter()
            .find(|(id, _)| id == model)
            .map(|(_, tokens)| *tokens)
    }

    fn stored(entry: &Entry) -> Option<Endpoint> {
        let value = &entry.value;
        let text = |field: &str| value.get(field)?.as_str().map(str::to_owned);
        Some(Endpoint {
            name: text("name")?,
            base_url: text("base_url")?,
            models: value
                .get("models")?
                .as_array()?
                .iter()
                .map(|model| model.as_str().map(str::to_owned))
                .collect::<Option<_>>()?,
            key_variable: match value.get("key_variable")? {
                Value::Null => None,
                _ => Some(text("key_variable")?),
            },
            local: value.get("local")?.as_bool()?,
            reasoning: match value.get("reasoning") {
                None | Some(Value::Null) => None,
                Some(levels) => Some(
                    levels
                        .as_array()?
                        .iter()
                        .map(|name| Level::parse(name.as_str()?))
                        .collect::<Option<_>>()?,
                ),
            },
            context_windows: match value.get("context_windows") {
                None | Some(Value::Null) => Vec::new(),
                Some(windows) => windows
                    .as_object()?
                    .iter()
                    .map(|(model, tokens)| Some((model.clone(), tokens.as_u64()?)))
                    .collect::<Option<_>>()?,
            },
            file: entry.file.clone(),
        })
    }
}

/// Settings combined from their layers.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Every value, lowest layer first.
    entries: Vec<Entry>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings::new([])
    }
}

impl Settings {
    /// Combines values from any layers with the built-in defaults. Within
    /// a layer, a later value wins.
    pub fn new(entries: impl IntoIterator<Item = Entry>) -> Settings {
        let limits = Limits::default();
        let defaults = [
            (FILE_BYTES, limits.file as u64),
            (TOTAL_BYTES, limits.total as u64),
            (MAX_STEPS_KEY, u64::from(STEP_LIMIT)),
        ]
        .map(|(key, value)| Entry {
            key,
            value: value.into(),
            layer: Layer::Default,
            file: None,
        });
        let mut entries: Vec<Entry> = defaults.into_iter().chain(entries).collect();
        entries.sort_by_key(|entry| entry.layer);
        Settings { entries }
    }

    /// The value that applies: the one from the highest layer.
    pub fn get(&self, key: &str) -> Option<&Entry> {
        self.entries.iter().rev().find(|entry| entry.key == key)
    }

    /// Every value of a list, lowest layer first.
    pub fn all(&self, key: &str) -> Vec<&Entry> {
        self.entries
            .iter()
            .filter(|entry| entry.key == key)
            .collect()
    }

    pub fn model(&self) -> Option<&Entry> {
        self.get(MODEL)
    }

    /// The reasoning level the highest layer chose, or `None` for the
    /// model's own.
    pub fn reasoning(&self) -> Option<Level> {
        Level::parse(self.get(REASONING)?.value.as_str()?)
    }

    /// The endpoint the user's settings define under `name`, or the file
    /// that defined it with a mistake. Only the user's layer defines
    /// endpoints.
    pub fn endpoint(&self, name: &str) -> Option<Result<Endpoint, String>> {
        let entry = self
            .endpoint_entries()
            .rev()
            .find(|entry| entry.value["name"] == name)?;
        Some(Endpoint::stored(entry).ok_or_else(|| entry.file.clone().unwrap_or_default()))
    }

    /// The variables the user's endpoints take keys from, which child
    /// processes never inherit.
    pub fn key_variables(&self) -> Vec<&str> {
        let mut variables: Vec<&str> = Vec::new();
        let valid = self
            .endpoint_entries()
            .filter(|entry| Endpoint::stored(entry).is_some());
        for variable in valid.filter_map(|entry| entry.value["key_variable"].as_str()) {
            if !variables.contains(&variable) {
                variables.push(variable);
            }
        }
        variables
    }

    /// Every endpoint the user's settings define without a mistake, by
    /// name.
    pub fn endpoints(&self) -> Vec<Endpoint> {
        let mut endpoints: Vec<Endpoint> = Vec::new();
        for endpoint in self.endpoint_entries().filter_map(Endpoint::stored) {
            match endpoints
                .iter_mut()
                .find(|known| known.name == endpoint.name)
            {
                Some(known) => *known = endpoint,
                None => endpoints.push(endpoint),
            }
        }
        endpoints
    }

    /// These settings with `entry` above every other value of its layer.
    pub fn with(&self, entry: Entry) -> Settings {
        let mut entries = self.entries.clone();
        entries.push(entry);
        entries.sort_by_key(|entry| entry.layer);
        Settings { entries }
    }

    fn endpoint_entries(&self) -> impl DoubleEndedIterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(|entry| entry.key == ENDPOINTS && entry.layer == Layer::User)
    }

    /// The approval rules of every layer. Their order does not matter.
    pub fn rules(&self) -> Vec<Rule> {
        self.entries
            .iter()
            .filter_map(|entry| match schema(entry.key)?.kind {
                Kind::Rules(decision) => Rule::parse(decision, entry.value.as_str()?).ok(),
                _ => None,
            })
            .collect()
    }

    /// Each model's compaction threshold the settings set, as the model's
    /// id and a number of tokens, lowest layer first, so a later one for
    /// the same model wins.
    pub fn thresholds(&self) -> Vec<(&str, u64)> {
        self.entries
            .iter()
            .filter(|entry| entry.key == THRESHOLDS)
            .filter_map(|entry| {
                Some((
                    entry.value["model"].as_str()?,
                    entry.value["tokens"].as_u64()?,
                ))
            })
            .collect()
    }

    /// The most requests one turn may send.
    pub fn max_steps(&self) -> u32 {
        self.get(MAX_STEPS_KEY)
            .and_then(|entry| entry.value.as_u64())
            .and_then(|steps| u32::try_from(steps).ok())
            .unwrap_or(STEP_LIMIT)
    }

    pub fn limits(&self) -> Limits {
        let bytes = |key| {
            self.get(key)
                .and_then(|entry| entry.value.as_u64())
                .map_or(0, |bytes| bytes as usize)
        };
        Limits {
            file: bytes(FILE_BYTES),
            total: bytes(TOTAL_BYTES),
        }
    }
}

/// A relative path with `/` between folders, as people write it.
fn slashes(path: &Path) -> String {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}
