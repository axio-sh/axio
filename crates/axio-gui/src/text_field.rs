//! A single-line text field on GPUI's platform text input, so input
//! methods and dead keys work: the platform asks for and replaces text in
//! UTF-16 ranges and marks the text it is still composing, which the field
//! underlines.
//!
//! The field has the `TextField` key context, and `TextField composing`
//! while marked text exists; its keys are commands in the shared table
//! (`keys::commands`), so a user can rebind them. While composing, Enter
//! and Escape finish or drop the composition rather than reaching the view
//! around the field.
//!
//! Styling (font, size, padding) comes from the element around it; the
//! field fills its width and is one line tall.

use crate::keys;
use crate::theme::Theme;
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, Hsla,
    InspectorElementId, LayoutId, MouseButton, MouseDownEvent, PaintQuad, Pixels, Role, ShapedLine,
    SharedString, Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div,
    fill, point, prelude::*, px, relative, size,
};
use std::ops::Range;
use std::panic::Location;

actions!(
    text_field,
    [
        Left,
        Right,
        SelectLeft,
        SelectRight,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        SelectAll,
        Backspace,
        Delete,
        DeleteWordBack,
        DeleteToStart,
        Copy,
        Cut,
        Paste,
        /// Keep the text being composed as it stands.
        CommitComposition,
        /// Drop the text being composed.
        CancelComposition,
    ]
);

/// How many characters a field holds unless told otherwise.
const MAX_CHARS: usize = 1_000;

pub enum TextFieldEvent {
    Changed,
}

/// What the last paint laid out, for the platform's questions about where
/// text is on screen.
struct Layout {
    /// `None` while the placeholder shows.
    line: Option<ShapedLine>,
    bounds: Bounds<Pixels>,
}

