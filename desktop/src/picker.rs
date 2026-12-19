//! Keyboard navigation in the current window. A picker owns its directory
//! walk. Closing or replacing it makes late results ineligible.
use super::*;
use std::sync::Arc;
pub mod search;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Running,
    Review,
    Unread,
}

impl Filter {
    pub fn includes(self, chat: &project::Chat) -> bool {
        match self {
            Self::All => true,
            Self::Running => chat.agent.running(),
            Self::Review => chat.agent.pending_review().is_some(),
            Self::Unread => chat.unread,
        }
    }
}

pub struct Entry {
    pub label: String,
    pub hint: &'static str,
    pub command: Command,
    searchable: String,
    hidden: bool,
}

impl Entry {
    fn new(label: String, hint: &'static str, command: Command) -> Self {
        Self {
            searchable: label.to_lowercase(),
            hidden: false,
            label,
            hint,
            command,
        }
    }
}

#[derive(Default)]
pub struct Picker {
    pub entries: Vec<Entry>,
    pub matches: Vec<usize>,
    pub selected: usize,
    pub total: usize,
    pub partial: bool,
    pub position: Option<(usize, usize)>,
    active_file: Option<String>,
    pub files: bool,
    pub activity: Option<Filter>,
    pub settings: bool,
    pub changed_lines: bool,
    pub creating: Option<usize>,
    pub project_search: bool,
    pub scroll: gpui::ScrollHandle,
    pub loading: Option<Arc<()>>,
    query: Option<String>,
    restore: Option<gpui::FocusHandle>,
}

