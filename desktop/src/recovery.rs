// Recovery is explicit and edits the destination in memory only.
use super::*;

struct Destination {
    project: usize,
    chat: usize,
    file: Option<String>,
    revision: u64,
}

impl Axio {
    fn destination(&self, file: bool) -> Result<Destination, &'static str> {
        let p = self.project();
        if file && (!p.editing() || p.review || p.current().is_none_or(project::Buffer::dirty)) {
            return Err("Open an unmodified file in the editor to recover a copy.");
        }
        if !file && !p.chat().note.is_empty() {
            return Err("Recover into an empty draft. Start a new chat to keep this one.");
        }
        Ok(Destination {
            project: self.index,
            chat: p.selected,
            file: if file { p.active.clone() } else { None },
            revision: if file {
                self.document.revision()
            } else {
                self.editor.revision()
            },
        })
    }

    pub fn recover_copy(&mut self, file: bool, window: &mut Window, cx: &mut Context<Self>) {
        let target = match self.destination(file) {
            Ok(target) => target,
            Err(e) => {
                self.fail(e);
                return;
            }
        };
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                if file {
                    "Recover edits"
                } else {
                    "Recover draft"
                }
                .into(),
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = match selection.await {
                Ok(Ok(Some(paths))) if paths.len() == 1 => {
                    cx.background_executor()
                        .spawn(async move { project::read_copy(&paths[0]) })
                        .await
                }
                Ok(Ok(_)) => return,
                _ => Err(std::io::Error::other("Could not open the draft picker.")),
            };
            let _ = this.update_in(cx, move |app, window, cx| {
                match result {
                    Err(e) => app.fail(e.to_string()),
                    Ok(text) => app.apply_copy(target, &text, window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_copy(
        &mut self,
        target: Destination,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.capture();
        let file = target.file.is_some();
        let view = if file { &self.document } else { &self.editor };
        if self.confirming
            || self.input.is_some()
            || self.picker.is_some()
            || !self.destination(file).is_ok_and(|now| {
                now.project == target.project && now.chat == target.chat && now.file == target.file
            })
            || !view.recover(target.revision, text)
        {
            self.fail("The destination changed. Nothing was replaced.");
            return;
        }
        self.capture();
        self.work_mut().expanded = false;
        if file {
            self.focus_surface(window, cx);
            self.tell(keys::hint(
                "Recovered edits. Review before saving. ⌘Z to undo.",
                "Recovered edits. Review before saving. Ctrl+Z to undo.",
            ));
        } else {
            if self.compact(window) {
                self.project_mut().dock = None;
            }
            self.focus_editor(window, cx);
            self.tell(keys::hint(
                "Draft recovered. ⌘Z to undo.",
                "Draft recovered. Ctrl+Z to undo.",
            ));
        }
        window.set_window_edited(self.projects.iter().any(Project::dirty));
    }
}
