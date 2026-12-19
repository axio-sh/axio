use super::*;
use crate::{project::Chat, terminal::Terminal};
use std::time::Duration;

#[cfg(unix)]
pub fn shutdown(
    child: &mut std::process::Child,
    signal: i32,
    grace: Duration,
    mut drain: impl FnMut(),
) {
    if !matches!(child.try_wait(), Ok(None)) {
        return;
    }
    // A child that has not been reaped still owns this PID.
    unsafe {
        libc::kill(child.id() as i32, signal);
    }
    let deadline = std::time::Instant::now() + grace;
    while std::time::Instant::now() < deadline {
        drain();
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    let _ = child.kill();
    let _ = child.wait();
}

// Runs `start` while this process ignores SIGINT, as it does when a script
// starts the app as a background job. Tests that change it take turns.
#[cfg(all(unix, test))]
pub fn ignoring_interrupts<T>(start: impl FnOnce() -> T) -> T {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let previous = unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) };
    let result = start();
    unsafe { libc::signal(libc::SIGINT, previous) };
    result
}

pub struct Work {
    pub chats: Vec<Chat>,
    pub shell: Option<Terminal>,
    pub panel: bool,
    pub expanded: bool,
}
impl Default for Work {
    fn default() -> Self {
        Self {
            chats: vec![Chat::default()],
            shell: None,
            panel: false,
            expanded: false,
        }
    }
}
impl Project {
    // A review may modify this working tree. Keep it exclusive until its
    // child has exited, including the interval after Stop closes the pipe.
    pub fn allows_turn(&self, mode: agent::Mode) -> bool {
        let selected = &self.chat().agent;
        if self.root.as_os_str().is_empty() || selected.running() || self.chat().archived {
            return false;
        }
        let mut running = self
            .work
            .chats
            .iter()
            .map(|c| &c.agent)
            .filter(|a| a.running());
        let Some(other) = running.next() else {
            return true;
        };
        mode == agent::Mode::ReadOnly
            && running.next().is_none()
            && !other.reviewing()
            && other.target().is_some()
            && (selected.session.is_none() || selected.session != other.session)
    }

    #[cfg(any(feature = "voice-demo", test))]
    pub fn visible_turn(&self) -> Option<u64> {
        if self.chat().agent.running() {
            return self.chat().agent.target();
        }
        let mut active = self.work.chats.iter().filter(|c| c.agent.running());
        let target = active.next()?.agent.target();
        if active.next().is_some() {
            None
        } else {
            target
        }
    }
}

impl Work {
    pub fn active_count(&self) -> usize {
        self.chats.iter().filter(|c| c.agent.running()).count()
    }
    pub fn running(&self) -> bool {
        self.chats.iter().any(|c| c.agent.running())
    }
    pub fn busy(&self) -> bool {
        self.running() || self.shell.as_ref().is_some_and(Terminal::running)
    }
}

/// Something that happened in a project after its Changes snapshot.
pub enum Activity<'a> {
    Saved,
    Typed(&'a [u8]),
    TurnEnded,
}

/// Whether the activity could have changed files, so the snapshot is out of date.
pub fn outdates(activity: Activity) -> bool {
    match activity {
        Activity::Saved | Activity::TurnEnded => true,
        // Return submits a line to the shell or the program reading it.
        Activity::Typed(keys) => keys.iter().any(|&b| b == b'\r' || b == b'\n'),
    }
}

/// Typed at the shell prompt for the user to read and run. It ends without
/// Return, so nothing runs until they press it.
pub const DOCTOR: &[u8] = b"axio doctor";

