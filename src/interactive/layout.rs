//! Assemble the live rows above and below the editor and position the cursor.

use super::{
    ADDED, BOLD, CHOSEN, DIM, Pending, Pick, Picker, REMOVED, Reply, Retrying, Session, Shade,
    WARNING, commands, mentions, query_tail, wording,
};
use axio_runtime::files::mention;
use axio_term::{Colour, Cursor, Drawn, Span, Style, Work};
use std::io::{self, Write};
use std::time::Instant;

type Rows = Vec<Vec<(String, Style)>>;
const MENU_HINT: &str = "↑ ↓ choose · Tab completes · Enter runs · Esc hides";

impl Session {
    /// Lays out the footer, then draws.
    pub(super) fn draw(&mut self) -> io::Result<()> {
        if self.approval.as_ref().is_some_and(|p| p.diff.is_some()) {
            return self.show_diff();
        }
        if matches!(self.picker, Some(Picker::Workspace(_))) {
            // The alternate screen cannot commit lines to normal scrollback.
            // Return inline before a long turn accumulates too much output.
            if self.transcript.pending_bytes() < 256 * 1024 {
                return self.workspace_rows();
            }
            self.close_workspace();
        }
        self.terminal.close_view()?;
        if self.design.live_timers() {
            self.count_seconds();
        }
        let size = self.inline.size();
        let cols = usize::from(size.cols);
        let half = self.half();
        if let Some(pending) = &mut self.approval
            && let Some(editor) = &mut pending.reason
        {
            let label = format!("Decline with reason · {}", pending.title);
            let text = editor.expanded();
            let hint = if text.trim().len() > super::REASON_BYTES {
                format!("Shorten to {} bytes · Esc back", super::REASON_BYTES)
            } else {
                if cols < 48 {
                    "Enter sends · Esc back"
                } else {
                    "Enter sends to model · Esc back · Ctrl+C stops"
                }
                .to_owned()
            };
            let view = editor.view(cols, half.saturating_sub(2).clamp(1, 5));
            let mut rows = Vec::new();
            if half >= 3 {
                rows.push(vec![Span::new(&label, BOLD)]);
            }
            let mut cursor = view.cursor();
            cursor.row += rows.len();
            if editor.is_empty() {
                rows.push(vec![Span::new("› Type a reason", DIM)]);
            } else {
                rows.extend(view.rows());
            }
            if half >= 2 {
                rows.push(vec![Span::new(&hint, DIM)]);
            }
            self.inline
                .set_footer(&rows.iter().map(Vec::as_slice).collect::<Vec<_>>());
            self.inline.set_cursor(Some(cursor));
            return self.draw_frame();
        }
        let mut above = Rows::new();
        let focus_cursor = self.panel_rows(&mut above, half, cols);
        let status = self.menu_rows(&mut above, half, cols);
        let reviewing = self.approval.is_some();
        let focused = reviewing || self.picker.is_some();
        let show_editor = if matches!(self.picker, Some(Picker::Appearance(_))) {
            above.len() < half
        } else {
            !focused || !self.control.editor().is_empty()
        };
        if self.design.spacing == "airy" && !focused && half >= above.len() + 5 {
            above.push(Vec::new());
        }
        let layout = size.footer(above.len(), status);
        let status = layout
            .show_status
            .then(|| self.status_row(cols, super::status::Fields::for_design(self.design)));
        let editor_rows = layout.editor_rows;
        let view = self.control.editor_mut().composer(
            cols,
            editor_rows,
            self.design.composer(),
            self.design.appearance(),
        );
        let mut footer: Vec<Vec<Span>> = above
            .iter()
            .map(|row| {
                row.iter()
                    .map(|(text, style)| Span::new(text, *style))
                    .collect()
            })
            .collect();
        let offset = footer.len();
        if show_editor {
            footer.extend(view.rows());
        }
        if let Some(status) = &status {
            footer.push(
                status
                    .iter()
                    .map(|(text, style)| Span::new(text, *style))
                    .collect(),
            );
        }
        let rows: Vec<&[Span]> = footer.iter().map(Vec::as_slice).collect();
        self.inline.set_footer(&rows);
        let cursor = view.cursor();
        self.inline.set_cursor(if focused {
            focus_cursor
        } else {
            Some(Cursor {
                row: offset + cursor.row,
                column: cursor.column,
            })
        });
        self.draw_frame()
    }

