//! The settings a command runs with, and the trust a project folder needs
//! before its settings apply. `axio ask` never asks: it lists a project's
//! settings as not applied until the folder is trusted. The interactive
//! session asks once per folder.

use std::path::Path;

use axio_runtime::places::Places;
use axio_runtime::settings::{Entry, Found, Layer, Settings, Trust};

use crate::provider::MODEL_VARIABLE;

/// The settings files for the working directory, and its folder's trust.
pub(crate) struct Loaded {
    pub(crate) found: Found,
    /// Where decisions are kept, when there is a data folder.
    pub(crate) trust: Option<Trust>,
    /// The decision recorded for the project folder, read only when the
    /// folder has settings that wait for it.
    pub(crate) decision: Option<bool>,
    /// One line for each problem with the files or the trust record.
    pub(crate) notices: Vec<String>,
    /// Values from the environment and flags.
    more: Vec<Entry>,
}

/// Reads the settings for `workspace`, a canonical path, below `flags`
/// from the command line.
pub(crate) fn load(workspace: &Path, places: &Places, flags: Vec<Entry>) -> Loaded {
    let found = Found::find(workspace, places);
    let mut notices = found.notices();
    let trust = places.data.as_deref().map(Trust::new);
    let mut decision = None;
    if let (Some(trust), Some(folder)) = (&trust, &found.folder)
        && found.waiting().next().is_some()
    {
        match trust.get(folder) {
            Ok(recorded) => decision = recorded,
            Err(error) => notices.push(format!(
                "Could not read the trust decisions in {}: {error}. This folder counts as \
                 untrusted.",
                trust.path().display()
            )),
        }
    }
    // The model variable is the environment's only setting so far.
    let mut more: Vec<Entry> = std::env::var_os(MODEL_VARIABLE)
        .filter(|model| !model.is_empty())
        .map(|model| Entry::model(model.to_str().unwrap_or(""), Layer::Environment))
        .into_iter()
        .collect();
    more.extend(flags);
    Loaded {
        found,
        trust,
        decision,
        notices,
        more,
    }
}

impl Loaded {
    pub(crate) fn trusted(&self) -> bool {
        self.decision == Some(true)
    }

    /// The settings that apply, with the project's only when `trusted`.
    pub(crate) fn settings(&self, trusted: bool) -> Settings {
        self.found.settings(trusted, self.more.iter().cloned())
    }

    /// Whether the folder has settings that wait for a first answer.
    pub(crate) fn undecided(&self) -> bool {
        self.decision.is_none() && self.found.waiting().next().is_some()
    }

    /// One line naming the project settings that are not applied and why,
    /// when any wait for trust.
    pub(crate) fn untrusted(&self) -> Option<String> {
        if self.trusted() {
            return None;
        }
        let mut files: Vec<(&str, Vec<&str>)> = Vec::new();
        for entry in self.found.waiting() {
            let file = entry.file.as_deref().unwrap_or("");
            match files.iter_mut().find(|(name, _)| *name == file) {
                Some((_, keys)) if keys.contains(&entry.key) => {}
                Some((_, keys)) => keys.push(entry.key),
                None => files.push((file, vec![entry.key])),
            }
        }
        if files.is_empty() {
            return None;
        }
        let listed: Vec<String> = files
            .iter()
            .map(|(file, keys)| format!("{} from {file}", keys.join(", ")))
            .collect();
        let why = match self.decision {
            Some(false) => "you chose not to trust this folder",
            _ => "this folder is not trusted yet. Run axio here to review them and decide",
        };
        Some(format!(
            "Not applied: {}, because {why}.",
            listed.join("; ")
        ))
    }
}
