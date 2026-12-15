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
    pub(super) fn status_row(&self, cols: usize) -> Vec<(String, Style)> {
        let model = self.current_model().unwrap_or_else(|| match self.backend {
            super::Backend::None => "Axio".into(),
            super::Backend::Broken(_) => "Setup needed".into(),
            _ => "Offline script".into(),
        });
        let folder =
            self.start.workspace.file_name().map(|name| {
                axio_term::sanitize(&name.to_string_lossy()).replace(['\n', '\t'], " ")
            });
        let turn = if self.session_id.is_none() && self.prompts.is_empty() {
            "New session".to_owned()
        } else {
            match self.prompts.len() {
                0 => "Session".to_owned(),
                1 => "1 turn".to_owned(),
                n => format!("{n} turns"),
            }
        };
        let mut row = vec![(model, Style::PLAIN.fg(axio_term::Colour::Cyan))];
        let mut used = width(&row[0].0);
        for field in [
            self.status.context(),
            self.status.cost.map(|cost| crate::usage::cost(Some(cost))),
            folder,
            Some(turn),
            (!self.details.is_empty()).then(|| "Ctrl+O details".to_owned()),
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