impl Picker {
    pub fn current_search(&self, query: &str) -> bool {
        self.project_search && self.loading.is_none() && self.query.as_deref() == Some(query)
    }
    fn changes(owner: usize, snapshot: &changes::Snapshot) -> Self {
        let mut picker = Self {
            changed_lines: true,
            partial: snapshot.truncated,
            ..Default::default()
        };
        'files: for file in &snapshot.files {
            for row in changes::numbered(&file.patch) {
                let (Some(content), Some(line)) = (row.text.strip_prefix('+'), row.new) else {
                    continue;
                };
                if picker.entries.len() == 1000 {
                    picker.partial = true;
                    break 'files;
                }
                if let Some(at) = file.location(line) {
                    let preview = content.trim().chars().take(160).collect::<String>();
                    picker.entries.push(Entry::new(
                        format!("{}:{line}  {preview}", file.path),
                        "",
                        Command::OpenChange(owner, at),
                    ));
                }
            }
        }
        picker.search("");
        picker
    }

    fn activity(projects: &[Project]) -> Self {
        let mut rows = Vec::new();
        for (i, p) in projects.iter().enumerate().skip(1) {
            let label = ui::project_label(projects, i);
            for (n, chat) in p.work.chats.iter().enumerate() {
                if chat.archived || chat.agent.history.is_empty() {
                    continue;
                }
                let entry = Entry::new(
                    format!("{} · {}", label, chat.label()),
                    "",
                    Command::Chat(i, n),
                );
                let order = (
                    chat.agent.pending_review().is_none(),
                    !chat.agent.running(),
                    !chat.unread,
                    std::cmp::Reverse(chat.agent.latest_id),
                );
                rows.push((order, entry));
            }
        }
        // Keep row order stable while navigating, even as a run finishes.
        rows.sort_by_key(|r| r.0);
        let mut picker = Self {
            activity: Some(Filter::All),
            entries: rows.into_iter().map(|r| r.1).collect(),
            ..Default::default()
        };
        picker.search("");
        picker
    }

    pub fn filter_activity(&mut self, filter: Filter, projects: &[Project]) {
        let Some(previous) = self.activity else {
            return;
        };
        self.activity = Some(filter);
        let mut changed = false;
        for entry in &mut self.entries {
            if let Command::Chat(i, n) = entry.command {
                let chat = &projects[i].work.chats[n];
                let hidden = chat.archived || !filter.includes(chat);
                changed |= hidden != entry.hidden;
                entry.hidden = hidden;
            }
        }
        if changed {
            // A reply may arrive while the user is about to press Return.
            // Anchor the selection to its chat when earlier rows change.
            let anchor = self.matches.get(self.selected).copied();
            let query = self.query.take().unwrap_or_default();
            self.search(&query);
            if previous == filter
                && let Some(index) = anchor
                && let Some(row) = self.matches.iter().position(|&i| i == index)
            {
                self.selected = row;
                self.scroll.scroll_to_item(row);
            }
        }
    }

    fn commands(project: bool) -> Self {
        use Command::*;
        let mut choices = vec![
            ("Settings…", keys::hint("⌘,", "Ctrl+,"), Settings),
            (
                "Next pending review",
                keys::hint("⌥⌘A", "Ctrl+Alt+A"),
                NextReview,
            ),
            (
                "Next unread reply",
                keys::hint("⌥⌘U", "Ctrl+Alt+U"),
                NextUnread,
            ),
            ("Larger text", keys::hint("⌘+", "Ctrl++"), LargerText),
            ("Smaller text", keys::hint("⌘−", "Ctrl+−"), SmallerText),
            (
                "Actual size (100%)",
                keys::hint("⌘0", "Ctrl+0"),
                DefaultText,
            ),
            ("Reset window layout", "", ResetLayout),
            ("Open project…", keys::hint("⌘O", "Ctrl+O"), Pick),
            (
                "Agent activity",
                keys::hint("⇧⌘A", "Ctrl+Shift+A"),
                ActivityList,
            ),
            (
                "Activity: running agents",
                "",
                ActivityFilter(Filter::Running),
            ),
            (
                "Activity: waiting for review",
                "",
                ActivityFilter(Filter::Review),
            ),
            (
                "Activity: unread replies",
                "",
                ActivityFilter(Filter::Unread),
            ),
            ("Save draft copy…", "", SaveDraft),
            ("Recover draft…", "", RecoverDraft),
            ("Toggle sidebar", keys::hint("⌘B", "Ctrl+B"), Sidebar),
            ("Toggle terminal", keys::hint("⌘J", "Ctrl+J"), Terminal),
            ("Focus prompt", keys::hint("⌘L", "Ctrl+L"), Draft),
        ];
        if project {
            choices.splice(
                0..0,
                [
                    ("Quick open file", keys::hint("⌘P", "Ctrl+P"), QuickOpen),
                    (
                        "Find in project",
                        keys::hint("⇧⌘F", "Ctrl+Shift+F"),
                        ProjectSearch,
                    ),
                    ("New file…", keys::hint("⌥⌘N", "Ctrl+Alt+N"), NewFile),
                    ("New chat", keys::hint("⌘N", "Ctrl+N"), NewChat),
                    (
                        "Search chats and prompts",
                        keys::hint("⌘K", "Ctrl+K"),
                        Search,
                    ),
                    ("Toggle files", keys::hint("⌘1", "Ctrl+1"), Files),
                    ("Recover File Edits…", "", Recover),
                    ("Draft recovery…", "", DraftRecovery),
                    ("Saved chat organization…", "", ChatOrganization),
                    ("Remove project…", "", RemoveProject),
                    ("Next File", keys::hint("⇧⌘]", "Ctrl+Shift+]"), NextFile),
                    (
                        "Previous File",
                        keys::hint("⇧⌘[", "Ctrl+Shift+["),
                        PreviousFile,
                    ),
                    ("Close File", keys::hint("⌥⌘W", "Ctrl+Alt+W"), CloseFile),
                    (
                        "Reopen Closed File",
                        keys::hint("⇧⌘T", "Ctrl+Shift+T"),
                        ReopenFile,
                    ),
                    ("Toggle changes", keys::hint("⌘2", "Ctrl+2"), Changes),
                    (
                        "Review staged files",
                        "",
                        CompareScope(changes::Scope::Staged),
                    ),
                    (
                        "Review unstaged files",
                        "",
                        CompareScope(changes::Scope::Unstaged),
                    ),
                    (
                        "Review untracked files",
                        "",
                        CompareScope(changes::Scope::Untracked),
                    ),
                    (
                        "Review all tracked files",
                        "",
                        CompareScope(changes::Scope::Tracked),
                    ),
                    ("Add file selection to draft", "", AddSelection),
                    ("Focus file", keys::hint("⇧⌘E", "Ctrl+Shift+E"), FocusFile),
                    (
                        "Find in file or conversation",
                        keys::hint("⌘F", "Ctrl+F"),
                        ShowFind,
                    ),
                    (
                        "Find and replace in file",
                        keys::hint("⌥⌘F", "Ctrl+Alt+F"),
                        ShowReplace,
                    ),
                    (
                        "Jump to latest reply",
                        keys::hint("⇧⌘L", "Ctrl+Shift+L"),
                        Latest,
                    ),
                    ("Rename chat", "", Rename),
                    ("Toggle archived chats", "", Archived),
                ],
            );
        }
        let entries = choices
            .into_iter()
            .map(|(label, hint, command)| Entry::new(label.to_owned(), hint, command))
            .collect();
        let mut picker = Self {
            entries,
            ..Self::default()
        };
        picker.search("");
        picker
    }

    fn search(&mut self, query: &str) {
        if let Some(owner) = self.creating {
            self.selected = 0;
            self.entries.clear();
            self.matches.clear();
            if !query.trim().is_empty()
                && !query.ends_with('/')
                && !query.chars().any(char::is_control)
            {
                self.entries.push(Entry::new(
                    format!("Create {query}"),
                    "Empty file",
                    Command::CreateFile(owner, query.into()),
                ));
                self.matches.push(0);
            }
            self.total = self.matches.len();
            return;
        }
        let query = query.trim().to_lowercase();
        if self.query.as_ref() == Some(&query) {
            return;
        }
        self.position = None;
        let normalized;
        let mut search = query.as_str();
        if self.files {
            normalized = query.replace('\\', "/");
            search = normalized.strip_prefix("./").unwrap_or(&normalized);
            if let Some((path, line, column)) = project::position_suffix(search)
                && !self.entries.iter().any(|e| e.searchable == search)
            {
                self.position = Some((line, column));
                search = path;
            }
        }
        let current_only = self.position.is_some() && search.is_empty();
        let mut hits: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                !e.hidden && (!current_only || self.active_file.as_ref() == Some(&e.label))
            })
            .filter_map(|(i, e)| {
                // Fuzzy matching across a project and a title, or a path
                // and source text, can assemble an unrelated match.
                if self.activity.is_some() || self.changed_lines {
                    e.searchable.contains(search).then_some((0, i))
                } else {
                    rank(&e.searchable, search).map(|score| (score, i))
                }
            })
            .collect();
        hits.sort_unstable();
        self.total = hits.len();
        self.matches = hits.into_iter().take(80).map(|(_, i)| i).collect();
        self.query = Some(query);
        self.selected = 0;
        self.scroll.scroll_to_item(0);
    }

    fn step(&mut self, forward: bool) {
        let n = self.matches.len().max(1);
        self.selected = (self.selected + if forward { 1 } else { n - 1 }) % n;
        self.scroll.scroll_to_item(self.selected);
    }

    fn choice(&self) -> Option<Command> {
        Some(
            self.entries[*self.matches.get(self.selected)?]
                .command
                .clone(),
        )
    }
}

