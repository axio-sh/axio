mod agent;
mod changes;
#[cfg(feature = "voice-local")]
mod conversation;
mod disk;
mod drafts;
#[cfg(axio_appkit)]
mod editor;
#[cfg(not(axio_appkit))]
mod portable;
#[cfg(feature = "window-trial")]
#[path = "../tests/window/trial.rs"]
mod window_trial;
#[cfg(not(axio_appkit))]
use portable as editor;
mod find;
mod keys;
mod markdown;
mod picker;
mod project;
mod recovery;
mod saved;
#[cfg(feature = "voice-local")]
mod speech;
mod terminal;
mod theme;
mod transcript;
mod ui;
#[cfg(any(test, feature = "voice-demo"))]
mod voice;
mod work;
mod workspace;

use editor::Editor;
use gpui::{
    App, Bounds, Context, Focusable, KeyBinding, Menu, MenuItem, OsAction, PathPromptOptions,
    PromptButton, PromptLevel, QuitMode, Window, WindowBounds, WindowOptions, actions, point,
    prelude::*, px, size,
};
use project::{Dock, Project};
use std::path::{Path, PathBuf};

actions!(
    axio,
    [
        JumpLatest,
        SubmitField,
        QuickOpen,
        ProjectSearch,
        Commands,
        Settings,
        NewFile,
        NextReview,
        NextUnread,
        PickNext,
        PickPrevious,
        PickSelected,
        ShowTerminal,
        TallerTerminal,
        ShorterTerminal,
        ResetTerminal,
        ShowFiles,
        ShowChanges,
        FindChat,
        ShowFind,
        ShowReplace,
        ReplaceOne,
        FindNext,
        FindPrevious,
        CloseFind,
        StartChat,
        CancelField,
        AskAgent,
        StopAgent,
        LargerText,
        SmallerText,
        DefaultText,
        Narrower,
        Wider,
        Open,
        Save,
        CopyTo,
        ActivityList,
        DraftRecovery,
        RemoveProject,
        SaveDraft,
        RecoverDraft,
        Recover,
        NextFile,
        PreviousFile,
        CloseFile,
        ReopenFile,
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

#[cfg(feature = "voice-demo")]
actions!(axio, [DemoDictate, DemoQuestion, DemoCancel, DemoStatus]);

#[derive(Clone)]
enum Command {
    Latest,
    QuickOpen,
    ProjectSearch,
    OpenHit(picker::search::Hit),
    Commands,
    Settings,
    NewFile,
    CreateFile(usize, String),
    NextReview,
    NextUnread,
    LargerText,
    SmallerText,
    DefaultText,
    ResetLayout,
    #[cfg(feature = "voice-demo")]
    Voice(voice::Input),
    #[cfg(feature = "voice-local")]
    ToggleReplies,
    #[cfg(feature = "voice-local")]
    StartConversation,
    #[cfg(feature = "voice-local")]
    SpeakNow,
    FindOutput,
    SelectOutput,
    ShowReplace,
    ReplaceOne,
    ReplaceAll,
    ShowFind,
    FindNext,
    FindPrevious,
    CloseFind,
    Pick,
    Terminal,
    TallerTerminal,
    ShorterTerminal,
    ResetTerminal,
    Expand,
    Interrupt,
    Restart,
    Ask,
    AddSelection,
    AddPatch(changes::PatchTarget),
    ReviewAction(u64, u64, bool),
    DecideAction(u64, u64, bool),
    Stop,
    #[cfg(any(not(feature = "voice-demo"), feature = "voice-local"))]
    Model,
    NewChat,
    Chat(usize, usize),
    Pin,
    ChatOrganization,
    Archive,
    Archived,
    Rename,
    ApplyTitle,
    Search,
    CancelField,
    LoadSaved,
    SearchSaved,
    SavedPage(usize, saved::Direction),
    Restore(usize, String),
    Files,
    Changes,
    Compare,
    CompareScope(changes::Scope),
    ChangedLines,
    OpenChange(usize, changes::Location),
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
    FileAt(String, usize, usize),
    Folder(PathBuf),
    Save,
    CopyTo,
    ActivityList,
    ActivityFilter(picker::Filter),
    DraftRecovery,
    RemoveProject,
    SaveDraft,
    RecoverDraft,
    Recover,
    NextFile,
    PreviousFile,
    CloseFile,
    ReopenFile,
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

impl Command {
    fn changes_text_size(&self) -> bool {
        matches!(
            self,
            Self::LargerText | Self::SmallerText | Self::DefaultText
        )
    }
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

#[cfg(feature = "voice-demo")]
enum VoiceMessage {
    Status,
    Text(String),
}

struct Axio {
    projects: Vec<Project>,
    index: usize,
    #[cfg(feature = "voice-demo")]
    voice: voice::Session,
    #[cfg(feature = "voice-local")]
    recording: bool,
    #[cfg(feature = "voice-local")]
    replies: conversation::Replies,
    #[cfg(feature = "voice-demo")]
    voice_message: Option<VoiceMessage>,
    editor: Editor,
    document: Editor,
    output: Option<Editor>,
    find_box: Editor,
    replacement: Option<Editor>,
    find: Option<find::Surface>,
    find_count: String,
    page_find: find::History,
    field: Editor,
    picker: Option<picker::Picker>,
    transcript: transcript::Transcript,
    // What the conversation view last showed, to skip unchanged redraws.
    shown: u64,
    input: Option<Field>,
    archived: bool,
    manage: bool,
    tabs_scroll: gpui::ScrollHandle,
    dock_width: gpui::Pixels,
    sidebar: bool,
    text_size: theme::TextSize,
    sidebar_width: gpui::Pixels,
    notice: Notice,
    closing: bool,
    sample: Option<PathBuf>,
    focus: gpui::FocusHandle,
    terminal_focus: gpui::FocusHandle,
    terminal_height: Option<gpui::Pixels>,
    grid_origin: std::rc::Rc<std::cell::Cell<gpui::Point<gpui::Pixels>>>,
    sidebar_focus: gpui::FocusHandle,
    chat_browser: ui::Browser,
    file_browser: ui::Browser,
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
    #[cfg(axio_appkit)]
    fn reserve(native: &gpui::NativeView) {
        native.reserve_action::<JumpLatest>();
        native.reserve_action::<QuickOpen>();
        native.reserve_action::<ProjectSearch>();
        native.reserve_action::<Commands>();
        native.reserve_action::<Settings>();
        native.reserve_action::<NewFile>();
        native.reserve_action::<NextReview>();
        native.reserve_action::<NextUnread>();
        native.reserve_action::<ShowFiles>();
        native.reserve_action::<ShowChanges>();
        native.reserve_action::<FindChat>();
        native.reserve_action::<ShowFind>();
        native.reserve_action::<ShowReplace>();
        native.reserve_action::<FindNext>();
        native.reserve_action::<FindPrevious>();
        native.reserve_action::<StartChat>();
        native.reserve_action::<Undo>();
        native.reserve_action::<Redo>();
        native.reserve_action::<Open>();
        native.reserve_action::<ShowTerminal>();
        native.reserve_action::<TallerTerminal>();
        native.reserve_action::<ShorterTerminal>();
        native.reserve_action::<ResetTerminal>();
        native.reserve_action::<AskAgent>();
        native.reserve_action::<StopAgent>();
        native.reserve_action::<Reload>();
        native.reserve_action::<Save>();
        native.reserve_action::<CopyTo>();
        native.reserve_action::<ActivityList>();
        native.reserve_action::<DraftRecovery>();
        native.reserve_action::<RemoveProject>();
        native.reserve_action::<SaveDraft>();
        native.reserve_action::<RecoverDraft>();
        native.reserve_action::<Recover>();
        native.reserve_action::<NextFile>();
        native.reserve_action::<PreviousFile>();
        native.reserve_action::<CloseFile>();
        native.reserve_action::<ReopenFile>();
        native.reserve_action::<FocusChat>();
        native.reserve_action::<FocusFile>();
        native.reserve_action::<FocusNext>();
        native.reserve_action::<FocusPrevious>();
        native.reserve_action::<NextRegion>();
        native.reserve_action::<PreviousRegion>();
        native.reserve_action::<Review>();
        native.reserve_action::<Sidebar>();
        native.reserve_action::<LargerText>();
        native.reserve_action::<SmallerText>();
        native.reserve_action::<DefaultText>();
        native.reserve_action::<Narrower>();
        native.reserve_action::<Wider>();
        native.reserve_action::<Close>();
        native.reserve_action::<CloseWindow>();
        native.reserve_action::<Quit>();
    }
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        #[cfg(not(target_os = "macos"))]
        window.set_window_title("Axio");
        let editor = Editor::new(window, cx);
        #[cfg(feature = "voice-demo")]
        {
            #[cfg(axio_appkit)]
            editor.view.reserve_action::<DemoDictate>();
            #[cfg(axio_appkit)]
            editor.view.reserve_action::<DemoQuestion>();
            #[cfg(axio_appkit)]
            editor.view.reserve_action::<DemoCancel>();
            #[cfg(axio_appkit)]
            editor.view.reserve_action::<DemoStatus>();
            cx.observe_window_activation(window, |app, window, cx| {
                if !window.is_window_active() {
                    app.cancel_voice();
                    #[cfg(feature = "voice-local")]
                    app.interrupt_reply();
                    cx.notify();
                }
            })
            .detach();
        }
        cx.observe_window_activation(window, |app, window, cx| {
            if window.is_window_active()
                && app.project().editing()
                && app.project_mut().check_disk()
            {
                if app.project().review {
                    let b = app.project().current().unwrap();
                    app.document
                        .review(project::diff(b.baseline(), &b.text), cx);
                    app.update_find(2);
                }
                cx.notify();
            }
        })
        .detach();
        let document = Editor::new(window, cx);
        #[cfg(axio_appkit)]
        document.view.reserve_action::<CloseFind>();
        let field = Editor::new(window, cx);
        let find_box = Editor::new(window, cx);
        find_box.set("", 6, 0, "", cx);
        #[cfg(axio_appkit)]
        find_box.view.reserve_action::<CloseFind>();
        for view in [&editor, &document, &field, &find_box] {
            let is_find = std::ptr::eq(view, &find_box);
            #[cfg(axio_appkit)]
            let native = &view.view;
            #[cfg(axio_appkit)]
            Self::reserve(native);
            #[cfg(axio_appkit)]
            if std::ptr::eq(view, &field) {
                native.reserve_action::<SubmitField>();
                native.reserve_action::<CancelField>();
                native.reserve_action::<PickNext>();
                native.reserve_action::<PickPrevious>();
                native.reserve_action::<PickSelected>();
            }
            let changes = view.changes.clone();
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    let edited = changes.next().await;
                    if this
                        .update_in(cx, |app, window, cx| {
                            if edited && app.picker.is_some() {
                                app.update_picker(0, cx);
                            } else if edited && is_find {
                                app.update_find(0);
                            } else if edited {
                                if app.find == Some(find::Surface::Document) {
                                    app.update_find(2);
                                }
                                app.capture();
                                app.notice.settle();
                                window.set_window_edited(app.projects.iter().any(Project::dirty));
                            }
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
        #[cfg(axio_appkit)]
        Self::reserve(&transcript.view);
        #[cfg(axio_appkit)]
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
            .and_then(|p| {
                p.ancestors()
                    .nth(if cfg!(target_os = "macos") { 4 } else { 1 })
                    .map(|p| p.join("Nocturne"))
            })
            .filter(|p| p.join("guide.json").is_file());
        let mut app = Self {
            projects: vec![Project::default()],
            index: 0,
            #[cfg(all(feature = "voice-demo", not(feature = "voice-local")))]
            voice: voice::Session::default(),
            #[cfg(feature = "voice-local")]
            voice: voice::Session::conversational(),
            #[cfg(feature = "voice-local")]
            replies: conversation::Replies::default(),
            #[cfg(feature = "voice-local")]
            recording: false,
            #[cfg(feature = "voice-demo")]
            voice_message: None,
            editor,
            document,
            output: None,
            find_box,
            replacement: None,
            find: None,
            find_count: String::new(),
            page_find: find::History::default(),
            field,
            picker: None,
            transcript,
            shown: 0,
            input: None,
            archived: false,
            manage: false,
            tabs_scroll: gpui::ScrollHandle::default(),
            dock_width: px(400.),
            sidebar: true,
            text_size: theme::TextSize::default(),
            sidebar_width: px(242.),
            notice: Notice::default(),
            closing: false,
            sample,
            focus: cx.focus_handle(),
            terminal_focus: cx.focus_handle().tab_stop(true),
            terminal_height: None,
            grid_origin: Default::default(),
            sidebar_focus: cx.focus_handle(),
            chat_browser: ui::Browser::new(cx),
            file_browser: ui::Browser::new(cx),
            dock_focus: cx.focus_handle(),
            confirming: false,
            watching: false,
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
        #[cfg(axio_appkit)]
        transcript::announce(&text);
        self.notice = Notice { text, error: true };
    }
    fn capture_prompt(&mut self) {
        let cursor = self.editor.cursor();
        let note = self.editor.text();
        let chat = self.project_mut().chat_mut();
        chat.note = note;
        chat.cursor = cursor;
    }
    fn capture(&mut self) {
        self.capture_prompt();
        self.capture_layout();
        if self.project().editing() && !self.project().review {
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
        self.editor.set_prompts(&chat.recall());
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
            if let Some(i) = p
                .tabs
                .iter()
                .position(|path| Some(path) == p.active.as_ref())
            {
                self.tabs_scroll.scroll_to_item(i);
            }
            if p.review {
                self.document
                    .review(project::diff(buf.baseline(), &buf.text), cx);
            } else {
                let cursor = p
                    .positions
                    .get(p.active.as_ref().unwrap())
                    .copied()
                    .unwrap_or(0);
                self.document
                    .set(&buf.text, 1, cursor, &self.file_key(), cx);
            }
        }
        self.focus_surface(window, cx);
        // Native editors may attach on the following frame. Don't take
        // focus back if a keyboard or pointer action already moved it.
        let original = window.focused(cx);
        let this = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = this.update(cx, |app, cx| {
                if !app.terminal_focus.is_focused(window)
                    && original.is_some_and(|focus| focus.is_focused(window))
                {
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
        let mut incomplete = false;
        for project in &self.projects {
            incomplete |= !matches!(project.flush_recovery(false), Ok(0));
        }
        if !incomplete && !self.projects.iter().any(|p| p.dirty() || p.work.busy()) {
            for project in &self.projects {
                let _ = project.flush_recovery(true);
            }
            return true;
        }
        if self.closing {
            return false;
        }
        self.closing = true;
        let result = window.prompt(
            PromptLevel::Warning,
            "Close this workspace?",
            Some(if incomplete {
                "Some drafts could not be backed up. Save a copy before closing to keep them. All active turns and terminals will stop."
            } else if self.projects.iter().any(|p|p.drafts.is_some()){
                "Only projects with recovery enabled keep eligible drafts. Other unsaved edits will be lost. All active turns and terminals will stop."
            } else {
                "Unsaved edits and drafts will be lost. Active agent turns and terminals in all projects will stop."
            }),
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
                        let _ = project.flush_recovery(true);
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
            Ok(mut p) => {
                // A delayed folder choice also invalidates a pending file lookup.
                self.picker = None;
                self.index = if let Some(i) = self
                    .projects
                    .iter()
                    .position(|existing| existing.root == p.root)
                {
                    i
                } else {
                    p.check_recovery();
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
    fn copy_to(&mut self, cmd: Command, window: &mut Window, cx: &mut Context<Self>) {
        let p = self.project();
        let chat = p.selected;
        let note = matches!(cmd, Command::SaveDraft) || !p.editing();
        let clear = note && matches!(cmd, Command::Save);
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
                if target != 0 && app.projects[target].root != root {
                    return;
                }
                match result {
                    Ok(Ok(Some(path))) => match project::save_copy(&path, &text) {
                        Ok(()) => {
                            if clear && app.projects[target].work.chats[chat].note == text {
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
    #[cfg(feature = "voice-demo")]
    fn target(&self) -> voice::Target {
        voice::Target {
            project: self.index,
            chat: self.project().selected,
            stamp: self.editor.draft_stamp(),
            turn: self.project().chat().agent.target(),
            project_turn: self.project().visible_turn(),
        }
    }

    #[cfg(feature = "voice-demo")]
    fn voice_allowed(&self, window: &Window) -> bool {
        window.is_window_active()
            && self.project().chat().agent.pending_review().is_none()
            && !window.has_active_prompt()
            && !self.confirming
            && self.input.is_none()
            && self.picker.is_none()
            && self.index != 0
            && !self.work().expanded
            && !(self.project().dock.is_some() && self.compact(window))
    }

    #[cfg(feature = "voice-demo")]
    fn demo(&mut self, input: voice::Input, window: &mut Window, cx: &mut Context<Self>) {
        use voice::Input;
        #[cfg(feature = "voice-local")]
        if self.voice.hands_free.is_some() {
            if matches!(input, Input::Cancel) {
                self.cancel_voice();
                self.interrupt_reply();
                self.voice_message("Conversation ended. Mic off.".into());
            }
            return;
        }
        if !self.voice_allowed(window) {
            self.cancel_voice();
            return;
        }
        #[cfg(feature = "voice-local")]
        if matches!(input, Input::Toggle(_)) && speech::microphone() {
            self.cancel_voice();
            self.voice_message("Hold a voice button to use the microphone.".into());
            return;
        }
        #[cfg(feature = "voice-local")]
        let previous = self.voice.active;
        #[cfg(feature = "voice-local")]
        if matches!(
            input,
            Input::Press(_) | Input::Toggle(_) | Input::Typed | Input::Cancel
        ) {
            self.interrupt_reply();
        }
        let draft = matches!(input, Input::Typed).then(|| self.editor.text());
        let effect = self
            .voice
            .handle(input, self.target(), draft.as_deref().unwrap_or_default());
        #[cfg(feature = "voice-local")]
        match (previous, self.voice.active) {
            (None, Some(h)) => self.listen(h.id, window, cx),
            (Some(h), None) => {
                speech::end(h.id, false);
                self.recording = false;
            }
            (Some(old), Some(h)) if h.released && !old.released => {
                speech::end(h.id, true);
                self.recording = false;
            }
            _ => {}
        }
        if matches!(input, Input::Cancel) {
            self.cancel_voice();
            self.voice_message("Cancelled.".into());
        } else {
            self.apply_voice(effect, draft.is_some(), window, cx);
        }
    }

    #[cfg(feature = "voice-demo")]
    fn cancel_voice(&mut self) {
        #[cfg(feature = "voice-local")]
        if let Some(h) = self.voice.active {
            speech::end(h.id, false);
            self.recording = false;
        }
        self.voice.cancel();
    }

    #[cfg(feature = "voice-demo")]
    fn voice_message(&mut self, message: String) {
        #[cfg(axio_appkit)]
        transcript::announce(&message);
        self.voice_message = Some(VoiceMessage::Text(message));
    }

    #[cfg(feature = "voice-demo")]
    fn apply_voice(
        &mut self,
        effect: voice::Effect<'_>,
        _typed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use voice::Effect;
        let message = match effect {
            Effect::None => return,
            Effect::Insert(target, text) => {
                if self.editor.dictate(target, text) {
                    self.capture_prompt();
                    keys::hint(
                        "Inserted text. Undo with ⌘Z.",
                        "Inserted text. Undo with Ctrl+Z.",
                    )
                    .to_owned()
                } else {
                    "The prompt changed. Try dictating again.".to_owned()
                }
            }
            #[cfg(feature = "voice-local")]
            Effect::EndConversation => "Conversation ended. Mic off.".into(),
            #[cfg(feature = "voice-local")]
            Effect::Talk(question) => {
                self.converse(question, _typed, window, cx);
                return;
            }
            Effect::Status => {
                #[cfg(any(axio_appkit, feature = "voice-local"))]
                let status = work::workspace_status(&self.projects, self.index);
                #[cfg(feature = "voice-local")]
                self.read_aloud(&status.replace(" · ", ". "), window, cx);
                #[cfg(axio_appkit)]
                transcript::announce(&status);
                self.voice_message = Some(VoiceMessage::Status);
                return;
            }
            Effect::ViewRun(id) => {
                if let Some(chat) = self
                    .work()
                    .chats
                    .iter()
                    .position(|c| c.agent.target() == Some(id))
                {
                    self.act(Command::Chat(self.index, chat), window, cx);
                }
                return;
            }
            Effect::ConfirmStop(id) => {
                self.voice_message = None;
                self.confirm_stop(id, window, cx);
                return;
            }
            Effect::Refused => "No change. Focus the prompt or try “workspace status”.".to_owned(),
        };
        self.voice_message(message);
    }

    fn set_text_size(&mut self, size: theme::TextSize) {
        if self.text_size == size {
            return;
        }
        self.text_size = size;
        #[cfg(axio_appkit)]
        {
            for editor in [&self.editor, &self.document, &self.find_box, &self.field]
                .into_iter()
                .chain(self.replacement.iter())
                .chain(self.output.iter())
            {
                editor.set_scale(size.factor());
            }
            self.transcript.set_scale(size.factor());
        }
    }

    fn prepare(&mut self, cmd: &Command) {
        if cmd.changes_text_size() {
            return;
        }
        #[cfg(feature = "voice-local")]
        {
            if matches!(
                cmd,
                Command::ToggleReplies | Command::StartConversation | Command::SpeakNow
            ) {
                return;
            }
            if self.voice.hands_free.is_some() && !matches!(cmd, Command::Voice(_)) {
                self.interrupt_reply();
            }
            if matches!(
                cmd,
                Command::Chat(..)
                    | Command::NewChat
                    | Command::Archive
                    | Command::Sample
                    | Command::Project(_)
                    | Command::RemoveProject
                    | Command::DraftRecovery
                    | Command::ChatOrganization
                    | Command::Pick
                    | Command::Restore(..)
                    | Command::CloseWindow
                    | Command::Ask
                    | Command::Stop
            ) {
                self.interrupt_reply();
            }
        }
        #[cfg(feature = "voice-demo")]
        {
            if matches!(cmd, Command::Voice(_)) {
                return;
            }
            self.cancel_voice();
            self.voice_message = None;
        }
        if matches!(
            cmd,
            Command::FindOutput
                | Command::SelectOutput
                | Command::ShowReplace
                | Command::ReplaceOne
                | Command::ReplaceAll
                | Command::ShowFind
                | Command::FindNext
                | Command::FindPrevious
                | Command::CloseFind
        ) {
            return;
        }
        if self.find.is_some() {
            self.close_find();
        }
        self.capture();
        self.notice.settle();
        if !matches!(
            cmd,
            Command::Ask
                | Command::SearchSaved
                | Command::SavedPage(..)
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
    }

    fn act(&mut self, cmd: Command, window: &mut Window, cx: &mut Context<Self>) {
        // Check before prepare can cancel a hold, clear the input or silence a reply.
        #[cfg(feature = "voice-local")]
        if matches!(cmd, Command::Ask)
            && self.input.is_none()
            && !work::scripted()
            && !self.agent_draft_ready()
        {
            self.tell("Agent sends need an enabled, idle draft.");
            return;
        }
        if let Command::CreateFile(owner, path) = &cmd
            && (self.index != *owner
                || !self
                    .picker
                    .as_ref()
                    .is_some_and(|p| p.creating == Some(*owner))
                || self.field.text() != *path)
        {
            return;
        }
        if matches!(&cmd, Command::OpenHit(_))
            && !self
                .picker
                .as_ref()
                .is_some_and(|p| p.current_search(&self.field.text()))
        {
            return;
        }
        let position = match &cmd {
            Command::FileAt(_, line, column) => Some((*line, *column)),
            Command::File(_) => self.picker.as_ref().and_then(|p| p.position),
            _ => None,
        };
        let search = (matches!(
            cmd,
            Command::Chat(..)
                | Command::Restore(..)
                | Command::SearchSaved
                | Command::SavedPage(..)
        ) && self.input == Some(Field::Search))
        .then(|| self.field.text().trim().to_owned())
        .filter(|s| !s.is_empty());
        if self.picker.is_some()
            && !cmd.changes_text_size()
            && !matches!(
                cmd,
                Command::Commands
                    | Command::ChangedLines
                    | Command::NewFile
                    | Command::CreateFile(..)
                    | Command::Settings
                    | Command::QuickOpen
                    | Command::ProjectSearch
                    | Command::ActivityList
                    | Command::ActivityFilter(_)
            )
        {
            self.dismiss_picker(window, cx);
            if matches!(cmd, Command::CancelField | Command::Close) {
                return;
            }
        }
        self.prepare(&cmd);
        let mut reload = false;
        match cmd {
            #[cfg(feature = "voice-demo")]
            Command::Voice(input) => self.demo(input, window, cx),
            #[cfg(feature = "voice-local")]
            Command::StartConversation => self.start_conversation(window, cx),
            #[cfg(feature = "voice-local")]
            Command::SpeakNow => {
                if self.voice.hands_free.is_some() && self.replies.busy() {
                    self.interrupt_reply();
                    self.focus_editor(window, cx);
                }
            }
            #[cfg(feature = "voice-local")]
            Command::ToggleReplies => {
                self.replies.muted = !self.replies.muted;
                self.replies.quiet();
                self.focus_editor(window, cx);
            }
            Command::FindOutput
            | Command::SelectOutput
            | Command::ShowReplace
            | Command::ReplaceOne
            | Command::ReplaceAll
            | Command::ShowFind
            | Command::FindNext
            | Command::FindPrevious
            | Command::CloseFind => self.find_action(cmd, window, cx),
            Command::Latest => {
                self.act(Command::Draft, window, cx);
                if let Some(cursor) = &self.project().chat().saved_cursor
                    && cursor.page < cursor.pages
                {
                    self.read_saved_page(cursor.pages, None, window, cx);
                } else {
                    self.transcript.latest();
                }
            }
            Command::CreateFile(_, name) => match self.project_mut().create_file(&name) {
                Ok(()) => {
                    self.dismiss_picker(window, cx);
                    self.document.forget(&self.file_key());
                    self.tell(format!("Created {name}"));
                    reload = true;
                }
                Err(error) => self.fail(format!("Could not create the file. {error}")),
            },
            Command::QuickOpen | Command::ProjectSearch | Command::NewFile if self.index == 0 => {
                self.pick(false, window, cx)
            }
            Command::OpenHit(hit) => self.open_hit(hit, &self.field.text(), window, cx),
            Command::QuickOpen
            | Command::ProjectSearch
            | Command::Commands
            | Command::Settings
            | Command::NewFile
            | Command::ChangedLines
            | Command::ActivityList
            | Command::ActivityFilter(_) => self.open_picker(cmd, window, cx),
            Command::Pick => self.pick(false, window, cx),
            Command::Terminal => self.toggle_terminal(window, cx),
            Command::TallerTerminal | Command::ShorterTerminal if self.work().panel => {
                let height = window.viewport_size().height;
                let current = self
                    .terminal_height
                    .unwrap_or_else(|| ui::terminal_height(height, false));
                self.work_mut().expanded = false;
                let step = if matches!(cmd, Command::TallerTerminal) {
                    px(54.)
                } else {
                    px(-54.)
                };
                self.terminal_height = Some(ui::clamp_height(height, current + step));
            }
            Command::ResetTerminal => self.terminal_height = None,
            Command::TallerTerminal | Command::ShorterTerminal => self.tell(keys::hint(
                "Open the terminal with ⌘J.",
                "Open the terminal with Ctrl+J.",
            )),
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
            #[cfg(all(feature = "voice-demo", not(feature = "voice-local")))]
            Command::Ask if !work::scripted() => self.tell("Sending is off in the voice demo."),
            Command::Ask if self.index == 0 => self.pick(false, window, cx),
            Command::AddSelection => self.add_selection(window, cx),
            Command::AddPatch(target) => {
                if !self.confirming && !self.work().expanded && self.index != 0 {
                    let block = self.project().patch_context(self.index, &target);
                    self.append_to_draft(block, "Patch added", window, cx);
                }
            }
            Command::Ask => self.confirm_agent(window, cx),
            Command::ReviewAction(id, request, open) => {
                self.project_mut()
                    .chat_mut()
                    .agent
                    .show_review(id, request, open);
            }
            Command::DecideAction(id, request, allow) => {
                self.review_action(id, request, allow, window, cx);
            }
            Command::Stop => {
                if let Some(id) = self.project().chat().agent.target() {
                    self.confirm_stop(id, window, cx);
                }
            }
            #[cfg(any(not(feature = "voice-demo"), feature = "voice-local"))]
            Command::Model => self.choose_model(window, cx),
            Command::ReusePrompt(i) => {
                if let Some(a) = self.project().chat().agent.history.get(i)
                    && self.project().chat().note.is_empty()
                {
                    self.focus_editor(window, cx);
                    if self.editor.insert(self.editor.draft_stamp(), &a.prompt) {
                        self.capture_prompt();
                    } else {
                        self.tell("Focus the empty prompt and try again.");
                    }
                }
            }
            Command::Manage => self.manage = !self.manage,
            Command::Search => self.show_field(Field::Search, window, cx),
            Command::Rename => self.show_field(Field::Rename, window, cx),
            Command::ApplyTitle => self.apply_title(window, cx),
            Command::CancelField => self.cancel_field(window, cx),
            Command::Pin => {
                self.project_mut().chat_mut().pinned = !self.project().chat().pinned;
                self.remember_current(self.project().selected);
            }
            Command::Archive => {
                let archived = self.project().selected;
                self.project_mut().archive_chat();
                if self.project().work.chats[archived].archived {
                    self.remember_current(archived);
                }
                self.switch_to_chat(window, cx);
            }
            Command::Archived => self.archived = !self.archived,
            Command::Chat(i, n) => {
                let switched = self.index != i;
                self.index = i;
                let restoring = self.project().work.chats[n].archived;
                self.project_mut().choose_chat(n);
                if restoring {
                    self.remember_current(n);
                }
                if switched {
                    self.display(window, cx);
                }
                self.switch_to_chat(window, cx);
                if let Some(query) = search {
                    let lower = query.to_lowercase();
                    let chat = self.project().chat();
                    if self.project().saved_hit(chat, &lower)
                        && chat.prompt_preview(&lower).is_none()
                    {
                        self.read_saved_page(0, Some(query), window, cx);
                    } else {
                        self.find_saved_prompt(&query, window, cx);
                    }
                }
            }
            Command::NewChat if self.index == 0 => self.pick(false, window, cx),
            Command::NewChat => {
                self.project_mut().new_chat();
                self.switch_to_chat(window, cx);
            }
            Command::LoadSaved => self.load_saved(None, None, None, window, cx),
            Command::SavedPage(owner, direction) => {
                if owner == self.index {
                    self.load_saved(None, search, Some(direction), window, cx);
                }
            }
            Command::SearchSaved => {
                if let Some(query) = search {
                    self.load_saved(None, Some(query), None, window, cx);
                }
            }
            Command::Restore(index, id) => {
                if index == self.index {
                    self.load_saved(Some(id), search, None, window, cx);
                }
            }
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
                if self.project().dock == Some(Dock::Files) {
                    window.focus(&self.file_browser.focus, cx);
                } else {
                    self.focus_editor(window, cx);
                }
            }
            Command::OpenChange(owner, at) => {
                if self.index == owner {
                    match self.project_mut().open_change(&at) {
                        Ok(line) => {
                            self.display(window, cx);
                            if !self.document.jump_to(line, 1) {
                                self.tell("The line is outside the editor.");
                            }
                        }
                        Err(e) => self.fail(e.to_string()),
                    }
                }
            }
            Command::CompareScope(scope) => {
                if self.index != 0 && !self.project().comparing {
                    let p = self.project_mut();
                    p.work.expanded = false;
                    p.dock = Some(Dock::Changes);
                    p.change_scope = scope;
                    self.compare(window, cx);
                } else if self.project().comparing {
                    self.tell("Finish the current comparison first.");
                }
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
            Command::PreviousFile | Command::NextFile | Command::ReopenFile => {
                let p = self.project();
                let file = match cmd {
                    Command::ReopenFile => p.closed.last().map(String::as_str),
                    _ => p.adjacent(matches!(cmd, Command::NextFile)),
                };
                if let Some(name) = file {
                    self.act(Command::File(name.to_owned()), window, cx);
                } else {
                    self.tell(if matches!(cmd, Command::ReopenFile) {
                        "No recently closed files."
                    } else {
                        keys::hint("Open a file with ⌘P.", "Open a file with Ctrl+P.")
                    });
                }
            }
            Command::CloseFile if self.project().editing() => {
                let key = self.file_key();
                match self.project_mut().close_file() {
                    Ok(()) => {
                        self.document.forget(&key);
                        reload = true;
                    }
                    Err(e) => self.fail(e.to_string()),
                }
            }
            Command::CloseFile => self.tell("No file in the editor."),
            Command::File(name) | Command::FileAt(name, _, _) => {
                match self.project_mut().select(&name) {
                    Ok(()) => {
                        self.work_mut().expanded = false;
                        self.project_mut().dock = Some(Dock::Editor);
                        self.project_mut().review = false;
                        if let Some((line, column)) = position {
                            self.display(window, cx);
                            if !self.document.jump_to(line, column) {
                                self.tell(format!("No position at line {line}, column {column}."));
                            }
                        } else {
                            reload = true
                        }
                    }
                    Err(e) => self.fail(e.to_string()),
                }
            }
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
            Command::FocusFile if self.project().editing() && !self.work().expanded => {
                self.focus_region(keys::Region::Dock, window, cx);
            }
            Command::FocusFile => {
                self.work_mut().expanded = false;
                if self.project().active.is_some() {
                    self.project_mut().dock = Some(Dock::Editor);
                    reload = true;
                } else {
                    self.project_mut().dock = Some(Dock::Files);
                    window.focus(&self.file_browser.focus, cx);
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
                    self.project_mut().check_disk();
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
            Command::ChatOrganization => self.manage_organization(window, cx),
            Command::DraftRecovery | Command::RemoveProject => {
                self.manage_drafts(matches!(cmd, Command::RemoveProject), window, cx)
            }
            Command::CopyTo | Command::Save | Command::SaveDraft => self.copy_to(cmd, window, cx),
            Command::Recover | Command::RecoverDraft => {
                self.recover_copy(matches!(cmd, Command::Recover), window, cx)
            }
            Command::NextReview => self.next_activity(picker::Filter::Review, window, cx),
            Command::NextUnread => self.next_activity(picker::Filter::Unread, window, cx),
            Command::LargerText | Command::SmallerText | Command::DefaultText => {
                let size = if matches!(cmd, Command::DefaultText) {
                    theme::TextSize::default()
                } else {
                    self.text_size.step(matches!(cmd, Command::LargerText))
                };
                self.set_text_size(size);
                self.refresh_text_settings();
                self.capture_layout();
                #[cfg(axio_appkit)]
                transcript::announce(&format!("Text size {} percent", size.percent()));
                window.refresh();
            }
            Command::ResetLayout => {
                self.apply_panes(drafts::Panes::default());
                self.work_mut().expanded = false;
                self.tell("Restored the default layout and text size.");
            }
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

fn main() -> std::process::ExitCode {
    use std::{cell::Cell, process::ExitCode, rc::Rc};
    let result = Rc::new(Cell::new(ExitCode::FAILURE));
    let startup = result.clone();
    let trial = cfg!(feature = "window-trial")
        && std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--window-trial"));
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            cx.bind_keys(keys::bindings());
            cx.set_menus([
                Menu::new("Axio").items([
                    MenuItem::action("Settings…", Settings),
                    MenuItem::separator(),
                    MenuItem::action("Quit Axio", Quit),
                ]),
                Menu::new("File").items([
                    MenuItem::action("Open Project…", Open),
                    MenuItem::action("New File…", NewFile),
                    MenuItem::action("Quick Open…", QuickOpen),
                    MenuItem::action("Find in Project…", ProjectSearch),
                    MenuItem::action("New Chat", StartChat),
                    MenuItem::action("Find Chat", FindChat),
                    MenuItem::action("Focus Chat", FocusChat),
                    MenuItem::action("Jump to Latest Reply", JumpLatest),
                    MenuItem::action("Focus File", FocusFile),
                    MenuItem::separator(),
                    MenuItem::action("Save", Save),
                    MenuItem::action("Save Copy…", CopyTo),
                    MenuItem::action("Save Draft Copy…", SaveDraft),
                    MenuItem::action("Recover Draft…", RecoverDraft),
                    MenuItem::action("Recover File Edits…", Recover),
                    MenuItem::action("Draft Recovery…", DraftRecovery),
                    MenuItem::action("Remove Project…", RemoveProject),
                    MenuItem::action("Reload from Disk…", Reload),
                    MenuItem::separator(),
                    MenuItem::action("Next File", NextFile),
                    MenuItem::action("Previous File", PreviousFile),
                    MenuItem::action("Close File", CloseFile),
                    MenuItem::action("Reopen Closed File", ReopenFile),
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
                    MenuItem::separator(),
                    MenuItem::action("Find…", ShowFind),
                    MenuItem::action("Find and Replace…", ShowReplace),
                    MenuItem::action("Find Next", FindNext),
                    MenuItem::action("Find Previous", FindPrevious),
                ]),
                Menu::new("Agent").items([
                    MenuItem::action("Activity…", ActivityList),
                    MenuItem::action("Next Pending Review", NextReview),
                    MenuItem::action("Next Unread Reply", NextUnread),
                    #[cfg(not(feature = "voice-demo"))]
                    MenuItem::action("Send Prompt…", AskAgent),
                    #[cfg(all(feature = "voice-demo", not(feature = "voice-local")))]
                    MenuItem::action("Ask About Local Agents", DemoStatus),
                    #[cfg(feature = "voice-local")]
                    MenuItem::action("Ask on This Device", DemoStatus),
                    MenuItem::action("Stop Turn…", StopAgent),
                ]),
                Menu::new("View").items([
                    MenuItem::action("Commands…", Commands),
                    MenuItem::separator(),
                    MenuItem::action("Toggle Files", ShowFiles),
                    MenuItem::action("Toggle Changes", ShowChanges),
                    MenuItem::action("Toggle Terminal", ShowTerminal),
                    MenuItem::action("Increase Terminal Height", TallerTerminal),
                    MenuItem::action("Decrease Terminal Height", ShorterTerminal),
                    MenuItem::action("Reset Terminal Height", ResetTerminal),
                    MenuItem::action("Toggle Sidebar", Sidebar),
                    MenuItem::action("Larger Text", LargerText),
                    MenuItem::action("Smaller Text", SmallerText),
                    MenuItem::action("Actual Size", DefaultText),
                    MenuItem::action("Narrow Sidebar", Narrower),
                    MenuItem::action("Widen Sidebar", Wider),
                    MenuItem::action("Review Edits", Review),
                    MenuItem::separator(),
                    MenuItem::action("Next Region", NextRegion),
                    MenuItem::action("Previous Region", PreviousRegion),
                ]),
            ]);
            let bounds = Bounds::centered(None, size(px(1180.), px(774.)), cx);
            let window = cx.open_window(
                WindowOptions {
                    show: !trial,
                    focus: !trial,
                    #[cfg(target_os = "macos")]
                    titlebar: Some(gpui::TitlebarOptions {
                        title: Some("Axio".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(18.), px(18.))),
                    }),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(730.), px(470.))),
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| Axio::new(window, cx)),
            );
            cx.spawn(async move |cx| match window.await {
                Ok(_window) => {
                    #[cfg(feature = "window-trial")]
                    if trial {
                        if std::env::args_os().nth(3).as_deref()
                            == Some(std::ffi::OsStr::new("--test-history"))
                        {
                            window_trial::history::run(_window, cx).await;
                            cx.update(|cx| cx.quit());
                            startup.set(ExitCode::SUCCESS);
                            return;
                        }
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            window_trial::run(_window, cx);
                        }));
                        cx.update(|cx| cx.quit());
                        if result.is_err() {
                            return;
                        }
                    }
                    startup.set(ExitCode::SUCCESS);
                }
                Err(error) => {
                    eprintln!("Could not open the Axio window. {error:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            if !trial {
                cx.activate(true);
            }
        });
    result.get()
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

#[cfg(test)]
mod platform_test;

#[cfg(all(feature = "voice-local", not(axio_apple_voice)))]
mod local;
