use super::*;

enum History {
    List(Vec<saved::Saved>),
    Transcript(saved::Saved, String),
}

impl Axio {
    pub fn switch_to_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.archived = false;
        self.input = None;
        self.manage = false;
        if self.compact(window) {
            self.project_mut().dock = None;
        }
        self.display_chat(window, cx);
        let this = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = this.update(cx, |app, cx| app.focus_editor(window, cx));
        });
    }
    pub fn compact(&self, window: &Window) -> bool {
        let width = window.viewport_size().width;
        let available = width
            - if self.sidebar {
                ui::sidebar_width(self.sidebar_width, width)
            } else {
                px(0.)
            }
            - px(16.);
        ui::dock_width(self.dock_width, available).is_none()
    }
    pub fn show_field(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        if self.input == Some(field) {
            self.cancel_field(window, cx);
            return;
        }
        self.sidebar = true;
        self.input = Some(field);
        let text = if field == Field::Rename {
            self.project().chat().label()
        } else {
            String::new()
        };
        self.field.set(
            &text,
            if field == Field::Rename { 5 } else { 4 },
            text.encode_utf16().count(),
            "",
            cx,
        );
        let this = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = this.update(cx, |app, cx| {
                if app.input.is_some() {
                    window.focus(&app.field.view.focus_handle(cx), cx);
                    app.field.focus_text();
                }
            });
        });
    }
    pub fn cancel_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input = None;
        self.focus_surface(window, cx);
    }
    pub fn apply_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.field.text();
        let title = text.trim();
        if title.is_empty() || title.chars().count() > 80 || title.chars().any(char::is_control) {
            self.notice = "Use a single line of 1–80 characters.".into();
            return;
        }
        self.project_mut().chat_mut().title = title.into();
        self.cancel_field(window, cx);
    }

    pub fn compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.index == 0 || self.project().comparing {
            return;
        }
        let index = self.index;
        let p = self.project_mut();
        let root = p.root.clone();
        p.comparing = true;
        p.patch = None;
        p.stale = false;
        let task = cx
            .background_executor()
            .spawn(async move { changes::inspect(&root) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, move |app, _, cx| {
                let p = &mut app.projects[index];
                p.comparing = false;
                p.snapshot = Some(result);
                cx.notify();
            });
        })
        .detach();
    }

    // Only an explicit request asks the CLI to read and redact local sessions.
    pub fn load_saved(&mut self, row: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if self.index == 0 || self.project().loading {
            return;
        }
        let index = self.index;
        let selected = self.project().selected;
        let root = self.project().root.clone();
        let requested = row.and_then(|n| self.project().catalog.as_ref()?.get(n).cloned());
        if let Some(s) = &requested {
            if s.state != "ready" {
                self.notice =
                    "This chat is unavailable. Refresh the list after it becomes ready.".into();
                return;
            }
            if let Some(i) = self
                .work()
                .chats
                .iter()
                .position(|c| c.agent.session.as_ref() == Some(&s.id))
            {
                self.project_mut().choose_chat(i);
                self.switch_to_chat(window, cx);
                return;
            }
        }
        self.project_mut().loading = true;
        let task = cx.background_executor().spawn(async move {
            let exe = work::executable().map_err(|_| "Could not find the bundled engine.")?;
            match requested {
                None => saved::list(&exe, &root).map(History::List),
                Some(s) => {
                    saved::transcript(&exe, &root, &s.id).map(|text| History::Transcript(s, text))
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, move |app, window, cx| {
                app.capture();
                let p = &mut app.projects[index];
                p.loading = false;
                match result {
                    Err(e) => {
                        if app.index == index {
                            app.notice = e.into();
                        }
                    }
                    Ok(History::List(rows)) => {
                        if app.index == index
                            && rows.iter().all(|r| {
                                p.work
                                    .chats
                                    .iter()
                                    .any(|c| c.agent.session.as_ref() == Some(&r.id))
                            })
                        {
                            app.notice = "No other saved chats in this folder.".into();
                        }
                        p.catalog = Some(rows);
                    }
                    Ok(History::Transcript(row, text)) => {
                        // Keep a slow read with the original project if focus moved.
                        let restored = p.restore(row, text);
                        if app.index == index
                            && p.selected == selected
                            && app.input.is_none()
                            && !app.confirming
                        {
                            p.choose_chat(restored);
                            app.switch_to_chat(window, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
