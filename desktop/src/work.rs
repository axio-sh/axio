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
impl Work {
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
                    for (i, p) in app.projects.iter_mut().enumerate() {
                        let work = &mut p.work;
                        for (n, chat) in work.chats.iter_mut().enumerate() {
                            let running = chat.agent.running();
                            if chat.agent.pump() {
                                redraw = true;
                            }
                            if running
                                && !chat.agent.running()
                                && let Some(_answer) = chat.agent.history.last()
                            {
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
                    }
                    if redraw {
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
    #[cfg(not(feature = "voice-demo"))]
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

    pub fn confirm_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.index == 0 || self.work().running() || self.confirming || self.work().expanded {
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
        let detail = consent_detail(&self.project().root);
        let title = format!("Send via {}?", model.unwrap_or("the configured Axio model"));
        let decision = window.prompt(
            PromptLevel::Info,
            if scripted() {
                "Run the offline fixture?"
            } else {
                &title
            },
            Some(if scripted() {
                "The local scripted provider will run through the bundled engine."
            } else {
                &detail
            }),
            &[PromptButton::cancel("Cancel"), PromptButton::new("Send")],
            cx,
        );
        self.confirming = true;
        cx.spawn_in(window, async move |this, cx| {
            let send = matches!(decision.await, Ok(1));
            let _ = this.update_in(cx, move |app, window, cx| {
                app.confirming = false;
                if !send
                    || app.index != index
                    || app.project().selected != selected
                    || app.work().running()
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
                    let cmd = agent::command(&path, &app.project().root, model);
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

fn consent_detail(root: &std::path::Path) -> String {
    format!(
        "Project on this device\n{}\n\nThe provider may receive your prompt, conversation, project instructions and saved files, including hidden files such as .env. Usage may incur charges.\n\nAxio saves the session locally. The agent cannot edit files or run shell commands.",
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
    let running = projects
        .iter()
        .flat_map(|p| &p.work.chats)
        .filter(|c| c.agent.running())
        .count();
    let agent = &projects[selected].chat().agent;
    let state = if agent.running() && agent.target().is_none() {
        "Stopping"
    } else {
        agent.history.last().map_or("idle", |a| a.status)
    };
    format!("Window · {running} running · This chat · {state}")
}
