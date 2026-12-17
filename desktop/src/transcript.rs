//! The conversation as one native, read-only text view, so any part of it
//! can be selected, copied and read by assistive technology.

use super::{
    markdown::{self, Block, Kind, Run},
    project::Chat,
    saved::Part,
    theme,
};
use gpui::{App, Focusable, NativeView, Rgba, Window};
use std::{
    cell::RefCell,
    ffi::{CString, c_char, c_void},
    ptr::NonNull,
    rc::Rc,
    task::{Poll, Waker},
};

unsafe extern "C" {
    fn axio_transcript_create(context: *mut c_void, palette: *const c_char) -> *mut c_void;
    fn axio_transcript_release(view: *mut c_void);
    fn axio_transcript_set(view: *mut c_void, key: *const c_char, lines: *const c_char, n: usize);
    fn axio_transcript_follow(view: *mut c_void);
    fn axio_transcript_step(view: *mut c_void, forward: bool) -> bool;
    fn axio_transcript_enter(view: *mut c_void, forward: bool);
    fn axio_transcript_activate(view: *mut c_void) -> bool;
    fn axio_announce(text: *const c_char);
}

/// Speaks a change of state to assistive technology.
pub fn announce(text: &str) {
    if let Ok(text) = CString::new(text) {
        // SAFETY: Called on the main thread. AppKit copies the string.
        unsafe { axio_announce(text.as_ptr()) }
    }
}

