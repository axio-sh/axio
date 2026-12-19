use super::*;
struct ResizeDock;

pub(super) fn divider(cx: &mut Context<Axio>) -> impl IntoElement {
    div()
        .id("dock-divider")
        .w(px(6.))
        .h_full()
        .flex_shrink_0()
        .border_r_1()
        .border_color(BORDER_DEFAULT)
        .cursor_col_resize()
        .hover(|s| s.bg(SURFACE_GRIP))
        .on_drag(ResizeDock, |_, _, _, cx| cx.new(|_| gpui::EmptyView))
        .on_drag_move::<ResizeDock>(cx.listener(
            |app, ev: &gpui::DragMoveEvent<ResizeDock>, window, cx| {
                app.dock_width = window.viewport_size().width - ev.event.position.x - px(10.);
                cx.notify();
            },
        ))
}
impl Axio {
    pub(super) fn dock(
        &self,
        width: Option<gpui::Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.project();
        let dock = p.dock.unwrap();
        let mut title = row()
            .px(px(10.))
            .h(px(41.))
            .gap(px(5.))
            .flex_shrink_0()
            .border_b_1()
            .border_color(BORDER_DEFAULT)
            .when(width.is_none(), |r| {
                r.child(button(
                    "back-chat",
                    "Back to chat",
                    Icon::Chat,
                    Command::HideDock,
                    cx,
                ))
            });
        if dock == Dock::Editor {
            title = title
                .child(
                    button("browse", "Files", Icon::Folder, Command::Files, cx)
                        .aria_label("Browse files"),
                )
                .child(muted("/"))
                .child(div().min_w_0().truncate().child(p.active.clone().unwrap()));
        } else {
            title = title.child(div().pl(px(7.)).font_weight(FontWeight::SEMIBOLD).child(
                if dock == Dock::Files {
                    "Files"
                } else {
                    "Changes"
                },
            ));
            if let Some(file) = &p.active {
                title = title.child(
                    button(
                        "return-file",
                        name(Path::new(file)),
                        Icon::File,
                        Command::Editor,
                        cx,
                    )
                    .aria_label(format!("Return to {}", name(Path::new(file))))
                    .min_w_0()
                    .max_w(px(154.))
                    .bg(ACTION_SECONDARY)
                    .when(p.current().is_some_and(project::Buffer::dirty), |s| {
                        s.child(dot(STATUS_INFO_FG))
                    }),
                );
            }
        }
        title = title.child(div().flex_1());
        if dock == Dock::Editor && p.tabs.len() == 1 {
            title = title.child(button(
                "close-file",
                "Close file",
                Icon::Close,
                Command::CloseFile,
                cx,
            ));
        }
        if dock == Dock::Files {
            title = title.child(
                button("refresh", "", Icon::Reload, Command::Refresh, cx)
                    .aria_label("Refresh files"),
            );
        } else if dock == Dock::Changes
            && !p.comparing
            && !matches!(&p.snapshot,Some(Ok(s)) if s.files.is_empty() && !s.truncated)
        {
            title = title.child(
                button("refresh-changes", "", Icon::Reload, Command::Compare, cx)
                    .aria_label("Refresh changes against HEAD"),
            );
        }
        column()
            .track_focus(&self.dock_focus)
            .border_2()
            .border_color(CLEAR)
            .focus_visible(|s| s.border_color(FOCUS_RING))
            .bg(SURFACE_SUNKEN)
            .h_full()
            .overflow_hidden()
            .when_some(width, |s, w| s.w(w).flex_shrink_0())
            .when(width.is_none(), |s| s.flex_1())
            .child(
                title.child(
                    button("close-dock", "", Icon::Sidebar, Command::HideDock, cx)
                        .aria_label("Hide workspace dock"),
                ),
            )
            .child(match dock {
                Dock::Editor => self.file(window, cx),
                Dock::Changes => self.changes(cx),
                Dock::Files => self.files(cx),
            })
            .into_any_element()
    }
    fn files(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.project();
        let mut list = column()
            .id(format!("files-{}-{}", self.index, p.folder.display()))
            .flex_1()
            .overflow_y_scroll()
            .p(px(10.))
            .gap(px(2.));
        for (key, b) in &p.buffers {
            if b.dirty() && !p.entries.iter().any(|v| v.0 == *key) {
                list = list.child(
                    button(
                        format!("edited-{key}"),
                        key.clone(),
                        Icon::File,
                        Command::File(key.clone()),
                        cx,
                    )
                    .child(dot(STATUS_INFO_FG)),
                );
            }
        }
        if let Some(parent) = p.folder.parent() {
            list = list.child(button(
                "up",
                format!("Up from {}", name(&p.folder)),
                Icon::Up,
                Command::Folder(parent.to_owned()),
                cx,
            ));
        }
        for (path, folder) in &p.entries {
            let (glyph, cmd) = if *folder {
                (Icon::Folder, Command::Folder(path.into()))
            } else {
                (Icon::File, Command::File(path.clone()))
            };
            list = list.child(
                button(
                    format!("file-{path}"),
                    name(Path::new(path)),
                    glyph,
                    cmd,
                    cx,
                )
                .when(p.active.as_ref() == Some(path), |s| {
                    s.aria_label(format!("{} · selected", name(Path::new(path))))
                })
                .aria_selected(p.active.as_ref() == Some(path))
                .when(p.active.as_ref() == Some(path), |s| s.bg(SURFACE_SELECTED))
                .when(
                    p.buffers.get(path).is_some_and(project::Buffer::dirty),
                    |s| s.child(dot(STATUS_INFO_FG)),
                ),
            );
        }
        list.when(p.entries.is_empty(), |s| {
            s.child(muted("No visible files").ml(px(10.)))
        })
        .when(p.truncated, |s| {
            s.child(muted("Showing 500 items").ml(px(10.)))
        })
        .into_any_element()
    }
    fn changes(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.project();
        let mut list = column()
            .id(format!("changes-{}", self.index))
            .flex_1()
            .overflow_y_scroll()
            .p(px(15.))
            .gap(px(6.));
        let mut drafts = p.buffers.iter().filter(|(_, b)| b.dirty()).peekable();
        let has_drafts = drafts.peek().is_some();
        if has_drafts {
            list = list.child(muted("Unsaved edits").font_weight(FontWeight::SEMIBOLD));
            for (path, _) in drafts {
                list = list.child(
                    button(
                        format!("draft-{path}"),
                        path.clone(),
                        Icon::Pen,
                        Command::ReviewDraft(path.clone()),
                        cx,
                    )
                    .aria_label(format!("Review unsaved edits in {path}"))
                    .bg(SURFACE_RAISED)
                    .child(div().flex_1())
                    .child(muted("Review").text_color(STATUS_INFO_FG)),
                );
            }
            list = list.child(
                div()
                    .h(px(1.))
                    .bg(BORDER_DEFAULT)
                    .my(px(8.))
                    .flex_shrink_0(),
            );
        }
        if p.comparing {
            return list
                .child(muted("Comparing tracked files…"))
                .into_any_element();
        }
        let snapshot = match &p.snapshot {
            Some(Ok(s)) => s,
            Some(Err(e)) => {
                return list
                    .child(
                        column()
                            .flex_1()
                            .justify_center()
                            .items_center()
                            .gap(px(12.))
                            .child(icon(Icon::Branch))
                            .child(muted(*e))
                            .child(
                                button(
                                    "browse-local",
                                    "Browse files",
                                    Icon::Folder,
                                    Command::Files,
                                    cx,
                                )
                                .bg(ACTION_SECONDARY),
                            ),
                    )
                    .into_any_element();
            }
            None => return list.into_any_element(),
        };
        let (added, removed) = snapshot
            .files
            .iter()
            .fold((0, 0), |(a, r), c| (a + c.added, r + c.removed));
        let base = if snapshot.base.is_empty() {
            "Empty tree".into()
        } else {
            format!("HEAD · {}", snapshot.base)
        };
        let clean = snapshot.files.is_empty() && !snapshot.truncated;
        let branch = if snapshot.branch.is_empty() {
            "Detached".to_owned()
        } else {
            snapshot.branch.clone()
        };
        list = list
            .child(
                row()
                    .gap(px(7.))
                    .mb(px(7.))
                    .flex_shrink_0()
                    .child(icon(Icon::Branch))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(branch),
                    )
                    .child(muted(base).flex_shrink_0())
                    .child(div().flex_1())
                    .when(!clean, |r| r.child(counts(added, removed))),
            )
            .when(p.stale && !clean, |s| {
                s.child(
                    muted("Snapshot may be out of date. Refresh to compare again.")
                        .text_color(STATUS_WARNING_FG),
                )
            })
            .when(snapshot.truncated, |s| {
                s.child(
                    muted("Partial result · comparison limit reached")
                        .text_color(STATUS_WARNING_FG),
                )
            });
        if clean {
            return list
                .child(
                    column()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap(px(9.))
                        .pb(px(22.))
                        .child(
                            row()
                                .size(px(42.))
                                .justify_center()
                                .rounded_full()
                                .bg(if p.stale {
                                    STATUS_WARNING_BG
                                } else {
                                    STATUS_SUCCESS_BG
                                })
                                .child(icon(if p.stale { Icon::Reload } else { Icon::Check })),
                        )
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(if p.stale {
                                    "Refresh to check for changes"
                                } else {
                                    "No saved changes"
                                }),
                        )
                        .child(muted(if has_drafts {
                            "Review your unsaved edits above."
                        } else {
                            "Comparing tracked files on disk."
                        }))
                        .child(
                            button("recheck", "Refresh", Icon::Reload, Command::Compare, cx)
                                .bg(ACTION_SECONDARY)
                                .mt(px(6.)),
                        ),
                )
                .into_any_element();
        }
        list = list.child(
            muted("Saved changes")
                .font_weight(FontWeight::SEMIBOLD)
                .mt(px(6.))
                .mb(px(3.)),
        );
        for (i, file) in snapshot.files.iter().enumerate() {
            let open = p.patch == Some(i);
            list = list.child(
                button(
                    format!("delta-{i}"),
                    file.path.clone(),
                    if open { Icon::Down } else { Icon::File },
                    Command::Patch(i),
                    cx,
                )
                .aria_label(format!(
                    "{} · {}",
                    file.path,
                    if open { "expanded" } else { "collapsed" }
                ))
                .aria_expanded(open)
                .bg(if open {
                    SURFACE_SELECTED
                } else {
                    SURFACE_RAISED
                })
                .child(div().flex_1())
                .child(counts(file.added, file.removed)),
            );
            if open {
                if p.root.join(&file.path).is_file() {
                    list = list.child(row().child(button(
                        "edit-change",
                        "Open in editor",
                        Icon::Pen,
                        Command::File(file.path.clone()),
                        cx,
                    )));
                }
                let mut patch = column()
                    .flex_shrink_0()
                    .font_family("Menlo")
                    .text_size(px(12.))
                    .line_height(px(19.));
                let mut lines = file.patch.lines();
                for line in lines.by_ref().take(400) {
                    let (fg, bg) = match line.as_bytes().first() {
                        Some(b'+') => (STATUS_SUCCESS_FG, DIFF_ADDED_BG),
                        Some(b'-') => (STATUS_DANGER_FG, DIFF_REMOVED_BG),
                        Some(b'@') => (STATUS_INFO_FG, DIFF_HUNK_BG),
                        _ => (TEXT_SECONDARY, DIFF_CONTEXT_BG),
                    };
                    let shown = if line.len() > 1000 {
                        format!("{}…", line.chars().take(250).collect::<String>())
                    } else {
                        line.into()
                    };
                    patch = patch.child(div().px(px(6.)).bg(bg).text_color(fg).child(shown));
                }
                if lines.next().is_some() {
                    patch = patch.child(muted("Showing the first 400 lines."));
                }
                list = list.child(patch);
            }
        }
        list.into_any_element()
    }
}
fn counts(added: usize, removed: usize) -> Div {
    row()
        .gap(px(6.))
        .flex_shrink_0()
        .child(muted(format!("+{added}")).text_color(STATUS_SUCCESS_FG))
        .child(muted(format!("−{removed}")).text_color(STATUS_DANGER_FG))
}
