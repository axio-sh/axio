use super::*;
use crate::{Axio, Context, PromptButton, PromptLevel, Window};

const SAVED: &str = "Recovery on";
const SKIPPED: &str = "Some drafts skipped";
const FAILED: &str = "Recovery failed";

impl Project {
    pub fn check_recovery(&mut self) {
        let Ok(data) = data_dir() else { return };
        if !Store::available(&data, &self.root) {
            return;
        }
        // Opening the folder is a chance to prune expired copies, never to
        // load their text into any editor or opt this window in.
        self.recoverable =
            Store::open(&data, &self.root, now()).is_err() || Store::available(&data, &self.root);
    }

    pub(super) fn enable_recovery(&mut self, data: &Path, restore: bool) -> io::Result<usize> {
        if self.drafts.is_some() {
            return Err(reject());
        }
        let mut store = Store::open(data, &self.root, now())?;
        if !restore && !store.entries.is_empty() {
            self.recoverable = true;
            return Err(reject());
        }
        let count = store.restore(self)?;
        self.recoverable = false;
        self.drafts = Some(Recovery {
            store: Arc::new(Mutex::new(store)),
            label: "Saving drafts…",
        });
        Ok(count)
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
        self.forget(data)?;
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
        let mut choices = vec![PromptButton::cancel("Cancel")];
        let storage = if cfg!(windows) {
            "encrypted for this Windows user"
        } else {
            "as unencrypted text"
        };
        let recovery = format!(
            "For this window, copy unsent prompts and unsaved file edits {storage} in Axio’s data folder. Large or sensitive-looking drafts are skipped, but secrets can be missed. Copies survive quit and expire after seven days, cleaned on next open. Recovery opens prompts in new chats and never saves files."
        );
        let (title, detail, action) = if remove {
            (
                "Remove project from this window?",
                "Discard this project’s open drafts, chats and local recovery copies. Project files and saved sessions stay on disk.",
                "Remove project",
            )
        } else if on {
            (
                "Turn off draft recovery?",
                "Delete this project’s recovery copies. Your current edits and prompts stay open. Large or sensitive-looking drafts may have been skipped.",
                "Turn off and delete",
            )
        } else {
            (
                "Keep draft copies on this device?",
                recovery.as_str(),
                if available {
                    "Recover and enable"
                } else {
                    "Enable for this project"
                },
            )
        };
        choices.push(PromptButton::new(action));
        if available && !on && !remove {
            choices.push(PromptButton::new("Delete copies"));
        }
        let message = format!("{}\n\n{detail}", root.display());
        let decision = window.prompt(PromptLevel::Warning, title, Some(&message), &choices, cx);
        self.confirming = true;
        cx.spawn_in(window, async move |this, cx| {
            let choice = decision.await.unwrap_or(0);
            let _ = this.update_in(cx, move |app, window, cx| {
                app.confirming = false;
                if choice == 0 || app.index != i || app.project().root != root
                    || app.project().drafts.is_some() != on || app.project().recoverable != available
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
                } else if on || choice == 2 {
                    if app.project_mut().forget(&data).is_err() {
                        app.fail("Could not delete recovery copies. Check the folder and any other open window.");
                    } else {
                        app.tell("Recovery off. Copies deleted. Current edits kept.");
                    }
                } else {
                    app.begin_recovery(&data, available, window, cx);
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
        self.positions.retain(|(id, _), _| *id != i);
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

    fn begin_recovery(
        &mut self,
        data: &Path,
        restore: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.project_mut().enable_recovery(data,restore){
            Err(_)=>self.fail("Recovery paused. Check for unsaved edits, another window or an unsafe recovery folder."),
            Ok(n)=>{
                if n>0 {
                    self.archived=false;
                    self.display(window,cx);
                    self.tell(format!("Recovered {n} drafts. Review before saving or sending."));
                } else {self.tell("Draft recovery enabled for this project in this window.");}
                self.watch_drafts(window,cx);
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
