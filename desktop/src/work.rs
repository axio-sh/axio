use super::*;
use crate::{project::Chat, terminal::Terminal};
use std::time::Duration;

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

pub fn scripted() -> bool {
    std::env::var_os("AXIO_DEV_SCRIPT").is_some_and(|p| !p.is_empty())
}

pub fn executable() -> std::io::Result<PathBuf> {
    let path = std::env::current_exe()?;
    let contents = path
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| std::io::Error::other("Missing application bundle"))?;
    Ok(contents.join("Helpers/axio"))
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
                let Ok(next) = this.update_in(cx, |app, _, cx| {
                    let mut busy = false;
                    let mut redraw = false;
                    for (i, p) in app.projects.iter_mut().enumerate() {
                        let work = &mut p.work;
                        for chat in &mut work.chats {
                            let running = chat.agent.running();
                            if chat.agent.pump() {
                                redraw = true;
                            }
                            if running
                                && !chat.agent.running()
                                && let Some(answer) = chat.agent.history.last()
                            {
                                transcript::announce(&format!(
                                    "{}: reply {}",
                                    chat.label(),
                                    answer.status.to_lowercase()
                                ));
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
                    self.notice = format!("Could not start zsh. {e}");
                    cx.notify();
                    return;
                }
            }
        }
        self.work_mut().panel = true;
        self.project_mut().stale = true;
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
        self.project_mut().stale = true;
        if let Some(shell) = self.work_mut().shell.as_mut() {
            if let Err(e) = shell.send(input) {
                self.notice = e.to_string()
            } else {
                shell.pump();
                self.notice.clear();
            }
            window.focus(&self.terminal_focus, cx);
            cx.notify();
        }
    }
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
    pub fn confirm_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.index == 0 || self.work().running() || self.confirming || self.work().expanded {
            return;
        }
        let prompt = self.project().chat().note.clone();
        if prompt.trim().is_empty() || prompt.len() > 65536 || prompt.contains('\0') {
            self.notice = "Enter a prompt of up to 64 KiB.".into();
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
                        app.project_mut().chat_mut().note.clear();
                        app.transcript.follow();
                        app.display_chat(window, cx);
                        app.watch_work(window, cx);
                    }
                    Err(e) => {
                        app.notice = format!("Could not start the bundled Axio engine. {e}");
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
        "Project on this Mac\n{}\n\nThe provider may receive your prompt, conversation, project instructions and saved files, including hidden files such as .env. Usage may incur charges.\n\nAxio saves the session locally. The agent cannot edit files or run shell commands.",
        root.display()
    )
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
