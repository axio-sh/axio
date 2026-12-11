//! The composer's editable text and its platform input handler.

use crate::theme::Theme;
use gpui::{
    Bounds, ClipboardItem, Context, CursorStyle, ElementInputHandler, EntityInputHandler,
    FocusHandle, HighlightStyle, KeyDownEvent, MouseButton, Pixels, Point, Role, ScrollHandle,
    StyledText, TextLayout, UTF16Selection, UnderlineStyle, Window, canvas, div, fill, prelude::*,
    px, relative, size,
};
use std::ops::Range;

pub(crate) struct Prompt {
    pub focus: FocusHandle,
    pub text: String,
    anchor: usize,
    caret: usize,
    marked: Option<Range<usize>>,
    layout: Option<TextLayout>,
    selecting: bool,
    scroll: ScrollHandle,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
}

struct Snapshot {
    text: String,
    anchor: usize,
    caret: usize,
}

impl Prompt {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            text: String::new(),
            anchor: 0,
            caret: 0,
            marked: None,
            layout: None,
            selecting: false,
            scroll: ScrollHandle::new(),
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub fn ready(&self) -> bool {
        self.marked.is_none() && !self.text.trim().is_empty()
    }

    pub fn clear(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.text.clear();
        self.marked = None;
        self.undo.clear();
        self.redo.clear();
        self.select(0, false, window, cx);
        window.notify_text_input_changed(&self.focus);
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn select(&mut self, at: usize, extend: bool, window: &Window, cx: &mut Context<Self>) {
        self.caret = at;
        if !extend {
            self.anchor = at;
        }
        if at == self.text.len() {
            self.scroll.scroll_to_bottom();
        }
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn byte(&self, units: usize) -> usize {
        let mut consumed = 0;
        for (byte, ch) in self.text.char_indices() {
            consumed += ch.len_utf16();
            if consumed > units {
                return byte;
            }
        }
        self.text.len()
    }

    fn units(&self, byte: usize) -> usize {
        self.text[..byte].encode_utf16().count()
    }

    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Range<usize> {
        let range = range
            .map(|r| self.byte(r.start)..self.byte(r.end))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        if self.marked.is_none() && self.text[range.clone()] != *text {
            if self.undo.len() == 32 {
                self.undo.remove(0);
            }
            self.undo.push(self.snapshot());
            self.redo.clear();
        }
        self.text.replace_range(range.clone(), text);
        self.marked = None;
        self.layout = None;
        let inserted = range.start..range.start + text.len();
        self.select(inserted.end, false, window, cx);
        window.notify_text_input_changed(&self.focus);
        inserted
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            anchor: self.anchor,
            caret: self.caret,
        }
    }

    fn undo(&mut self, forward: bool, window: &Window, cx: &mut Context<Self>) {
        let current = self.snapshot();
        let (from, to) = if forward {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(previous) = from.pop() {
            to.push(current);
            self.text = previous.text;
            self.anchor = previous.anchor;
            self.layout = None;
            self.select(previous.caret, true, window, cx);
            window.notify_text_input_changed(&self.focus);
        }
    }

    fn index(&self, position: Point<Pixels>) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        Some(
            layout
                .index_for_position(position)
                .unwrap_or_else(|at| at)
                .min(self.text.len()),
        )
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let key = stroke.key.as_str();
        let m = stroke.modifiers;
        if self.marked.is_some() {
            return;
        }
        if m.secondary(cx) {
            match key {
                "z" => self.undo(m.shift, window, cx),
                "y" if !cx.platform_info().is_mac() => self.undo(true, window, cx),
                "a" => {
                    self.anchor = 0;
                    self.select(self.text.len(), true, window, cx);
                }
                "c" | "x" => {
                    let range = self.selection();
                    if !range.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            self.text[range].to_owned(),
                        ));
                        if key == "x" {
                            self.replace(None, "", window, cx);
                        }
                    }
                }
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        self.replace(None, &text.replace("\r\n", "\n"), window, cx);
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        let previous = self.text[..self.caret]
            .char_indices()
            .next_back()
            .map_or(0, |(ix, _)| ix);
        let next = self.text[self.caret..]
            .chars()
            .next()
            .map_or(self.caret, |c| self.caret + c.len_utf8());
        let selection = self.selection();
        let at = match key {
            "left" if !m.shift && !selection.is_empty() => selection.start,
            "right" if !m.shift && !selection.is_empty() => selection.end,
            "left" => previous,
            "right" => next,
            "home" => self.text[..self.caret].rfind('\n').map_or(0, |ix| ix + 1),
            "end" => self.text[self.caret..]
                .find('\n')
                .map_or(self.text.len(), |ix| self.caret + ix),
            "up" | "down" => {
                let Some(layout) = &self.layout else { return };
                let Some(mut position) = layout.position_for_index(self.caret) else {
                    return;
                };
                let step = if key == "up" { -0.5 } else { 1.5 };
                position.y += layout.line_height() * step;
                self.index(position).unwrap_or(self.caret)
            }
            "backspace" | "delete" => {
                let range = if selection.is_empty() {
                    if key == "backspace" {
                        previous..self.caret
                    } else {
                        self.caret..next
                    }
                } else {
                    selection
                };
                self.replace(
                    Some(self.units(range.start)..self.units(range.end)),
                    "",
                    window,
                    cx,
                );
                cx.stop_propagation();
                return;
            }
            "enter" if m.shift => {
                self.replace(None, "\n", window, cx);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        self.select(at, m.shift, window, cx);
        cx.stop_propagation();
    }
}

impl EntityInputHandler for Prompt {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.byte(range.start)..self.byte(range.end);
        *actual = Some(self.units(range.start)..self.units(range.end));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let range = self.selection();
        Some(UTF16Selection {
            range: self.units(range.start)..self.units(range.end),
            reversed: self.caret < self.anchor,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.anchor = self.byte(range.start);
        self.select(self.byte(range.end), true, window, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.units(self.text.len()))
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|r| self.units(r.start)..self.units(r.end))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(range, text, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let inserted = self.replace(range, text, window, cx);
        if let Some(selected) = selected {
            let start = self.units(inserted.start);
            let end = self.units(inserted.end);
            self.anchor = self.byte((start + selected.start).min(end));
            self.select(self.byte((start + selected.end).min(end)), true, window, cx);
        }
        self.marked = (!inserted.is_empty()).then_some(inserted);
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let start = layout.position_for_index(self.byte(range.start))?;
        let end = layout.position_for_index(self.byte(range.end))?;
        Some(Bounds::new(
            start,
            size((end.x - start.x).max(px(1.)), layout.line_height()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.index(position).map(|byte| self.units(byte))
    }
}

impl Render for Prompt {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let accent = theme.colors.accent;
        let empty = self.text.is_empty();
        let focused = self.focus.is_focused(window);
        let display_text = if empty {
            "Write a message".to_owned()
        } else {
            self.text.clone() + " "
        };
        let selected = self.selection();
        let highlights = if let Some(marked) = &self.marked {
            Some((
                marked.clone(),
                HighlightStyle {
                    underline: Some(UnderlineStyle {
                        color: Some(accent),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..Default::default()
                },
            ))
        } else {
            (!selected.is_empty() && focused).then_some((
                selected,
                HighlightStyle {
                    background_color: Some(accent.opacity(0.24)),
                    ..Default::default()
                },
            ))
        };
        let display = StyledText::new(display_text).with_highlights(highlights);
        let layout = display.layout().clone();
        let entity = cx.entity();
        let caret = self.caret;
        let focus = self.focus.clone();
        let editor = canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                if focus.is_focused(window)
                    && let Some(at) = layout.position_for_index(caret)
                {
                    window.paint_quad(fill(
                        Bounds::new(at, size(px(1.), layout.line_height())),
                        accent,
                    ));
                }
                let _ = entity.update(cx, |prompt, _| prompt.layout = Some(layout));
            },
        );
        let accessible_text = self.text.clone();
        div()
            .id("message")
            .role(Role::MultilineTextInput)
            .aria_label("Message")
            .aria_value(self.text.clone())
            .aria_placeholder("Write a message")
            .aria_description("Enter sends. Shift Enter inserts a new line.")
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .w_full()
            .min_h(theme.space.prompt_min)
            .max_h(theme.space.prompt_height)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(theme.space.sm)
            .rounded(theme.space.radius)
            .border_1()
            .border_color(theme.colors.border.opacity(0.))
            .focus(move |style| style.border_color(accent))
            .font_family(theme.font.sans.clone())
            .text_size(theme.font.body)
            .line_height(relative(theme.font.line))
            .text_color(if empty {
                theme.colors.muted
            } else {
                theme.colors.text
            })
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|prompt, event: &gpui::MouseDownEvent, window, cx| {
                    prompt.focus.focus(window, cx);
                    prompt.selecting = true;
                    if let Some(at) = prompt.index(event.position) {
                        prompt.select(at, event.modifiers.shift, window, cx);
                    }
                }),
            )
            .on_mouse_move(
                cx.listener(|prompt, event: &gpui::MouseMoveEvent, window, cx| {
                    if prompt.selecting
                        && event.pressed_button == Some(MouseButton::Left)
                        && let Some(at) = prompt.index(event.position)
                    {
                        prompt.select(at, true, window, cx);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|prompt, _, _, _| prompt.selecting = false),
            )
            .a11y_synthetic_children(move |builder| {
                fn empty_like<T: Default>(_: &T) -> T {
                    T::default()
                }
                for (line, value) in accessible_text.split_inclusive('\n').enumerate() {
                    let id = builder.synthetic_node_id(line);
                    let mut run = empty_like(builder.parent_node());
                    run.set_role(Role::TextRun);
                    run.set_character_lengths(
                        value
                            .chars()
                            .map(|c| c.len_utf8() as u8)
                            .collect::<Vec<_>>(),
                    );
                    run.set_value(value);
                    builder.push_child(id, run);
                }
            })
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(display)
                    .child(editor.absolute().top_0().left_0().size_full()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    async fn composing_and_undoing_preserves_unicode_and_lines(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::new(crate::theme::Mode::Light)));
        let window = cx
            .update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(Prompt::new)))
            .await
            .unwrap();
        let mut cx = gpui::VisualTestContext::from_window(window.into(), cx);
        let prompt = window.root(&mut cx).unwrap();
        cx.update(|window, cx| {
            prompt.update(cx, |prompt, cx| {
                prompt.replace_text_in_range(None, "🪷\n", window, cx);
                prompt.replace_and_mark_text_in_range(None, "ni", None, window, cx);
                assert!(!prompt.ready());
                prompt.replace_and_mark_text_in_range(None, "你", Some(1..1), window, cx);
                assert_eq!(prompt.marked_text_range(window, cx), Some(3..4));
                prompt.replace_text_in_range(None, "你好", window, cx);
                assert_eq!(prompt.text, "🪷\n你好");
                assert!(prompt.ready());
                prompt.undo(false, window, cx);
                assert_eq!(prompt.text, "🪷\n");
                prompt.undo(true, window, cx);
                assert_eq!(prompt.text, "🪷\n你好");
            })
        });
    }
}
