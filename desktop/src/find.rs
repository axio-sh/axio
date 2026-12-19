use super::*;
mod pages;
pub use pages::History;
#[cfg(axio_appkit)]
use std::ffi::{c_char, c_void};

#[cfg(axio_appkit)]
unsafe extern "C" {
    fn axio_replace(
        view: *mut c_void,
        s: *const c_char,
        length: usize,
        value: *const c_char,
        size: usize,
        all: bool,
    ) -> isize;
    fn axio_select_output(view: *mut c_void);
    fn axio_focus_query(view: *mut c_void);
    fn axio_find(
        view: *mut c_void,
        query: *const c_char,
        length: usize,
        step: i32,
        index: *mut usize,
    ) -> usize;
    fn axio_message_count(s: *const u8, length: usize, needle: *const u8, size: usize) -> usize;
    fn axio_message_find(
        view: *mut c_void,
        s: *const u8,
        length: usize,
        ordinal: usize,
        index: *mut usize,
    ) -> usize;
    fn axio_transcript_searching(view: *mut c_void, searching: bool);
}

pub fn message_count(text: &str, query: &str) -> usize {
    #[cfg(not(axio_appkit))]
    {
        crate::portable::message_count(text, query)
    }
    // SAFETY: both slices outlive this synchronous call on immutable text.
    #[cfg(axio_appkit)]
    unsafe {
        axio_message_count(text.as_ptr(), text.len(), query.as_ptr(), query.len())
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Surface {
    Terminal,
    Document,
    Conversation,
    Prompt,
}

impl Axio {
    pub fn close_find(&mut self) {
        self.output = None;
        self.replacement = None;
        self.find = None;
        self.page_find = History::default();
        // SAFETY: the attached AppKit scroll view is owned by this window.
        #[cfg(axio_appkit)]
        unsafe {
            axio_transcript_searching(self.transcript.raw.as_ptr(), false)
        };
        #[cfg(not(axio_appkit))]
        self.transcript.searching(false);
    }

    pub fn update_find(&mut self, step: i32) {
        let Some(surface) = self.find else { return };
        let query = self.find_box.text();
        self.page_find.check_query(&query);
        if step == 0 && (self.page_find.busy() || self.page_find.indexed()) {
            // An immediate Return already handled this field edit.
            return;
        }
        if query.is_empty() {
            self.find_count.clear();
            return;
        }
        if self.find_pages().is_some() {
            let ordinal = match step {
                0 => 1,
                3 => usize::MAX,
                _ => 0,
            };
            let (count, current) = self.page_matches(&query, ordinal);
            self.show_matches(count, current, step != 2);
            return;
        }
        let raw = match surface {
            Surface::Document => &self.document.raw,
            Surface::Terminal => &self.output.as_ref().unwrap().raw,
            _ => &self.transcript.raw,
        };
        #[cfg(not(axio_appkit))]
        let (count, current) = if step == 3 {
            self.transcript.find_prompt(&query)
        } else {
            raw.borrow_mut().find(&query, step)
        };
        #[cfg(axio_appkit)]
        let mut current = 0;
        // SAFETY: both views own a native text document. No pointers escape this call.
        #[cfg(axio_appkit)]
        let count = unsafe {
            axio_find(
                raw.as_ptr(),
                query.as_ptr().cast(),
                query.len(),
                step,
                &mut current,
            )
        };
        self.show_matches(count, current, step != 2);
    }
    fn show_matches(&mut self, count: usize, current: usize, announce: bool) {
        self.find_count = if self.page_find.busy() {
            "Searching…".into()
        } else if count == 0 && self.find_pages().is_some() && !self.page_find.indexed() {
            "Enter to search all".into()
        } else if count == 0 {
            "No matches".into()
        } else if current == 0 {
            format!("{count} found")
        } else {
            format!("{current} of {count}")
        };
        if announce && !self.find_count.is_empty() {
            #[cfg(axio_appkit)]
            transcript::announce(&self.find_count);
        }
    }

    fn replace_matches(&mut self, all: bool, window: &mut Window) {
        let Some(field) = &self.replacement else {
            return;
        };
        if self.find != Some(Surface::Document)
            || !self.project().editing()
            || self.project().review
        {
            return;
        }
        let query = self.find_box.text();
        let value = field.text();
        // SAFETY: the native editor checks editability and applies one bounded
        // edit synchronously, borrowing the query and replacement only here.
        #[cfg(axio_appkit)]
        let count = unsafe {
            axio_replace(
                self.document.raw.as_ptr(),
                query.as_ptr().cast(),
                query.len(),
                value.as_ptr().cast(),
                value.len(),
                all,
            )
        };
        #[cfg(not(axio_appkit))]
        let count = self.document.raw.borrow_mut().replace(&query, &value, all);
        match count {
            -2 => self.fail("Replacement must fit in a 1 MiB text file."),
            ..0 => self.fail("Finish the current edit before replacing text."),
            0 => self.update_find(0),
            n => {
                self.capture();
                self.update_find(if all { 2 } else { 1 });
                window.set_window_edited(self.projects.iter().any(Project::dirty));
                if all {
                    self.tell(format!(
                        "Replaced {n} matches. {} to undo.",
                        keys::hint("⌘Z", "Ctrl+Z")
                    ));
                }
            }
        }
    }

    pub fn find_action(&mut self, cmd: Command, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(cmd, Command::CloseFind) {
            let surface = self.find;
            self.close_find();
            match surface {
                Some(Surface::Terminal) => window.focus(&self.terminal_focus, cx),
                Some(Surface::Document) => self.focus_surface(window, cx),
                Some(Surface::Conversation) => {
                    window.focus(&self.transcript.view.focus_handle(cx), cx)
                }
                _ => self.focus_editor(window, cx),
            }
            return;
        }
        if self.input.is_some() || self.confirming {
            return;
        }
        if matches!(cmd, Command::ReplaceOne | Command::ReplaceAll) {
            self.replace_matches(matches!(cmd, Command::ReplaceAll), window);
            return;
        }
        let replace = matches!(cmd, Command::ShowReplace);
        let opening = replace || matches!(cmd, Command::ShowFind | Command::FindOutput);
        let select = matches!(cmd, Command::SelectOutput);
        let refresh = select || matches!(cmd, Command::FindOutput);
        let grid =
            self.work().panel && (self.work().expanded || self.terminal_focus.is_focused(window));
        if replace {
            if !self.project().editing() || self.project().review || self.work().expanded {
                self.tell("Open a file in the editor to replace text.");
                return;
            }
            if self.replacement.is_none() {
                self.close_find();
                let field = Editor::new(window, cx);
                #[cfg(axio_appkit)]
                {
                    Self::reserve(&field.view);
                    field.set_scale(self.text_size.factor());
                }
                #[cfg(axio_appkit)]
                field.view.reserve_action::<CloseFind>();
                #[cfg(axio_appkit)]
                field.view.reserve_action::<ReplaceOne>();
                field.set("", 11, 0, "", cx);
                self.find = Some(Surface::Document);
                self.replacement = Some(field);
            }
        } else if refresh || (grid && self.output.is_none()) {
            let Some(shell) = &self.work().shell else {
                return;
            };
            let text = terminal::output(shell.parser.screen());
            self.close_find();
            let reader = Editor::new(window, cx);
            #[cfg(axio_appkit)]
            {
                Self::reserve(&reader.view);
                reader.set_scale(self.text_size.factor());
            }
            #[cfg(axio_appkit)]
            reader.view.reserve_action::<CloseFind>();
            reader.set(&text, 9, usize::MAX, "", cx);
            self.output = Some(reader);
            self.find = Some(Surface::Terminal);
        } else if self.find.is_none()
            || (opening
                && !self.find_box.focused(window, cx)
                && !self.output.as_ref().is_some_and(|r| r.focused(window, cx)))
        {
            self.close_find();
            let file = self.project().editing();
            let chat = self.project().chat().has_messages();
            let target =
                if file && (self.document.focused(window, cx) || !chat || self.compact(window)) {
                    Surface::Document
                } else if !chat || (self.compact(window) && self.project().dock.is_some()) {
                    self.tell("Open a file or a conversation to search.");
                    return;
                } else if self.transcript.focused(window, cx) {
                    Surface::Conversation
                } else {
                    Surface::Prompt
                };
            self.find = Some(target);
            #[cfg(not(axio_appkit))]
            self.transcript.searching(target != Surface::Document);
            #[cfg(axio_appkit)]
            unsafe {
                axio_transcript_searching(self.transcript.raw.as_ptr(), target != Surface::Document)
            };
        }
        if self.find_pages().is_some() && matches!(cmd, Command::FindNext | Command::FindPrevious) {
            self.step_pages(matches!(cmd, Command::FindNext), window, cx);
        } else {
            self.update_find(match cmd {
                Command::ShowReplace => 0,
                Command::FindNext => 1,
                Command::FindPrevious => -1,
                _ => 2,
            });
        }
        // Set GPUI focus in the same event as opening Find. A keystroke can
        // arrive before the native field attaches on the following frame.
        let field = if select {
            self.output.as_ref().unwrap()
        } else {
            &self.find_box
        };
        window.focus(&field.view.focus_handle(cx), cx);
        #[cfg(not(axio_appkit))]
        {
            field.focus_text();
            if select || opening {
                field.select_all();
            }
        }
        #[cfg(axio_appkit)]
        {
            let this = cx.weak_entity();
            let revision = field.revision();
            window.on_next_frame(move |window, cx| {
                let _ = this.update(cx, |app, cx| {
                    if select
                        && let Some(reader) = &app.output
                        && reader.focused(window, cx)
                    {
                        reader.focus_text();
                        // SAFETY: the output snapshot owns the read-only native text.
                        unsafe { axio_select_output(reader.raw.as_ptr()) };
                    } else if app.find.is_some() && app.find_box.focused(window, cx) {
                        if opening && revision == app.find_box.revision() {
                            // SAFETY: the field stays attached for this main-thread call.
                            unsafe { axio_focus_query(app.find_box.raw.as_ptr()) };
                        } else {
                            app.find_box.focus_text();
                        }
                    }
                });
            });
        }
    }
}
