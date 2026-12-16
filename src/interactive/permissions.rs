//! The rules of an interactive session beyond its settings, and
//! `/permissions`, which lists every rule that applies.
//!
//! `s` on a command's approval approves, for the rest of the session,
//! each command of its line that no rule decided, exactly as written.
//! Those session rules live in memory only: nothing writes them to a
//! file, and a new or resumed session starts with none. They are allow
//! rules, so a deny or ask rule from the settings still wins.

use std::sync::{Mutex, MutexGuard, PoisonError};

use axio_core::permission::{Decision, Rule, Rules};
use axio_runtime::settings::{File, Layer, Settings};

use crate::settings::Standing;

#[cfg(test)]
mod tests;

/// The start of every rule setting's name.
const RULES: &str = "permissions.";

/// The rules approved for the session, shared by the interface, which
/// adds them when the user answers `s`, and the worker, which judges each
/// call with them.
#[derive(Debug, Default)]
pub(super) struct Approved(Mutex<Vec<Rule>>);

impl Approved {
    /// Adds the exact allow rules among `rules` that are not there yet.
    /// Any other rule is left out, so a session rule never covers more
    /// than the command it names.
    pub(super) fn add(&self, rules: &[Rule]) {
        let mut approved = self.lock();
        for rule in rules {
            if rule.is_exact() && rule.decision() == Decision::Allow && !approved.contains(rule) {
                approved.push(rule.clone());
            }
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// The approved rules, oldest first.
    pub(super) fn rules(&self) -> Vec<Rule> {
        self.lock().clone()
    }

    /// The rules that judge a call: the settings' and the approved ones.
    pub(super) fn with(&self, settings: &Rules) -> Rules {
        let mut rules = settings.rules().to_vec();
        rules.extend(self.rules());
        Rules::new(rules)
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Rule>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Why a project's settings wait, by where the folder's trust stands, or
/// `None` once it is trusted and they apply.
pub(super) fn waiting(standing: Standing) -> Option<&'static str> {
    match standing {
        Standing::Trusted => None,
        Standing::Declined => Some("you chose not to trust this folder"),
        Standing::Changed => Some("they changed since you last decided"),
        Standing::Unknown => Some("your decision did not record which settings it covered"),
        Standing::Unusable => Some("no trust decision can be used here"),
        Standing::Undecided => Some("this folder is not trusted yet"),
    }
}

/// The lines naming the rules of a project's settings `files` that do
/// not apply, under each file, and why: allow rules, which only the
/// user's settings may set, and every rule while the files wait for
/// trust, for the reason `waiting` gives.
pub(super) fn unapplied(files: &[File], waiting: Option<&str>) -> Vec<String> {
    let mut lines = Vec::new();
    for file in files {
        let mut rows: Vec<String> = file
            .user_only
            .iter()
            .filter(|key| key.starts_with(RULES))
            .map(|key| format!("  {key} · only your user settings may set it"))
            .collect();
        if let Some(why) = waiting {
            for entry in file.entries.iter() {
                if let (Some(decision), Some(rule)) =
                    (entry.key.strip_prefix(RULES), entry.value.as_str())
                {
                    rows.push(format!("  {decision} {rule} · {why}"));
                }
            }
        }
        if !rows.is_empty() {
            lines.push(format!("Not applied from {}", file.name));
            lines.extend(rows);
        }
    }
    lines
}

/// What `/permissions` shows: each rule that applies, deny rules first,
/// with where it comes from; then the `unapplied` lines and what happens
/// to a call that no rule matches.
pub(super) fn listing(settings: &Settings, session: &[Rule], unapplied: &[String]) -> String {
    let mut lines = Vec::new();
    for decision in [Decision::Deny, Decision::Ask, Decision::Allow] {
        let key = format!("{RULES}{}", decision.as_str());
        for entry in settings.all(&key) {
            let Some(rule) = entry.value.as_str() else {
                continue;
            };
            let file = entry.file.as_deref().map(|file| format!(" {file}"));
            let source = match entry.layer {
                Layer::User => format!("user settings{}", file.unwrap_or_default()),
                Layer::Project | Layer::Local => {
                    format!("trusted project settings{}", file.unwrap_or_default())
                }
                Layer::Environment => "environment".into(),
                Layer::Flag => "flag".into(),
                Layer::Default => "default".into(),
            };
            lines.push(format!("{} {rule} · {source}", decision.as_str()));
        }
    }
    lines.extend(session.iter().map(|rule| format!("{rule} · this session")));
    if lines.is_empty() {
        lines.push("No rules apply.".into());
    }
    lines.extend(unapplied.iter().cloned());
    lines.push("Without a matching rule, reads inside the workspace run, as do task updates, saved output reads and polling or stopping background commands started here. Other calls ask.".into());
    lines.join("\n")
}