pub struct TextField {
    focus: FocusHandle,
    text: String,
    /// In bytes; the caret is its end, or its start when `reversed`.
    selection: Range<usize>,
    reversed: bool,
    /// The text an input method is composing, in bytes.
    marked: Option<Range<usize>>,
    label: SharedString,
    placeholder: SharedString,
    max_chars: usize,
    scroll_x: Pixels,
    last: Option<Layout>,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextField {
    /// `label` names the field for screen readers; `placeholder` shows
    /// while it is empty.
    pub fn new(
        label: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<TextField>,
    ) -> TextField {
        TextField {
            focus: cx.focus_handle(),
            text: String::new(),
            selection: 0..0,
            reversed: false,
            marked: None,
            label: label.into(),
            placeholder: placeholder.into(),
            max_chars: MAX_CHARS,
            scroll_x: px(0.),
            last: None,
        }
    }

    /// Caps the length; typing and pasting past it is cut off.
    pub fn with_max_chars(mut self, max_chars: usize) -> TextField {
        self.max_chars = max_chars;
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<TextField>) {
        self.marked = None;
        self.replace(0..self.text.len(), text, cx);
        self.move_to(self.text.len(), cx);
    }

    pub fn is_composing(&self) -> bool {
        self.marked.is_some()
    }

    /// The selection in bytes, and whether the caret is at its start.
    pub fn selection(&self) -> (Range<usize>, bool) {
        (self.selection.clone(), self.reversed)
    }

    fn cursor(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    fn move_to(&mut self, at: usize, cx: &mut Context<TextField>) {
        self.selection = at..at;
        self.reversed = false;
        cx.notify();
    }

    fn select_to(&mut self, at: usize, cx: &mut Context<TextField>) {
        if self.reversed {
            self.selection.start = at;
        } else {
            self.selection.end = at;
        }
        if self.selection.end < self.selection.start {
            self.reversed = !self.reversed;
            self.selection = self.selection.end..self.selection.start;
        }
        cx.notify();
    }

    /// Puts `new` in place of `range`: line breaks and tabs become spaces,
    /// other control characters go, and the cap cuts the rest. Returns
    /// where the new text now is.
    fn replace(
        &mut self,
        range: Range<usize>,
        new: &str,
        cx: &mut Context<TextField>,
    ) -> Range<usize> {
        let kept = self.text.chars().count() - self.text[range.clone()].chars().count();
        let room = self.max_chars.saturating_sub(kept);
        let new: String = new
            .chars()
            .filter_map(|c| match c {
                '\n' | '\r' | '\t' => Some(' '),
                c if c.is_control() => None,
                c => Some(c),
            })
            .take(room)
            .collect();
        let at = range.start;
        if self.text[range.clone()] != new {
            self.text.replace_range(range, &new);
            cx.emit(TextFieldEvent::Changed);
        }
        cx.notify();
        at..at + new.len()
    }

    /// Replaces the selection, or deletes from the caret to `to` when
    /// nothing is selected.
    fn delete_to(&mut self, to: usize, window: &mut Window, cx: &mut Context<TextField>) {
        if self.selection.is_empty() {
            self.select_to(to, cx);
        }
        self.marked = None;
        self.replace_text_in_range(None, "", window, cx);
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<TextField>) {
        let to = if self.selection.is_empty() {
            previous(&self.text, self.cursor())
        } else {
            self.selection.start
        };
        self.move_to(to, cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<TextField>) {
        let to = if self.selection.is_empty() {
            next(&self.text, self.cursor())
        } else {
            self.selection.end
        };
        self.move_to(to, cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<TextField>) {
        if !self.selection.is_empty() {
            let text = self.text[self.selection.clone()].to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<TextField>) {
        if !self.selection.is_empty() {
            self.copy(&Copy, window, cx);
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn paste_clipboard(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<TextField>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn commit(&mut self, _: &CommitComposition, window: &mut Window, cx: &mut Context<TextField>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn cancel(&mut self, _: &CancelComposition, window: &mut Window, cx: &mut Context<TextField>) {
        if let Some(marked) = self.marked.take() {
            let at = self.replace(marked, "", cx).start;
            self.move_to(at, cx);
            window.notify_text_input_changed(&self.focus);
        }
    }

    fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<TextField>,
    ) {
        window.focus(&self.focus, cx);
        let at = self.index_for_x(event.position.x);
        if event.modifiers.shift {
            self.select_to(at, cx);
        } else {
            self.move_to(at, cx);
        }
    }

    fn index_for_x(&self, x: Pixels) -> usize {
        match &self.last {
            Some(Layout {
                line: Some(line),
                bounds,
            }) => line.closest_index_for_x(x - bounds.left() + self.scroll_x),
            _ => 0,
        }
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        from_utf16(&self.text, range.start)..from_utf16(&self.text, range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        to_utf16(&self.text, range.start)..to_utf16(&self.text, range.end)
    }
}

fn previous(text: &str, at: usize) -> usize {
    text[..at].char_indices().next_back().map_or(0, |(i, _)| i)
}

fn next(text: &str, at: usize) -> usize {
    text[at..].chars().next().map_or(at, |c| at + c.len_utf8())
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The start of the word before `at`, past any spaces and punctuation.
fn word_left(text: &str, at: usize) -> usize {
    let mut to = at;
    let mut in_word = false;
    for (i, c) in text[..at].char_indices().rev() {
        if is_word(c) {
            in_word = true;
        } else if in_word {
            break;
        }
        to = i;
    }
    to
}

/// The end of the word after `at`, past any spaces and punctuation.
fn word_right(text: &str, at: usize) -> usize {
    let mut in_word = false;
    for (i, c) in text[at..].char_indices() {
        if is_word(c) {
            in_word = true;
        } else if in_word {
            return at + i;
        }
    }
    text.len()
}

fn to_utf16(text: &str, byte: usize) -> usize {
    text[..byte].encode_utf16().count()
}

/// The byte where UTF-16 offset `unit` falls, rounded up to a whole
/// character.
fn from_utf16(text: &str, unit: usize) -> usize {
    let mut units = 0;
    for (i, c) in text.char_indices() {
        if units >= unit {
            return i;
        }
        units += c.len_utf16();
    }
    text.len()
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range);
        *adjusted = Some(self.range_to_utf16(&range));
        Some(self.text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selection),
            reversed: self.reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A key's own control character, as some systems send for Enter
        // or Tab, is not text.
        if !text.is_empty() && text.chars().all(char::is_control) {
            return;
        }
        let range = range
            .map(|r| self.range_from_utf16(&r))
            .or_else(|| self.marked.take())
            .unwrap_or_else(|| self.selection.clone());
        self.marked = None;
        let end = self.replace(range, text, cx).end;
        self.move_to(end, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|r| self.range_from_utf16(&r))
            .or_else(|| self.marked.take())
            .unwrap_or_else(|| self.selection.clone());
        let new = self.replace(range, text, cx);
        self.marked = (!new.is_empty()).then(|| new.clone());
        let inserted = &self.text[new.clone()];
        self.selection = match selected {
            Some(s) => {
                new.start + from_utf16(inserted, s.start)..new.start + from_utf16(inserted, s.end)
            }
            None => new.end..new.end,
        };
        self.reversed = false;
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range);
        let x = |at: usize| match self.last.as_ref().and_then(|l| l.line.as_ref()) {
            Some(line) => bounds.left() + line.x_for_index(at) - self.scroll_x,
            None => bounds.left(),
        };
        Some(Bounds::from_corners(
            point(x(range.start), bounds.top()),
            point(x(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        at: gpui::Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last.as_ref()?.bounds;
        if !bounds.contains(&at) {
            return None;
        }
        Some(to_utf16(&self.text, self.index_for_x(at.x)))
    }
}

impl Render for TextField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::get(cx).colors;
        let mut context = keys::key_context(Some("TextField"), cx);
        if self.marked.is_some() {
            context.add("composing");
        }
        div()
            .id(("text-field", cx.entity_id().as_u64() as usize))
            .key_context(context)
            .track_focus(&self.focus)
            .role(Role::TextInput)
            .aria_label(self.label.clone())
            .aria_value(self.text.clone())
            .aria_placeholder(self.placeholder.clone())
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(|f, _: &SelectLeft, _, cx| {
                f.select_to(previous(&f.text, f.cursor()), cx)
            }))
            .on_action(
                cx.listener(|f, _: &SelectRight, _, cx| f.select_to(next(&f.text, f.cursor()), cx)),
            )
            .on_action(
                cx.listener(|f, _: &WordLeft, _, cx| f.move_to(word_left(&f.text, f.cursor()), cx)),
            )
            .on_action(
                cx.listener(|f, _: &WordRight, _, cx| {
                    f.move_to(word_right(&f.text, f.cursor()), cx)
                }),
            )
            .on_action(cx.listener(|f, _: &SelectWordLeft, _, cx| {
                f.select_to(word_left(&f.text, f.cursor()), cx)
            }))
            .on_action(cx.listener(|f, _: &SelectWordRight, _, cx| {
                f.select_to(word_right(&f.text, f.cursor()), cx)
            }))
            .on_action(cx.listener(|f, _: &Home, _, cx| f.move_to(0, cx)))
            .on_action(cx.listener(|f, _: &End, _, cx| f.move_to(f.text.len(), cx)))
            .on_action(cx.listener(|f, _: &SelectHome, _, cx| f.select_to(0, cx)))
            .on_action(cx.listener(|f, _: &SelectEnd, _, cx| f.select_to(f.text.len(), cx)))
            .on_action(cx.listener(|f, _: &SelectAll, _, cx| {
                f.move_to(0, cx);
                f.select_to(f.text.len(), cx);
            }))
            .on_action(cx.listener(|f, _: &Backspace, window, cx| {
                f.delete_to(previous(&f.text, f.cursor()), window, cx)
            }))
            .on_action(cx.listener(|f, _: &Delete, window, cx| {
                f.delete_to(next(&f.text, f.cursor()), window, cx)
            }))
            .on_action(cx.listener(|f, _: &DeleteWordBack, window, cx| {
                f.delete_to(word_left(&f.text, f.cursor()), window, cx)
            }))
            .on_action(cx.listener(|f, _: &DeleteToStart, window, cx| f.delete_to(0, window, cx)))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste_clipboard))
            .on_action(cx.listener(Self::commit))
            .on_action(cx.listener(Self::cancel))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .cursor(CursorStyle::IBeam)
            .w_full()
            .child(TextLine {
                field: cx.entity(),
                text: colors.text,
                muted: colors.muted,
                accent: colors.accent,
            })
    }
}

/// The field's line of text, its selection and caret, and where the
/// platform's text input is attached.
struct TextLine {
    field: Entity<TextField>,
    text: Hsla,
    muted: Hsla,
    accent: Hsla,
}

struct Prepainted {
    line: ShapedLine,
    empty: bool,
    scroll: Pixels,
    selection: Option<PaintQuad>,
    caret: Option<PaintQuad>,
}

impl IntoElement for TextLine {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for TextLine {
    type RequestLayoutState = ();
    type PrepaintState = Prepainted;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepainted {
        let field = self.field.read(cx);
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let empty = field.text.is_empty();
        let (content, runs) = if empty {
            let placeholder = field.placeholder.clone();
            let run = TextRun {
                color: self.muted,
                ..style.to_run(placeholder.len())
            };
            (placeholder, vec![run])
        } else {
            let base = TextRun {
                color: self.text,
                ..style.to_run(0)
            };
            let underline = UnderlineStyle {
                thickness: px(1.),
                color: Some(self.text),
                wavy: false,
            };
            let marked = field.marked.clone().unwrap_or(0..0);
            let runs = [
                (0..marked.start, None),
                (marked.clone(), Some(underline)),
                (marked.end..field.text.len(), None),
            ]
            .into_iter()
            .filter(|(range, _)| !range.is_empty())
            .map(|(range, underline)| TextRun {
                len: range.len(),
                underline,
                ..base.clone()
            })
            .collect();
            (SharedString::from(field.text.clone()), runs)
        };
        let line = window
            .text_system()
            .shape_line(content, font_size, &runs, None);

        let caret_width = window.rem_size() * 0.1;
        let x = |at: usize| if empty { px(0.) } else { line.x_for_index(at) };
        let caret = x(field.cursor());
        let width = bounds.size.width;
        // Keep the caret in view when the text is wider than the field.
        let scroll = if line.width + caret_width <= width {
            px(0.)
        } else if caret < field.scroll_x {
            caret
        } else if caret + caret_width > field.scroll_x + width {
            caret + caret_width - width
        } else {
            field.scroll_x
        };
        let left = bounds.left() - scroll;
        let selection = (!field.selection.is_empty()).then(|| {
            fill(
                Bounds::from_corners(
                    point(left + x(field.selection.start), bounds.top()),
                    point(left + x(field.selection.end), bounds.bottom()),
                ),
                self.accent.alpha(0.3),
            )
        });
        let caret = (field.selection.is_empty() && field.focus.is_focused(window)).then(|| {
            fill(
                Bounds::new(
                    point(left + caret, bounds.top()),
                    size(caret_width, bounds.size.height),
                ),
                self.accent,
            )
        });
        Prepainted {
            line,
            empty,
            scroll,
            selection,
            caret,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepainted: &mut Prepainted,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.field.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.field.clone()),
            cx,
        );
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(selection) = prepainted.selection.take() {
                window.paint_quad(selection);
            }
            let origin = point(bounds.left() - prepainted.scroll, bounds.top());
            let line_height = window.line_height();
            prepainted
                .line
                .paint(origin, line_height, TextAlign::Left, None, window, cx)
                .ok();
            if let Some(caret) = prepainted.caret.take() {
                window.paint_quad(caret);
            }
        });
        let line = (!prepainted.empty).then(|| prepainted.line.clone());
        let scroll = prepainted.scroll;
        self.field.update(cx, |field, _| {
            field.scroll_x = scroll;
            field.last = Some(Layout { line, bounds });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Mode;
    use gpui::{TestAppContext, VisualTestContext};

    #[test]
    fn words_end_at_spaces_and_punctuation() {
        let text = "open the_file, now";
        assert_eq!(word_right(text, 0), 4);
        assert_eq!(word_right(text, 4), 13);
        assert_eq!(word_right(text, 13), text.len());
        assert_eq!(word_left(text, text.len()), 15);
        assert_eq!(word_left(text, 15), 5);
        assert_eq!(word_left(text, 3), 0);
    }

    #[test]
    fn utf16_offsets_count_surrogate_pairs() {
        let text = "a😀é";
        assert_eq!(to_utf16(text, 1), 1);
        assert_eq!(to_utf16(text, 5), 3);
        assert_eq!(to_utf16(text, text.len()), 4);
        assert_eq!(from_utf16(text, 3), 5);
        // Half a pair rounds up to the whole character.
        assert_eq!(from_utf16(text, 2), 5);
        assert_eq!(from_utf16(text, 9), text.len());
    }

    struct Host {
        field: Entity<TextField>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(300.)).child(self.field.clone())
        }
    }

    fn open(cx: &mut TestAppContext, max: usize) -> (Entity<TextField>, &mut VisualTestContext) {
        cx.update(|cx| {
            cx.set_global(Theme::new(Mode::Light));
            keys::init(None, cx);
        });
        let (host, cx) = cx.add_window_view(|window, cx| {
            let field = cx.new(|cx| TextField::new("Search", "Type here", cx).with_max_chars(max));
            window.focus(&field.focus_handle(cx), cx);
            Host { field }
        });
        cx.run_until_parked();
        let field = host.read_with(&*cx, |host, _| host.field.clone());
        (field, cx)
    }

    fn state(field: &Entity<TextField>, cx: &mut VisualTestContext) -> (String, Range<usize>) {
        field.read_with(&*cx, |f, _| (f.text.clone(), f.selection.clone()))
    }

    /// Runs `f` as the platform's input method would, on the field.
    fn ime<R>(
        field: &Entity<TextField>,
        cx: &mut VisualTestContext,
        f: impl FnOnce(&mut TextField, &mut Window, &mut Context<TextField>) -> R,
    ) -> R {
        let r = cx.update(|window, cx| field.update(cx, |field, cx| f(field, window, cx)));
        cx.run_until_parked();
        r
    }

    #[gpui::test]
    fn typing_moves_and_deletes_by_keyboard(cx: &mut TestAppContext) {
        let (field, cx) = open(cx, MAX_CHARS);
        cx.simulate_keystrokes("h e l l o space b i g space w o r l d");
        assert_eq!(state(&field, cx), ("hello big world".into(), 15..15));
        let word_left = if cfg!(target_os = "macos") {
            "alt-left"
        } else {
            "ctrl-left"
        };
        let delete_word = if cfg!(target_os = "macos") {
            "alt-backspace"
        } else {
            "ctrl-backspace"
        };
        cx.simulate_keystrokes(word_left);
        assert_eq!(state(&field, cx).1, 10..10);
        cx.simulate_keystrokes("left shift-left shift-left");
        assert_eq!(state(&field, cx).1, 7..9);
        cx.simulate_keystrokes("backspace");
        assert_eq!(state(&field, cx), ("hello b world".into(), 7..7));
        cx.simulate_keystrokes(delete_word);
        assert_eq!(state(&field, cx), ("hello  world".into(), 6..6));
        cx.simulate_keystrokes("home delete end");
        assert_eq!(state(&field, cx), ("ello  world".into(), 11..11));
        cx.simulate_keystrokes("secondary-a");
        assert_eq!(state(&field, cx).1, 0..11);
        cx.simulate_input("x");
        assert_eq!(state(&field, cx), ("x".into(), 1..1));
        // Enter is not text in a single-line field.
        cx.simulate_keystrokes("enter");
        assert_eq!(state(&field, cx).0, "x");
    }

    #[gpui::test]
    fn paste_is_one_line_and_capped(cx: &mut TestAppContext) {
        let (field, cx) = open(cx, 10);
        cx.update(|_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string("one\ntwo\tthree".into()))
        });
        cx.simulate_keystrokes("secondary-v");
        assert_eq!(state(&field, cx), ("one two th".into(), 10..10));
        cx.simulate_input("x");
        assert_eq!(state(&field, cx).0, "one two th", "full");
        cx.simulate_keystrokes("secondary-a secondary-x");
        assert_eq!(state(&field, cx).0, "");
        let pasted = cx.update(|_, cx| cx.read_from_clipboard().and_then(|i| i.text()));
        assert_eq!(pasted.as_deref(), Some("one two th"));
    }

    #[gpui::test]
    fn an_input_method_composes_in_utf16_over_non_ascii_text(cx: &mut TestAppContext) {
        let (field, cx) = open(cx, MAX_CHARS);
        ime(&field, cx, |f, w, cx| {
            f.replace_text_in_range(None, "é", w, cx)
        });
        // Kana as the reading is typed, then the kanji chosen for it.
        ime(&field, cx, |f, w, cx| {
            f.replace_and_mark_text_in_range(None, "か", Some(1..1), w, cx)
        });
        ime(&field, cx, |f, w, cx| {
            f.replace_and_mark_text_in_range(None, "かん", Some(2..2), w, cx)
        });
        assert_eq!(
            ime(&field, cx, |f, w, cx| f.marked_text_range(w, cx)),
            Some(1..3)
        );
        assert!(field.read_with(&*cx, |f, _| f.is_composing()));
        ime(&field, cx, |f, w, cx| {
            f.replace_and_mark_text_in_range(None, "漢", Some(0..1), w, cx)
        });
        assert_eq!(state(&field, cx), ("é漢".into(), 2..5));
        ime(&field, cx, |f, w, cx| {
            f.replace_text_in_range(None, "漢字", w, cx)
        });
        assert_eq!(state(&field, cx), ("é漢字".into(), 8..8));
        assert!(!field.read_with(&*cx, |f, _| f.is_composing()));
        let selected = ime(&field, cx, |f, w, cx| f.selected_text_range(false, w, cx)).unwrap();
        assert_eq!(selected.range, 3..3);
        // An explicit range, as an input method's reconversion sends.
        ime(&field, cx, |f, w, cx| {
            f.replace_and_mark_text_in_range(Some(1..2), "かん", None, w, cx)
        });
        assert_eq!(state(&field, cx).0, "éかん字");
        assert_eq!(
            ime(&field, cx, |f, w, cx| f.marked_text_range(w, cx)),
            Some(1..3)
        );
        ime(&field, cx, |f, w, cx| f.unmark_text(w, cx));
        assert!(!field.read_with(&*cx, |f, _| f.is_composing()));
    }

    #[gpui::test]
    fn emoji_are_two_utf16_units(cx: &mut TestAppContext) {
        let (field, cx) = open(cx, MAX_CHARS);
        ime(&field, cx, |f, w, cx| {
            f.replace_text_in_range(None, "a😀b", w, cx)
        });
        let mut adjusted = None;
        let text = ime(&field, cx, |f, w, cx| {
            f.text_for_range(1..3, &mut adjusted, w, cx)
        });
        assert_eq!(text.as_deref(), Some("😀"));
        assert_eq!(adjusted, Some(1..3));
        cx.simulate_keystrokes("left backspace");
        assert_eq!(state(&field, cx), ("ab".into(), 1..1));
    }

    #[gpui::test]
    fn escape_drops_what_is_being_composed(cx: &mut TestAppContext) {
        let (field, cx) = open(cx, MAX_CHARS);
        cx.simulate_input("a");
        ime(&field, cx, |f, w, cx| {
            f.replace_and_mark_text_in_range(None, "´", None, w, cx)
        });
        assert_eq!(state(&field, cx).0, "a´");
        cx.simulate_keystrokes("escape");
        assert_eq!(state(&field, cx), ("a".into(), 1..1));
        assert!(!field.read_with(&*cx, |f, _| f.is_composing()));
    }
}