// Links followed in the view. AppKit reports them during GPUI dispatch, so
// they wait here for the foreground executor.
#[derive(Default)]
pub struct Links(RefCell<(Vec<String>, Option<Waker>)>);
impl Links {
    pub async fn next(&self) -> Vec<String> {
        std::future::poll_fn(|cx| {
            let mut state = self.0.borrow_mut();
            if state.0.is_empty() {
                state.1 = Some(cx.waker().clone());
                Poll::Pending
            } else {
                Poll::Ready(std::mem::take(&mut state.0))
            }
        })
        .await
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn axio_transcript_link(context: *const Links, href: *const c_char) {
    // SAFETY: Transcript holds the allocation for the lifetime of the
    // callback, and the string is valid until this returns.
    let (links, href) = unsafe { (&*context, std::ffi::CStr::from_ptr(href)) };
    let waker = {
        let mut state = links.0.borrow_mut();
        state.0.push(href.to_string_lossy().into_owned());
        state.1.take()
    };
    if let Some(w) = waker {
        w.wake()
    }
}

pub struct Transcript {
    pub view: NativeView,
    pub links: Rc<Links>,
    raw: NonNull<c_void>,
}

impl Transcript {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        let links = Rc::new(Links::default());
        let number = |c: Rgba| {
            let byte = |v: f32| (v * 255.).round() as u32;
            (byte(c.r) << 24) | (byte(c.g) << 16) | (byte(c.b) << 8) | byte(c.a)
        };
        let palette = serde_json::json!({
            "text": number(theme::TEXT_PRIMARY),
            "secondary": number(theme::TEXT_SECONDARY),
            "muted": number(theme::TEXT_MUTED),
            "link": number(theme::STATUS_INFO_FG),
            "success": number(theme::STATUS_SUCCESS_FG),
            "warning": number(theme::STATUS_WARNING_FG),
            "panel": number(theme::SURFACE_PANEL),
            "prompt": number(theme::SURFACE_PROMPT),
            "code": number(theme::SURFACE_RAISED),
            "rule": number(theme::BORDER_STRONG),
            "selection": number(theme::SURFACE_SELECTED),
        });
        let palette = CString::new(palette.to_string()).unwrap();
        // SAFETY: The new scroll view is retained, unattached and main-thread
        // only. The palette is copied before the call returns.
        let raw = NonNull::new(unsafe {
            axio_transcript_create(Rc::as_ptr(&links).cast_mut().cast(), palette.as_ptr())
        })
        .unwrap();
        let view = unsafe { NativeView::new(raw, window, cx) }.expect("Attach conversation view");
        let _ = view.focus_handle(cx).tab_stop(true);
        view.set_background(theme::SURFACE_PANEL, cx);
        Self { view, links, raw }
    }
    pub fn focused(&self, window: &Window, cx: &App) -> bool {
        self.view.focus_handle(cx).is_focused(window)
    }
    // `key` names the conversation. A new key replaces the text outright.
    pub fn set(&self, key: &str, blocks: &[Block]) {
        let lines: Vec<_> = blocks.iter().map(Block::line).collect();
        let lines = lines.join("\n");
        let key = CString::new(key).unwrap_or_default();
        // SAFETY: The native side copies both strings before returning.
        unsafe {
            axio_transcript_set(
                self.raw.as_ptr(),
                key.as_ptr(),
                lines.as_ptr().cast(),
                lines.len(),
            )
        }
    }
    /// Shows the end at the next change, wherever the view is scrolled to.
    pub fn follow(&self) {
        unsafe { axio_transcript_follow(self.raw.as_ptr()) }
    }
    /// Moves to the next or previous link. False once there are no more.
    pub fn step(&self, forward: bool) -> bool {
        unsafe { axio_transcript_step(self.raw.as_ptr(), forward) }
    }
    pub fn enter(&self, forward: bool) {
        unsafe { axio_transcript_enter(self.raw.as_ptr(), forward) }
    }
    pub fn activate(&self) -> bool {
        unsafe { axio_transcript_activate(self.raw.as_ptr()) }
    }
}
impl Drop for Transcript {
    fn drop(&mut self) {
        // Clear the callback before releasing our ownership of its context.
        unsafe { axio_transcript_release(self.raw.as_ptr()) }
    }
}

fn label(text: impl Into<String>, style: u8) -> Block {
    Block::new(Kind::Label, vec![Run::new(text, style)])
}
// A reply's blocks, each code block carrying the action that copies it.
fn reply(text: &str, code: impl Fn(usize) -> String) -> Vec<Block> {
    let mut blocks = markdown::parse(text);
    for (n, block) in blocks
        .iter_mut()
        .filter(|b| b.kind == Kind::Code)
        .enumerate()
    {
        block.href = Some(code(n));
    }
    blocks
}

/// Everything a chat shows, oldest first. `reusable` offers a failed or
/// stopped prompt back while the draft is empty.
pub fn blocks(chat: &Chat, reusable: bool) -> Vec<Block> {
    let mut out = Vec::new();
    let head = |status: &str, style: u8, actions: Vec<Run>| {
        let mut runs = vec![Run::new("Axio", markdown::BOLD)];
        if !status.is_empty() {
            runs.push(Run::new(format!("   {status}"), style));
        }
        for action in actions {
            runs.push(Run::new("   ", 0));
            runs.push(action);
        }
        Block::new(Kind::Head, runs)
    };
    if let Some(history) = &chat.transcript {
        let start = history.len().saturating_sub(200);
        out.push(label(
            if start > 0 {
                "Recent saved messages"
            } else {
                "Earlier in this chat"
            },
            0,
        ));
        for (i, part) in history.iter().enumerate().skip(start) {
            match part {
                Part::Question(text) => {
                    out.push(Block::new(Kind::Prompt, vec![Run::new(text.clone(), 0)]))
                }
                Part::Reply(text) => {
                    out.push(head("", 0, Vec::new()));
                    out.extend(reply(text, |n| format!("axio:saved-code/{i}/{n}")));
                }
                Part::Text(text) => out.extend(reply(text, |n| format!("axio:saved-code/{i}/{n}"))),
                Part::Interrupted => out.push(label("Stopped before finishing", markdown::WARNING)),
            }
        }
        if !chat.agent.history.is_empty() {
            out.push(Block::new(Kind::Rule, Vec::new()));
        }
    }
    let last = chat.agent.history.len().saturating_sub(1);
    for (i, answer) in chat.agent.history.iter().enumerate() {
        out.push(Block::new(
            Kind::Prompt,
            vec![Run::new(answer.prompt.clone(), 0)],
        ));
        let mut actions = Vec::new();
        if !answer.text.is_empty() {
            actions.push(Run::link("Copy", format!("axio:copy/{i}")));
        }
        if reusable && i == last && !answer.complete() {
            actions.push(Run::link("Use prompt again", format!("axio:reuse/{i}")));
        }
        let style = if answer.complete() {
            markdown::SUCCESS
        } else {
            markdown::MUTED
        };
        out.push(head(answer.status, style, actions));
        if !answer.tools.is_empty() {
            out.push(label(answer.tools.join("  ·  "), 0));
        }
        out.extend(reply(&answer.text, |n| format!("axio:code/{i}/{n}")));
    }
    out
}

/// The text of the `n`th code block in a reply.
pub fn code(text: &str, n: usize) -> Option<String> {
    markdown::parse(text)
        .iter()
        .filter(|b| b.kind == Kind::Code)
        .nth(n)
        .map(Block::text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::Answer;

    #[test]
    fn a_chat_becomes_prompts_headers_and_rendered_replies() {
        let mut chat = Chat {
            transcript: Some(vec![
                Part::Question("Earlier?".into()),
                Part::Reply("Yes.\n\n```\nold\n```".into()),
                Part::Interrupted,
            ]),
            ..Default::default()
        };
        let mut first = Answer::default();
        first.prompt = "Where?".into();
        first.text = "In **src**:\n\n```rust\nfn a() {}\n```\n\n```\nb\n```".into();
        first.status = "Complete";
        first.tools = vec!["Read src/a.rs".into()];
        let mut second = Answer::default();
        second.prompt = "Again".into();
        second.status = "Stopped";
        chat.agent.history.extend([first, second]);
        let blocks = blocks(&chat, true);
        let kinds: Vec<_> = blocks.iter().map(|b| b.kind).collect();
        use Kind::*;
        assert_eq!(
            kinds,
            [
                Label, Prompt, Head, Paragraph, Code, Label, Rule, Prompt, Head, Label, Paragraph,
                Code, Code, Prompt, Head
            ]
        );
        assert_eq!(blocks[4].href.as_deref(), Some("axio:saved-code/1/0"));
        assert_eq!(blocks[11].href.as_deref(), Some("axio:code/0/0"));
        assert_eq!(blocks[12].href.as_deref(), Some("axio:code/0/1"));
        let actions =
            |b: &Block| -> Vec<String> { b.runs.iter().filter_map(|r| r.href.clone()).collect() };
        assert_eq!(actions(&blocks[8]), ["axio:copy/0"]);
        // Only the last, unfinished turn offers its prompt back.
        assert_eq!(actions(&blocks[14]), ["axio:reuse/1"]);
        assert!(
            super::blocks(&chat, false)[14]
                .runs
                .iter()
                .all(|r| r.href.is_none())
        );
        assert_eq!(blocks[8].runs[1].style, markdown::SUCCESS);
        assert_eq!(code(&chat.agent.history[0].text, 1).as_deref(), Some("b"));
        assert_eq!(code(&chat.agent.history[0].text, 2), None);
    }
}
