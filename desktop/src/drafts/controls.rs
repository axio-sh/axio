use super::*;
use crate::{Axio, Context, PromptButton, PromptLevel, Window};

const SAVED: &str = "Recovery on";
const SKIPPED: &str = "Some drafts skipped";
const FAILED: &str = "Recovery failed";

impl Project {
    pub fn check_recovery(&mut self) {
        let Ok(data) = data_dir() else { return };
        self.organization_unavailable = self.open_organization(&data, now()).is_err();
        if !Store::available(&data, &self.root) {
            return;
        }
        // Opening the folder is a chance to prune expired copies, never to
        // load their text into any editor or opt this window in.
        self.recoverable =
            Store::open(&data, &self.root, now()).is_err() || Store::available(&data, &self.root);
    }

    pub(super) fn enable_recovery(
        &mut self,
        data: &Path,
        restore: bool,
        layout: Option<Panes>,
    ) -> io::Result<usize> {
        if self.drafts.is_some() {
            return Err(reject());
        }
        let mut store = Store::open(data, &self.root, now())?;
        if !restore && (!store.entries.is_empty() || store.layout.is_some()) {
            self.recoverable = true;
            return Err(reject());
        }
        let count = store.restore(self)?;
        store.layout_enabled = layout.is_some();
        if layout.is_some() {
            self.panes = layout;
            if let Some((state, _)) = &store.layout {
                state.restore(self);
            }
        }
        self.recoverable = false;
        self.drafts = Some(Recovery {
            store: Arc::new(Mutex::new(store)),
            label: "Saving drafts…",
        });
        Ok(count)
    }
    pub(super) fn set_layout(&mut self, panes: Option<Panes>) -> io::Result<usize> {
        let active = self.drafts.as_ref().ok_or_else(reject)?;
        let mut store = active.store.lock().map_err(|_| reject())?;
        if store.closed {
            return Err(reject());
        }
        let previous = self.panes;
        self.panes = panes;
        match store.update(Batch::collect(self), now()) {
            Ok(n) => {
                store.layout_enabled = panes.is_some();
                Ok(n)
            }
            Err(e) => {
                self.panes = previous;
                Err(e)
            }
        }
    }
    pub fn flush_recovery(&self, closing: bool) -> io::Result<usize> {
        let Some(active) = &self.drafts else {
            return Ok(0);
        };
        let mut store = active.store.lock().map_err(|_| reject())?;
        let result = store.update(Batch::collect(self), now());
        if closing {
            store.closed = true;
        }
        result
    }
    pub(super) fn forget(&mut self, data: &Path) -> io::Result<()> {
        if let Some(active) = &self.drafts {
            active.store.lock().map_err(|_| reject())?.erase()?;
        } else if Store::available(data, &self.root) {
            Store::lock(data, &self.root)?.erase()?;
        }
        self.drafts = None;
        self.panes = None;
        self.recoverable = false;
        Ok(())
    }
    fn removable(&self) -> bool {
        !self.root.as_os_str().is_empty() && !self.work.busy() && !self.loading && !self.comparing
    }
    pub(super) fn remove(&mut self, data: &Path) -> io::Result<()> {
        if !self.removable() {
            return Err(reject());
        }
        if let Some(active) = &self.organization {
            active.preflight()?;
        }
        let mut inactive = self.inactive_organization(data)?;
        if let Some(store) = &inactive {
            store.preflight_erase()?;
        }
        self.forget(data)?;
        if let Some(active) = &mut self.organization {
            active.erase()?;
        } else if let Some(store) = &mut inactive {
            store.erase()?;
        }
        // Never recycle a project number. Delayed UI actions and background
        // work in other projects must keep pointing at the same rows.
        *self = Project::default();
        Ok(())
    }
}

