use super::*;

impl Axio {
    pub(super) fn navigation(
        &self,
        width: gpui::Pixels,
        short: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = if self.input == Some(Field::Search) {
            self.field.text().trim().to_lowercase()
        } else {
            String::new()
        };
        let commands = button(
            "commands",
            keys::hint("⇧⌘P", "Ctrl+Shift+P"),
            Icon::Search,
            Command::Commands,
            cx,
        )
        .text_size(type_size(12.))
        .text_color(TEXT_SECONDARY)
        .bg(SURFACE_TINT)
        .aria_label(keys::hint(
            "Commands · Command Shift P",
            "Commands · Control Shift P",
        ));
        let mut top = column().gap(px(2.)).flex_shrink_0();
        let mut bar = row().h(px(48.)).flex_shrink_0().child(drag());
        let hide =
            button("hide", "", Icon::Sidebar, Command::Sidebar, cx).aria_label("Hide sidebar");
        if short {
            bar = bar.child(commands).child(hide);
            top = top.child(bar);
        } else {
            top = top.child(bar.child(hide)).child(
                row()
                    .px(px(9.))
                    .mb(px(13.))
                    .gap(px(9.))
                    .child(mark(24.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(type_size(19.))
                            .child("Axio"),
                    )
                    .child(div().flex_1())
                    .child(commands),
            );
        }
        if self.index != 0 {
            top = top.child(
                button("new", "New chat", Icon::Note, Command::NewChat, cx)
                    .bg(SURFACE_TINT)
                    .child(div().flex_1())
                    .child(muted(keys::hint("⌘N", "Ctrl+N"))),
            );
        }
        top = top.child(
            button(
                "open",
                if self.index == 0 && !self.project().chat().note.is_empty() {
                    "Move draft…"
                } else {
                    "Open project"
                },
                Icon::Folder,
                Command::Pick,
                cx,
            )
            .child(div().flex_1())
            .child(muted(keys::hint("⌘O", "Ctrl+O"))),
        );
        if let Some(field) = self.input {
            top = top.child(
                column()
                    .key_context("ChatField")
                    .mt(px(6.))
                    .gap(px(4.))
                    .child(
                        div()
                            .w_full()
                            .h(px(35.))
                            .p(px(1.))
                            .rounded(px(7.))
                            .border_2()
                            .border_color(FOCUS_RING)
                            .bg(SURFACE_INPUT)
                            .child(self.field.view.clone()),
                    )
                    .child(
                        row()
                            .justify_end()
                            .child(button(
                                "cancel",
                                "Cancel",
                                Icon::Close,
                                Command::CancelField,
                                cx,
                            ))
                            .when(
                                field == Field::Search
                                    && self.index != 0
                                    && !self.archived
                                    && !query.is_empty(),
                                |s| {
                                    if self.project().loading {
                                        s.child(muted("Reading…"))
                                    } else {
                                        s.child(
                                            button(
                                                "search-saved",
                                                "Search saved",
                                                Icon::History,
                                                Command::SearchSaved,
                                                cx,
                                            )
                                            .aria_label("Search saved prompts in this project"),
                                        )
                                    }
                                },
                            )
                            .when(field == Field::Rename, |s| {
                                s.child(primary(button(
                                    "rename-ok",
                                    if !self.project().chat().custom_title.is_empty()
                                        && self.field.text().trim().is_empty()
                                    {
                                        "Reset"
                                    } else {
                                        "Save"
                                    },
                                    Icon::Pen,
                                    Command::ApplyTitle,
                                    cx,
                                )))
                            }),
                    ),
            );
        } else if self.projects.iter().any(|p| !p.root.as_os_str().is_empty()) {
            top = top.child(
                button("find", "Search chats", Icon::Search, Command::Search, cx)
                    .child(div().flex_1())
                    .child(muted(keys::hint("⌘K", "Ctrl+K"))),
            );
        }
        if self.index != 0 && self.input.is_none() {
            top = top.child(
                button(
                    "quick-open",
                    "Quick open",
                    Icon::File,
                    Command::QuickOpen,
                    cx,
                )
                .child(div().flex_1())
                .child(muted(keys::hint("⌘P", "Ctrl+P"))),
            );
        }
        let waiting = self
            .projects
            .iter()
            .flat_map(|p| &p.work.chats)
            .filter(|c| !c.archived && c.agent.pending_review().is_some())
            .count();
        let running: usize = self.projects.iter().map(|p| p.work.active_count()).sum();
        let unread = self
            .projects
            .iter()
            .flat_map(|p| &p.work.chats)
            .filter(|c| c.unread && !c.archived)
            .count();
        if self.input.is_none() && self.projects.iter().any(|p| !p.root.as_os_str().is_empty()) {
            top = top.child(
                button(
                    "activity",
                    "Activity",
                    Icon::History,
                    Command::ActivityList,
                    cx,
                )
                .child(div().flex_1())
                .when(unread > 0, |s| s.child(dot(STATUS_INFO_FG)))
                .child(if waiting > 0 {
                    muted(format!("{waiting} to review")).text_color(STATUS_WARNING_FG)
                } else if running > 0 {
                    muted(format!("{running} running")).text_color(STATUS_SUCCESS_FG)
                } else if unread > 0 {
                    muted(format!("{unread} new")).text_color(STATUS_INFO_FG)
                } else {
                    muted(keys::hint("⇧⌘A", "Ctrl+Shift+A"))
                }),
            );
        }
        let mut items = browse::Rows::default();
        let list = column()
            .id("project-browser")
            .flex_1()
            .overflow_y_scroll()
            .gap(px(2.));
        let mut found = false;
        let mut first_match = !self.archived && !query.is_empty();
        for (i, p) in self.projects.iter().enumerate().skip(1) {
            if p.root.as_os_str().is_empty() {
                continue;
            }
            let rows = p.matching(&query, self.archived);
            let load_archives =
                self.archived && self.index == i && p.has_archives() && query.is_empty();
            let saved = if self.index == i {
                p.visible_saved(&query, self.archived)
            } else {
                Vec::new()
            };
            let page = (!self.archived && self.index == i)
                .then(|| p.saved_page(&query))
                .flatten();
            if (!query.is_empty() || self.archived)
                && rows.is_empty()
                && saved.is_empty()
                && !load_archives
                && !page.is_some_and(|page| {
                    page.offset != 0 || page.offset_for(saved::Direction::Older).is_some()
                })
            {
                continue;
            }
            found = true;
            let collapsed = p.collapsed && query.is_empty() && !self.archived;
            items.push(
                button(
                    format!("project-{i}"),
                    project_label(&self.projects, i),
                    if collapsed { Icon::Folder } else { Icon::Down },
                    Command::Project(i),
                    cx,
                )
                .aria_label(format!(
                    "{} · {}",
                    project_label(&self.projects, i),
                    if collapsed { "collapsed" } else { "expanded" }
                ))
                .aria_expanded(!collapsed)
                .mt(px(3.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(div().flex_1())
                .when(collapsed && p.work.running(), |r| {
                    r.child(
                        muted(format!("{} running", p.work.active_count()))
                            .text_color(STATUS_SUCCESS_FG),
                    )
                })
                .when(p.buffers.values().any(project::Buffer::dirty), |s| {
                    s.child(dot(STATUS_INFO_FG))
                }),
                collapsed && i == self.index,
            );
            if collapsed {
                continue;
            }
            if i == self.index
                && !self.archived
                && query.is_empty()
                && (p.recoverable || p.drafts.is_some())
            {
                let label = p.drafts.as_ref().map_or("Recover workspace…", |r| r.label);
                items.push(
                    button(
                        "project-recovery",
                        label,
                        Icon::History,
                        Command::DraftRecovery,
                        cx,
                    )
                    .ml(px(12.))
                    .aria_label(format!("Draft recovery · {label} · Manage")),
                    false,
                );
            }
            let names = chat_names(&p.work.chats);
            for n in rows {
                let c = &p.work.chats[n];
                let state = if c.agent.pending_review().is_some() {
                    Some(("Review", STATUS_WARNING_FG))
                } else if c.agent.running() {
                    Some(("Running", STATUS_SUCCESS_FG))
                } else if !c.note.is_empty() {
                    Some(("Draft", STATUS_INFO_FG))
                } else {
                    c.agent.history.last().map(|answer| {
                        if answer.complete() {
                            ("Done", STATUS_SUCCESS_FG)
                        } else if answer.status == "Finished with errors" {
                            ("Errors", STATUS_WARNING_FG)
                        } else if answer.status == "Stopped" {
                            ("Stopped", TEXT_MUTED)
                        } else {
                            ("Failed", STATUS_DANGER_FG)
                        }
                    })
                };
                let title = c.label();
                let preview = c.prompt_preview(&query);
                let selected = i == self.index && n == p.selected;
                // The macOS adapter drops the selected state of a button, so
                // the name carries it too.
                let mut heard = format!(
                    "{} {}{}{}",
                    if self.archived { "Restore" } else { "Open" },
                    names[n],
                    match state {
                        Some(("Done", _)) => " · completed".into(),
                        Some((label, _)) if !self.archived =>
                            format!(" · {}", label.to_lowercase()),
                        _ => String::new(),
                    },
                    if selected { " · selected" } else { "" }
                );
                if c.unread {
                    heard.push_str(" · unread");
                }
                if let Some(snippet) = &preview {
                    heard.push_str(" · ");
                    heard.push_str(snippet);
                }
                let mut r = row()
                    .id(format!("session-{i}-{n}"))
                    .h(px(if preview.is_some() { 51. } else { 32. }))
                    .ml(px(12.))
                    .px(px(7.))
                    .border_2()
                    .border_color(CLEAR)
                    .gap(px(7.))
                    .flex_shrink_0()
                    .rounded(px(7.))
                    .role(Role::Button)
                    .tab_stop(true)
                    .focusable()
                    .aria_label(heard)
                    .aria_selected(selected)
                    .cursor_pointer()
                    .hover(|s| s.bg(SURFACE_HOVER))
                    .focus_visible(|s| s.border_color(FOCUS_RING))
                    .when(selected, |s| s.bg(SURFACE_SELECTED))
                    .when(c.unread, |r| r.child(dot(STATUS_INFO_FG)))
                    .when(c.pinned, |r| r.child(icon(Icon::Pin)))
                    .when(!c.pinned, |r| r.child(icon(Icon::Chat)))
                    .child(
                        column()
                            .flex_1()
                            .child(div().min_w_0().truncate().child(title))
                            .when_some(preview, |s, snippet| {
                                s.child(muted(snippet).truncate().text_color(STATUS_INFO_FG))
                            }),
                    )
                    .on_click(cx.listener(move |a, _, w, cx| a.act(Command::Chat(i, n), w, cx)));
                if first_match {
                    first_match = false;
                    r = r.child(muted("↵").text_color(STATUS_INFO_FG));
                }
                if self.archived {
                    r = r.child(muted("Restore"));
                } else if let Some((label, color)) = state {
                    r = if label == "Done" {
                        r.child(icon(Icon::Check))
                    } else {
                        r.child(muted(label).text_color(color).flex_shrink_0())
                    };
                }
                items.push(r, selected);
            }
            if i == self.index && (!self.archived || load_archives || !saved.is_empty()) {
                if query.is_empty() {
                    let label = if p.loading {
                        "Reading saved chats…"
                    } else if p.catalog.is_none() {
                        "Load saved chats"
                    } else {
                        "Refresh history"
                    };
                    items.push(
                        button("history", label, Icon::History, Command::LoadSaved, cx)
                            .ml(px(10.))
                            .text_color(TEXT_SECONDARY)
                            .text_size(type_size(12.)),
                        false,
                    );
                }
                if let Some(page) = page {
                    use saved::Direction::*;
                    if page.offset != 0 || page.offset_for(Older).is_some() {
                        items.info(
                            muted(format!(
                                "Saved · {}–{}",
                                page.offset + 1,
                                page.offset + page.rows.len()
                            ))
                            .ml(px(20.))
                            .mt(px(6.)),
                        );
                    }
                    for (direction, label, icon) in [
                        (Newer, "Newer chats", Icon::Up),
                        (Older, "Older chats", Icon::Down),
                    ] {
                        if page.offset_for(direction).is_some() {
                            items.push(
                                button(label, label, icon, Command::SavedPage(i, direction), cx)
                                    .ml(px(10.))
                                    .aria_label(format!("{label} · saved history")),
                                false,
                            );
                        }
                    }
                }
                for chat in saved {
                    let state = match chat.state {
                        "ready" => format!("{} turns", chat.turns),
                        "in_use" => "In use".into(),
                        "damaged" => "Damaged".into(),
                        _ => "Newer format".into(),
                    };
                    items.push(
                        button(
                            format!("saved-{i}-{}", chat.id),
                            p.saved_label(chat).to_owned(),
                            if p.is_pinned(&chat.id) {
                                Icon::Pin
                            } else {
                                Icon::Chat
                            },
                            Command::Restore(i, chat.id.clone()),
                            cx,
                        )
                        .aria_label(format!(
                            "{}{} · {state}",
                            if self.archived {
                                "Restore "
                            } else if p.is_pinned(&chat.id) {
                                "Pinned · "
                            } else {
                                ""
                            },
                            p.saved_label(chat)
                        ))
                        .ml(px(10.))
                        .child(div().flex_1())
                        .child(
                            muted(if self.archived && chat.state == "ready" {
                                "Restore".into()
                            } else {
                                state
                            })
                            .flex_shrink_0(),
                        ),
                        false,
                    );
                }
            }
        }
        if !found && (!query.is_empty() || self.archived) {
            items.info(
                muted(if self.archived {
                    "No archived chats"
                } else {
                    "No matching chats"
                })
                .ml(px(10.))
                .mt(px(10.)),
            );
        }
        if query.is_empty()
            && !self.archived
            && self
                .sample
                .as_ref()
                .is_some_and(|path| !self.projects.iter().any(|p| p.root == *path))
        {
            items.push(
                button("example", "Nocturne", Icon::Moon, Command::Sample, cx)
                    .child(div().flex_1())
                    .child(muted("Sample")),
                false,
            );
        }
        column()
            .track_focus(&self.sidebar_focus)
            .w(width - px(6.))
            .h_full()
            .px(px(12.))
            .flex_shrink_0()
            .bg(linear_gradient(
                166.,
                linear_color_stop(SURFACE_SIDEBAR_START, 0.),
                linear_color_stop(SURFACE_SIDEBAR_END, 0.72),
            ))
            .child(top)
            .child(
                row()
                    .mt(if short { px(6.) } else { px(21.) })
                    .mb(px(5.))
                    .pl(px(9.))
                    .flex_shrink_0()
                    .child(
                        muted(if self.archived {
                            "Archived"
                        } else {
                            "Projects"
                        })
                        .font_weight(FontWeight::SEMIBOLD),
                    ),
            )
            .child(items.render(list, &self.chat_browser, window, cx))
            .child(
                column()
                    .border_t_1()
                    .border_color(BORDER_ON_TINT)
                    .py(if short { px(3.) } else { px(10.) })
                    .gap(px(4.))
                    .flex_shrink_0()
                    .when(
                        self.projects.iter().any(|p| !p.root.as_os_str().is_empty()),
                        |s| {
                            s.child(button(
                                "archived",
                                if self.archived {
                                    "Show active chats"
                                } else {
                                    "Archived chats"
                                },
                                Icon::Archive,
                                Command::Archived,
                                cx,
                            ))
                        },
                    )
                    .child(
                        row()
                            .child(
                                button("scratch", "Scratchpad", Icon::Pen, Command::Project(0), cx)
                                    .when(self.index == 0, |s| {
                                        s.aria_label("Scratchpad · selected")
                                    })
                                    .aria_selected(self.index == 0)
                                    .when(self.index == 0, |s| s.bg(SURFACE_SELECTED))
                                    .when(self.projects[0].dirty(), |s| {
                                        s.child(dot(STATUS_INFO_FG))
                                    }),
                            )
                            .child(div().flex_1())
                            .child(
                                button("settings", "", Icon::Settings, Command::Settings, cx)
                                    .aria_label(keys::hint(
                                        "Settings · Command comma",
                                        "Settings · Control comma",
                                    )),
                            ),
                    ),
            )
            .into_any_element()
    }
}

// Chats can share a title, so a number tells them apart when read aloud.
fn chat_names(chats: &[project::Chat]) -> Vec<String> {
    let names: Vec<_> = chats.iter().map(project::Chat::label).collect();
    let mut counts = std::collections::HashMap::new();
    for title in &names {
        counts.entry(title).or_insert((0, 0)).0 += 1;
    }
    names
        .iter()
        .map(|title| {
            let (total, index) = counts.get_mut(title).unwrap();
            if *total == 1 {
                return title.clone();
            }
            *index += 1;
            format!("{title} {index}")
        })
        .collect()
}

#[cfg(test)]
#[test]
fn chats_with_the_same_title_get_distinct_names() {
    let chat = |title: &str| project::Chat {
        title: title.into(),
        ..Default::default()
    };
    let chats = [chat(""), chat("Tide"), chat(""), chat("Notes")];
    let names = chat_names(&chats);
    assert_eq!(names, ["New chat 1", "Tide", "New chat 2", "Notes"]);
}
