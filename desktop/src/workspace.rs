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
    // Hand the chat on screen to the conversation view when it has changed.
    pub fn sync_transcript(&mut self) {
        use std::hash::{Hash, Hasher};
        let chat = self.project().chat();
        let reusable = !chat.agent.running() && chat.note.is_empty();
        let mut state = std::collections::hash_map::DefaultHasher::new();
        (self.index, self.project().selected, reusable).hash(&mut state);
        chat.transcript.as_ref().map(Vec::len).hash(&mut state);
        for answer in &chat.agent.history {
            (answer.prompt.len(), answer.text.len(), answer.status).hash(&mut state);
            (answer.cause, answer.details).hash(&mut state);
            answer.tools.hash(&mut state);
        }
        #[cfg(feature = "voice-local")]
        chat.dialogue.revision.hash(&mut state);
        let seen = state.finish();
        if seen != self.shown {
            let key = format!("chat {} {}", self.index, self.project().selected);
            self.transcript
                .set(&key, &transcript::blocks(chat, reusable));
            self.shown = seen;
            if matches!(
                self.find,
                Some(find::Surface::Conversation | find::Surface::Prompt)
            ) {
                self.update_find(2);
            }
        }
    }
    // Act on a link from the conversation. A reply chooses the link's text,
    // so nothing opens outside the project without showing where it leads.
    pub fn follow(&mut self, href: &str, window: &mut Window, cx: &mut Context<Self>) {
        let number = |s: Option<&str>| s.and_then(|s| s.parse::<usize>().ok());
        if let Some(action) = href.strip_prefix("axio:") {
            let mut parts = action.split('/');
            let (name, a, b) = (parts.next(), number(parts.next()), number(parts.next()));
            let chat = self.project().chat();
            let code = match (name, a, b) {
                (Some("copy"), Some(i), None) => {
                    return self.act(Command::CopyAnswer(i), window, cx);
                }
                (Some("reuse"), Some(i), None) => {
                    return self.act(Command::ReusePrompt(i), window, cx);
                }
                (Some("doctor"), None, None) => return self.act(Command::Doctor, window, cx),
                (Some("details"), Some(i), None) => {
                    if let Some(answer) = self.project_mut().chat_mut().agent.history.get_mut(i) {
                        answer.details = !answer.details;
                    }
                    cx.notify();
                    return;
                }
                (Some("code"), Some(i), Some(n)) => chat
                    .agent
                    .history
                    .get(i)
                    .and_then(|answer| transcript::code(&answer.text, n)),
                (Some("saved-code"), Some(i), Some(n)) => {
                    match chat.transcript.as_ref().and_then(|parts| parts.get(i)) {
                        Some(saved::Part::Reply(text) | saved::Part::Text(text)) => {
                            transcript::code(text, n)
                        }
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some(code) = code {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(code));
                self.tell("Code copied");
                cx.notify();
            }
            return;
        }
        match markdown::target(&self.project().root, href) {
            markdown::Target::File(path) => {
                let command = match markdown::link_position(href, &path) {
                    Some((line, column)) => Command::FileAt(path, line, column),
                    None => Command::File(path),
                };
                self.act(command, window, cx)
            }
            markdown::Target::Web(address) => {
                let answer = window.prompt(
                    PromptLevel::Info,
                    "Open this link in your browser?",
                    Some(&address),
                    &[
                        PromptButton::cancel("Cancel"),
                        PromptButton::new("Open link"),
                    ],
                    cx,
                );
                cx.spawn_in(window, async move |_, cx| {
                    if matches!(answer.await, Ok(1)) {
                        let _ = cx.update(|_, cx| cx.open_url(&address));
                    }
                })
                .detach();
            }
            markdown::Target::Refused => {
                self.fail("That link does not lead to a project file or a web page.");
                cx.notify();
            }
        }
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
            self.fail("Use a single line of 1–80 characters.");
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
                self.fail("This chat is unavailable. Refresh the list after it becomes ready.");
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
                            app.fail(e);
                        }
                    }
                    Ok(History::List(rows)) => {
                        let known = rows.iter().all(|r| {
                            p.work
                                .chats
                                .iter()
                                .any(|c| c.agent.session.as_ref() == Some(&r.id))
                        });
                        p.catalog = Some(rows);
                        if app.index == index && known {
                            app.tell("No other saved chats in this folder.");
                        }
                    }
                    Ok(History::Transcript(row, text)) => {
                        // Keep a slow read with the original project if focus moved.
                        let restored = p.restore(row, text);
                        if app.index == index
                            && p.selected == selected
                            && app.input.is_none()
                            && app.picker.is_none()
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