impl Axio {
    pub fn manage_drafts(&mut self, remove: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirming || window.has_active_prompt() {
            return;
        }
        if self.index == 0 {
            self.fail("Open a project first.");
            return;
        }
        if remove && !self.project().removable() {
            self.fail("Finish the project’s tasks and close its terminal first.");
            return;
        }
        let i = self.index;
        let p = self.project();
        let root = p.root.clone();
        let on = p.drafts.is_some();
        let available = p.recoverable;
        let layout = p.panes.is_some();
        let mut choices = vec![PromptButton::cancel("Cancel")];
        let storage = if cfg!(windows) {
            "encrypted for this Windows user"
        } else {
            "as unencrypted text"
        };
        let recovery = format!(
            "Store unsent prompts and unsaved edits {storage} in Axio’s data folder. \
             Copies expire after seven days and are cleaned up on next open. \
             Large or sensitive drafts may be skipped. Some secrets can still be saved.\n\n\
             Include layout to reopen up to 16 tabs and restore paths, cursors and pane sizes. \
             Drafts only removes saved layout data. Recovery never sends or saves your edits."
        );
        let (title, detail, action) = if remove {
            (
                "Remove project from this window?",
                "Discard this project’s open drafts, chats and local recovery copies, including saved chat organization. Project files and saved sessions stay on disk.",
                "Remove project",
            )
        } else if on {
            (
                "Manage project recovery",
                if layout {
                    "Switching to drafts only removes saved paths, cursors and pane sizes. Turning off recovery deletes all copies. Your current edits stay open."
                } else {
                    recovery.as_str()
                },
                if layout {
                    "Switch to drafts only"
                } else {
                    "Include layout"
                },
            )
        } else {
            (
                "Keep recovery copies on this device?",
                recovery.as_str(),
                if available {
                    "Recover drafts only"
                } else {
                    "Drafts only"
                },
            )
        };
        choices.push(PromptButton::new(action));
        if on && !remove {
            choices.push(PromptButton::new("Turn off and delete"));
        } else if !remove {
            choices.push(PromptButton::new(if available {
                "Recover drafts + layout"
            } else {
                "Drafts + layout"
            }));
        }
        if available && !on && !remove {
            choices.push(PromptButton::new("Delete copies"));
        }
        let message = format!("{}\n\n{detail}", root.display());
        let count = choices.len();
        let decision = window.prompt(PromptLevel::Warning, title, Some(&message), &choices, cx);
        self.confirming = true;
        cx.spawn_in(window, async move |this, cx| {
            let choice = decision.await.unwrap_or(0);
            let _ = this.update_in(cx, move |app, window, cx| {
                app.confirming = false;
                if choice == 0 || choice >= count || app.index != i
                    || app.project().root != root
                    || app.project().panes.is_some() != layout
                    || app.project().drafts.is_some() != on
                    || app.project().recoverable != available
                {
                    return;
                }
                app.capture();
                let Ok(data) = data_dir() else {
                    app.fail("Axio needs an absolute data folder for recovery.");
                    return;
                };
                if remove {
                    app.remove_current(&data, window, cx);
                } else if on && choice == 1 {
                    let panes = (!layout).then(|| app.current_panes());
                    match app.project_mut().set_layout(panes) {
                        Ok(0) if layout => app.tell("Keeping drafts only. Saved layout removed."),
                        Ok(0) => app.tell("Saving drafts and workspace layout."),
                        Ok(_) => app.tell("Recovery changed. Some drafts were skipped."),
                        Err(_) => app.fail("Could not change recovery. Your previous setting is still in effect."),
                    }
                } else if on || choice == 3 {
                    if app.project_mut().forget(&data).is_err() {
                        app.fail("Could not delete recovery copies. Check the folder and any other open window.");
                    } else {
                        app.tell("Recovery off. Copies deleted. Current edits kept.");
                    }
                } else {
                    app.begin_recovery(&data, available, choice == 2, window, cx);
                }
                cx.notify();
            });
        }).detach();
    }

    fn remove_current(&mut self, data: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let i = self.index;
        let chats = self.work().chats.len();
        let files = self
            .project()
            .buffers
            .keys()
            .chain(&self.project().closed)
            .cloned()
            .collect::<Vec<_>>();
        if self.project_mut().remove(data).is_err() {
            self.fail("Project kept. Finish active tasks and check the recovery folder.");
            return;
        }
        self.index = self
            .projects
            .iter()
            .rposition(|p| !p.root.as_os_str().is_empty())
            .unwrap_or(0);
        self.archived = false;
        self.display(window, cx);
        for n in 0..chats {
            self.editor.forget(&format!("chat {i} {n}"));
        }
        for path in files {
            self.document.forget(&format!("file {i} {path}"));
        }
        self.tell("Project removed from this window.");
    }

    pub(crate) fn begin_recovery(
        &mut self,
        data: &Path,
        restore: bool,
        layout: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panes = layout.then(|| self.current_panes());
        match self.project_mut().enable_recovery(data, restore, panes) {
            Err(_) => self.fail("Recovery paused. Check for unsaved edits, another window or an unsafe recovery folder."),
            Ok(n) => {
                if layout && restore && let Some(panes) = self.project().panes {
                    self.apply_panes(panes);
                }
                if n > 0 || (layout && restore) {
                    self.archived = false;
                    self.display(window, cx);
                    if n > 0 {
                        self.tell(format!("Recovered {n} drafts. Review before saving or sending."));
                    } else {
                        self.tell("Workspace recovery enabled. Unavailable files were skipped.");
                    }
                } else {
                    self.tell("Recovery enabled for this project in this window.");
                }
                self.watch_drafts(window, cx);
            }
        }
    }