/// Gives a child the default SIGINT. An ignored signal stays ignored across
/// exec, and a script's background job starts the app that way. The engine
/// then cannot install its interrupt handler and refuses to run.
#[cfg(unix)]
pub fn default_interrupt(cmd: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: signal is async-signal-safe, as code between fork and exec must be.
    unsafe {
        cmd.pre_exec(|| {
            if libc::signal(libc::SIGINT, libc::SIG_DFL) == libc::SIG_ERR {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[cfg(windows)]
pub fn default_interrupt(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
}
pub fn scripted() -> bool {
    std::env::var_os("AXIO_DEV_SCRIPT").is_some_and(|p| !p.is_empty())
}

pub fn executable() -> std::io::Result<PathBuf> {
    let path = std::env::current_exe()?;
    #[cfg(not(target_os = "macos"))]
    {
        Ok(path.with_file_name(if cfg!(windows) { "axio.exe" } else { "axio" }))
    }
    #[cfg(target_os = "macos")]
    {
        let contents = path
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| std::io::Error::other("Missing application bundle"))?;
        Ok(contents.join("Helpers/axio"))
    }
}

impl Axio {
    pub fn work(&self) -> &Work {
        &self.project().work
    }
    pub fn work_mut(&mut self) -> &mut Work {
        &mut self.project_mut().work
    }
    pub fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.editor.view.focus_handle(cx), cx);
        self.editor.focus_text();
    }
    fn watch_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.watching {
            return;
        }
        self.watching = true;
        cx.spawn_in(window, async move |this, cx| {
            let mut delay = 16;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let Ok(next) = this.update_in(cx, |app, window, cx| {
                    let visible = window.is_window_active()
                        && app.picker.is_none()
                        && !app.work().expanded
                        && (app.project().dock.is_none() || !app.compact(window));
                    let mut busy = false;
                    let mut redraw = false;
                    let mut unsaved = false;
                    for (i, p) in app.projects.iter_mut().enumerate() {
                        let mut ended = false;
                        let mut assigned = Vec::new();
                        let work = &mut p.work;
                        for (n, chat) in work.chats.iter_mut().enumerate() {
                            let running = chat.agent.running();
                            #[cfg(axio_appkit)]
                            let waiting = chat.agent.pending_review().is_some();
                            if chat.agent.pump() {
                                if chat.remember_pending && chat.agent.session.is_some() {
                                    assigned.push(n);
                                }
                                redraw = true;
                                #[cfg(axio_appkit)]
                                if !waiting && chat.agent.pending_review().is_some() {
                                    transcript::announce("An agent action needs review.");
                                }
                            }
                            if running
                                && !chat.agent.running()
                                && let Some(_answer) = chat.agent.history.last()
                            {
                                ended = true;
                                chat.unread = !visible || i != app.index || n != p.selected;
                                p.stale |= outdates(Activity::TurnEnded);
                                #[cfg(axio_appkit)]
                                transcript::announce(
                                    format!(
                                        "{}: reply {}. {}",
                                        chat.label(),
                                        _answer.status.to_lowercase(),
                                        _answer.cause
                                    )
                                    .trim_end_matches(['.', ' ']),
                                );
                            }
                        }
                        if let Some(shell) = &mut work.shell
                            && shell.pump()
                            && i == app.index
                            && work.panel
                        {
                            redraw = true;
                        }
                        busy |= work.busy();
                        for n in assigned {
                            unsaved |= !matches!(p.remember_chat(n, drafts::now()), Ok(false));
                        }
                        if ended {
                            p.check_disk();
                        }
                    }
                    if unsaved {
                        app.fail("Some chat settings could not be saved. Check project settings.");
                    }
                    if redraw {
                        if let Some(picker) = &mut app.picker
                            && let Some(filter) = picker.activity
                            && filter != picker::Filter::All
                        {
                            picker.filter_activity(filter, &app.projects);
                        }
                        cx.notify();
                    }
                    app.watching = busy;
                    if !busy {
                        0
                    } else if redraw {
                        16
                    } else {
                        delay.saturating_mul(2).min(80)
                    }
                }) else {
                    break;
                };
                if next == 0 {
                    break;
                }
                delay = next;
            }
        })
        .detach();
    }
    pub fn show_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.index == 0 {
            self.pick(true, window, cx);
            return;
        }
        if self.work().shell.is_none() {
            let root = &self.project().root;
            let home = std::env::home_dir().unwrap_or_else(|| root.clone());
            match Terminal::launch(root, &home, 12, 80) {
                Ok(shell) => self.work_mut().shell = Some(shell),
                Err(e) => {
                    self.fail(format!("Could not start the shell. {e}"));
                    cx.notify();
                    return;
                }
            }
        }
        self.work_mut().panel = true;
        window.focus(&self.terminal_focus, cx);
        self.watch_work(window, cx);
        cx.notify();
    }
    pub fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.work().panel {
            self.work_mut().panel = false;
            self.work_mut().expanded = false;
            self.focus_editor(window, cx);
        } else {
            self.show_terminal(window, cx)
        }
    }
    pub fn send_keys(&mut self, input: &[u8], window: &mut Window, cx: &mut Context<Self>) {
        self.project_mut().stale |= outdates(Activity::Typed(input));
        if let Some(shell) = self.work_mut().shell.as_mut() {
            if let Err(e) = shell.send(input) {
                self.fail(e.to_string())
            } else {
                shell.pump();
                self.notice.settle();
            }
            window.focus(&self.terminal_focus, cx);
            cx.notify();
        }
    }
    // Opens the terminal with the setup check typed at an idle prompt.
    pub fn check_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.work().shell.as_ref().is_some_and(|t| !t.running()) {
            self.work_mut().shell = None;
        }
        self.show_terminal(window, cx);
        match &self.work().shell {
            Some(shell) if shell.idle() => self.send_keys(DOCTOR, window, cx),
            #[cfg(windows)]
            Some(_) => self.tell("At the shell prompt, type axio doctor to check your setup."),
            #[cfg(unix)]
            Some(_) => self.fail("The terminal is busy. Type axio doctor there once it is free."),
            None => {}
        }
    }
    #[cfg(feature = "voice-local")]
    pub fn agent_draft_ready(&self) -> bool {
        self.index != 0
            && self.project().allows_turn(agent::Mode::ReadOnly)
            && !self.confirming
            && self.voice.active.is_none()
            && !self.recording
            && self.voice.hands_free.is_none()
            && !self.replies.busy()
            && !self.project().chat().note.trim().is_empty()
            && std::env::var_os("AXIO_VOICE_AGENT").as_deref() == Some(std::ffi::OsStr::new("1"))
    }

    #[cfg(any(not(feature = "voice-demo"), feature = "voice-local"))]
    pub fn choose_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project().chat().agent.running() || scripted() {
            return;
        }
        let index = self.index;
        let selected = self.project().selected;
        let answer = window.prompt(
            PromptLevel::Info,
            "Choose a model for this chat",
            Some("Default uses your Axio configuration. ChatGPT uses your signed-in plan with gpt-6-luna. The selection applies to this chat and new chats started from it."),
            &[PromptButton::cancel("Cancel"), PromptButton::new("Default model"), PromptButton::new("ChatGPT")],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await;
            let _ = this.update_in(cx, move |app, window, cx| {
                if index == app.index
                    && selected == app.project().selected
                    && !app.project().chat().agent.running()
                    && let Ok(n @ (1 | 2)) = choice
                {
                    app.project_mut().chat_mut().agent.chatgpt = n == 2;
                    app.focus_editor(window, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub fn next_activity(
        &mut self,
        filter: picker::Filter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = (self.index, self.project().selected);
        let target =
            self.projects
                .iter()
                .enumerate()
                .skip(1)
                .flat_map(|(i, p)| {
                    p.work.chats.iter().enumerate().filter_map(move |(n, c)| {
                        (!c.archived && filter.includes(c)).then_some((i, n))
                    })
                })
                .min_by_key(|&pos| (pos <= here, pos));
        let Some((i, n)) = target else {
            self.tell(if filter == picker::Filter::Unread {
                "No unread replies."
            } else {
                "No agent is waiting for review."
            });
            return;
        };
        let agent = &mut self.projects[i].work.chats[n].agent;
        if filter == picker::Filter::Review
            && let Some((run, r)) = agent.pending_review()
        {
            agent.show_review(run, r.request, true);
        }
        self.act(Command::Chat(i, n), window, cx);
    }

    pub fn confirm_stop(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirming
            || window.has_active_prompt()
            || self.project().chat().agent.target() != Some(id)
        {
            return;
        }
        let project = self.index;
        let chat = self.project().selected;
        let detail = format!(
            "Project {} · Chat {}. The partial reply will remain here.",
            self.project().root.display(),
            chat + 1
        );
        let decision = window.prompt(
            PromptLevel::Warning,
            "Stop this turn?",
            Some(&detail),
            &[
                PromptButton::cancel("Cancel"),
                PromptButton::new("Stop turn"),
            ],
            cx,
        );
        self.confirming = true;
        cx.spawn_in(window, async move |this, cx| {
            let accepted = matches!(decision.await, Ok(1));
            let _ = this.update_in(cx, move |app, _, cx| {
                app.confirming = false;
                if accepted
                    && (app.index, app.project().selected) == (project, chat)
                    && !app.project_mut().chat_mut().agent.stop_target(id)
                {
                    app.tell("That turn has already ended.");
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn review_action(
        &mut self,
        id: u64,
        request: u64,
        allow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.confirming || window.has_active_prompt() {
            return;
        }
        if !allow {
            self.project_mut()
                .chat_mut()
                .agent
                .decide(id, request, false);
            return;
        }
        let p = self.project();
        let Some(review) = ready_action(p, id, request) else {
            self.fail("Review the current request and save any edits to its file first.");
            return;
        };
        let (title, detail, accept) = if review.shell() {
            (
                "Run this command once?",
                format!(
                    "{}\n\n{}\n\nRuns with your account permissions, including access beyond this folder. Output can go to the provider.",
                    p.root.display(),
                    review.preview
                ),
                "Run once",
            )
        } else {
            (
                "Apply the reviewed change?",
                format!(
                    "Project\n{}\n\nFile\n{}\n\nThis writes the reviewed version to disk.",
                    p.root.display(),
                    review.path
                ),
                "Apply once",
            )
        };
        let decision = window.prompt(
            PromptLevel::Warning,
            title,
            Some(&detail),
            &[PromptButton::cancel("Cancel"), PromptButton::new(accept)],
            cx,
        );
        self.confirming = true;
        cx.spawn_in(window, async move |this, cx| {
            let accepted = matches!(decision.await, Ok(1));
            let _ = this.update_in(cx, move |app, _, cx| {
                app.confirming = false;
                if accepted {
                    app.capture();
                    if ready_action(app.project(), id, request).is_none()
                        || !app.project_mut().chat_mut().agent.decide(id, request, true)
                    {
                        app.fail("The request or editor changed. No approval was sent.");
                    } else {
                        app.transcript.follow();
                        app.project_mut().stale = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn add_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p = self.project();
        if self.index == 0 || !p.editing() || p.review || self.confirming || self.work().expanded {
            self.tell("Open a project file to add a selection.");
            return;
        }
        let Some(range) = self.document.selection() else {
            self.tell("Select the text to include in your draft first.");
            return;
        };
        let path = p.active.as_deref().unwrap();
        let block = excerpt(path, &p.buffers[path].text, range, p.chat().note.len());
        self.append_to_draft(block, "Selection added", window, cx);
    }

    pub fn append_to_draft(
        &mut self,
        block: Result<String, &'static str>,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match block {
            Err(message) => self.fail(message),
            Ok(text) if self.editor.append_context(&text) => {
                self.capture_prompt();
                if self.compact(window) {
                    self.project_mut().dock = None;
                }
                self.focus_editor(window, cx);
                self.tell(format!("{message} to the draft. Check it before sending."));
            }
            Ok(_) => self.fail("Finish editing the draft before adding a selection."),
        }
    }

    pub fn confirm_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.index == 0 || self.confirming || self.work().expanded || window.has_active_prompt()
        {
            return;
        }
        if !self.project().allows_turn(agent::Mode::ReadOnly) {
            self.tell("Draft kept. Wait for the active turn or open Activity.");
            return;
        }
        let prompt = self.project().chat().note.clone();
        if prompt.trim().is_empty() || prompt.len() > 65536 || prompt.contains('\0') {
            self.fail("Enter a prompt of up to 64 KiB.");
            return;
        }
        let model = self.project().chat().agent.model();
        let index = self.index;
        let selected = self.project().selected;
        let session = self.project().chat().agent.session.clone();
        let can_review = self.project().allows_turn(agent::Mode::Review);
        let mut detail = if scripted() {
            "The local scripted provider will run through the bundled engine.".to_owned()
        } else {
            consent_detail(&self.project().root)
        };
        let mut choices = vec![
            PromptButton::cancel("Cancel"),
            PromptButton::new("Read only"),
        ];
        if can_review {
            choices.push(PromptButton::new("Review actions"));
        } else {
            detail.push_str("\n\nAnother chat is running in this folder. Both turns must be read only. Each uses its own session.");
        }
        let title = format!("Send via {}?", model.unwrap_or("the configured Axio model"));
        let decision = window.prompt(
            PromptLevel::Info,
            if scripted() {
                "Run the offline fixture?"
            } else {
                &title
            },
            Some(&detail),
            &choices,
            cx,
        );
        self.confirming = true;
        cx.spawn_in(window, async move |this, cx| {
            let mode = match decision.await {
                Ok(1) => Some(agent::Mode::ReadOnly),
                Ok(2) if can_review => Some(agent::Mode::Review),
                _ => None,
            };
            let _ = this.update_in(cx, move |app, window, cx| {
                app.confirming = false;
                let Some(mode) = mode else { return };
                if app.index != index
                    || app.project().selected != selected
                    || app.project().chat().agent.session != session
                    || !app.project().allows_turn(mode)
                {
                    return;
                }
                app.capture();
                if app.project().chat().note != prompt
                    || app.project().chat().agent.model() != model
                {
                    return;
                }
                let result = executable().and_then(|path| {
                    let cmd = agent::command(&path, &app.project().root, model, mode);
                    app.project_mut().chat_mut().agent.start(cmd, &prompt)
                });
                match result {
                    Ok(()) => {
                        app.project_mut().chat_mut().unread = false;
                        app.project_mut().chat_mut().note.clear();
                        app.transcript.follow();
                        app.display_chat(window, cx);
                        app.watch_work(window, cx);
                    }
                    Err(e) => {
                        app.fail(format!("Could not start the bundled Axio engine. {e}"));
                        cx.notify()
                    }
                }
            });
        })
        .detach();
    }
}

fn excerpt(
    path: &str,
    source: &str,
    range: std::ops::Range<usize>,
    draft: usize,
) -> Result<String, &'static str> {
    let text = source
        .get(range.clone())
        .filter(|s| !s.is_empty())
        .ok_or("Select some text first.")?;
    let line = source[..range.start]
        .replace("\r\n", "\n")
        .matches(['\n', '\r'])
        .count()
        + 1;
    context_block(path, text, &format!(":{line}"), "", draft)
}

pub(super) fn context_block(
    path: &str,
    text: &str,
    suffix: &str,
    language: &str,
    draft: usize,
) -> Result<String, &'static str> {
    if text.len() > 65536 {
        return Err("Select a smaller excerpt to fit the 64 KiB prompt limit.");
    }
    let normalized = text.replace('\r', "\n");
    if drafts::sensitive(&format!("f:{}", path.replace('\\', "/")), text)
        || path.chars().any(char::is_control)
        || markdown::clean(path) != path
        || markdown::clean(&normalized) != normalized
    {
        return Err(
            "The selection may contain credentials or hidden characters. Review it before copying manually.",
        );
    }
    let ticks = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat((ticks + 1).max(3));
    let gap = if draft == 0 { "" } else { "\n\n" };
    let end = if text.ends_with('\n') { "" } else { "\n" };
    let chunk = format!("{gap}{path}{suffix}\n{fence}{language}\n{text}{end}{fence}\n");
    if draft + chunk.len() > 65536 {
        return Err("Select a smaller excerpt to fit the 64 KiB prompt limit.");
    }
    Ok(chunk)
}

// A run id is unique across all windows and projects, even after a chat is removed.
pub(super) fn ready_action(p: &Project, id: u64, request: u64) -> Option<&agent::Review> {
    let (run, r) = p.chat().agent.pending_review()?;
    if !r.open || run != id || r.request != request {
        return None;
    }
    if !r.shell()
        && p.buffers.iter().any(|(path, buf)| {
            (buf.dirty() || buf.conflict.is_some())
                && (Path::new(path) == Path::new(&r.path)
                    || p.root.join(path).canonicalize().is_ok_and(|file| {
                        p.root
                            .join(&r.path)
                            .canonicalize()
                            .is_ok_and(|other| file == other)
                    }))
        })
    {
        return None;
    }
    Some(r)
}

fn consent_detail(root: &std::path::Path) -> String {
    format!(
        "Project on this device\n{}\n\nThe provider may receive your prompt, conversation, project instructions and saved files, including hidden files such as .env. Usage may incur charges.\n\nAxio saves the session locally. Read only blocks edits and commands. Review actions asks before each file change or shell command. Tool results go back to the provider.",
        root.display()
    )
}

#[test]
fn the_setup_check_is_typed_but_never_submitted() {
    assert_eq!(DOCTOR, b"axio doctor");
    assert!(!DOCTOR.iter().any(|b| b.is_ascii_control()));
    assert!(!outdates(Activity::Typed(DOCTOR)));
}

#[test]
fn only_a_save_a_submitted_command_or_a_finished_turn_outdates_changes() {
    assert!(outdates(Activity::Saved));
    assert!(outdates(Activity::TurnEnded));
    for line in [&b"\r"[..], b"make\r", b"\n", b"\x1b[200~a\nb\x1b[201~"] {
        assert!(outdates(Activity::Typed(line)), "{line:?}");
    }
    for keys in [&b"l"[..], b"ls -la", &[3], &[4], b"\x1b[A", b"\t", b"\x7f"] {
        assert!(!outdates(Activity::Typed(keys)), "{keys:?}");
    }
}

#[test]
fn consent_distinguishes_checkouts_and_explains_hidden_file_access() {
    let one = consent_detail(std::path::Path::new("/work/one/example"));
    let two = consent_detail(std::path::Path::new("/work/two/example"));
    assert_ne!(one, two);
    assert!(one.contains("/work/one/example"));
    assert!(one.contains("hidden files"));
    assert!(one.contains("provider"));
}

#[cfg(feature = "voice-demo")]
#[test]
fn status_counts_only_this_window_and_reports_the_selected_turn() {
    let mut projects = [Project::default(), Project::default()];
    assert_eq!(
        workspace_status(&projects, 1),
        "Window · 0 running · This chat · idle"
    );
    let mut answer = agent::Answer::default();
    answer.status = "Stopped";
    projects[1].chat_mut().agent.history.push(answer);
    assert_eq!(
        workspace_status(&projects, 1),
        "Window · 0 running · This chat · Stopped"
    );
    projects[1].new_chat();
    assert_eq!(
        workspace_status(&projects, 1),
        "Window · 0 running · This chat · idle"
    );
}

#[cfg(feature = "voice-demo")]
pub fn workspace_status(projects: &[Project], selected: usize) -> String {
    let running: usize = projects.iter().map(|p| p.work.active_count()).sum();
    let agent = &projects[selected].chat().agent;
    let state = if agent.running() && agent.target().is_none() {
        "Stopping"
    } else {
        agent.history.last().map_or("idle", |a| a.status)
    };
    format!("Window · {running} running · This chat · {state}")
}

#[test]
fn excerpt_is_literal_bounded_and_only_contains_the_selected_text() {
    let src = "private\r\n🌊\n~~~\nmore";
    assert_eq!(
        excerpt("tide.rs", src, 9..13, 3).unwrap(),
        "\n\ntide.rs:2\n```\n🌊\n```\n"
    );
    assert_eq!(
        excerpt("a.md", "```", 0..3, 0).unwrap(),
        "a.md:1\n````\n```\n````\n"
    );
    assert!(excerpt("a.txt", src, 10..13, 0).is_err());
    assert!(excerpt("a.txt", src, 0..0, 0).is_err());
    assert!(excerpt("a.txt", src, 9..13, 65530).is_err());
    assert!(excerpt("secrets.json", src, 9..13, 0).is_err());
    assert!(excerpt("a.txt", "password=private", 0..16, 0).is_err());
}
