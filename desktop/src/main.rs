mod agent;
mod changes;
mod editor;
mod keys;
mod markdown;
mod project;
mod saved;
mod terminal;
mod theme;
mod transcript;
mod ui;
mod work;
mod workspace;

use editor::Editor;
use gpui::{
    App, Bounds, Context, Focusable, KeyBinding, Menu, MenuItem, OsAction, PathPromptOptions,
    PromptButton, PromptLevel, QuitMode, TitlebarOptions, Window, WindowBounds, WindowOptions,
    actions, point, prelude::*, px, size,
};
use project::{Dock, Project};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

actions!(
    axio,
    [
        ShowTerminal,
        ShowFiles,
        ShowChanges,
        FindChat,
        StartChat,
        CancelField,
        AskAgent,
        StopAgent,
        Narrower,
        Wider,
        Open,
        Save,
        CopyTo,
        FocusChat,
        FocusFile,
        FocusNext,
        FocusPrevious,
        ActivateLink,
        NextRegion,
        PreviousRegion,
        Reload,
        Review,
        Sidebar,
        Close,
        CloseWindow,
        Quit,
        Cut,
        Copy,
        Paste,
        SelectAll,
        Undo,
        Redo
    ]
);

#[derive(Clone)]
enum Command {
    Pick,
    Terminal,
    Expand,
    Interrupt,
    Restart,
    Ask,
    Stop,
    Model,
    NewChat,
    Chat(usize, usize),
    Pin,
    Archive,
    Archived,
    Rename,
    ApplyTitle,
    Search,
    CancelField,
    LoadSaved,
    Restore(usize),
    Files,
    Changes,
    Compare,
    Patch(usize),
    ReviewDraft(String),
    HideDock,
    Editor,
    Manage,

    CopyAnswer(usize),
    ReusePrompt(usize),
    CopySession,
    Doctor,
    Dismiss,
    Sample,
    Project(usize),
    File(String),
    Folder(PathBuf),
    Save,
    CopyTo,
    Review,
    Draft,
    Sidebar,
    Narrower,
    Wider,
    Close,
    CloseWindow,
    FocusFile,
    Step(bool),
    Region(bool),
    Reveal,
    Refresh,
    Reload,
}

#[derive(PartialEq, Copy, Clone)]
enum Field {
    Search,
    Rename,
}

// The line at the foot of the window.
#[derive(Default)]
struct Notice {
    text: String,
    error: bool,
}
impl Notice {
    // Typing and each action clear a confirmation. An error stays until the
    // user dismisses it, so it can still be read.
    fn settle(&mut self) {
        if !self.error {
            self.text.clear();
        }
    }
}

struct Axio {
    projects: Vec<Project>,
    index: usize,
    editor: Editor,
    document: Editor,
    field: Editor,
    transcript: transcript::Transcript,
    // What the conversation view last showed, to skip unchanged redraws.
    shown: u64,
    input: Option<Field>,
    archived: bool,
    manage: bool,
    positions: BTreeMap<(usize, String), usize>,
    dock_width: gpui::Pixels,
    sidebar: bool,
    sidebar_width: gpui::Pixels,
    notice: Notice,
    closing: bool,
    sample: Option<PathBuf>,
    focus: gpui::FocusHandle,
    terminal_focus: gpui::FocusHandle,
    sidebar_focus: gpui::FocusHandle,
    dock_focus: gpui::FocusHandle,
    confirming: bool,
    watching: bool,
}

