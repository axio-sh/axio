//! Compact session state. No settings, filesystem or credential lookups on redraw.

use axio_term::{Style, width};

use super::{DIM, Session};
use crate::compaction::Context;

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
        lines.push("/permissions shows the active rules · /usage shows totals".into());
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

    pub(super) fn status_row(&self, cols: usize) -> Vec<(String, Style)> {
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
        let mut row = vec![(model, self.design.appearance().accent())];
        if self.design.status == "model" && !plan {
            return row;
        }
        let mut used = width(&row[0].0);
        for field in [
            plan.then(|| "Using ChatGPT plan".to_owned()),
            self.status.context(),
            self.status.cost.map(|cost| crate::usage::cost(Some(cost))),
            folder,
            Some(turn),
            (!self.details.is_empty())
                .then(|| format!("{} details", self.bindings.label(axio_term::Key::ctrl('o')))),
        ]
        .into_iter()
        .flatten()
        {
            let len = width(&field) + 3;
            if !field.is_empty() && used + len <= cols {
                row.push((format!(" · {field}"), DIM));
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
