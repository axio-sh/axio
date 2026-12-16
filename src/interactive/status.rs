//! Compact session state. No settings, filesystem or credential lookups on redraw.

use axio_term::{Style, width};

use super::{DIM, Session};
use crate::compaction::Context;

const LABELS: [&str; 6] = [
    "Model",
    "Context",
    "Cost",
    "Folder",
    "Turns",
    "Details shortcut",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Fields([bool; LABELS.len()]);

impl Fields {
    pub fn decode(value: &serde_json::Value) -> Option<Self> {
        let mut fields = Self([false; LABELS.len()]);
        for name in value.as_array()? {
            let index = LABELS.iter().position(|&key| Some(key) == name.as_str())?;
            if std::mem::replace(&mut fields.0[index], true) {
                return None;
            }
        }
        Some(fields)
    }

    pub fn encode(self) -> serde_json::Value {
        LABELS
            .into_iter()
            .zip(self.0)
            .filter_map(|(name, on)| on.then_some(name))
            .collect()
    }

    pub fn for_design(design: super::appearance::Design) -> Self {
        if let Some(fields) = design.fields {
            return fields;
        }
        let mut shown = [design.status == "full"; LABELS.len()];
        shown[0] = design.status != "off";
        Self(shown)
    }
}

pub(super) struct Editor {
    pub fields: Fields,
    selected: usize,
}

impl Editor {
    pub fn new(fields: Fields) -> Self {
        Self {
            fields,
            selected: 0,
        }
    }

    pub fn key(&mut self, key: axio_term::KeyCode) {
        use axio_term::KeyCode;
        if let Some(row) = super::palette::navigate(self.selected, LABELS.len(), key) {
            self.selected = row;
            return;
        }
        let on = &mut self.fields.0[self.selected];
        match key {
            KeyCode::Char(' ') | KeyCode::Tab => *on = !*on,
            KeyCode::Right => *on = true,
            KeyCode::Left => *on = false,
            _ => {}
        }
    }

    pub fn rows(&self, space: usize) -> Vec<Vec<(String, Style)>> {
        let mut rows = Vec::new();
        if space >= 3 {
            rows.push(vec![("Status fields".into(), super::BOLD)]);
        }
        let room = space.saturating_sub(2).max(1);
        let start = self.selected.saturating_sub(room - 1);
        for (i, label) in LABELS.iter().enumerate().skip(start).take(room) {
            let (mark, style) = if i == self.selected {
                ("▸", super::CHOSEN)
            } else {
                (" ", Style::PLAIN)
            };
            let check = if self.fields.0[i] { "x" } else { " " };
            rows.push(vec![(format!("{mark} [{check}] {label}"), style)]);
        }
        if space >= 2 {
            rows.push(vec![(
                "Space toggle · Enter apply · Esc cancel".into(),
                DIM,
            )]);
        }
        rows
    }
}

#[derive(Default)]
pub(super) struct Status {
    pub(super) context: Option<Context>,
    pub(super) cost: Option<u64>,
}

impl Status {
    fn context(&self) -> Option<String> {
        let used = self.context.as_ref()?;
        let prefix = if used.estimated { "~" } else { "" };
        Some(match used.percent() {
            Some(percent) => format!("{prefix}{percent}% context"),
            None => format!("{prefix}{} tokens", crate::context::grouped(used.tokens)),
        })
    }
}

impl Session {
    fn model_label(&self) -> String {
        self.current_model().unwrap_or_else(|| match self.backend {
            super::Backend::None if self.settings.model().is_some() => {
                "Setup needed · /provider".into()
            }
            super::Backend::None => "No model · /provider".into(),
            super::Backend::Broken(_) => "Setup needed".into(),
            _ => "Offline script".into(),
        })
    }

    fn at_home(&self) -> bool {
        self.start.places.home.as_ref() == Some(&self.start.workspace)
    }

    pub(super) fn warn_scope(&mut self) {
        let scope = if self.start.workspace.parent().is_none() {
            "the filesystem root"
        } else if self.at_home() {
            "your home folder"
        } else {
            return;
        };
        self.transcript.notice(axio_term::Notice::Info, &format!(
            "Working in {scope}. File tools can read across this folder. Start in a project folder to narrow the scope."
        ));
    }

    pub(super) fn show_status(&mut self) {
        let mut lines = vec![
            format!("Workspace: {}", self.start.workspace.display()),
            format!("Model: {}", self.model_label()),
            format!("Approvals: {} · no sandbox", self.policy_label()),
        ];
        if let Some(view) = self.view() {
            lines.push(view.status());
        }
        if let Some(id) = &self.session_id {
            lines.push(format!(
                "Resume with {}",
                super::resume_command(id, &self.settings)
            ));
        } else if matches!(self.backend, super::Backend::None) {
            lines.push("Ctrl+G opens provider setup and keeps your draft".into());
        } else if !matches!(self.backend, super::Backend::Broken(_)) {
            lines.push("New session · send a prompt to start recording".into());
        }
        lines.push("/permissions shows the active rules · /usage shows totals\n/status fields changes the footer".into());
        let id = self.transcript.output("Session");
        self.transcript.append(id, &lines.join("\n"));
        self.transcript.finish(id, axio_term::Outcome::Done);
    }

    pub(super) fn show_usage(&mut self) {
        let id = self.transcript.output("Usage");
        self.transcript.append(
            id,
            self.usage_details
                .as_deref()
                .unwrap_or("No usage reported in this session yet."),
        );
        if self.model_label().starts_with("chatgpt:") {
            self.transcript.append(
                id,
                "\nUsing ChatGPT plan · Manage usage at https://chatgpt.com/settings/usage",
            );
        }
        self.transcript.finish(id, axio_term::Outcome::Done);
    }

    pub(super) fn policy_label(&self) -> &'static str {
        if self.configured_rules || !self.approved.is_empty() {
            "custom rules"
        } else {
            "default"
        }
    }

    pub(super) fn status_row(&self, cols: usize, fields: Fields) -> Vec<(String, Style)> {
        let model = self.model_label();
        let folder = if self.at_home() {
            Some("~".into())
        } else {
            self.start
                .workspace
                .file_name()
                .map(|name| axio_term::sanitize(&name.to_string_lossy()).replace(['\n', '\t'], " "))
                .or_else(|| Some(self.start.workspace.display().to_string()))
        };
        let turn = if self.session_id.is_none() && self.prompts.is_empty() {
            "New session".to_owned()
        } else {
            match self.prompts.len() {
                0 => "Session".to_owned(),
                1 => "1 turn".to_owned(),
                n => format!("{n} turns"),
            }
        };
        let plan = model.starts_with("chatgpt:");
        let [show_model, context, cost, workspace, turns, details] = fields.0;
        let policy = format!("{} · no sandbox", self.policy_label());
        let mut used = width(&policy);
        let model =
            if matches!(self.backend, super::Backend::None) && used + 3 + width(&model) > cols {
                "/provider".to_owned()
            } else {
                model
            };
        let mut row = vec![(policy, DIM)];
        let accent = self.design.appearance().accent();
        for (field, style) in [
            (plan.then(|| "Using ChatGPT plan".to_owned()), DIM),
            (self.status.context().filter(|_| context), DIM),
            (
                self.status
                    .cost
                    .filter(|_| cost)
                    .map(|cost| crate::usage::cost(Some(cost))),
                DIM,
            ),
            (show_model.then_some(model), accent),
            (folder.filter(|_| workspace), DIM),
            (turns.then_some(turn), DIM),
            (
                (details && !self.details.is_empty())
                    .then(|| format!("{} details", self.bindings.label(axio_term::Key::ctrl('o')))),
                DIM,
            ),
        ] {
            let Some(field) = field else {
                continue;
            };
            let len = width(&field) + 3;
            if !field.is_empty() && used + len <= cols {
                row.push((" · ".into(), DIM));
                row.push((field, style));
                used += len;
            }
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_field_combinations_round_trip_and_invalid_lists_fail_closed() {
        for mask in 0..64 {
            let fields = Fields(std::array::from_fn(|i| mask & (1 << i) != 0));
            assert_eq!(Fields::decode(&fields.encode()), Some(fields));
            let mut editor = Editor::new(fields);
            editor.key(axio_term::KeyCode::End);
            for space in 1..=10 {
                let rows = editor.rows(space);
                assert!(rows.len() <= space);
                assert!(
                    rows.iter()
                        .any(|r| r[0].0.starts_with('▸') && r[0].0.contains("Details shortcut"))
                );
            }
        }
        for bad in [
            serde_json::json!(["Model", "Model"]),
            serde_json::json!(["Approvals"]),
            serde_json::json!([7]),
        ] {
            assert!(Fields::decode(&bad).is_none());
        }
    }

    #[test]
    fn context_distinguishes_unknown_windows_and_estimates() {
        let mut status = Status::default();
        assert_eq!(status.context(), None);
        status.context = Some(Context {
            tokens: 1234,
            window: None,
            estimated: true,
        });
        assert_eq!(status.context().as_deref(), Some("~1,234 tokens"));
        status.context = Some(Context {
            tokens: 529,
            window: Some(2000),
            estimated: false,
        });
        assert_eq!(status.context().as_deref(), Some("26% context"));
    }
}