fn rank(path: &str, query: &str) -> Option<u8> {
    let file = path.rsplit('/').next()?;
    if query.is_empty() || file == query || path == query {
        Some(0)
    } else if file.starts_with(query) {
        Some(1)
    } else if file.contains(query) {
        Some(2)
    } else if path.contains(query) {
        Some(3)
    } else {
        let mut chars = path.chars();
        query.chars().all(|c| chars.any(|p| p == c)).then_some(4)
    }
}

// Breadth first so a deep tree cannot hide all top-level files. Inspect
// metadata only. Project::select rechecks the path before opening any bytes.
fn files(root: &Path, cancelled: impl Fn() -> bool) -> (Vec<String>, bool) {
    use std::collections::VecDeque;
    let mut dirs = VecDeque::from([PathBuf::new()]);
    let mut partial = false;
    let mut names = vec![];
    let mut remaining = 20_000;
    'scan: while let Some(folder) = dirs.pop_front() {
        if cancelled() {
            break;
        }
        let path = root.join(&folder);
        if !path.canonicalize().is_ok_and(|real| real == path) {
            partial = true;
            continue;
        }
        let Ok(entries) = std::fs::read_dir(path) else {
            partial = true;
            continue;
        };
        for item in entries {
            if cancelled() {
                break 'scan;
            }
            if remaining == 0 {
                partial = true;
                break 'scan;
            }
            remaining -= 1;
            let Ok(item) = item else {
                partial = true;
                continue;
            };
            let relative = folder.join(item.file_name());
            if !project::visible(&relative) {
                continue;
            }
            match item.file_type() {
                Ok(t) if t.is_file() => names.push(project::relative_name(&relative)),
                Ok(t) if t.is_dir() => {
                    if !matches!(
                        item.file_name().to_str(),
                        Some("node_modules" | "target" | "dist" | "build")
                    ) {
                        dirs.push_back(relative);
                    }
                }
                Err(_) => partial = true,
                _ => {}
            }
        }
    }
    names.sort_unstable();
    (names, partial)
}

