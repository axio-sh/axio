mod agent;
mod editor;
mod project;
mod terminal;
mod ui;
mod work;

use editor::Editor;
use gpui::{
    App, Bounds, Context, Focusable, KeyBinding, Menu, MenuItem, OsAction, PathPromptOptions,
    PromptButton, PromptLevel, QuitMode, TitlebarOptions, Window, WindowBounds, WindowOptions,
    actions, point, prelude::*, px, size,
};
use project::Project;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

actions!(
    axio,
    [
        ShowTerminal,
        AskAgent,
        StopAgent,
        Narrower,
        Wider,
        Open,
        Save,
        CopyTo,
        Draft,
        Reload,
        Review,
        Sidebar,
        Close,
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
    CopyAnswer(usize),
    ReusePrompt(usize),
    CopySession,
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
    Reveal,
    Refresh,
    Reload,
}

struct Axio {
    projects: Vec<Project>,
    index: usize,
    editor: Editor,
    positions: BTreeMap<(usize, Option<String>), usize>,
    review: bool,
    sidebar: bool,
    sidebar_width: gpui::Pixels,
    notice: String,
    closing: bool,
    sample: Option<PathBuf>,
    focus: gpui::FocusHandle,
    terminal_focus: gpui::FocusHandle,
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
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = Editor::new(window, cx);
        let native = &editor.view;
        native.reserve_action::<Open>();
        native.reserve_action::<ShowTerminal>();
        native.reserve_action::<AskAgent>();
        native.reserve_action::<StopAgent>();
        native.reserve_action::<Reload>();
        native.reserve_action::<Save>();
        native.reserve_action::<CopyTo>();
        native.reserve_action::<Draft>();
        native.reserve_action::<Review>();
        native.reserve_action::<Sidebar>();
        native.reserve_action::<Narrower>();
        native.reserve_action::<Wider>();
        native.reserve_action::<Close>();
        native.reserve_action::<Quit>();
        let changes = editor.changes.clone();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                changes.next().await;
                if this
                    .update_in(cx, |app, window, cx| {
                        app.capture();
                        app.notice.clear();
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
            review: false,
            sidebar: true,
            sidebar_width: px(232.),
            notice: String::new(),
            closing: false,
            sample,
            focus: cx.focus_handle(),
            terminal_focus: cx.focus_handle(),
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
    fn capture(&mut self) {
        if self.review {
            return;
        }
        self.positions.insert(
            (self.index, self.project().active.clone()),
            self.editor.cursor(),
        );
        let text = self.editor.text();
        self.project_mut().edit(text);
    }
    fn display(&self, window: &mut Window, cx: &mut Context<Self>) {
        let project = self.project();
        let cursor = *self
            .positions
            .get(&(self.index, project.active.clone()))
            .unwrap_or(&0);
        match project.current() {
            Some(buf) if self.review => {
                self.editor
                    .set(&project::diff(&buf.original, &buf.text), 2, 0, cx)
            }
            Some(buf) => self.editor.set(&buf.text, 1, cursor, cx),
            None => self.editor.set(
                &project.note,
                if self.index == 0 { 0 } else { 3 },
                cursor,
                cx,
            ),
        }
        // Accept a key even if it arrives before the next frame. AppKit can
        // change first responder again while mounting or finishing a click.
        if self.work().expanded {
            window.focus(&self.terminal_focus, cx);
        } else {
            self.focus_editor(window, cx);
        }
        let this = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = this.update(cx, |app, cx| {
                if !app.terminal_focus.is_focused(window) {
                    app.focus_editor(window, cx);
                }
            });
        });
        window.set_window_edited(self.projects.iter().any(Project::dirty));
        cx.notify();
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
                        project.work = Default::default();
                    }
                    window.remove_window()
                }
            });
        })
        .detach();
        false
    }
    fn open(&mut self, path: &Path) {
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
                self.review = false;
                self.sidebar = true;
            }
            Err(e) => self.notice = e.to_string(),
        }
    }
    fn pick(&mut self, terminal: bool, window: &mut Window, cx: &mut Context<Self>) {
        let move_draft = !terminal && self.index == 0 && !self.project().note.is_empty();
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
                    app.open(&paths[0]);
                    if move_draft && app.index!=0 && app.notice.is_empty(){
                        let (scratch,rest)=app.projects.split_at_mut(1);
                        let target=&mut rest[app.index-1];
                        if !target.take_draft(&mut scratch[0]){
                            app.notice="This project has a draft. Your first draft is still in Scratchpad.".into();
                        }
                        target.active=None;
                        target.work.expanded=false;
                    }
                    app.display(window, cx);
                    if terminal && app.index != 0 && app.notice.is_empty() {
                        app.show_terminal(window, cx);
                    }
                }
                Ok(Ok(_)) => {}
                _ => {
                    app.notice = "Could not open the folder picker.".into();
                    cx.notify()
                }
            });
        })
        .detach();
    }
    fn copy_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p = self.project();
        let text = p.current().map(|b| &b.text).unwrap_or(&p.note).clone();
        if text.is_empty() && p.active.is_none() {
            self.notice = "Write a draft first.".into();
            return;
        }
        let root = if self.index != 0 {
            p.root.clone()
        } else {
            std::env::home_dir().unwrap_or_default()
        };
        let path = cx.prompt_for_new_path(
            &root,
            Some(if p.active.is_some() {
                "copy.txt"
            } else {
                "Notes.md"
            }),
        );
        let target = self.index;
        let note = p.active.is_none();
        cx.spawn_in(window, async move |this, cx| {
            let result = path.await;
            let _ = this.update_in(cx, move |app, window, cx| {
                app.capture();
                match result {
                    Ok(Ok(Some(path))) => match project::save_copy(&path, &text) {
                        Ok(()) => {
                            if note && app.projects[target].note == text {
                                app.projects[target].note.clear();
                                if target == app.index && app.project().active.is_none() {
                                    app.display(window, cx);
                                }
                            }
                            let folder = app.projects[target].folder.clone();
                            if target != 0 {
                                let _ = app.projects[target].browse(&folder);
                            }
                            app.notice = if note {
                                "Draft saved to a new file."
                            } else {
                                "Copy saved. Original buffer kept."
                            }
                            .into();
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                            app.notice = "That name already exists. Choose a new name.".into()
                        }
                        Err(e) => app.notice = e.to_string(),
                    },
                    Ok(Ok(None)) => {}
                    _ => app.notice = "Could not open the save panel.".into(),
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn reload_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.project_mut().reload() {
            Ok(()) => {
                self.review = false;
                self.display(window, cx);
                self.notice = "Reloaded from disk".into();
            }
            Err(e) => self.notice = format!("Could not reload. Edits kept. {e}"),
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
        self.notice.clear();
        let mut reload = false;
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
            Command::Ask if self.index == 0 => self.pick(false, window, cx),
            Command::Ask => self.confirm_agent(window, cx),
            Command::Stop => self.work_mut().agent.stop(),
            Command::Model => self.choose_model(window, cx),
            Command::ReusePrompt(i) => {
                if let Some(a) = self.work().agent.history.get(i)
                    && self.project().note.is_empty()
                {
                    self.project_mut().note = a.prompt.clone();
                    reload = true;
                }
            }
            Command::NewChat => {
                if !self.work().agent.running() {
                    let model = self.work().agent.chatgpt;
                    self.work_mut().agent = Default::default();
                    self.work_mut().agent.chatgpt = model;
                    self.focus_editor(window, cx);
                }
            }
            Command::CopyAnswer(i) => {
                if let Some(a) = self.work().agent.history.get(i) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(a.text.clone()));
                    self.notice = "Reply copied".into();
                }
            }
            Command::CopySession => {
                if let Some(id) = &self.work().agent.session {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(id.clone()));
                    self.notice = "Session ID copied".into();
                }
            }
            Command::Sample => {
                if let Some(root) = self.sample.clone() {
                    self.open(&root);
                    if self.notice.is_empty() {
                        if let Err(e) = self.project_mut().select("guide.json") {
                            self.notice = e.to_string()
                        }
                        reload = true;
                    }
                }
            }
            Command::Project(i) => {
                self.index = i;
                self.review = false;
                reload = true
            }
            Command::File(name) => match self.project_mut().select(&name) {
                Ok(()) => {
                    self.work_mut().expanded = false;
                    self.review = false;
                    reload = true
                }
                Err(e) => self.notice = e.to_string(),
            },
            Command::Folder(dir) => {
                if let Err(e) = self.project_mut().browse(&dir) {
                    self.notice = e.to_string()
                }
            }
            Command::Reload => self.confirm_reload(window, cx),
            Command::Refresh => {
                let dir = self.project().folder.clone();
                if let Err(e) = self.project_mut().browse(&dir) {
                    self.notice = e.to_string()
                }
            }
            Command::Draft => {
                self.work_mut().expanded = false;
                self.project_mut().active = None;
                self.review = false;
                reload = true
            }
            Command::Review => {
                if self.project().active.is_some() {
                    self.review = !self.review;
                    reload = true
                }
            }
            Command::Save if self.project().active.is_some() => match self.project_mut().save() {
                Ok(()) => {
                    self.notice = "Saved to disk".into();
                    reload = self.review;
                    self.review = false
                }
                Err(e) => self.notice = e.to_string(),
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
            cx.bind_keys([
                KeyBinding::new("cmd-o", Open, None),
                KeyBinding::new("cmd-j", ShowTerminal, None),
                KeyBinding::new("cmd-enter", AskAgent, None),
                KeyBinding::new("cmd-.", StopAgent, None),
                KeyBinding::new("cmd-shift-r", Reload, None),
                KeyBinding::new("cmd-s", Save, None),
                KeyBinding::new("cmd-shift-s", CopyTo, None),
                KeyBinding::new("cmd-n", Draft, None),
                KeyBinding::new("cmd-shift-d", Review, None),
                KeyBinding::new("cmd-b", Sidebar, None),
                KeyBinding::new("cmd-alt-left", Narrower, None),
                KeyBinding::new("cmd-alt-right", Wider, None),
                KeyBinding::new("cmd-w", Close, None),
                KeyBinding::new("cmd-q", Quit, None),
                KeyBinding::new("cmd-x", Cut, None),
                KeyBinding::new("cmd-c", Copy, None),
                KeyBinding::new("cmd-v", Paste, None),
                KeyBinding::new("cmd-a", SelectAll, None),
                KeyBinding::new("cmd-z", Undo, None),
                KeyBinding::new("cmd-shift-z", Redo, None),
            ]);
            cx.set_menus([
                Menu::new("Axio").items([MenuItem::action("Quit Axio", Quit)]),
                Menu::new("File").items([
                    MenuItem::action("Open Project…", Open),
                    MenuItem::action("Project Draft", Draft),
                    MenuItem::separator(),
                    MenuItem::action("Save", Save),
                    MenuItem::action("Save Copy…", CopyTo),
                    MenuItem::action("Reload from Disk…", Reload),
                    MenuItem::separator(),
                    MenuItem::action("Close Window", Close),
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
                    MenuItem::action("Toggle Terminal", ShowTerminal),
                    MenuItem::action("Toggle Sidebar", Sidebar),
                    MenuItem::action("Narrow Sidebar", Narrower),
                    MenuItem::action("Widen Sidebar", Wider),
                    MenuItem::action("Review Edits", Review),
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
