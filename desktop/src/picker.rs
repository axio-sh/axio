//! Keyboard navigation in the current window. A picker owns its directory
//! walk. Closing or replacing it makes late results ineligible.
use super::*;
use std::sync::Arc;
pub mod search;

pub struct Entry {
    pub label: String,
    pub hint: &'static str,
    pub command: Command,
    searchable: String,
}

impl Entry {
    fn new(label: String, hint: &'static str, command: Command) -> Self {
        Self {
            searchable: label.to_lowercase(),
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
    pub activity: bool,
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
            activity: true,
            entries: rows.into_iter().map(|r| r.1).collect(),
            ..Default::default()
        };
        picker.search("");
        picker
    }

    fn commands(project: bool) -> Self {
        use Command::*;
        let mut choices = vec![
            ("Open project…", keys::hint("⌘O", "Ctrl+O"), Pick),
            (
                "Agent activity",
                keys::hint("⇧⌘A", "Ctrl+Shift+A"),
                ActivityList,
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
                    ("New chat", keys::hint("⌘N", "Ctrl+N"), NewChat),
                    (
                        "Search chats and prompts",
                        keys::hint("⌘K", "Ctrl+K"),
                        Search,
                    ),
                    ("Toggle files", keys::hint("⌘1", "Ctrl+1"), Files),
                    ("Recover File Edits…", "", Recover),
                    ("Draft recovery…", "", DraftRecovery),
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
            .filter(|(_, e)| !current_only || self.active_file.as_ref() == Some(&e.label))
            .filter_map(|(i, e)| rank(&e.searchable, search).map(|score| (score, i)))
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
    pub fn open_picker(&mut self, kind: Command, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirming {
            return;
        }
        let restore = self
            .picker
            .take()
            .and_then(|p| p.restore)
            .or_else(|| window.focused(cx));
        let files_only = matches!(kind, Command::QuickOpen);
        let activity = matches!(kind, Command::ActivityList);
        let in_project = matches!(kind, Command::ProjectSearch);
        let mut picker = if in_project {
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
            Picker::commands(self.index != 0)
        };
        picker.restore = restore;
        self.picker = Some(picker);
        self.field.set(
            "",
            if in_project {
                12
            } else if files_only {
                7
            } else if activity {
                10
            } else {
                8
            },
            0,
            "",
            cx,
        );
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
            self.act(command, window, cx);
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
