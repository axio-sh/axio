use super::{ToolCard, ToolKind, ToolRow, ToolStatus};
use crate::components::{self, Tone};
use crate::theme::Theme;
use gpui::{
    App, ClickEvent, Context, Div, Entity, FocusHandle, Render, Role, SharedString, Stateful,
    Window, div, prelude::*, px, relative, rems, transparent_black,
};

/// A single disclosure, initially collapsed. Keep the entity while a live
/// card changes status so the person's focus and expansion are retained.
pub struct ToolCardView {
    card: ToolCard,
    focus: FocusHandle,
    output_focus: FocusHandle,
    expanded: bool,
    all_output: bool,
}

impl ToolCardView {
    pub fn new(card: ToolCard, cx: &mut Context<Self>) -> Self {
        Self {
            card,
            focus: cx.focus_handle().tab_stop(true),
            output_focus: cx.focus_handle().tab_stop(true),
            expanded: false,
            all_output: false,
        }
    }

    pub fn set_card(&mut self, card: ToolCard, cx: &mut Context<Self>) {
        if self.card.id != card.id {
            self.expanded = false;
            self.all_output = false;
        }
        self.card = card;
        cx.notify();
    }

    fn body(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let mut body = card_body(theme).child(code(theme, "Input", &self.card.input_preview()));
        if let Some(result) = &self.card.result {
            let (preview, more) = result.preview();
            let output = if self.all_output {
                result.output()
            } else {
                preview
            };
            body = body.child(code(
                theme,
                "Output",
                if output.is_empty() {
                    "No output"
                } else {
                    output
                },
            ));
            if more > 0 {
                let label = if self.all_output {
                    "Show fewer lines".into()
                } else {
                    format!(
                        "Show {more} more {}",
                        if more == 1 { "line" } else { "lines" }
                    )
                };
                let accent = theme.colors.accent;
                body = body.child(
                    components::button(
                        theme,
                        "tool-output-toggle",
                        label,
                        cx.listener(|this, _, _, cx| {
                            this.all_output = !this.all_output;
                            cx.notify();
                        }),
                    )
                    .track_focus(&self.output_focus)
                    .aria_expanded(self.all_output)
                    .aria_keyshortcuts("Enter Space")
                    .focus_visible(move |style| style.border_color(accent)),
                );
            }
        }
        body
    }
}

impl Render for ToolCardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let status = self.card.status;
        let header = disclosure(
            theme,
            self.card.accessible_label(),
            self.expanded,
            &self.focus,
            cx.listener(|this, _, _, cx| {
                this.expanded = !this.expanded;
                cx.notify();
            }),
        )
        .child(components::text(theme, Tone::Muted, mark(self.card.kind)).flex_shrink_0())
        .child(
            components::text(theme, Tone::Body, self.card.title.clone())
                .text_size(theme.font.small)
                .max_w(relative(0.4))
                .min_w(px(0.))
                .truncate(),
        )
        .child(
            components::text(theme, Tone::Code, self.card.target.clone())
                .flex_1()
                .min_w(px(0.))
                .truncate(),
        )
        .when_some(self.card.result.as_ref(), |header, result| {
            header
                .when(result.exit_code.is_none(), |header| {
                    header.child(
                        components::text(theme, Tone::Muted, result.summary.clone())
                            .max_w(relative(0.25))
                            .min_w(px(0.))
                            .truncate(),
                    )
                })
                .when_some(result.exit_code, |header, code| {
                    header.child(
                        components::text(theme, Tone::Muted, format!("Exit {code}"))
                            .flex_shrink_0(),
                    )
                })
        })
        .when_some(self.card.duration_label(), |header, duration| {
            header.child(components::text(theme, Tone::Muted, duration).flex_shrink_0())
        })
        .child(status_text(theme, status))
        .child(chevron(theme, self.expanded));

        card_panel(theme)
            .child(header)
            .when(self.expanded, |panel| panel.child(self.body(theme, cx)))
    }
}