    fn panel_rows(&mut self, above: &mut Rows, half: usize, cols: usize) -> Option<Cursor> {
        if let Some(Picker::Jobs(view)) = &mut self.picker {
            let room = half.saturating_sub(usize::from(!self.control.editor().is_empty()));
            above.extend(view.rows(&self.monitor, room, self.design.live_timers()));
            return None;
        }
        if let Some((title, start)) = &self.searching {
            above.push(vec![(self.design.running(title, *start), DIM)]);
        }
        if self.picker.is_none()
            && self.approval.is_none()
            && half >= 7
            && self.queued.is_empty()
            && self.pending_change.is_none()
        {
            let summary = match self.design.layout {
                "workspace" => Some(format!(
                    "{} prompts · {} calls",
                    self.prompts.len(),
                    self.details.len()
                )),
                "inspector" => Some(
                    self.details
                        .back()
                        .map(|row| row.title.clone())
                        .unwrap_or_else(|| "No recent calls".into()),
                ),
                "review" => Some("Recent file edits".into()),
                "command-centre" => Some(format!(
                    "{} active · {} recent calls",
                    self.rows.len(),
                    self.details.len()
                )),
                _ => None,
            };
            if let Some(text) = summary {
                above.push(vec![
                    (
                        format!("F3 {}  ", self.design.layout),
                        self.design.appearance().accent(),
                    ),
                    (text, DIM),
                ]);
            }
        }
        if self.picker.is_none()
            && self.approval.is_none()
            && self.pending_change.is_none()
            && self.queued.is_empty()
            && !self.stopping
            && self.retrying.is_none()
        {
            if half > above.len() + 3
                && let Some(progress) = self.tasks.progress()
            {
                above.push(vec![(
                    axio_term::sanitize(&progress),
                    self.design.appearance().accent(),
                )]);
                if self.expanded {
                    for line in self
                        .tasks
                        .lines()
                        .take(half.saturating_sub(above.len() + 4).min(5))
                    {
                        above.push(vec![(axio_term::sanitize(&line), DIM)]);
                    }
                }
            }
            let room = half.saturating_sub(above.len() + 3).min(7);
            let summaries = self.design.reasoning == "summary";
            let thought = if summaries {
                self.fold.heading(self.design.live_timers())
            } else {
                None
            };
            let activity =
                self.expanded && (self.design.layout != "detailed" || self.fold.calls > 0);
            if room > 0 && (activity || thought.is_some()) {
                let key = self.bindings.label(axio_term::Key::ctrl('t'));
                let calls = self.fold.calls;
                let heading = thought.unwrap_or_else(|| {
                    format!(
                        "Activity · {calls} {}",
                        if calls == 1 { "call" } else { "calls" }
                    )
                });
                let action = if self.expanded { "fold" } else { "expand" };
                above.push(vec![(format!("{heading} · {key} {action}"), DIM)]);
                if self.expanded {
                    let preview = if summaries {
                        self.fold.preview(cols.saturating_sub(2), room - 1)
                    } else {
                        Vec::new()
                    };
                    let left = room - 1 - preview.len();
                    for line in preview {
                        above.push(vec![(format!("  {line}"), DIM)]);
                    }
                    for detail in self.details.iter().rev().take(calls.min(left)) {
                        above.push(vec![(
                            format!("  {}", axio_term::sanitize(&detail.title)),
                            DIM,
                        )]);
                    }
                }
            }
        }
        for item in &self.queued {
            let first = item.text.lines().next().unwrap_or("");
            above.push(vec![
                ("queued  ".into(), DIM),
                (first.into(), Style::PLAIN),
                (
                    format!("  #{}{}", item.id, if item.steer { " · steer" } else { "" }),
                    DIM,
                ),
            ]);
        }
        let space =
            half.saturating_sub(above.len() + usize::from(!self.control.editor().is_empty()));
        let mut focus_cursor = None;
        if let Some(change) = self.pending_change {
            above.push(vec![(format!("{change} · wait to send"), DIM)]);
        } else if let Some(Picker::StatusFields(editor)) = &self.picker {
            above.extend(editor.rows(space.saturating_sub(1)));
            if space >= 2 {
                above.push(self.status_row(cols, editor.fields));
            }
        } else if let Some(Picker::Themes(themes)) = &self.picker {
            above.extend(themes.rows(space));
        } else if let Some(Picker::Appearance(preview)) = &self.picker {
            above.extend(preview.rows(
                self.design,
                half.saturating_sub(above.len() + 3).max(1),
                cols,
            ));
        } else if let Some(Picker::Palette(palette)) = &self.picker {
            let row = above.len();
            let column = palette.render(above, space, cols);
            focus_cursor = Some(Cursor { row, column });
        } else if let Some(Picker::Models(picker)) = &self.picker {
            let (lines, cursor) = picker.render(space, cols);
            focus_cursor = cursor.map(|(row, column)| Cursor {
                row: above.len() + row,
                column,
            });
            above.extend(lines);
        } else if let Some(Picker::Changes(list)) = &mut self.picker {
            above.extend(list.rows(space, cols));
        } else if let Some(Picker::Undo(conflict)) = &mut self.picker {
            above.extend(conflict.rows(space, cols));
        } else if let Some(Picker::Sessions(sessions)) = &self.picker {
            // One row stays for the editor, as beside the branch picker.
            let space = half.saturating_sub(above.len() + 1);
            let (rows, column) = sessions.rows(space, cols, std::time::SystemTime::now());
            focus_cursor = Some(Cursor {
                row: above.len() + 1,
                column,
            });
            above.extend(rows);
        } else if let Some(Picker::Copy { blocks, picked }) = &self.picker {
            above.push(vec![(
                format!("Copy code · {}/{}", picked + 1, blocks.len()),
                BOLD,
            )]);
            let room = half.saturating_sub(above.len() + 2).max(1);
            let start = picked.saturating_sub(room - 1);
            for (row, (number, preview)) in blocks.iter().enumerate().skip(start).take(room) {
                let (mark, style) = if row == *picked {
                    ("›", CHOSEN)
                } else {
                    (" ", Style::PLAIN)
                };
                above.push(vec![(format!("{mark} {number} · {preview}"), style)]);
            }
            above.push(vec![("↑ ↓ choose · Enter copy · Esc cancel".into(), DIM)]);
        } else if let Some(Picker::Details(picked)) = self.picker {
            above.push(vec![("Open which activity?".into(), BOLD)]);
            let room = half.saturating_sub(above.len() + 2).max(1);
            let start = picked.saturating_sub(room - 1);
            let count = self.details.len();
            for row in start..count.min(start + room) {
                let title = &self.details[count - 1 - row].title;
                let style = if row == picked { CHOSEN } else { Style::PLAIN };
                above.push(vec![(format!("  {title}"), style)]);
            }
            above.push(vec![(
                "↑ ↓ choose · Enter shows its details · Esc closes".into(),
                DIM,
            )]);
        } else if let Some(Picker::Search(search)) = &self.picker {
            let prefix = if cols >= 24 {
                "Search prompts: "
            } else {
                "Find: "
            };
            let (visible, column) = query_tail(prefix, search.query(), cols);
            focus_cursor = Some(Cursor {
                row: above.len(),
                column,
            });
            above.push(vec![(prefix.into(), BOLD), (visible, Style::PLAIN)]);
            let matches = search.matches(&self.prompts);
            if matches.is_empty() {
                above.push(vec![("  No prompt matches.".into(), DIM)]);
            }
            let room = half.saturating_sub(above.len() + 2).max(1);
            let start = search.picked.saturating_sub(room - 1);
            for (row, &at) in matches.iter().enumerate().skip(start).take(room) {
                let preview = search.preview(&self.prompts[at]);
                let style = if row == search.picked {
                    CHOSEN
                } else {
                    Style::PLAIN
                };
                above.push(vec![(
                    format!(
                        "{}{}",
                        if row == search.picked { "▸ " } else { "  " },
                        preview
                    ),
                    style,
                )]);
            }
            above.push(vec![(
                "Type to search · ↑ ↓ or Ctrl+R choose · Enter puts it in the draft · Esc cancels"
                    .into(),
                DIM,
            )]);
        } else if let Some(Picker::Branch(picked)) = self.picker {
            above.push(vec![("Branch before which prompt?".into(), BOLD)]);
            let room = half.saturating_sub(above.len() + 2).max(1);
            let start = picked.saturating_sub(room - 1);
            let count = self.prompts.len();
            for row in start..count.min(start + room) {
                let text = &self.prompts[count - 1 - row];
                let first = text.lines().next().unwrap_or("");
                let style = if row == picked { CHOSEN } else { Style::PLAIN };
                above.push(vec![(format!("  {first}"), style)]);
            }
            above.push(vec![(
                "↑ ↓ choose · Enter branches before it · Esc closes".into(),
                DIM,
            )]);
        } else if let Some(pending) = &self.approval {
            self.review_rows(above, pending, half, cols);
        } else if self.stopping {
            above.push(vec![("Stopping…".into(), DIM)]);
        } else {
            match self.control.work() {
                Work::Idle => {}
                Work::Responding => {
                    let row = match &self.retrying {
                        Some(Retrying { name, retry, until }) => {
                            let left = self
                                .design
                                .live_timers()
                                .then(|| until.saturating_duration_since(Instant::now()));
                            let line = crate::provider::retrying(name, retry, left, false);
                            format!("{line} · Esc stops")
                        }
                        None => {
                            let stage = if self.compacting.is_some() {
                                "Compacting"
                            } else if self.text.is_some() {
                                "Receiving reply"
                            } else {
                                "Waiting for reply"
                            };
                            if !self.design.live_timers() {
                                format!("{stage} · Esc stops")
                            } else {
                                let secs = self.turn_started.elapsed().as_secs();
                                let mark = if self.design.motion == "pulse" {
                                    if secs.is_multiple_of(2) {
                                        "● "
                                    } else {
                                        "○ "
                                    }
                                } else {
                                    ""
                                };
                                format!("{mark}{stage} · {secs} s · Esc stops")
                            }
                        }
                    };
                    above.push(vec![(row, DIM)]);
                }
                Work::Tool => above.push(vec![(
                    "Esc stops the command · Ctrl+C stops the turn".into(),
                    DIM,
                )]),
            }
        }
        focus_cursor
    }