    fn recovery_status(&mut self, i: usize, label: &'static str, cx: &mut Context<Self>) {
        let Some(active) = &mut self.projects[i].drafts else {
            return;
        };
        if active.label == label {
            return;
        }
        active.label = label;
        if i == self.index {
            if label == FAILED {
                self.fail("Could not save recovery copies. Save your edits separately.");
            }
            if label == SKIPPED {
                self.tell("Recovery skipped sensitive, expired or oversized drafts. Save a copy if needed.");
            }
        }
        cx.notify();
    }

    pub fn watch_drafts(&self, window: &mut Window, cx: &mut Context<Self>) {
        let i = self.index;
        let lease = Arc::downgrade(&self.project().drafts.as_ref().unwrap().store);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(Some(batch)) = this.update_in(cx, |app, _, _| {
                    if i == app.index {
                        app.capture_layout();
                    }
                    let p = &app.projects[i];
                    p.drafts
                        .as_ref()
                        .filter(|r| lease.ptr_eq(&Arc::downgrade(&r.store)))
                        .map(|_| Batch::collect(p))
                }) else {
                    break;
                };
                let worker = lease.clone();
                let label = cx
                    .background_executor()
                    .spawn(async move {
                        let store = worker.upgrade()?;
                        let mut store = store.lock().ok()?;
                        if store.closed {
                            return None;
                        }
                        if !store.accepts(&batch) {
                            return Some(SAVED);
                        }
                        Some(match store.update(batch, now()) {
                            Ok(0) => SAVED,
                            Ok(_) => SKIPPED,
                            Err(_) => FAILED,
                        })
                    })
                    .await;
                let Some(label) = label else { break };
                if this
                    .update_in(cx, |app, _, cx| {
                        if lease.strong_count() > 0 {
                            app.recovery_status(i, label, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
            }
        })
        .detach();
    }
}

impl Axio {
    pub fn remember_current(&mut self, index: usize) {
        match self.project_mut().remember_chat(index, now()) {
            Ok(false) => {}
            Ok(true) => self.tell("That name may contain sensitive text. It stays in this window."),
            Err(_) => self.fail(
                "Chat changes kept in this window only. Check storage or the 128-chat limit.",
            ),
        }
    }

    pub fn manage_organization(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.index == 0 || self.confirming || window.has_active_prompt() {
            return;
        }
        if self.project().loading {
            self.tell("Wait for history to finish loading.");
            return;
        }
        let index = self.index;
        let p = self.project();
        let root = p.root.clone();
        let on = p.organization.is_some();
        let unavailable = p.organization_unavailable;
        let storage = if cfg!(windows) {
            "encrypted for this Windows user"
        } else {
            "as unencrypted text"
        };
        let (title, detail, action) = if on || unavailable {
            ("Delete saved chat organization?",
             "Remove local pins, archive choices and custom names for this project. Open chats keep their current names and order until you close the window. Saved sessions and draft recovery are unaffected.".to_string(),
             "Turn off and delete")
        } else {
            (
                "Remember chat organization for this project?",
                format!(
                    "Keep pins, archive choices and names you enter for up to 128 saved chats {storage} in Axio’s data folder. Includes current and future choices. Avoid secrets in names. No drafts or messages are copied.\n\nApplies automatically when you reopen this project. Each entry expires seven days after its last change. After seven days without changes, the setting also expires on reopen."
                ),
                "Remember in this project",
            )
        };
        let detail = format!("{}\n\n{detail}", root.display());
        let choice = window.prompt(
            PromptLevel::Warning,
            title,
            Some(&detail),
            &[PromptButton::cancel("Cancel"), PromptButton::new(action)],
            cx,
        );
        self.confirming = true;
        cx.spawn_in(window,async move |this,cx|{
            let accepted = matches!(choice.await,Ok(1));
            let _ = this.update_in(cx, move |app,_,cx|{
                app.confirming = false;
                if !accepted || app.index!=index || app.project().root!=root
                    || app.project().organization.is_some()!=on
                    || app.project().organization_unavailable!=unavailable
                    || app.project().loading {return;}
                let Ok(data) = data_dir() else {
                    app.fail("Axio needs an absolute data folder.");return;
                };
                if on || unavailable {
                    match app.project_mut().forget_organization(&data) {
                        Ok(()) => app.tell("Saved organization deleted. Open chats kept."),
                        Err(_) => app.fail("Could not delete chat settings. Check for another window or changed data."),
                    }
                } else {
                    match app.project_mut().enable_organization(&data,now()) {
                        Ok(false)=>app.tell("Remembering saved chat names, pins and archive choices."),
                        Ok(true)=>app.tell("Remembering chat organization. Some sensitive names were skipped."),
                        Err(_)=>app.fail("Chat settings unchanged. Check for another window, existing settings or the 128-chat limit."),
                    }
                }
                cx.notify();
            });
        }).detach();
    }
}