/// One transcript row. A read run keeps its individual cards behind a
/// separate disclosure, so opening a group does not open every tool output.
pub struct ToolRowView {
    summary: Option<String>,
    cards: Vec<Entity<ToolCardView>>,
    focus: FocusHandle,
    expanded: bool,
}

impl ToolRowView {
    pub fn new(row: ToolRow, cx: &mut Context<Self>) -> Self {
        Self {
            summary: row.read_summary(),
            cards: row
                .into_cards()
                .into_iter()
                .map(|card| cx.new(|cx| ToolCardView::new(card, cx)))
                .collect(),
            focus: cx.focus_handle().tab_stop(true),
            expanded: false,
        }
    }
}

impl Render for ToolRowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(summary) = &self.summary else {
            return div().w_full().child(self.cards[0].clone());
        };
        let theme = Theme::get(cx);
        let header = disclosure(
            theme,
            format!("{summary}, done"),
            self.expanded,
            &self.focus,
            cx.listener(|this, _, _, cx| {
                this.expanded = !this.expanded;
                cx.notify();
            }),
        )
        .child(components::text(theme, Tone::Muted, mark(ToolKind::Read)).flex_shrink_0())
        .child(
            components::text(theme, Tone::Body, summary.clone())
                .text_size(theme.font.small)
                .min_w(px(0.))
                .flex_1()
                .truncate(),
        )
        .child(status_text(theme, ToolStatus::Done))
        .child(chevron(theme, self.expanded));

        card_panel(theme)
            .child(header)
            .when(self.expanded, |panel| {
                panel.child(card_body(theme).children(self.cards.iter().cloned()))
            })
    }
}

fn card_panel(theme: &Theme) -> Div {
    components::panel(theme).w_full().p_0().flex().flex_col()
}

fn disclosure(
    theme: &Theme,
    label: impl Into<SharedString>,
    expanded: bool,
    focus: &FocusHandle,
    activate: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (hover, accent) = (theme.colors.hover, theme.colors.accent);
    div()
        .id("tool-disclosure")
        .role(Role::Button)
        .aria_label(label)
        .aria_expanded(expanded)
        .aria_keyshortcuts("Enter Space")
        .track_focus(focus)
        .w_full()
        .h(rems(1.75))
        .px(theme.space.sm)
        .rounded(theme.space.radius)
        .border_2()
        .border_color(transparent_black())
        .flex()
        .items_center()
        .gap(theme.space.sm)
        .hover(move |style| style.bg(hover))
        .focus_visible(move |style| style.border_color(accent))
        .cursor_pointer()
        .on_click(activate)
}

fn card_body(theme: &Theme) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_start()
        .gap(theme.space.sm)
        .border_t_1()
        .border_color(theme.colors.border)
        .p(theme.space.sm)
}

fn code(theme: &Theme, label: &'static str, value: &str) -> Stateful<Div> {
    div()
        .id(label)
        .role(Role::Paragraph)
        .aria_label(format!("{label}\n{value}"))
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space.xs)
        .child(components::text(theme, Tone::Muted, label))
        .child(components::text(theme, Tone::Code, value.to_owned()))
}

fn status_text(theme: &Theme, status: ToolStatus) -> Div {
    let color = match status {
        ToolStatus::Running => theme.colors.accent,
        ToolStatus::Failed => theme.colors.error,
        _ => theme.colors.muted,
    };
    components::text(theme, Tone::Muted, status.label())
        .text_color(color)
        .flex_shrink_0()
}

fn mark(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::Read => "≡",
        ToolKind::Search => "⌕",
        ToolKind::Write => "+",
        ToolKind::Edit => "✎",
        ToolKind::Bash => "$",
        ToolKind::Agent => "◆",
        ToolKind::Mcp => "◇",
        ToolKind::Other => "•",
    }
}

fn chevron(theme: &Theme, expanded: bool) -> Div {
    components::text(theme, Tone::Muted, if expanded { "▾" } else { "▸" }).flex_shrink_0()
}