    fn review_rows(&self, above: &mut Rows, pending: &Pending, half: usize, cols: usize) {
        let guarded = self.control.guarded() && !self.control.editor().is_empty();
        let fixed = 3 + usize::from(guarded) + 1;
        if half >= above.len() + fixed + 2 && cols >= 40 {
            above.push(vec![(
                format!("{} · no sandbox · 1 needs you", self.policy_label()),
                DIM,
            )]);
        }
        let room = half.saturating_sub(above.len() + fixed);
        above.push(vec![
            ("Review  ".into(), Style::PLAIN.fg(Colour::Cyan).bold()),
            (pending.title.clone(), BOLD),
        ]);
        let shown = if pending.rows.len() > room {
            room.saturating_sub(1)
        } else {
            pending.rows.len()
        };
        for (row, shade) in &pending.rows[..shown] {
            let (row, style) = match shade {
                Shade::Added => (row.clone(), ADDED),
                Shade::Removed => (row.clone(), REMOVED),
                Shade::Context => (row.clone(), Style::PLAIN),
                Shade::Note => (row.clone(), DIM),
                Shade::Path => (wording::shorten(row, cols), DIM),
            };
            above.push(vec![(row, style)]);
        }
        let hidden = pending.rows.len() - shown;
        if hidden > 0 {
            let note = if pending.printed {
                format!("… {hidden} more lines, shown in full above")
            } else {
                format!("… {hidden} more lines")
            };
            above.push(vec![(note, DIM)]);
        }
        let (yes, hint) = match (&pending.reply, &pending.session) {
            (Reply::Call(_), Some(_)) => ("Yes, once", "y once · s session · n no · Esc declines"),
            (Reply::Call(_) | Reply::Attachment(_), _) => {
                ("Yes, once", "y yes · n no · Esc declines")
            }
            (Reply::Trust, _) => (
                "Yes, trust",
                "y trusts · n keeps them off · Esc asks next time",
            ),
            (Reply::Elsewhere, _) => (
                "Yes, continue here",
                "y continues here · n or Esc keeps it closed",
            ),
        };
        let mut choices = Vec::new();
        for pick in pending.picks() {
            let label = match pick {
                Pick::Yes => yes,
                Pick::Session => "Yes for this session",
                Pick::No => "No",
            };
            if !choices.is_empty() {
                choices.push(("   ".into(), Style::PLAIN));
            }
            let style = if *pick == pending.picked {
                CHOSEN
            } else {
                Style::PLAIN
            };
            choices.push((label.into(), style));
        }
        above.push(choices);
        if guarded {
            above.push(vec![(
                "Early keys went to the draft · Backspace edits draft".into(),
                DIM,
            )]);
        }
        let opening = self.control.prompt_opening(Instant::now());
        let hint = if opening {
            match pending.reply {
                Reply::Trust => "Review first · Esc asks next time",
                Reply::Elsewhere => "Review first · Esc keeps it closed",
                Reply::Call(_) | Reply::Attachment(_) => "Review first · Esc declines",
            }
        } else {
            hint
        };
        let hint = if matches!(pending.reply, Reply::Call(_)) && !opening {
            format!("{hint} · r reason")
        } else {
            hint.to_owned()
        };
        if pending.has_diff() && !opening {
            above.push(vec![(format!("d full diff · {hint}"), DIM)]);
        } else {
            above.push(vec![(hint, DIM)]);
        }
    }