impl Axio {
    fn project(&self) -> &Project {
        &self.projects[self.index]
    }
    fn project_mut(&mut self) -> &mut Project {
        &mut self.projects[self.index]
    }
    // Keys the app answers itself wherever a native view has the keyboard.
    // The key context decides whether Tab is bound where the view sits.
    fn reserve(native: &gpui::NativeView) {
        native.reserve_action::<ShowFiles>();
        native.reserve_action::<ShowChanges>();
        native.reserve_action::<FindChat>();
        native.reserve_action::<StartChat>();
        native.reserve_action::<Undo>();
        native.reserve_action::<Redo>();
        native.reserve_action::<Open>();
        native.reserve_action::<ShowTerminal>();
        native.reserve_action::<AskAgent>();
        native.reserve_action::<StopAgent>();
        native.reserve_action::<Reload>();
        native.reserve_action::<Save>();
        native.reserve_action::<CopyTo>();
        native.reserve_action::<FocusChat>();
        native.reserve_action::<FocusFile>();
        native.reserve_action::<FocusNext>();
        native.reserve_action::<FocusPrevious>();
        native.reserve_action::<NextRegion>();
        native.reserve_action::<PreviousRegion>();
        native.reserve_action::<Review>();
        native.reserve_action::<Sidebar>();
        native.reserve_action::<Narrower>();
        native.reserve_action::<Wider>();
        native.reserve_action::<Close>();
        native.reserve_action::<CloseWindow>();
        native.reserve_action::<Quit>();
    }
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = Editor::new(window, cx);
        let document = Editor::new(window, cx);
        let field = Editor::new(window, cx);
        for view in [&editor, &document, &field] {
            let native = &view.view;
            Self::reserve(native);
            if std::ptr::eq(view, &field) {
                native.reserve_action::<CancelField>();
            }
            let changes = view.changes.clone();
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    changes.next().await;
                    if this
                        .update_in(cx, |app, window, cx| {
                            app.capture();
                            app.notice.settle();
                            window.set_window_edited(app.projects.iter().any(Project::dirty));
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        let transcript = transcript::Transcript::new(window, cx);
        Self::reserve(&transcript.view);
        transcript.view.reserve_action::<ActivateLink>();
        let links = transcript.links.clone();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let followed = links.next().await;
                let alive = this.update_in(cx, |app, window, cx| {
                    for href in followed {
                        app.follow(&href, window, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |app, cx| app.may_close(window, cx))
                .unwrap_or(true)
        });
        let sample = std::env::current_exe()
            .ok()
            .and_then(|p| p.ancestors().nth(4).map(|p| p.join("Nocturne")))
            .filter(|p| p.join("guide.json").is_file());
        let mut app = Self {
            projects: vec![Project::default()],
            index: 0,
            editor,
            document,
            field,
            transcript,
            shown: 0,
            input: None,
            archived: false,
            manage: false,
            dock_width: px(400.),
            sidebar: true,
            sidebar_width: px(242.),
            notice: Notice::default(),
            closing: false,
            sample,
            focus: cx.focus_handle(),
            terminal_focus: cx.focus_handle().tab_stop(true),
            sidebar_focus: cx.focus_handle(),
            dock_focus: cx.focus_handle(),
            confirming: false,
            watching: false,
            positions: BTreeMap::new(),
        };
        if let Some(path) = std::env::args_os()
            .skip(1)
            .find(|s| !s.to_string_lossy().starts_with('-'))
        {
            app.open(&PathBuf::from(path));
        }
        app.display(window, cx);
        app
    }
    // A confirmation never hides an error the user has not dismissed.
    fn tell(&mut self, text: impl Into<String>) {
        if !self.notice.error {
            self.notice.text = text.into();
        }
    }
    fn fail(&mut self, text: impl Into<String>) {
        let text = text.into();
        transcript::announce(&text);
        self.notice = Notice { text, error: true };
    }
    fn capture(&mut self) {
        let cursor = self.editor.cursor();
        let note = self.editor.text();
        let chat = self.project_mut().chat_mut();
        chat.note = note;
        chat.cursor = cursor;
        if self.project().editing() && !self.project().review {
            let name = self.project().active.clone().unwrap();
            self.positions
                .insert((self.index, name), self.document.cursor());
            let text = self.document.text();
            self.project_mut().edit(text);
        }
    }
    fn display_chat(&self, window: &mut Window, cx: &mut Context<Self>) {
        let chat = self.project().chat();
        self.editor.set(
            &chat.note,
            if self.index == 0 { 0 } else { 3 },
            chat.cursor,
            &format!("chat {} {}", self.index, self.project().selected),
            cx,
        );
        self.focus_editor(window, cx);
    }
    fn file_key(&self) -> String {
        let name = self.project().active.as_deref().unwrap_or_default();
        format!("file {} {name}", self.index)
    }
    fn display(&self, window: &mut Window, cx: &mut Context<Self>) {
        let p = self.project();
        self.display_chat(window, cx);
        if p.editing() {
            let buf = p.current().unwrap();
            if p.review {
                self.document
                    .set(&project::diff(&buf.original, &buf.text), 2, 0, "", cx);
            } else {
                let cursor = self
                    .positions
                    .get(&(self.index, p.active.clone().unwrap()))
                    .copied()
                    .unwrap_or(0);
                self.document
                    .set(&buf.text, 1, cursor, &self.file_key(), cx);
            }
        }
        self.focus_surface(window, cx);
        let this = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = this.update(cx, |app, cx| {
                if !app.terminal_focus.is_focused(window) {
                    app.focus_surface(window, cx);
                }
            });
        });
        window.set_window_edited(self.projects.iter().any(Project::dirty));
        cx.notify();
    }
    fn focus_surface(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.work().expanded {
            window.focus(&self.terminal_focus, cx);
        } else if self.project().editing() {
            window.focus(&self.document.view.focus_handle(cx), cx);
            self.document.focus_text();
        } else {
            self.focus_editor(window, cx);
        }
    }
    // The regions on screen, in reading order.
    fn regions(&self, window: &Window) -> Vec<keys::Region> {
        use keys::Region::*;
        let expanded = self.work().expanded;
        let dock = self.project().dock.is_some();
        let mut shown = Vec::new();
        if self.sidebar {
            shown.push(Sidebar);
        }
        if !expanded && (!dock || !self.compact(window)) {
            shown.push(Chat);
        }
        if !expanded && dock {
            shown.push(Dock);
        }
        if self.work().panel {
            shown.push(Terminal);
        }
        shown
    }
    fn region(&self, window: &Window, cx: &App) -> keys::Region {
        if self.terminal_focus.is_focused(window) {
            keys::Region::Terminal
        } else if self.sidebar_focus.contains_focused(window, cx) {
            keys::Region::Sidebar
        } else if self.dock_focus.contains_focused(window, cx) {
            keys::Region::Dock
        } else {
            keys::Region::Chat
        }
    }
    fn focus_region(&self, region: keys::Region, window: &mut Window, cx: &mut Context<Self>) {
        let first_control = |handle: &gpui::FocusHandle, window: &mut Window, cx: &mut App| {
            // A region's own handle comes just before its controls in tab order.
            window.focus(handle, cx);
            window.focus_next(cx);
        };
        match region {
            keys::Region::Sidebar => first_control(&self.sidebar_focus, window, cx),
            keys::Region::Chat => self.focus_editor(window, cx),
            keys::Region::Dock if self.project().editing() => {
                window.focus(&self.document.view.focus_handle(cx), cx);
                self.document.focus_text();
            }
            keys::Region::Dock => first_control(&self.dock_focus, window, cx),
            keys::Region::Terminal => window.focus(&self.terminal_focus, cx),
        }
    }
    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.capture();
        if !self.projects.iter().any(|p| p.dirty() || p.work.busy()) {
            return true;
        }
        if self.closing {
            return false;
        }
        self.closing = true;
        let result = window.prompt(
            PromptLevel::Warning,
            "Close this workspace?",
            Some("Unsaved edits and drafts will be lost. Active agent turns and terminals in all projects will stop."),
            &[
                PromptButton::cancel("Keep working"),
                PromptButton::new("Close workspace"),
            ],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let discard = matches!(result.await, Ok(1));
            let _ = this.update_in(cx, |app, window, _| {
                app.closing = false;
                if discard {
                    // Finish child cleanup before the platform can terminate the app.
                    for project in &mut app.projects {
                        project.selected = 0;
                        project.work = Default::default();
                    }
                    window.remove_window()
                }
            });
        })
        .detach();
        false
    }
    fn open(&mut self, path: &Path) -> bool {
        match Project::open(path) {
            Ok(p) => {
                self.index = if let Some(i) = self
                    .projects
                    .iter()
                    .position(|existing| existing.root == p.root)
                {
                    i
                } else {
                    self.projects.push(p);
                    self.projects.len() - 1
                };
                self.project_mut().review = false;
                self.sidebar = true;
                true
            }
            Err(e) => {
                self.fail(e.to_string());
                false
            }
        }
    }
    fn pick(&mut self, terminal: bool, window: &mut Window, cx: &mut Context<Self>) {
        let move_draft = !terminal && self.index == 0 && !self.project().chat().note.is_empty();
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                if move_draft {
                    "Move draft here"
                } else {
                    "Open project"
                }
                .into(),
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = selection.await;
            let _ = this.update_in(cx, move |app, window, cx| match result {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    app.capture();
                    let opened = app.open(&paths[0]);
                    if move_draft && app.index!=0 && opened {
                        let (scratch,rest)=app.projects.split_at_mut(1);
                        let target=&mut rest[app.index-1];
                        let moved=target.take_draft(&mut scratch[0]);
                        target.dock=None;
                        target.work.expanded=false;
                        if !moved{
                            app.tell("This project has a draft. Your first draft is still in Scratchpad.");
                        }
                    }
                    app.display(window, cx);
                    if terminal && app.index != 0 && opened {
                        app.show_terminal(window, cx);
                    }
                }
                Ok(Ok(_)) => {}
                _ => {
                    app.fail("Could not open the folder picker.");
                    cx.notify()
                }
            });
        })
        .detach();
    }
    fn copy_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p = self.project();
        let chat = p.selected;
        let note = !p.editing();
        let text = if note {
            p.chat().note.clone()
        } else {
            p.current().unwrap().text.clone()
        };
        if text.is_empty() && note {
            self.fail("Write a draft first.");
            return;
        }
        let root = if self.index != 0 {
            p.root.clone()
        } else {
            std::env::home_dir().unwrap_or_default()
        };
        let path = cx.prompt_for_new_path(&root, Some(if !note { "copy.txt" } else { "Notes.md" }));
        let target = self.index;

        cx.spawn_in(window, async move |this, cx| {
            let result = path.await;
            let _ = this.update_in(cx, move |app, window, cx| {
                app.capture();
                match result {
                    Ok(Ok(Some(path))) => match project::save_copy(&path, &text) {
                        Ok(()) => {
                            if note && app.projects[target].work.chats[chat].note == text {
                                app.projects[target].work.chats[chat].note.clear();
                                if target == app.index && app.project().selected == chat {
                                    app.display_chat(window, cx);
                                }
                            }
                            let folder = app.projects[target].folder.clone();
                            if target != 0 {
                                let _ = app.projects[target].browse(&folder);
                            }
                            app.tell(if note {
                                "Draft saved to a new file."
                            } else {
                                "Copy saved. Original buffer kept."
                            });
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                            app.fail("That name already exists. Choose a new name.")
                        }
                        Err(e) => app.fail(e.to_string()),
                    },
                    Ok(Ok(None)) => {}
                    _ => app.fail("Could not open the save panel."),
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn reload_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.project_mut().reload() {
            Ok(()) => {
                self.project_mut().review = false;
                self.document.forget(&self.file_key());
                self.display(window, cx);
                self.tell("Reloaded from disk");
            }
            Err(e) => self.fail(format!("Could not reload. Edits kept. {e}")),
        }
        cx.notify();
    }
    fn confirm_reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(buf) = self.project().current() else {
            return;
        };
        if !buf.dirty() {
            self.reload_file(window, cx);
            return;
        }
        let index = self.index;
        let active = self.project().active.clone();
        let draft = buf.text.clone();
        let answer = window.prompt(
            PromptLevel::Warning,
            "Discard edits and reload this file?",
            Some("This replaces only the current file’s unsaved edits with the version on disk."),
            &[
                PromptButton::cancel("Keep edits"),
                PromptButton::new("Discard and reload"),
            ],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if !matches!(answer.await, Ok(1)) {
                return;
            }
            let _ = this.update_in(cx, move |app, window, cx| {
                app.capture();
                if app.index == index
                    && app.project().active == active
                    && app.project().current().is_some_and(|b| b.text == draft)
                {
                    app.reload_file(window, cx)
                }
            });
        })
        .detach();
    }
    fn act(&mut self, cmd: Command, window: &mut Window, cx: &mut Context<Self>) {
        self.capture();
        self.notice.settle();
        let mut reload = false;
        if !matches!(
            cmd,
            Command::Ask
                | Command::ApplyTitle
                | Command::Search
                | Command::CancelField
                | Command::Rename
        ) {
            self.input = None;
        }
        if !matches!(cmd, Command::Manage | Command::Pin) {
            self.manage = false;
        }
        match cmd {
            Command::Pick => self.pick(false, window, cx),
            Command::Terminal => self.toggle_terminal(window, cx),
            Command::Expand => {
                self.work_mut().expanded = !self.work().expanded;
                window.focus(&self.terminal_focus, cx);
            }
            Command::Interrupt => self.send_keys(&[3], window, cx),
            Command::Restart => {
                if self.work().shell.as_ref().is_some_and(|t| !t.running()) {
                    self.work_mut().shell = None;
                    self.show_terminal(window, cx);
                }
            }
            Command::Ask if self.input == Some(Field::Rename) => self.apply_title(window, cx),
            Command::Ask if self.input.is_some() => self.cancel_field(window, cx),
            Command::Ask if self.index == 0 => self.pick(false, window, cx),
            Command::Ask => self.confirm_agent(window, cx),
            Command::Stop => self.project_mut().chat_mut().agent.stop(),
            Command::Model => self.choose_model(window, cx),
            Command::ReusePrompt(i) => {
                if let Some(a) = self.project().chat().agent.history.get(i)
                    && self.project().chat().note.is_empty()
                {
                    self.project_mut().chat_mut().note = a.prompt.clone();
                    reload = true;
                }
            }
            Command::Manage => self.manage = !self.manage,
            Command::Search => self.show_field(Field::Search, window, cx),
            Command::Rename => self.show_field(Field::Rename, window, cx),
            Command::ApplyTitle => self.apply_title(window, cx),
            Command::CancelField => self.cancel_field(window, cx),
            Command::Pin => {
                self.project_mut().chat_mut().pinned = !self.project().chat().pinned;
            }
            Command::Archive => {
                self.project_mut().archive_chat();
                self.switch_to_chat(window, cx);
            }
            Command::Archived => self.archived = !self.archived,
            Command::Chat(i, n) => {
                let switched = self.index != i;
                self.index = i;
                self.project_mut().choose_chat(n);
                if switched {
                    self.display(window, cx);
                }
                self.switch_to_chat(window, cx);
            }
            Command::NewChat if self.index == 0 => self.pick(false, window, cx),
            Command::NewChat => {
                self.project_mut().new_chat();
                self.switch_to_chat(window, cx);
            }
            Command::LoadSaved => self.load_saved(None, window, cx),
            Command::Restore(n) => self.load_saved(Some(n), window, cx),
            Command::Files | Command::Changes if self.index == 0 => self.pick(false, window, cx),
            Command::Files | Command::Changes => {
                let dock = if matches!(cmd, Command::Files) {
                    Dock::Files
                } else {
                    Dock::Changes
                };
                let p = self.project_mut();
                p.work.expanded = false;
                p.dock = if p.dock == Some(dock) {
                    None
                } else {
                    Some(dock)
                };
                if p.dock == Some(Dock::Changes) && p.snapshot.is_none() {
                    self.compare(window, cx);
                }
                self.focus_editor(window, cx);
            }
            Command::Compare => self.compare(window, cx),
            Command::ReviewDraft(path) => reload = self.project_mut().review_draft(&path),
            Command::Patch(i) => {
                let p = self.project_mut();
                p.patch = if p.patch == Some(i) { None } else { Some(i) };
            }
            Command::Editor => {
                self.project_mut().dock = Some(Dock::Editor);
                reload = true;
            }
            Command::HideDock => {
                self.project_mut().dock = None;
                self.focus_editor(window, cx);
            }
            Command::CopyAnswer(i) => {
                if let Some(a) = self.project().chat().agent.history.get(i) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(a.text.clone()));
                    self.tell("Reply copied");
                }
            }
            Command::Doctor => self.check_setup(window, cx),
            Command::Dismiss => {
                self.notice = Notice::default();
                self.focus_surface(window, cx);
            }
            Command::CopySession => {
                if let Some(id) = &self.project().chat().agent.session {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(id.clone()));
                    self.tell("Session ID copied");
                }
            }
            Command::Sample => {
                if let Some(root) = self.sample.clone()
                    && self.open(&root)
                {
                    match self.project_mut().select("guide.json") {
                        Err(e) => self.fail(e.to_string()),
                        Ok(()) => self.project_mut().dock = Some(Dock::Editor),
                    }
                    reload = true;
                }
            }
            Command::Project(i) => {
                if self.index == i && i != 0 {
                    self.project_mut().collapsed = !self.project().collapsed;
                } else {
                    self.index = i;
                    self.project_mut().collapsed = false;
                    reload = true
                }
            }
            Command::File(name) => match self.project_mut().select(&name) {
                Ok(()) => {
                    self.work_mut().expanded = false;
                    self.project_mut().dock = Some(Dock::Editor);
                    self.project_mut().review = false;
                    reload = true
                }
                Err(e) => self.fail(e.to_string()),
            },
            Command::Folder(dir) => {
                if let Err(e) = self.project_mut().browse(&dir) {
                    self.fail(e.to_string())
                }
            }
            Command::Reload => {
                if self.project().editing() {
                    self.confirm_reload(window, cx)
                }
            }
            Command::Refresh => {
                let dir = self.project().folder.clone();
                if let Err(e) = self.project_mut().browse(&dir) {
                    self.fail(e.to_string())
                }
            }
            Command::Draft => {
                self.work_mut().expanded = false;
                if self.compact(window) {
                    self.project_mut().dock = None;
                }
                self.focus_editor(window, cx);
            }
            Command::FocusFile if self.index == 0 => self.pick(false, window, cx),
            Command::FocusFile => {
                self.work_mut().expanded = false;
                if self.project().active.is_some() {
                    self.project_mut().dock = Some(Dock::Editor);
                    reload = true;
                } else {
                    // Its controls join the tab order once the dock is drawn, so
                    // focus waits on the dock itself and Tab enters from there.
                    self.project_mut().dock = Some(Dock::Files);
                    window.focus(&self.dock_focus, cx);
                }
            }
            // Inside the conversation Tab walks its links before moving on.
            Command::Step(forward)
                if self.transcript.focused(window, cx) && self.transcript.step(forward) => {}
            Command::Step(forward) => {
                if forward {
                    window.focus_next(cx)
                } else {
                    window.focus_prev(cx)
                }
                if self.transcript.focused(window, cx) {
                    self.transcript.enter(forward);
                }
            }
            Command::Region(forward) => {
                let shown = self.regions(window);
                let current = self.region(window, cx);
                if let Some(next) = keys::next_region(current, &shown, forward) {
                    self.focus_region(next, window, cx);
                }
            }
            Command::Review => {
                if self.project().active.is_some() {
                    self.project_mut().review = !self.project().review;
                    self.project_mut().dock = Some(Dock::Editor);
                    self.work_mut().expanded = false;
                    reload = true
                }
            }
            Command::Save if self.project().editing() => match self.project_mut().save() {
                Ok(()) => {
                    self.tell("Saved to disk");
                    reload = self.project().review;
                    self.project_mut().stale |= work::outdates(work::Activity::Saved);
                    self.project_mut().review = false
                }
                Err(e) => self.fail(e.to_string()),
            },
            Command::CopyTo | Command::Save => self.copy_to(window, cx),
            Command::Sidebar => self.sidebar = !self.sidebar,
            Command::Narrower | Command::Wider => {
                self.sidebar = true;
                let viewport = window.viewport_size().width;
                let width = ui::sidebar_width(self.sidebar_width, viewport);
                let adjustment = if matches!(cmd, Command::Wider) {
                    px(24.)
                } else {
                    px(-24.)
                };
                self.sidebar_width = ui::sidebar_width(width + adjustment, viewport);
            }
            Command::Reveal => {
                if self.index != 0 {
                    cx.reveal_path(&self.project().root)
                }
            }
            Command::Close => {
                let terminal = self.work().panel;
                let focused = self.terminal_focus.is_focused(window) || self.work().expanded;
                match keys::closes(focused, self.project().dock.is_some(), terminal) {
                    keys::Closes::Terminal => self.toggle_terminal(window, cx),
                    keys::Closes::Dock => {
                        self.project_mut().dock = None;
                        self.focus_surface(window, cx);
                    }
                    keys::Closes::Window => {
                        if self.may_close(window, cx) {
                            window.remove_window();
                            return;
                        }
                    }
                }
            }
            Command::CloseWindow => {
                if self.may_close(window, cx) {
                    window.remove_window();
                    return;
                }
            }
        }
        if reload {
            self.display(window, cx)
        }
        window.set_window_edited(self.projects.iter().any(Project::dirty));
        cx.notify()
    }
}