impl Axio {
    fn settings(&self) -> Picker {
        use Command::*;
        let mut picker = Picker {
            settings: true,
            ..Default::default()
        };
        let mut add =
            |label: &str, hint, cmd| picker.entries.push(Entry::new(label.into(), hint, cmd));
        if self.index != 0 {
            let p = self.project();
            let state = if p.panes.is_some() {
                "Drafts + layout"
            } else if p.drafts.is_some() {
                "Drafts only"
            } else if p.recoverable {
                "Copies found"
            } else {
                "Off"
            };
            add("Project recovery…", state, DraftRecovery);
            let state = if p.organization_unavailable {
                "Unavailable"
            } else if p.organization.is_some() {
                "On"
            } else {
                "Off"
            };
            add("Saved chat organization…", state, ChatOrganization);
            #[cfg(any(not(feature = "voice-demo"), feature = "voice-local"))]
            if !work::scripted() && !p.chat().agent.running() {
                add(
                    "Chat model…",
                    if p.chat().agent.chatgpt {
                        "ChatGPT"
                    } else {
                        "Default"
                    },
                    Model,
                );
            }
        }
        #[cfg(feature = "voice-local")]
        add(
            "Spoken replies",
            if self.replies.muted { "Muted" } else { "On" },
            ToggleReplies,
        );
        add(
            if self.sidebar {
                "Hide sidebar"
            } else {
                "Show sidebar"
            },
            keys::hint("⌘B", "Ctrl+B"),
            Sidebar,
        );
        add("Widen sidebar", "", Wider);
        add("Narrow sidebar", "", Narrower);
        if self.work().panel {
            add("Increase terminal height", "", TallerTerminal);
            add("Decrease terminal height", "", ShorterTerminal);
        }
        let mut zoom = |name: &str, shortcut, command| {
            add(
                &format!("{name} · {}%", self.text_size.percent()),
                shortcut,
                command,
            )
        };
        if self.text_size.percent() < 150 {
            zoom("Larger text", keys::hint("⌘+", "Ctrl++"), LargerText);
        }
        if self.text_size.percent() > 85 {
            zoom("Smaller text", keys::hint("⌘−", "Ctrl+−"), SmallerText);
        }
        add(
            "Actual size (100%)",
            keys::hint("⌘0", "Ctrl+0"),
            DefaultText,
        );
        add("Reset window layout", "", ResetLayout);
        picker.search("");
        picker
    }

