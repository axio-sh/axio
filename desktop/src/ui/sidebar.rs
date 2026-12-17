use super::*;

impl Axio {
    pub(super) fn navigation(&self, width: gpui::Pixels, cx: &mut Context<Self>) -> AnyElement {
        let query = if self.input == Some(Field::Search) {
            self.field.text().trim().to_lowercase()
        } else {
            String::new()
        };
        let mut top = column()
            .gap(px(2.))
            .flex_shrink_0()
            .child(row().h(px(48.)).flex_shrink_0().child(drag()).child(
                button("hide", "", Icon::Sidebar, Command::Sidebar, cx).aria_label("Hide sidebar"),
            ))
            .child(
                row()
                    .px(px(9.))
                    .mb(px(13.))
                    .gap(px(9.))
                    .child(mark(24.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(19.))
                            .child("Axio"),
                    ),
            );
        if self.index != 0 {
            top = top.child(
                button("new", "New chat", Icon::Note, Command::NewChat, cx)
                    .bg(rgba(0xffffff12))
                    .child(div().flex_1())
                    .child(muted("⇧⌘N")),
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
            .child(muted("⌘O")),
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
                            .p(px(2.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(rgb(BLUE))
                            .bg(rgb(0x1d1f26))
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
                            .when(field == Field::Rename, |s| {
                                s.child(primary(button(
                                    "rename-ok",
                                    "Save",
                                    Icon::Pen,
                                    Command::ApplyTitle,
                                    cx,
                                )))
                            }),
                    ),
            );
        } else if self.projects.len() > 1 {
            top = top.child(
                button("find", "Search chats", Icon::Search, Command::Search, cx)
                    .child(div().flex_1())
                    .child(muted("⌘K")),
            );
        }
        let mut list = column()
            .id("project-browser")
            .flex_1()
            .overflow_y_scroll()
            .gap(px(2.));
        let mut found = false;
        for (i, p) in self.projects.iter().enumerate().skip(1) {
            let rows = p.matching(&query, self.archived);
            let saved: Vec<_> = p
                .catalog
                .iter()
                .flatten()
                .enumerate()
                .filter(|(_, r)| {
                    !self.archived
                        && r.title.to_lowercase().contains(&query)
                        && !p
                            .work
                            .chats
                            .iter()
                            .any(|c| c.agent.session.as_ref() == Some(&r.id))
                })
                .collect();
            if (!query.is_empty() || self.archived) && rows.is_empty() && saved.is_empty() {
                continue;
            }
            found = true;
            let collapsed = p.collapsed && query.is_empty() && !self.archived;
            list = list.child(
                button(
                    format!("project-{i}"),
                    project_label(&self.projects, i),
                    if collapsed { Icon::Folder } else { Icon::Down },
                    Command::Project(i),
                    cx,
                )
                .mt(px(3.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(div().flex_1())
                .when(collapsed && p.work.running(), |r| {
                    r.child(muted("Running").text_color(rgb(MINT)))
                })
                .when(p.buffers.values().any(project::Buffer::dirty), |s| {
                    s.child(dot(BLUE))
                }),
            );
            if collapsed {
                continue;
            }
            for n in rows {
                let c = &p.work.chats[n];
                let state = if c.agent.running() {
                    Some(("Running", MINT))
                } else if !c.note.is_empty() {
                    Some(("Draft", BLUE))
                } else {
                    c.agent.history.last().map(|answer| {
                        if answer.complete() {
                            ("Done", MINT)
                        } else if answer.status == "Stopped" {
                            ("Stopped", MUTED)
                        } else {
                            ("Failed", 0xffbc96)
                        }
                    })
                };
                let title = c.label();
                let mut r = row()
                    .id(format!("session-{i}-{n}"))
                    .h(px(32.))
                    .ml(px(12.))
                    .px(px(9.))
                    .gap(px(7.))
                    .flex_shrink_0()
                    .rounded(px(7.))
                    .role(Role::Button)
                    .tab_stop(true)
                    .focusable()
                    .aria_label(format!(
                        "{} {title}",
                        if self.archived { "Restore" } else { "Open" }
                    ))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff15)))
                    .focus_visible(|s| s.bg(rgb(0x345399)))
                    .when(i == self.index && n == p.selected, |s| {
                        s.bg(rgba(0x8caeff38))
                    })
                    .when(c.pinned, |r| r.child(icon(Icon::Pin)))
                    .when(!c.pinned, |r| r.child(icon(Icon::Chat)))
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .on_click(cx.listener(move |a, _, w, cx| a.act(Command::Chat(i, n), w, cx)));
                if self.archived {
                    r = r.child(muted("Restore"));
                } else if let Some((label, color)) = state {
                    r = if label == "Done" {
                        r.child(dot(color))
                            .aria_label(format!("Open {} · completed", c.label()))
                    } else {
                        r.child(muted(label).text_color(rgb(color)).flex_shrink_0())
                    };
                }
                list = list.child(r);
            }
            if !self.archived && i == self.index {
                list = list.child(if p.loading {
                    muted("Reading saved chats…")
                        .ml(px(21.))
                        .my(px(8.))
                        .into_any_element()
                } else {
                    button(
                        "history",
                        if p.catalog.is_none() {
                            "Load saved chats"
                        } else {
                            "Refresh history"
                        },
                        Icon::History,
                        Command::LoadSaved,
                        cx,
                    )
                    .ml(px(10.))
                    .text_color(rgb(0xaebedc))
                    .text_size(px(12.))
                    .into_any_element()
                });

                for (n, chat) in saved {
                    let state = match chat.state {
                        "ready" => format!("{} turns", chat.turns),
                        "in_use" => "In use".into(),
                        "damaged" => "Damaged".into(),
                        _ => "Newer format".into(),
                    };
                    list = list.child(
                        button(
                            format!("saved-{n}"),
                            chat.title.clone(),
                            Icon::Chat,
                            Command::Restore(n),
                            cx,
                        )
                        .ml(px(10.))
                        .child(div().flex_1())
                        .child(muted(state).flex_shrink_0()),
                    );
                }
            }
        }
        if !found && (!query.is_empty() || self.archived) {
            list = list.child(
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
            list = list.child(
                button("example", "Nocturne", Icon::Moon, Command::Sample, cx)
                    .child(div().flex_1())
                    .child(muted("Sample")),
            );
        }
        column()
            .w(width - px(6.))
            .h_full()
            .px(px(12.))
            .flex_shrink_0()
            .bg(linear_gradient(
                166.,
                linear_color_stop(rgb(0x1b3366), 0.),
                linear_color_stop(rgb(0x131925), 0.72),
            ))
            .child(top)
            .child(
                row()
                    .mt(px(21.))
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
            .child(list)
            .child(
                column()
                    .border_t_1()
                    .border_color(rgba(0xffffff19))
                    .py(px(10.))
                    .gap(px(4.))
                    .flex_shrink_0()
                    .when(self.projects.len() > 1, |s| {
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
                    })
                    .child(
                        button("scratch", "Scratchpad", Icon::Pen, Command::Project(0), cx)
                            .when(self.index == 0, |s| s.bg(rgba(0xffffff18)))
                            .when(self.projects[0].dirty(), |s| s.child(dot(BLUE))),
                    ),
            )
            .into_any_element()
    }
}