fn main() {
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            cx.bind_keys(keys::bindings());
            cx.set_menus([
                Menu::new("Axio").items([MenuItem::action("Quit Axio", Quit)]),
                Menu::new("File").items([
                    MenuItem::action("Open Project…", Open),
                    MenuItem::action("New Chat", StartChat),
                    MenuItem::action("Find Chat", FindChat),
                    MenuItem::action("Focus Chat", FocusChat),
                    MenuItem::action("Focus File", FocusFile),
                    MenuItem::separator(),
                    MenuItem::action("Save", Save),
                    MenuItem::action("Save Copy…", CopyTo),
                    MenuItem::action("Reload from Disk…", Reload),
                    MenuItem::separator(),
                    MenuItem::action("Close Pane", Close),
                    MenuItem::action("Close Window", CloseWindow),
                ]),
                Menu::new("Edit").items([
                    MenuItem::os_action("Undo", Undo, OsAction::Undo),
                    MenuItem::os_action("Redo", Redo, OsAction::Redo),
                    MenuItem::separator(),
                    MenuItem::os_action("Cut", Cut, OsAction::Cut),
                    MenuItem::os_action("Copy", Copy, OsAction::Copy),
                    MenuItem::os_action("Paste", Paste, OsAction::Paste),
                    MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
                ]),
                Menu::new("Agent").items([
                    MenuItem::action("Send Prompt…", AskAgent),
                    MenuItem::action("Stop Turn", StopAgent),
                ]),
                Menu::new("View").items([
                    MenuItem::action("Toggle Files", ShowFiles),
                    MenuItem::action("Toggle Changes", ShowChanges),
                    MenuItem::action("Toggle Terminal", ShowTerminal),
                    MenuItem::action("Toggle Sidebar", Sidebar),
                    MenuItem::action("Narrow Sidebar", Narrower),
                    MenuItem::action("Widen Sidebar", Wider),
                    MenuItem::action("Review Edits", Review),
                    MenuItem::separator(),
                    MenuItem::action("Next Region", NextRegion),
                    MenuItem::action("Previous Region", PreviousRegion),
                ]),
            ]);
            let bounds = Bounds::centered(None, size(px(1180.), px(774.)), cx);
            cx.open_window(
                WindowOptions {
                    titlebar: Some(TitlebarOptions {
                        title: Some("Axio".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(18.), px(18.))),
                    }),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(730.), px(470.))),
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| Axio::new(window, cx)),
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    use super::Notice;

    #[test]
    fn errors_stay_until_dismissed_and_confirmations_clear_themselves() {
        let mut error = Notice {
            text: "Could not reload.".into(),
            error: true,
        };
        error.settle();
        assert_eq!(error.text, "Could not reload.");
        let mut confirmation = Notice {
            text: "Reply copied".into(),
            error: false,
        };
        confirmation.settle();
        assert!(confirmation.text.is_empty());
    }
}
