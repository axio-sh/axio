//! The first components: text, a button, a list row and a panel. Each takes
//! its look from the [`Theme`]; screens put them together and style nothing
//! themselves.

use crate::theme::Theme;
use gpui::{
    App, ClickEvent, Div, ElementId, FontWeight, Role, SharedString, Stateful, Window, div,
    prelude::*, px, relative,
};

/// What a piece of text is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Ordinary reading text.
    Body,
    /// A heading.
    Title,
    /// Secondary: labels, counts, notes.
    Muted,
    /// Program text: commands, paths, output.
    Code,
    /// Something went wrong.
    Error,
}

/// Text in one of the theme's tones. It wraps to its container.
pub fn text(theme: &Theme, tone: Tone, content: impl Into<SharedString>) -> Div {
    let (font, size, color, weight) = match tone {
        Tone::Body => (&theme.font.sans, theme.font.body, theme.colors.text, None),
        Tone::Title => (
            &theme.font.sans,
            theme.font.title,
            theme.colors.text,
            Some(FontWeight::SEMIBOLD),
        ),
        Tone::Muted => (&theme.font.sans, theme.font.small, theme.colors.muted, None),
        Tone::Code => (&theme.font.mono, theme.font.small, theme.colors.muted, None),
        Tone::Error => (&theme.font.mono, theme.font.small, theme.colors.error, None),
    };
    div()
        .font_family(font.clone())
        .text_size(size)
        .line_height(relative(theme.font.line))
        .text_color(color)
        .when_some(weight, |el, w| el.font_weight(w))
        .child(content.into())
}

/// A button with a text label, which is also its name for screen readers.
pub fn button(
    theme: &Theme,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    let hover = theme.colors.hover;
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex_shrink_0()
        .px(theme.space.md)
        .py(theme.space.xs)
        .rounded(theme.space.radius)
        .border_1()
        .border_color(theme.colors.border)
        .bg(theme.colors.raised)
        .hover(move |style| style.bg(hover))
        .cursor_pointer()
        .font_family(theme.font.sans.clone())
        .text_size(theme.font.small)
        .text_color(theme.colors.text)
        .on_click(on_click)
        .child(label)
}

/// A row of a list: a short leading label in the gutter, then the body,
/// which takes the rest of the width.
pub fn list_row(theme: &Theme, leading: impl Into<SharedString>, body: impl IntoElement) -> Div {
    div()
        .w_full()
        .flex()
        .flex_row()
        .gap(theme.space.md)
        .px(theme.space.xl)
        .py(theme.space.sm)
        .child(
            div()
                .w(theme.space.gutter)
                .flex_shrink_0()
                .font_family(theme.font.sans.clone())
                .text_size(theme.font.small)
                .line_height(relative(theme.font.line))
                .text_color(theme.colors.muted)
                .child(leading.into()),
        )
        .child(div().flex_1().min_w(px(0.)).child(body))
}

/// A raised area that groups what is inside it.
pub fn panel(theme: &Theme) -> Div {
    div()
        .p(theme.space.md)
        .rounded(theme.space.radius)
        .border_1()
        .border_color(theme.colors.border)
        .bg(theme.colors.surface)
}
