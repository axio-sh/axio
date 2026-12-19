use super::*;

enum History {
    List(saved::Page, Vec<saved::Saved>),
    Transcript(saved::Saved, saved::Transcript),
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
            let _ = this.update(cx, |app, cx| {
                if app.editor.focused(window, cx) {
                    app.focus_editor(window, cx);
                }
            });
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
        chat.saved_start().hash(&mut state);
        chat.saved_cursor.hash(&mut state);
        for answer in &chat.agent.history {
            (answer.prompt.len(), answer.text.len(), answer.status).hash(&mut state);
            (answer.cause, answer.details).hash(&mut state);
            answer.tools.hash(&mut state);
            answer.review.hash(&mut state);
        }
        #[cfg(feature = "voice-local")]
        chat.dialogue.revision.hash(&mut state);
        let seen = state.finish();
        if seen != self.shown {
            let key = match chat.agent.pending_review() {
                Some((run, review)) if review.open => format!("review {run} {}", review.request),
                _ => format!(
                    "chat {} {} {}",
                    self.index,
                    self.project().selected,
                    chat.saved_cursor.as_ref().map_or(0, |c| c.page)
                ),
            };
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
            if name == Some("history") {
                if let Some(target) = chat.saved_cursor.as_ref().and_then(|c| c.target(href)) {
                    self.read_saved_page(target, None, window, cx);
                }
                return;
            }
            let code = match (name, a, b) {
                (Some("earlier"), Some(before), None) => {
                    if self.project_mut().chat_mut().earlier(before) {
                        self.sync_transcript();
                        self.transcript.start();
                        cx.notify();
                    }
                    return;
                }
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
                    if chat.saved_code_link(i, n) != href {
                        return;
                    }
                    match chat.transcript.as_ref().and_then(|parts| parts.get(i)) {
                        Some(saved::Part::Reply(text)) => transcript::code(text, n),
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
        if self.input != Some(Field::Rename) {
            return;
        }
        if (title.is_empty() && self.project().chat().custom_title.is_empty())
            || title.chars().count() > 80
            || title
                .chars()
                .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        {
            self.fail("Use a single line of 1–80 characters.");
            return;
        }
        if self.project().chat().label() != title {
            let chat = self.project_mut().chat_mut();
            chat.custom_title = title.into();
            self.remember_current(self.project().selected);
        }
        self.cancel_field(window, cx);
    }

    pub fn compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.index == 0 || self.project().comparing {
            return;
        }
        let index = self.index;
        let p = self.project_mut();
        let root = p.root.clone();
        let scope = p.change_scope;
        p.comparing = true;
        p.patch = None;
        p.stale = false;
        let task = cx
            .background_executor()
            .spawn(async move { changes::inspect_scope(&root, scope) });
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

    pub fn find_saved_prompt(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        let lower = query.to_lowercase();
        if self.project().chat().prompt_preview(&lower).is_some() {
            self.project_mut().chat_mut().reveal_prompt(&lower);
            self.sync_transcript();
            self.find_box.set(query, 6, 0, "", cx);
            self.find_action(Command::ShowFind, window, cx);
            self.update_find(3);
        }
    }

    // Only an explicit request asks the CLI to read and redact local sessions.
    pub fn load_saved(
        &mut self,
        id: Option<String>,
        search: Option<String>,
        page: Option<saved::Direction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.index == 0 || self.project().loading {
            return;
        }
        let index = self.index;
        let selected = self.project().selected;
        let root = self.project().root.clone();
        let query = search.map(|s| s.to_lowercase());
        let requested = if let Some(id) = id {
            let Some(row) = self
                .project()
                .visible_saved(query.as_deref().unwrap_or_default(), self.archived)
                .into_iter()
                .find(|s| s.id == id)
            else {
                return;
            };
            Some(row.clone())
        } else {
            None
        };
        let listed = self
            .project()
            .saved_page(query.as_deref().unwrap_or_default());
        // A local title match can come from an unfiltered catalog page.
        let filter = if requested.is_some() && listed.is_none() {
            None
        } else {
            query.clone()
        };
        let offset = if let Some(direction) = page {
            let Some(offset) = listed.and_then(|p| p.offset_for(direction)) else {
                return;
            };
            offset
        } else if requested.is_some() {
            listed
                .or(self.project().catalog.as_ref())
                .map_or(0, |p| p.offset)
        } else {
            0
        };
        if requested.as_ref().is_some_and(|s| s.state != "ready") {
            self.fail("This chat is unavailable. Refresh the list after it becomes ready.");
            return;
        }
        let keys = self.project().organized_keys();
        let archived = self.archived;
        self.project_mut().loading = true;
        let page_focus = window.focused(cx).filter(|_| {
            requested.is_none() && self.chat_browser.focus.contains_focused(window, cx)
        });
        let lookup = query.clone();
        let task = cx.background_executor().spawn(async move {
            let exe = work::executable().map_err(|_| "Could not find the bundled engine.")?;
            match requested {
                None => {
                    let rows = saved::list(&exe, &root, filter.as_deref(), offset)?;
                    let organized = saved::selected(&exe, &root, &keys)?;
                    Ok(History::List(rows, organized))
                }
                Some(s) if keys.contains(&drafts::fingerprint(s.id.as_bytes())) => {
                    saved::transcript_selected(&exe, &root, &s.id, lookup.as_deref())
                        .map(|text| History::Transcript(s, text))
                }
                Some(s) => saved::transcript(&exe, &root, &s.id, filter.as_deref(), offset)
                    .map(|text| History::Transcript(s, text)),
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
                    Ok(History::List(rows, organized)) => {
                        let current = app.index == index
                            && archived == app.archived
                            && query.as_ref().is_none_or(|q| {
                                app.input == Some(Field::Search)
                                    && app.field.text().trim().to_lowercase() == *q
                            });
                        if query.is_some() && !current {
                            cx.notify();
                            return;
                        }
                        let key = query.as_deref().unwrap_or_default();
                        if page.is_some()
                            && !p.saved_page(key).is_some_and(|old| old.adjacent(&rows))
                        {
                            if current {
                                app.fail("Saved history changed. Refresh history or search again.");
                            }
                            cx.notify();
                            return;
                        }
                        let newer = rows.offset > 0;
                        let older = rows.offset_for(saved::Direction::Older).is_some();
                        let paged = newer || older;
                        p.organized = organized;
                        if let Some(q) = &query {
                            p.saved_matches = Some((q.clone(), rows));
                        } else {
                            p.catalog = Some(rows);
                        }
                        let visible = p.visible_saved(key, archived);
                        let known = visible.is_empty();
                        if current && page_focus.is_some_and(|focus| focus.is_focused(window)) {
                            if let Some(row) = visible.first() {
                                app.chat_browser
                                    .focus_row(format!("saved-{index}-{}", row.id));
                            } else if !archived && newer {
                                app.chat_browser.focus_row("Newer chats");
                            } else if !archived && older {
                                app.chat_browser.focus_row("Older chats");
                            }
                        }
                        if current && known {
                            app.tell(if paged {
                                "All chats on this page are already open or archived."
                            } else {
                                "No other saved chats match in this folder."
                            });
                        }
                    }
                    Ok(History::Transcript(row, parts)) => {
                        let current = app.index == index
                            && app.archived == archived
                            && p.selected == selected
                            && app.input.is_none()
                            && app.picker.is_none()
                            && !app.confirming;
                        // Restoring an archived row also changes a saved preference.
                        // Leaving that view withdraws the restore request.
                        if archived && !current {
                            cx.notify();
                            return;
                        }
                        let count = p.work.chats.len();
                        let restored = p.restore(row, parts.parts);
                        if restored == count {
                            let chat = &mut p.work.chats[restored];
                            chat.saved_cursor = Some(parts.cursor);
                            chat.saved_recall = parts.recall;
                        }
                        if current {
                            let unarchive = p.work.chats[restored].archived;
                            p.choose_chat(restored);
                            if unarchive {
                                app.remember_current(restored);
                            }
                            app.switch_to_chat(window, cx);
                            if let Some(query) = query {
                                app.find_saved_prompt(&query, window, cx);
                            }
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Axio {
    pub fn read_saved_page(
        &mut self,
        page: usize,
        query: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = self.index;
        let p = self.project();
        let selected = p.selected;
        let chat = p.chat();
        let (Some(current), Some(id)) = (chat.saved_cursor.clone(), chat.agent.session.clone())
        else {
            return;
        };
        if p.loading || self.confirming || self.input.is_some() || self.picker.is_some() {
            return;
        }
        if chat.agent.running() {
            self.tell("Wait for this turn to finish before paging through saved messages.");
            cx.notify();
            return;
        }
        if query.is_none() && (page == 0 || page > current.pages || page == current.page) {
            return;
        }
        let root = p.root.clone();
        let mut target = current.clone();
        target.page = page;
        let needle = query.clone();
        let session = id.clone();
        self.project_mut().loading = true;
        self.close_find();
        self.tell("Reading saved messages…");
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let exe = work::executable().map_err(|_| "Could not find the bundled engine.")?;
            saved::turn_page(&exe, &root, &session, &target, needle.as_deref(), None)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, move |app, window, cx| {
                let p = &mut app.projects[index];
                p.loading = false;
                cx.notify();
                if app.notice.text == "Reading saved messages…" {
                    app.notice.settle();
                }
                if app.index != index
                    || p.selected != selected
                    || app.confirming
                    || app.input.is_some()
                    || app.picker.is_some()
                    || app.find.is_some()
                    || p.chat().agent.running()
                    || p.chat().agent.session.as_ref() != Some(&id)
                    || p.chat().saved_cursor.as_ref() != Some(&current)
                {
                    return;
                }
                let history = match result {
                    Ok(data) => data,
                    Err(message) => {
                        app.fail(message);
                        return;
                    }
                };
                let chat = p.chat_mut();
                if chat.saved_recall != history.recall {
                    app.fail("The saved chat changed. Reopen it to read the current history.");
                    return;
                }
                let latest = history.cursor.page == history.cursor.pages;
                chat.transcript = Some(history.parts);
                chat.saved_cursor = Some(history.cursor);
                chat.earlier_parts = 0;
                app.sync_transcript();
                if let Some(phrase) = query {
                    app.find_saved_prompt(&phrase, window, cx);
                    if app.find.is_none() {
                        app.tell("No matching question on the saved chat’s active branch.");
                    }
                } else if latest {
                    app.transcript.latest();
                } else {
                    app.transcript.start();
                }
            });
        })
        .detach();
    }
}
