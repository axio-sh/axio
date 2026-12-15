//! The settings a command runs with, and the trust a project folder needs
//! before its settings apply. `axio ask` never asks: it lists a project's
//! settings as not applied until the folder is trusted. The interactive
//! session asks once per folder, and again when what the project's settings
//! files would apply changes.

use std::path::Path;

use axio_runtime::places::Places;
use axio_runtime::settings::{Entry, Found, Layer, Settings, Trust};

use crate::provider::MODEL_VARIABLE;

/// Where the project folder stands, read only when it has settings that
/// wait for trust.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Standing {
    /// No decision is recorded.
    Undecided,
    /// The decision was made for other project settings.
    Changed,
    /// The decision was recorded without the settings it covered.
    Unknown,
    Trusted,
    Declined,
    /// No decision can be used; a notice says why.
    Unusable,
}

/// The settings files for the working directory, and its folder's trust.
pub(crate) struct Loaded {
    pub(crate) found: Found,
    /// Where decisions are kept, when there is a data folder.
    pub(crate) trust: Option<Trust>,
    pub(crate) standing: Standing,
    /// The digest of the project settings, which a decision records.
    pub(crate) digest: String,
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
    let digest = found.digest();
    let mut standing = Standing::Undecided;
    if let Some(folder) = &found.folder
        && found.waiting().next().is_some()
    {
        standing = match &trust {
            // Without a home folder, the home folder could pass for a
            // project, so no decision is used.
            _ if places.home.is_none() => {
                let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
                notices.push(format!(
                    "{home} is not set, so Axio cannot tell a project from your home folder. No \
                     folder's settings are trusted until it is set."
                ));
                Standing::Unusable
            }
            None => Standing::Undecided,
            Some(trust) => match trust.get(folder) {
                Ok(None) => Standing::Undecided,
                Ok(Some(recorded)) => match recorded.digest {
                    None => Standing::Unknown,
                    Some(made) if made != digest => Standing::Changed,
                    Some(_) if recorded.trusted => Standing::Trusted,
                    Some(_) => Standing::Declined,
                },
                Err(error) => {
                    notices.push(format!(
                        "Could not use the trust decisions: {error}. This folder counts as \
                         untrusted."
                    ));
                    Standing::Unusable
                }
            },
        };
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
        standing,
        digest,
        notices,
        more,
    }
}

impl Loaded {
    pub(crate) fn trusted(&self) -> bool {
        self.standing == Standing::Trusted
    }

    /// The settings that apply, with the project's only when `trusted`.
    pub(crate) fn settings(&self, trusted: bool) -> Settings {
        self.found.settings(trusted, self.more.iter().cloned())
    }

    /// Whether the folder has settings that wait for an answer: a first
    /// one, or one for settings that changed.
    pub(crate) fn undecided(&self) -> bool {
        matches!(
            self.standing,
            Standing::Undecided | Standing::Changed | Standing::Unknown
        ) && self.found.waiting().next().is_some()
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
        let review = crate::launcher::hint("Run axio here to review them and decide");
        let why = match self.standing {
            Standing::Declined => "you chose not to trust this folder".into(),
            Standing::Changed => format!("they changed since you last decided. {review}"),
            Standing::Unknown => format!(
                "your decision for this folder did not record which settings it covered. \
                 {review}"
            ),
            Standing::Unusable => "no trust decision can be used here".into(),
            Standing::Undecided | Standing::Trusted => {
                format!("this folder is not trusted yet. {review}")
            }
        };
        Some(format!(
            "Not applied: {}, because {why}.",
            listed.join("; ")
        ))
    }
}