    /// Returns whether the workspace line has space below the editor.
    fn menu_rows(&self, above: &mut Rows, half: usize, cols: usize) -> bool {
        // Reserve the editor and its workspace line before sizing the list.
        let frame = self.approval.is_none() && self.picker.is_none();
        let status = frame && half >= above.len() + 4 && cols >= 25;
        let divider = self.design.frame == "bare"
            && self.design.spacing != "compact"
            && status
            && half >= above.len() + 5
            && cols >= 36;
        let room_for_menu =
            half.saturating_sub(above.len() + 1 + usize::from(status) + usize::from(divider));
        if divider {
            above.push(vec![("─".repeat(cols.saturating_sub(1)), DIM)]);
        }
        if let Some(specs) = self.menu() {
            let room = room_for_menu.saturating_sub(1).max(1);
            let picked = self.menu.picked.min(specs.len() - 1);
            let first = picked.saturating_sub(room - 1);
            let label = |spec: &commands::Spec| {
                if cols < 48 {
                    spec.word.to_owned()
                } else {
                    commands::usage(spec)
                }
            };
            let width = specs
                .iter()
                .map(|spec| label(spec).len())
                .max()
                .unwrap_or(0);
            for (place, spec) in specs.iter().enumerate().skip(first).take(room) {
                let style = if place == picked {
                    CHOSEN
                } else {
                    Style::PLAIN
                };
                above.push(vec![
                    (
                        format!(
                            "{}{:width$}",
                            if place == picked { "▸ " } else { "  " },
                            label(spec)
                        ),
                        style,
                    ),
                    (format!("  {}", spec.summary), DIM),
                ]);
            }
            let hint = if cols >= MENU_HINT.chars().count() {
                MENU_HINT
            } else {
                "↑↓ pick · Enter run · Esc hide"
            };
            if room_for_menu >= 2 {
                above.push(vec![(hint.into(), DIM)]);
            }
        } else if room_for_menu > 0
            && let Some(value) = self.completion()
        {
            above.push(vec![(format!("Tab: {value}"), DIM)]);
        } else if self.mention_token().is_some() && !self.mentions.hidden {
            let draft = self.control.editor().text();
            let cursor = self.control.editor().cursor();
            if let Some(token) = mention::token_at(draft, cursor) {
                let hits = self.index.query(&token.query, mention::HITS);
                let picked = self.mentions.picked.min(hits.len().saturating_sub(1));
                let exact = hits
                    .get(picked)
                    .is_some_and(|path| mentions::sends(&token, path));
                let room = room_for_menu.max(1);
                above.extend(mentions::rows(
                    self.mentions.picked,
                    &hits,
                    room,
                    cols,
                    self.indexing,
                    exact,
                    self.index.stopped().is_some(),
                ));
            }
        }
        if self.warned.is_some_and(|warned| warned.elapsed() < WARNING) {
            above.push(vec![("Press Ctrl+C again to exit".into(), DIM)]);
        }

        status
    }

    /// Rewrites each running row whose whole seconds have changed, so
    /// its time moves at most once a second.
    fn count_seconds(&mut self) {
        for row in self.rows.values_mut() {
            let elapsed = row.started.elapsed();
            if elapsed.as_secs() != row.shown {
                row.shown = elapsed.as_secs();
                let title = wording::running_for(&row.title, elapsed);
                self.transcript.set_title(row.id, &title);
            }
        }
    }

    pub(super) fn draw_frame(&mut self) -> io::Result<()> {
        let mut out = io::stdout().lock();
        while self.inline.draw(&mut self.transcript, &mut out)? == Drawn::Pending {}
        out.flush()
    }
}
