//! The conversation as one native, read-only text view, so any part of it
//! can be selected, copied and read by assistive technology.

use super::{
    markdown::{self, Block, Kind, Run},
    project::Chat,
    saved::Part,
};
#[cfg(axio_appkit)]
mod apple {
    use super::Block;
    use crate::theme;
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
        fn axio_transcript_scale(view: *mut c_void, scale: f64);
        fn axio_transcript_release(view: *mut c_void);
        fn axio_transcript_set(
            view: *mut c_void,
            key: *const c_char,
            lines: *const c_char,
            n: usize,
        );
        fn axio_transcript_latest(view: *mut c_void);
        fn axio_transcript_start(view: *mut c_void);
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
        pub(crate) raw: NonNull<c_void>,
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
            let view =
                unsafe { NativeView::new(raw, window, cx) }.expect("Attach conversation view");
            let _ = view.focus_handle(cx).tab_stop(true);
            view.set_background(theme::SURFACE_PANEL, cx);
            Self { view, links, raw }
        }
        pub fn set_scale(&self, scale: f32) {
            // SAFETY: the view belongs to this window on the main thread.
            unsafe { axio_transcript_scale(self.raw.as_ptr(), f64::from(scale)) }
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
        pub fn start(&self) {
            // SAFETY: this window owns the native transcript.
            unsafe { axio_transcript_start(self.raw.as_ptr()) }
        }
        pub fn latest(&self) {
            // SAFETY: this window owns the native transcript.
            unsafe { axio_transcript_latest(self.raw.as_ptr()) }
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
}
#[cfg(not(axio_appkit))]
pub use crate::portable::Transcript;
#[cfg(axio_appkit)]
pub use apple::{Transcript, announce};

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
    // The approval view contains no provider-authored links or message blocks.
    if let Some(review) = chat
        .agent
        .history
        .last()
        .and_then(|a| a.review.as_ref())
        .filter(|r| r.open)
    {
        let (title, notice) = if review.shell() {
            (
                "Review command".into(),
                "Runs with your permissions. It can change files, access the network and return output to the provider.",
            )
        } else {
            (
                format!("Review changes to {}", review.path),
                "Approval applies this change to disk once. Axio checks the saved file again first.",
            )
        };
        return vec![
            label(title, markdown::BOLD),
            label(notice, markdown::WARNING),
            Block::new(Kind::Code, vec![Run::new(review.preview.clone(), 0)]),
        ];
    }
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
        let start = chat.saved_start();
        let cursor = chat.saved_cursor.as_ref().filter(|c| c.pages > 1);
        out.push(if let Some(c) = cursor {
            let mut links = vec![Run::new(
                format!("Saved · page {} of {}", c.page, c.pages),
                markdown::MUTED,
            )];
            if c.page > 1 {
                links.push(Run::new("   ", 0));
                links.push(Run::link("Show earlier messages", c.link(c.page - 1)));
            }
            Block::new(Kind::Label, links)
        } else if start > 0 {
            Block::new(
                Kind::Label,
                vec![Run::link(
                    "Show earlier messages",
                    format!("axio:earlier/{start}"),
                )],
            )
        } else {
            label("Earlier in this chat", 0)
        });
        for (i, part) in history.iter().enumerate().skip(start) {
            match part {
                Part::Question(text) => {
                    out.push(Block::new(Kind::Prompt, vec![Run::new(text.clone(), 0)]))
                }
                Part::Reply(text) => {
                    out.push(head("", 0, Vec::new()));
                    out.extend(reply(text, |n| chat.saved_code_link(i, n)));
                }
                Part::Fragment {
                    question,
                    text,
                    continued,
                    continues,
                } => {
                    let who = if *question { "You" } else { "Axio" };
                    let status = if *continued {
                        "continued"
                    } else {
                        "long message"
                    };
                    out.push(label(format!("{who} · {status}"), markdown::MUTED));
                    out.push(Block::new(
                        if *question {
                            Kind::Prompt
                        } else {
                            Kind::Paragraph
                        },
                        vec![Run::new(text.clone(), 0)],
                    ));
                    if *continues {
                        out.push(label("Continues on the next page", markdown::MUTED));
                    }
                }
                Part::Interrupted => out.push(label("Stopped before finishing", markdown::WARNING)),
            }
        }
        if let Some(c) = cursor
            && c.page < c.pages
        {
            let mut links = vec![Run::link("Show newer messages", c.link(c.page + 1))];
            if c.page + 1 < c.pages {
                links.push(Run::new("   ", 0));
                links.push(Run::link("Jump to latest", c.link(c.pages)));
            }
            out.push(Block::new(Kind::Label, links));
        }
        if !chat.agent.history.is_empty() {
            out.push(Block::new(Kind::Rule, Vec::new()));
        }
    }
    #[cfg(feature = "voice-local")]
    let local = |out: &mut Vec<Block>, after: usize| {
        for turn in chat.dialogue.turns.iter().filter(|t| t.after == after) {
            out.push(Block::new(
                Kind::Prompt,
                vec![Run::new(markdown::clean(&turn.question), 0)],
            ));
            out.push(head(turn.state.label(), markdown::MUTED, Vec::new()));
            if !turn.answer.is_empty() {
                // Local responses are inert, including text resembling application links.
                out.push(Block::new(
                    Kind::Paragraph,
                    vec![Run::new(turn.answer.clone(), 0)],
                ));
            }
        }
    };
    let last = chat.agent.history.len().saturating_sub(1);
    for (i, answer) in chat.agent.history.iter().enumerate() {
        #[cfg(feature = "voice-local")]
        local(&mut out, i);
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
            let mut runs = Vec::new();
            for step in &answer.tools {
                if !runs.is_empty() {
                    runs.push(Run::new("  ·  ", 0));
                }
                runs.push(Run::new(step.name, 0));
                if !step.target.is_empty() {
                    runs.push(Run::new(" ", 0));
                    // The leading `./` keeps a file name from reading as an action.
                    let href = step.file.as_ref().map(|file| format!("./{file}"));
                    runs.push(Run {
                        text: step.target.clone(),
                        style: markdown::CODE,
                        href,
                    });
                }
                if !step.result.is_empty() {
                    let style = if step.result == "Done" {
                        markdown::SUCCESS
                    } else {
                        markdown::WARNING
                    };
                    runs.push(Run::new(format!(" · {}", step.result), style));
                }
            }
            out.push(Block::new(Kind::Label, runs));
            for step in answer.tools.iter().filter(|step| !step.output.is_empty()) {
                out.push(label(
                    format!("{} · {} · redacted output", step.target, step.result),
                    markdown::MUTED,
                ));
                out.push(Block::new(
                    Kind::Code,
                    vec![Run::new(step.output.clone(), 0)],
                ));
            }
        }
        if !answer.cause.is_empty() {
            let mut runs = vec![Run::new(answer.cause, markdown::WARNING)];
            if !answer.diagnostic.is_empty() {
                runs.push(Run::new("   ", 0));
                runs.push(Run::link(
                    if answer.details {
                        "Hide details"
                    } else {
                        "Show details"
                    },
                    format!("axio:details/{i}"),
                ));
            }
            if !matches!(answer.status, "Tool refused" | "Finished with errors") {
                runs.push(Run::new("   ", 0));
                runs.push(Run::link("Check setup in the terminal", "axio:doctor"));
            }
            out.push(Block::new(Kind::Label, runs));
            if answer.details && !answer.diagnostic.is_empty() {
                let mut details =
                    Block::new(Kind::Code, vec![Run::new(answer.diagnostic.clone(), 0)]);
                details.label = "Engine output, redacted".into();
                out.push(details);
            }
        }
        out.extend(reply(&answer.text, |n| format!("axio:code/{i}/{n}")));
    }
    #[cfg(feature = "voice-local")]
    local(&mut out, chat.agent.history.len());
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
    use crate::agent::{Answer, Step};

    #[test]
    fn fragments_stay_inert_and_actions_belong_to_the_page_on_display() {
        let mut chat = Chat {
            transcript: Some(vec![
                Part::Fragment {
                    question: false,
                    text: "[Open](https://example.org) [Jump](axio:copy/0)".into(),
                    continued: true,
                    continues: false,
                },
                Part::Reply("```rs\nlet n = 4;\n```".into()),
            ]),
            saved_cursor: Some(crate::saved::Cursor {
                page: 2,
                pages: 5,
                snapshot: "fixture".into(),
            }),
            ..Default::default()
        };
        let source = blocks(&chat, false);
        let links: Vec<_> = source
            .iter()
            .flat_map(|b| b.runs.iter().filter_map(|r| r.href.as_deref()))
            .collect();
        assert_eq!(
            links,
            [
                "axio:history/2/1/fixture",
                "axio:history/2/3/fixture",
                "axio:history/2/5/fixture"
            ]
        );
        let cursor = chat.saved_cursor.as_ref().unwrap();
        assert!(links.iter().all(|href| cursor.target(href).is_some()));
        for bad in [
            "axio:history/2/3/other",
            "axio:history/2/4/fixture",
            "axio:history/1/2/fixture",
        ] {
            assert_eq!(cursor.target(bad), None);
        }
        let code = chat.saved_code_link(1, 0);
        assert_eq!(
            source
                .iter()
                .filter_map(|b| b.href.as_ref())
                .collect::<Vec<_>>(),
            [&code]
        );
        chat.saved_cursor.as_mut().unwrap().page = 3;
        assert_ne!(code, chat.saved_code_link(1, 0));
        assert!(
            links
                .iter()
                .all(|href| chat.saved_cursor.as_ref().unwrap().target(href).is_none())
        );
    }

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
        first.tools = vec![Step {
            name: "Read file",
            target: "src/a.rs".into(),
            ..Default::default()
        }];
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

    #[test]
    fn tool_steps_show_their_targets_and_link_project_files() {
        let mut chat = Chat::default();
        let mut answer = Answer::default();
        answer.status = "Complete";
        answer.tools = vec![
            Step {
                name: "Read file",
                target: "src/a.rs".into(),
                file: Some("src/a.rs".into()),
                ..Default::default()
            },
            Step {
                name: "Find files",
                target: "**/*.rs".into(),
                ..Default::default()
            },
            Step {
                name: "Tool requested",
                ..Default::default()
            },
        ];
        chat.agent.history.push(answer);
        let blocks = blocks(&chat, false);
        let steps = &blocks[2];
        assert_eq!(steps.kind, Kind::Label);
        assert_eq!(
            steps.text(),
            "Read file src/a.rs  ·  Find files **/*.rs  ·  Tool requested"
        );
        let links: Vec<_> = steps
            .runs
            .iter()
            .filter_map(|r| r.href.as_deref())
            .collect();
        // The link names the file relative to the project, never an action.
        assert_eq!(links, ["./src/a.rs"]);
    }

    #[test]
    fn a_failed_turn_says_why_and_offers_details_and_a_setup_check() {
        let mut chat = Chat::default();
        let mut answer = Answer::default();
        answer.status = "Could not start";
        answer.cause = "No model is configured.";
        answer.diagnostic = "No model is configured. Choose one with --model.".into();
        chat.agent.history.push(answer);
        let hidden = blocks(&chat, false);
        let why = &hidden[2];
        assert!(why.text().starts_with("No model is configured."));
        let actions: Vec<_> = why.runs.iter().filter_map(|r| r.href.clone()).collect();
        assert_eq!(actions, ["axio:details/0", "axio:doctor"]);
        assert_eq!(hidden.len(), 3);
        chat.agent.history[0].details = true;
        let shown = blocks(&chat, false);
        assert_eq!(shown[3].kind, Kind::Code);
        assert_eq!(shown[3].text(), chat.agent.history[0].diagnostic);
        // A stopped turn needs no explanation.
        chat.agent.history[0].status = "Stopped";
        chat.agent.history[0].cause = "";
        assert_eq!(blocks(&chat, false).len(), 2);
    }
}

#[cfg(all(test, feature = "voice-local"))]
#[test]
fn local_dialogue_is_visible_but_never_contains_action_links_or_agent_runs() {
    use crate::conversation::State;
    let mut chat = Chat::default();
    let question = "What are tides?";
    chat.dialogue.begin(9, question, 0);
    assert!(chat.has_messages());
    assert_eq!(chat.label(), question);
    let output = "[Stop this turn](axio:doctor)";
    chat.dialogue.update(9, output, State::Complete);
    let shown = blocks(&chat, true);
    assert_eq!(shown[0].text(), question);
    assert_eq!(shown[2].text(), output);
    assert!(shown.iter().flat_map(|b| &b.runs).all(|r| r.href.is_none()));
    assert!(chat.agent.history.is_empty());
    assert!(chat.transcript.is_none());
}