    pub fn open_picker(&mut self, kind: Command, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirming {
            return;
        }
        if let Command::ActivityFilter(filter) = kind
            && let Some(picker) = self.picker.as_mut().filter(|p| p.activity.is_some())
        {
            picker.filter_activity(filter, &self.projects);
            window.focus(&self.field.view.focus_handle(cx), cx);
            self.field.focus_text();
            cx.notify();
            return;
        }
        let restore = self
            .picker
            .take()
            .and_then(|p| p.restore)
            .or_else(|| window.focused(cx));
        let files_only = matches!(kind, Command::QuickOpen);
        let activity = matches!(kind, Command::ActivityList | Command::ActivityFilter(_));
        let in_project = matches!(kind, Command::ProjectSearch);
        let creating = matches!(kind, Command::NewFile);
        let snapshot = self
            .project()
            .snapshot
            .as_ref()
            .and_then(|s| s.as_ref().ok())
            .filter(|s| !self.project().comparing && s.files.iter().any(|f| f.added > 0));
        let mut picker = if matches!(kind, Command::ChangedLines) {
            let Some(snapshot) = snapshot else {
                self.tell("Open Changes and select a comparison with added lines first.");
                return;
            };
            Picker::changes(self.index, snapshot)
        } else if creating {
            Picker {
                creating: Some(self.index),
                ..Default::default()
            }
        } else if matches!(kind, Command::Settings) {
            self.settings()
        } else if in_project {
            Picker {
                project_search: true,
                ..Default::default()
            }
        } else if activity {
            Picker::activity(&self.projects)
        } else if files_only {
            let token = Arc::new(());
            let owner = Arc::downgrade(&token);
            let root = self.project().root.clone();
            let scan = cx
                .background_executor()
                .spawn(async move { files(&root, || owner.strong_count() == 0) });
            let weak = Arc::downgrade(&token);
            cx.spawn_in(window, async move |this, cx| {
                let (paths, partial) = scan.await;
                let _ = this.update_in(cx, |app, _, cx| {
                    if weak.upgrade().is_none() {
                        return;
                    }
                    let Some(picker) = app.picker.as_mut() else {
                        return;
                    };
                    let project = &app.projects[app.index];
                    picker.entries.extend(
                        paths
                            .into_iter()
                            .filter(|path| !project.buffers.contains_key(path))
                            .map(|path| Entry::new(path.clone(), "", Command::File(path))),
                    );
                    picker.partial = partial;
                    picker.loading = None;
                    picker.query = None;
                    picker.search(&app.field.text());
                    cx.notify();
                });
            })
            .detach();
            let mut picker = Picker {
                files: true,
                active_file: self.project().active.clone(),
                loading: Some(token),
                ..Default::default()
            };
            for (path, buffer) in &self.project().buffers {
                picker.entries.push(Entry::new(
                    path.clone(),
                    if buffer.dirty() { "Edited" } else { "Open" },
                    Command::File(path.clone()),
                ));
            }
            picker
                .entries
                .sort_by_key(|e| self.project().active.as_ref() != Some(&e.label));
            picker.search("");
            picker
        } else {
            let mut picker = Picker::commands(self.index != 0);
            if let Some(target) = self.project().patch_target(self.index) {
                picker.entries.push(Entry::new(
                    "Add patch to draft".into(),
                    "",
                    Command::AddPatch(target),
                ));
            }
            if snapshot.is_some() {
                picker.entries.push(Entry::new(
                    "Jump to changed line".into(),
                    "",
                    Command::ChangedLines,
                ));
            }
            picker.query = None;
            picker.search("");
            picker
        };
        if let Command::ActivityFilter(filter) = kind {
            picker.filter_activity(filter, &self.projects);
        }
        picker.restore = restore;
        self.picker = Some(picker);
        let initial = if creating && !self.project().folder.as_os_str().is_empty() {
            format!("{}/", project::relative_name(&self.project().folder))
        } else {
            String::new()
        };
        self.field.set(
            &initial,
            if matches!(kind, Command::ChangedLines) {
                16
            } else if creating {
                14
            } else if matches!(kind, Command::Settings) {
                15
            } else if in_project {
                12
            } else if files_only {
                7
            } else if activity {
                10
            } else {
                8
            },
            initial.encode_utf16().count(),
            "",
            cx,
        );
        // Route keys immediately, even before the native field attaches on the next frame.
        window.focus(&self.field.view.focus_handle(cx), cx);
        let this = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = this.update(cx, |app, cx| {
                if app.picker.is_some() {
                    window.focus(&app.field.view.focus_handle(cx), cx);
                    app.field.focus_text();
                }
            });
        });
    }

    pub fn update_picker(&mut self, step: i32, cx: &mut Context<Self>) {
        if self.picker.as_ref().is_some_and(|p| p.project_search) {
            self.search_files(cx);
        }
        if let Some(picker) = &mut self.picker {
            if !picker.project_search {
                picker.search(&self.field.text());
            }
            if step != 0 {
                picker.step(step > 0);
                #[cfg(axio_appkit)]
                if let Some(row) = picker.matches.get(picker.selected) {
                    #[cfg(axio_appkit)]
                    transcript::announce(&picker.entries[*row].label);
                }
            }
        }
    }

    pub fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_picker(0, cx);
        if let Some(command) = self.picker.as_ref().and_then(Picker::choice) {
            self.select_entry(command, window, cx);
        }
    }

    pub fn select_entry(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        // Picking a zoom command closes the list. A keyboard shortcut while
        // filtering any picker keeps the field, selection and query.
        if command.changes_text_size() {
            self.dismiss_picker(window, cx);
        }
        self.act(command, window, cx);
    }

    pub fn refresh_text_settings(&mut self) {
        if let Some(old) = self.picker.take_if(|p| p.settings) {
            let mut settings = self.settings();
            settings.restore = old.restore;
            settings.search(&self.field.text());
            self.picker = Some(settings);
        }
    }

    pub fn dismiss_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(restore) = self.picker.take().and_then(|p| p.restore) {
            window.focus(&restore, cx);
        } else {
            self.focus_surface(window, cx);
        }
        cx.notify();
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_filters_preserve_the_query_and_target_as_other_replies_arrive() {
        let folder = project::fixture();
        let mut projects = vec![Project::default(), Project::open(&folder).unwrap()];
        for (n, prompt) in ["Check health", "Check files", "Check tests", "Write docs"]
            .into_iter()
            .enumerate()
        {
            if n != 0 {
                projects[1].new_chat();
            }
            let chat = projects[1].chat_mut();
            let mut answer = agent::Answer::default();
            answer.prompt = prompt.into();
            answer.status = "Complete";
            chat.agent.history.push(answer);
            chat.unread = n > 0;
        }
        let mut picker = Picker::activity(&projects);
        picker.search("check");
        assert_eq!(picker.total, 3);
        picker.filter_activity(Filter::Unread, &projects);
        assert_eq!(picker.total, 2);
        picker.step(true);
        assert!(matches!(picker.choice(), Some(Command::Chat(1, 2))));
        projects[1].work.chats[1].unread = false;
        picker.filter_activity(Filter::Unread, &projects);
        assert_eq!(picker.total, 1);
        assert!(matches!(picker.choice(), Some(Command::Chat(1, 2))));
        picker.filter_activity(Filter::Review, &projects);
        assert!(picker.choice().is_none());
        picker.filter_activity(Filter::Running, &projects);
        assert!(picker.choice().is_none());
        picker.filter_activity(Filter::All, &projects);
        assert_eq!(picker.total, 3);
        picker.search("");
        assert_eq!(picker.total, 4);
    }

    #[test]
    fn activity_ranks_live_and_unread_chats_and_never_uses_drafts_or_tool_arguments() {
        let one = project::fixture();
        let two = project::fixture();
        let mut projects = vec![
            Project::default(),
            Project::open(&one).unwrap(),
            Project::open(&two).unwrap(),
        ];
        projects[1].chat_mut().note = "private unsent draft".into();
        assert!(Picker::activity(&projects).choice().is_none());
        for p in &mut projects[1..] {
            let mut answer = agent::Answer::default();
            answer.prompt = "Check health".into();
            answer.status = "Complete";
            answer.tools.push(agent::Step {
                target: "private args".into(),
                ..Default::default()
            });
            p.chat_mut().agent.history.push(answer);
        }
        projects[2].chat_mut().unread = true;
        let mut picker = Picker::activity(&projects);
        assert!(matches!(picker.choice(), Some(Command::Chat(2, 0))));
        picker.search("private");
        assert_eq!(picker.total, 0);
        projects[1].new_chat();
        #[cfg(unix)]
        let mut command = std::process::Command::new("/bin/cat");
        #[cfg(windows)]
        let mut command = {
            let mut c = std::process::Command::new(std::env::current_exe().unwrap());
            c.arg("--list");
            c
        };
        command.env_clear().current_dir(&*one);
        projects[1]
            .chat_mut()
            .agent
            .start(command, "Running tests")
            .unwrap();
        let mut picker = Picker::activity(&projects);
        assert!(matches!(picker.choice(), Some(Command::Chat(1, 1))));
        picker.search("health");
        assert_eq!(picker.total, 2);
        projects[2].choose_chat(0);
        assert!(!projects[2].chat().unread);
        projects[2].archive_chat();
        assert_eq!(Picker::activity(&projects).total, 2);
    }

    #[test]
    fn quick_open_accepts_compiler_locations_and_windows_separators() {
        let mut picker = Picker {
            files: true,
            ..Default::default()
        };
        for path in ["lib/clock.rs", "src/clock.rs"] {
            picker
                .entries
                .push(Entry::new(path.into(), "", Command::File(path.into())));
        }
        for query in [
            "src/clock.rs:42:8",
            r"src\clock.rs:42:8",
            "./src/clock.rs:42:8",
        ] {
            picker.search(query);
            assert!(
                matches!(picker.choice(), Some(Command::File(path)) if path=="src/clock.rs"),
                "{query}"
            );
            assert_eq!(picker.position, Some((42, 8)));
        }
        for query in [
            ":5",
            "clock:0:2",
            "clock:3:0",
            "clock:2:9999999999999999999999999",
        ] {
            picker.search(query);
            assert!(picker.choice().is_none(), "{query}");
        }
        picker.active_file = Some("src/clock.rs".into());
        picker.search(":5:9");
        assert_eq!(picker.total, 1);
        assert!(matches!(picker.choice(), Some(Command::File(path)) if path=="src/clock.rs"));
        assert_eq!(picker.position, Some((5, 9)));
        picker.entries.push(Entry::new(
            "notes:12".into(),
            "",
            Command::File("notes:12".into()),
        ));
        picker.search("notes:12");
        assert_eq!(picker.position, None);
        assert!(matches!(picker.choice(), Some(Command::File(path)) if path=="notes:12"));
    }

    #[test]
    fn line_numbers_are_optional_and_only_for_files() {
        let mut picker = Picker {
            files: true,
            ..Default::default()
        };
        picker.entries.push(Entry::new(
            "src/clock.rs".into(),
            "",
            Command::File("src/clock.rs".into()),
        ));
        picker.search("clock:42");
        assert!(matches!(picker.choice(), Some(Command::File(_))));
        assert_eq!(picker.position, Some((42, 1)));
        picker.search("clock");
        assert_eq!(picker.position, None);
        picker.search("clock:0");
        assert!(picker.choice().is_none());
    }

    #[test]
    fn matching_favors_filenames_and_accepts_path_fragments() {
        assert!(rank("src/clock.rs", "clock.rs") < rank("clock.rs/test", "clock.rs"));
        assert!(rank("clock.rs", "clkr").is_some());
        assert!(rank("src/clock.rs", "src/cl").is_some());
        assert!(rank("src/clock.rs", "clock/").is_none());
        assert!(rank("名前/雪.rs", "名雪").is_some());
    }

    #[test]
    fn keyboard_moves_wrap_and_a_changed_query_resets_the_choice() {
        let mut picker = Picker::commands(true);
        let count = picker.matches.len();
        assert!(count > 6);
        picker.step(false);
        assert_eq!(picker.selected, count - 1);
        picker.step(true);
        assert_eq!(picker.selected, 0);
        picker.step(true);
        picker.search("TERM");
        assert_eq!(picker.selected, 0);
        assert!(matches!(picker.choice(), Some(Command::Terminal)));
        picker.search("none of these");
        picker.step(false);
        assert!(picker.choice().is_none());
        assert!(
            Picker::commands(false)
                .entries
                .iter()
                .all(|e| !matches!(e.command, Command::File(_) | Command::QuickOpen))
        );
    }

    #[test]
    fn quick_open_indexes_names_only_and_skips_links_hidden_and_build_trees() {
        let root = project::fixture();
        let root = root.canonicalize().unwrap();
        for dir in ["target", ".hidden", "node_modules"] {
            std::fs::create_dir(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join("other"), "data").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("src"), root.join("alias")).unwrap();
        std::fs::write(root.join(".env"), "fixture").unwrap();
        let (names, partial) = files(&root, || false);
        assert_eq!(names, ["README.md", "src/clock.rs"]);
        assert!(!partial);
        assert!(files(&root, || true).0.is_empty());
    }
}
