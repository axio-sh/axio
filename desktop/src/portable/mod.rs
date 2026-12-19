//! GPUI text surfaces shared by Linux and Windows. The owner keeps a handle
//! to the document so a command can snapshot a selection before changing focus.
mod model;
mod pane;

use crate::markdown::{BOLD, Block, CODE, Kind};
use gpui::{App, Entity, Focusable, Pixels, Window, px};
use model::Document;
use pane::Pane;
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    task::{Poll, Waker},
};

#[derive(Default)]
pub struct Signal<T>(RefCell<(Option<T>, Option<Waker>)>);
impl<T> Signal<T> {
    fn send(&self, value: T) {
        let mut state = self.0.borrow_mut();
        state.0 = Some(value);
        let w = state.1.take();
        drop(state);
        if let Some(w) = w {
            w.wake()
        }
    }
    pub async fn next(&self) -> T {
        std::future::poll_fn(|cx| {
            let mut state = self.0.borrow_mut();
            if let Some(value) = state.0.take() {
                Poll::Ready(value)
            } else {
                state.1 = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }
}

struct Span {
    prompt: bool,
    range: Range<usize>,
    style: u8,
    link: Option<String>,
}
#[derive(Default)]
struct State {
    focused: Cell<bool>,
    height: Cell<usize>,
    line: Cell<usize>,
    following: Cell<bool>,
    searching: Cell<bool>,
    spans: RefCell<Vec<Span>>,
    messages: RefCell<Vec<(Range<usize>, bool)>>,
    links: Rc<Signal<Vec<String>>>,
    changes: Rc<Signal<bool>>,
}
impl State {
    fn changed(&self, edited: bool) {
        if edited || self.changes.0.borrow().0.is_none() {
            self.changes.send(edited)
        }
    }
}

pub struct Editor {
    pub view: Entity<Pane>,
    pub raw: Rc<RefCell<Document>>,
    pub changes: Rc<Signal<bool>>,
    state: Rc<State>,
}
impl Editor {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        let raw = Rc::new(RefCell::new(Document::default()));
        let state = Rc::new(State::default());
        let view = Pane::new(raw.clone(), state.clone(), window, cx);
        Self {
            view,
            raw,
            changes: state.changes.clone(),
            state,
        }
    }
    pub fn text(&self) -> String {
        self.raw.borrow().text.clone()
    }
    pub fn focused(&self, w: &Window, cx: &App) -> bool {
        self.view.focus_handle(cx).is_focused(w)
    }
    pub fn focus_text(&self) {
        // Our caller has just moved GPUI focus. Focus events are delivered
        // later, but a prompt reuse in the same action needs its stamp now.
        self.state.focused.set(true);
        self.raw.borrow_mut().reveal = true;
    }
    pub fn set_prompts(&self, prompts: &[&str]) {
        self.raw.borrow_mut().prompts = prompts[prompts.len().saturating_sub(64)..]
            .iter()
            .map(|s| s.to_string())
            .collect();
    }
    pub fn prompt_height(&self) -> (Pixels, Pixels) {
        let line = match self.state.line.get() {
            0 => 20,
            n => n,
        };
        (
            px(self.state.height.get().max(line) as f32),
            px(line as f32),
        )
    }
    pub fn revision(&self) -> u64 {
        self.raw.borrow().revision
    }
    pub fn recover(&self, revision: u64, text: &str) -> bool {
        let mut d = self.raw.borrow_mut();
        if revision == 0
            || revision != d.revision
            || !d.editable()
            || d.field()
            || d.marked.is_some()
            || (d.mode != 1 && !d.text.is_empty())
            || text.is_empty()
            || text.contains('\0')
        {
            return false;
        }
        let end = d.text.len();
        d.select(0, end);
        d.insert(text);
        self.state.changed(true);
        true
    }
    pub fn selection(&self) -> Option<Range<usize>> {
        let d = self.raw.borrow();
        (d.marked.is_none() && !d.range().is_empty()).then(|| d.range())
    }
    pub fn append_context(&self, text: &str) -> bool {
        let mut d = self.raw.borrow_mut();
        if d.mode != 3 || d.marked.is_some() || text.is_empty() {
            return false;
        }
        let end = d.text.len();
        d.select(end, end);
        d.insert(text);
        self.state.changed(true);
        true
    }
    pub fn draft_stamp(&self) -> u64 {
        let d = self.raw.borrow();
        if d.mode == 3 && d.marked.is_none() && self.state.focused.get() {
            d.stamp
        } else {
            0
        }
    }
    pub fn insert(&self, stamp: u64, words: &str) -> bool {
        if stamp == 0 || stamp != self.draft_stamp() || words.is_empty() || words.contains('\0') {
            return false;
        }
        self.raw.borrow_mut().insert(words);
        self.state.changed(true);
        true
    }
    #[cfg(feature = "voice-demo")]
    pub fn dictate(&self, stamp: u64, words: &str) -> bool {
        let d = self.raw.borrow();
        let mut value = String::from(words);
        if d.range().is_empty() {
            if d.text[..d.caret].ends_with(char::is_alphanumeric)
                && words.starts_with(char::is_alphanumeric)
            {
                value.insert(0, ' ');
            }
            if d.text[d.caret..].starts_with(char::is_alphanumeric)
                && words.ends_with(char::is_alphanumeric)
            {
                value.push(' ');
            }
        }
        drop(d);
        self.insert(stamp, &value)
    }
    pub fn line(&self) -> usize {
        self.raw.borrow().position().0
    }
    pub fn column(&self) -> usize {
        self.raw.borrow().position().1
    }
    pub fn jump(&self, line: usize) -> bool {
        self.raw.borrow_mut().jump(line)
    }
    pub fn jump_to(&self, line: usize, column: usize) -> bool {
        self.raw.borrow_mut().jump_to(line, column)
    }
    pub fn cursor(&self) -> usize {
        self.raw.borrow().cursor()
    }
    pub fn review(&self, review: crate::project::Review, cx: &mut App) {
        self.set(&review.text, 2, 0, "", cx);
        self.raw.borrow_mut().review_marks = review.marks;
    }
    pub fn set(&self, text: &str, mode: i32, cursor: usize, key: &str, _: &mut App) {
        self.raw.borrow_mut().load(key, mode, text, cursor);
    }
    pub fn forget(&self, key: &str) {
        self.raw.borrow_mut().forget(key)
    }
    pub fn select_all(&self) {
        let len = self.raw.borrow().text.len();
        self.raw.borrow_mut().select(0, len);
    }
}

pub struct Transcript {
    pub view: Entity<Pane>,
    pub raw: Rc<RefCell<Document>>,
    pub links: Rc<Signal<Vec<String>>>,
    state: Rc<State>,
}
impl Transcript {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        let Editor {
            view, raw, state, ..
        } = Editor::new(window, cx);
        raw.borrow_mut().mode = 13;
        Self {
            view,
            raw,
            links: state.links.clone(),
            state,
        }
    }
    pub fn focused(&self, w: &Window, cx: &App) -> bool {
        self.view.focus_handle(cx).is_focused(w)
    }
    pub fn set(&self, key: &str, blocks: &[Block]) {
        let mut text = String::new();
        let mut spans = vec![];
        let mut messages = vec![];
        for block in blocks {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            if let Some(href) = &block.href {
                text.push_str(&block.label);
                text.push(' ');
                let start = text.len();
                text.push_str("Copy code");
                spans.push(Span {
                    prompt: block.kind == Kind::Prompt,
                    range: start..text.len(),
                    style: 0,
                    link: Some(href.clone()),
                });
                text.push('\n');
            }
            let extra = match block.kind {
                Kind::Heading | Kind::Head | Kind::Label => BOLD,
                Kind::Code | Kind::Table => CODE,
                _ => 0,
            };
            let body = text.len();
            for run in &block.runs {
                let start = text.len();
                text.push_str(&run.text);
                spans.push(Span {
                    prompt: block.kind == Kind::Prompt,
                    range: start..text.len(),
                    style: run.style | extra,
                    link: run.href.clone(),
                });
            }
            if !matches!(block.kind, Kind::Head | Kind::Label | Kind::Rule) && body < text.len() {
                messages.push((body..text.len(), block.kind == Kind::Prompt));
            }
        }
        *self.state.messages.borrow_mut() = messages;
        *self.state.spans.borrow_mut() = spans;
        let mut d = self.raw.borrow_mut();
        let switched = d.key != key;
        if switched {
            d.key = key.to_owned();
            d.select(0, 0);
            self.state.following.set(true);
        }
        if switched || d.text != text {
            d.text = text;
            d.revision += 1;
            let clamp = |i: usize| d.text.floor_char_boundary(i.min(d.text.len()));
            let (a, b) = (clamp(d.anchor), clamp(d.caret));
            d.anchor = a;
            d.caret = b;
            if self.state.following.get() && !self.state.searching.get() && a == b {
                d.scroll = usize::MAX;
                d.reveal = false;
            }
        }
    }
    pub fn searching(&self, yes: bool) {
        self.state.searching.set(yes)
    }
    pub fn find_message(&self, query: &str, ordinal: usize) -> (usize, usize) {
        let mut d = self.raw.borrow_mut();
        let mut count = 0;
        let mut current = 0;
        let selection = d.range();
        let mut choice = None;
        for (range, prompt) in self.state.messages.borrow().iter() {
            for hit in model::matches(&d.text[range.clone()], query) {
                count += 1;
                let hit = (range.start + hit.start)..(range.start + hit.end);
                if ordinal == 0 && hit == selection {
                    current = count;
                } else if ordinal == count || (ordinal == usize::MAX && *prompt && choice.is_none())
                {
                    current = count;
                    choice = Some(hit);
                }
            }
        }
        if let Some(hit) = choice {
            d.select(hit.start, hit.end);
        }
        (count, current)
    }
    pub fn find_prompt(&self, query: &str) -> (usize, usize) {
        let mut d = self.raw.borrow_mut();
        let hits = model::matches(&d.text, query);
        let spans = self.state.spans.borrow();
        let mut prompts = spans.iter().filter(|s| s.prompt).peekable();
        for (n, hit) in hits.iter().enumerate() {
            while prompts.peek().is_some_and(|s| s.range.end <= hit.start) {
                prompts.next();
            }
            if prompts
                .peek()
                .is_some_and(|s| s.range.start <= hit.start && hit.end <= s.range.end)
            {
                d.select(hit.start, hit.end);
                return (hits.len(), n + 1);
            }
        }
        (hits.len(), 0)
    }
    pub fn follow(&self) {
        self.state.following.set(true);
        self.raw.borrow_mut().select(0, 0);
    }
    pub fn start(&self) {
        self.state.following.set(false);
        let mut d = self.raw.borrow_mut();
        d.select(0, 0);
        d.scroll = 0;
        d.reveal = false;
    }
    pub fn latest(&self) {
        self.follow();
        let mut d = self.raw.borrow_mut();
        d.scroll = usize::MAX;
        d.reveal = false;
    }
    pub fn step(&self, forward: bool) -> bool {
        let mut d = self.raw.borrow_mut();
        let r = d.range();
        let spans = self.state.spans.borrow();
        let mut links = spans.iter().filter(|s| s.link.is_some());
        let next = if forward {
            links.find(|s| s.range.start >= r.end)
        } else {
            links.rfind(|s| s.range.end <= r.start)
        };
        if let Some(s) = next {
            d.select(s.range.start, s.range.end);
            true
        } else {
            false
        }
    }
    pub fn enter(&self, forward: bool) {
        let i = if forward {
            0
        } else {
            self.raw.borrow().text.len()
        };
        self.raw.borrow_mut().select(i, i);
        self.step(forward);
    }
    pub fn activate(&self) -> bool {
        let range = self.raw.borrow().range();
        if let Some(url) = self
            .state
            .spans
            .borrow()
            .iter()
            .find(|s| s.range == range)
            .and_then(|s| s.link.clone())
        {
            self.links.send(vec![url]);
            true
        } else {
            false
        }
    }
}

pub fn message_count(text: &str, query: &str) -> usize {
    model::matches(text, query).len()
}

pub fn matching_lines(text: &str, query: &str, out: &mut [usize]) -> usize {
    let mut offset = 0;
    let mut cursor = 0;
    let mut count = 0;
    for range in model::lines(text) {
        if count == out.len() {
            break;
        }
        if let Some(hit) = model::matches(&text[range.clone()], query).first() {
            let start = range.start + hit.start;
            offset += text[cursor..start].encode_utf16().count();
            cursor = start;
            out[count] = offset;
            count += 1;
        }
    }
    count
}
