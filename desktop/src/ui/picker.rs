use super::*;

impl Axio {
    pub(super) fn picker_panel(
        &self,
        picker: &crate::picker::Picker,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = match picker.total {
            _ if picker.creating.is_some() => String::new(),
            _ if picker.project_search && picker.loading.is_some() => "Searching…".to_owned(),
            _ if picker.project_search && self.field.text().is_empty() => String::new(),
            _ if picker.loading.is_some() => "Looking for files…".to_owned(),
            n if n > picker.matches.len() => format!("First {} of {n}", picker.matches.len()),
            0 => "No matches".into(),
            n => format!("{} of {n}", picker.selected + 1),
        };
        let mut results = column()
            .id("picker-results")
            .track_scroll(&picker.scroll)
            .overflow_y_scroll()
            .gap(px(2.))
            .px(px(6.))
            .py(px(6.));
        if picker.matches.is_empty() && picker.loading.is_none() {
            results = results.child(
                muted(if picker.creating.is_some() {
                    "Enter a file name or a project path in an existing folder."
                } else if picker.project_search && self.field.text().is_empty() {
                    "Search visible files and unsaved edits in this project."
                } else if picker.project_search {
                    "Try another phrase on one line, up to 1 KiB."
                } else if picker.activity.is_some() && picker.entries.is_empty() {
                    "No agent turns in this window yet."
                } else if let Some(filter) = picker.activity
                    && self.field.text().trim().is_empty()
                {
                    use crate::picker::Filter;
                    match filter {
                        Filter::All => "No agent turns in this window yet.",
                        Filter::Unread => "All replies have been read.",
                        Filter::Running => "No agents are running.",
                        Filter::Review => "No actions are waiting for review.",
                    }
                } else if picker.files
                    && picker.position.is_some()
                    && self.field.text().trim().starts_with(':')
                {
                    "Open a file first, or enter a file name before the line number."
                } else if picker.files && picker.entries.is_empty() {
                    "No visible project files found."
                } else {
                    "Try a shorter search or clear the field."
                })
                .p(px(12.)),
            );
        }
        for (n, i) in picker.matches.iter().enumerate() {
            let e = &picker.entries[*i];
            let (dir, title) = if let Command::OpenHit(hit) = &e.command {
                (hit.path.as_str(), hit.preview.as_str())
            } else if picker.files {
                e.label.rsplit_once('/').unwrap_or(("", e.label.as_str()))
            } else {
                ("", e.label.as_str())
            };
            let hint = if let Command::OpenHit(hit) = &e.command {
                format!("Line {}", hit.line)
            } else if let Command::Chat(i, n) = e.command {
                let chat = &self.projects[i].work.chats[n];
                format!(
                    "{}{}",
                    if chat.unread { "New · " } else { "" },
                    chat.agent.activity()
                )
            } else {
                e.hint.to_owned()
            };
            let selected = picker.selected == n;
            let hint = match picker.position {
                Some((line, 1)) if selected => format!("Line {line}"),
                Some((line, column)) if selected => format!("Line {line}, Col {column}"),
                _ => hint,
            };
            let glyph = match e.command {
                Command::CreateFile(..)
                | Command::NewFile
                | Command::File(_)
                | Command::OpenHit(_)
                | Command::FocusFile => Icon::File,
                Command::Files | Command::Pick => Icon::Folder,
                Command::Terminal => Icon::Terminal,
                Command::NewChat => Icon::Note,
                Command::Chat(..) | Command::NextUnread => Icon::Chat,
                Command::ActivityList | Command::ActivityFilter(_) | Command::DraftRecovery => {
                    Icon::History
                }
                Command::Settings => Icon::Settings,
                Command::ResetLayout => Icon::Reload,
                Command::Narrower | Command::Wider => Icon::Sidebar,
                Command::NextReview | Command::CompareScope(_) => Icon::Diff,
                Command::TallerTerminal | Command::ShorterTerminal => Icon::Terminal,
                Command::Sidebar => Icon::Sidebar,
                Command::Draft => Icon::Chat,
                Command::Latest => Icon::Down,
                Command::Rename => Icon::Pen,
                Command::Changes | Command::ChangedLines | Command::OpenChange(..) => Icon::Diff,
                Command::Archived | Command::ChatOrganization => Icon::Archive,
                _ => Icon::Search,
            };
            let cmd = e.command.clone();
            results = results.child(
                row()
                    .id(("pick", *i))
                    .h(px(37.))
                    .gap(px(9.))
                    .px(px(10.))
                    .flex_shrink_0()
                    .rounded(px(7.))
                    .role(Role::Button)
                    .cursor_pointer()
                    .aria_label(format!("{} {}", e.label, hint))
                    .aria_selected(selected)
                    .hover(|s| s.bg(SURFACE_HOVER))
                    .when(selected, |s| s.bg(SURFACE_SELECTED))
                    .child(icon(glyph))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(title.to_owned()),
                    )
                    .when(!dir.is_empty(), |s| {
                        s.child(muted(dir.to_owned()).min_w_0().max_w(px(210.)).truncate())
                    })
                    .child(div().flex_1())
                    .child(muted(hint).flex_shrink_0())
                    .when(selected, |s| s.child(muted("↵").text_color(STATUS_INFO_FG)))
                    .on_mouse_down(gpui::MouseButton::Left, |_, w, _| w.prevent_default())
                    .on_click(
                        cx.listener(move |app, _, w, cx| app.select_entry(cmd.clone(), w, cx)),
                    ),
            );
        }
        let title = if picker.creating.is_some() {
            "New file"
        } else if picker.changed_lines {
            "Jump to changed line"
        } else if picker.settings {
            "Settings"
        } else if picker.project_search {
            "Find in project"
        } else if picker.activity.is_some() {
            "Agent activity"
        } else if picker.files {
            "Quick open"
        } else {
            "Commands"
        };
        let (other, shortcut, cmd) = if picker.files {
            (
                "Commands",
                keys::hint("⇧⌘P", "Ctrl+Shift+P"),
                Command::Commands,
            )
        } else {
            ("Quick open", keys::hint("⌘P", "Ctrl+P"), Command::QuickOpen)
        };
        column()
            .flex_1()
            .items_center()
            .px(px(18.))
            .pt(px(20.))
            .pb(px(18.))
            .child(
                column()
                    .w_full()
                    .max_w(px(640.))
                    .max_h(px(486.))
                    .gap(px(10.))
                    .child(
                        row()
                            .flex_shrink_0()
                            .gap(px(12.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(type_size(16.))
                                    .child(title),
                            )
                            .child(muted(count))
                            .child(div().flex_1())
                            .when(self.index != 0, |s| {
                                s.child(
                                    button("mode", other, Icon::Search, cmd, cx)
                                        .child(muted(shortcut)),
                                )
                            })
                            .child(
                                button("dismiss-picker", "", Icon::Close, Command::CancelField, cx)
                                    .aria_label("Close picker"),
                            ),
                    )
                    .child(
                        row()
                            .gap(px(8.))
                            .px(px(10.))
                            .h(px(42.))
                            .flex_shrink_0()
                            .border_2()
                            .border_color(FOCUS_RING)
                            .rounded(px(9.))
                            .bg(SURFACE_INPUT)
                            .child(icon(Icon::Search))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(32.))
                                    .key_context("Picker")
                                    .child(self.field.view.clone()),
                            ),
                    )
                    .when_some(picker.activity, |s, active| {
                        use crate::picker::Filter;
                        let mut filters = row().gap(px(4.)).flex_shrink_0().flex_wrap();
                        for (filter, label, glyph) in [
                            (Filter::All, "All", Icon::History),
                            (Filter::Running, "Running", Icon::Chat),
                            (Filter::Review, "Needs review", Icon::Diff),
                            (Filter::Unread, "Unread", Icon::Down),
                        ] {
                            let selected = active == filter;
                            filters = filters.child(
                                button(label, label, glyph, Command::ActivityFilter(filter), cx)
                                    .aria_selected(selected)
                                    .when(selected, |s| {
                                        s.bg(SURFACE_ACTIVE).border_color(BORDER_STRONG)
                                    }),
                            );
                        }
                        s.child(filters)
                    })
                    .child(
                        column()
                            .min_h_0()
                            .bg(SURFACE_RAISED)
                            .rounded(px(10.))
                            .border_1()
                            .border_color(BORDER_DEFAULT)
                            .child(results)
                            .child(
                                row()
                                    .px(px(14.))
                                    .h(px(36.))
                                    .flex_shrink_0()
                                    .gap(px(18.))
                                    .border_t_1()
                                    .border_color(BORDER_DEFAULT)
                                    .child(muted("↑ ↓  Select"))
                                    .child(muted("↵  Open"))
                                    .child(muted("Esc  Cancel"))
                                    .child(div().flex_1())
                                    .when(picker.partial, |s| {
                                        s.child(muted("Partial list").text_color(STATUS_WARNING_FG))
                                    }),
                            ),
                    ),
            )
    }
}
