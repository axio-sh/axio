//! The command palette: one field over the commands that work where focus
//! was, grouped, each with its key, run by keyboard alone.
//!
//! [`WithPalette`] wraps a window's content: it holds the palette, opens it
//! on `axio::OpenPalette` (⌘K), and when a command is chosen closes it,
//! gives focus back to what had it and dispatches the command's action
//! there, so context-scoped commands run where the person was.

pub mod fuzzy;
pub mod model;

use crate::components::{self, Tone};
use crate::keys::{self, OpenPalette, commands, file};
use crate::theme::Theme;
use gpui::{
    AnyView, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Global,
    HighlightStyle, KeyDownEvent, MouseButton, Role, ScrollStrategy, SharedString, StyledText,
    Subscription, UniformListScrollHandle, Window, actions, deferred, div, prelude::*, px,
    relative, rems, uniform_list,
};
use model::{Entry, Line, Model};

actions!(
    palette,
    [
        /// Highlight the next result.
        SelectNext,
        /// Highlight the previous result.
        SelectPrevious,
        /// Run the highlighted command.
        Confirm,
        /// Close the palette.
        Dismiss,
    ]
);

/// Every list row and heading is this tall, as `uniform_list` needs.
const ROW: f32 = 30.;
/// Rows shown before the list scrolls.
const ROWS: usize = 12;

/// Commands run from the palette, most recent first, for this run of the
/// app.
#[derive(Default)]
pub struct Recent(pub Vec<&'static str>);

impl Global for Recent {}

pub enum PaletteEvent {
    Run(&'static str),
    Dismissed,
}

pub struct Palette {
    model: Model,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Focusable for Palette {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Palette {
    pub fn new(model: Model, cx: &mut Context<Palette>) -> Palette {
        Palette {
            model,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    pub fn model(&self) -> &Model {
        &self.model
    }

    fn changed(&mut self, cx: &mut Context<Palette>) {
        if let Some(line) = self.model.selected_line() {
            // Show the group's heading with its first row.
            let line = if self.model.selected_ix() == Some(0) {
                0
            } else {
                line
            };
            self.scroll.scroll_to_item(line, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Palette>) {
        self.model.select_next();
        self.changed(cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Palette>) {
        self.model.select_previous();
        self.changed(cx);
    }

    fn confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Palette>) {
        if let Some(entry) = self.model.selected() {
            cx.emit(PaletteEvent::Run(entry.id));
        }
    }

    fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Palette>) {
        cx.emit(PaletteEvent::Dismissed);
    }

    /// Typing goes to the field; bound keys never reach here.
    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Palette>) {
        let keystroke = &event.keystroke;
        let m = keystroke.modifiers;
        if keystroke.key == "backspace" {
            if m.platform || m.control {
                self.model.set_query("");
            } else {
                self.model.delete_back();
            }
        } else if let Some(text) = keystroke.key_char.as_deref()
            && !(m.platform || m.control || m.function)
            && !text.chars().any(char::is_control)
        {
            self.model.type_text(text);
        } else {
            return;
        }
        cx.stop_propagation();
        self.changed(cx);
    }

    fn field(&self, theme: &Theme) -> impl IntoElement {
        let query = self.model.query().to_string();
        let empty = query.is_empty();
        let shown = if empty {
            SharedString::from("Search commands…")
        } else {
            SharedString::from(query)
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(44.))
            .px(theme.space.lg)
            .border_b_1()
            .border_color(theme.colors.border)
            .font_family(theme.font.sans.clone())
            .text_size(theme.font.body)
            .text_color(if empty {
                theme.colors.muted
            } else {
                theme.colors.text
            })
            .when(!empty, |el| el.child(shown.clone()))
            // The caret, after the text and before the placeholder.
            .child(div().w(px(1.5)).h(theme.font.body).bg(theme.colors.accent))
            .when(empty, |el| el.child(div().pl(px(2.)).child(shown)))
    }

    fn row(&self, line: Line, ix: usize, theme: &Theme, cx: &Context<Palette>) -> gpui::AnyElement {
        let base = div()
            .h(px(ROW))
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .px(theme.space.lg)
            .gap(theme.space.md);
        let item = match line {
            Line::Heading(heading) => {
                return base
                    .id(("palette-heading", ix))
                    .role(Role::Heading)
                    .aria_label(heading)
                    .child(components::text(theme, Tone::Muted, heading))
                    .into_any_element();
            }
            Line::Item(item) => item,
        };
        let shown = &self.model.shown()[item];
        let entry = self.model.entry(shown.entry);
        let selected = self.model.selected_ix() == Some(item);
        let label = match &entry.keys {
            Some(keys) => format!("{}, {keys}", entry.title),
            None => entry.title.to_string(),
        };
        let title = highlighted(entry.title, &shown.positions);
        let hover = theme.colors.hover;
        base.id(("palette-row", item))
            .role(Role::ListBoxOption)
            .aria_label(label)
            .aria_selected(selected)
            .aria_position_in_set(item + 1)
            .aria_size_of_set(self.model.shown().len())
            .when(selected, |el| el.aria_active_descendant().bg(hover))
            .when_some(entry.keys.clone(), |el, keys| el.aria_keyshortcuts(keys))
            .rounded(theme.space.radius)
            .cursor_pointer()
            .on_click(cx.listener(move |palette, _, _, cx| {
                palette.model.select(item);
                let id = palette.model.selected().map(|e| e.id);
                if let Some(id) = id {
                    cx.emit(PaletteEvent::Run(id));
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .font_family(theme.font.sans.clone())
                    .text_size(theme.font.body)
                    .text_color(theme.colors.text)
                    .child(title),
            )
            .when_some(entry.keys.clone(), |el, keys| {
                el.child(components::text(theme, Tone::Muted, keys).flex_shrink_0())
            })
            .into_any_element()
    }
}

/// The title with its matched letters in semibold.
fn highlighted(title: &'static str, positions: &[usize]) -> StyledText {
    let strong = HighlightStyle {
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    let ranges = title
        .char_indices()
        .enumerate()
        .filter(|(n, _)| positions.contains(n))
        .map(|(_, (at, ch))| (at..at + ch.len_utf8(), strong));
    StyledText::new(title).with_highlights(ranges)
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx).clone();
        let lines = self.model.lines().len();
        let list = if lines == 0 {
            div()
                .p(theme.space.lg)
                .child(components::text(
                    &theme,
                    Tone::Muted,
                    format!("No commands match “{}”", self.model.query()),
                ))
                .into_any_element()
        } else {
            let rows = cx.processor(|palette, range: std::ops::Range<usize>, _, cx| {
                let theme = Theme::get(cx).clone();
                range
                    .map(|ix| palette.row(palette.model.lines()[ix], ix, &theme, cx))
                    .collect::<Vec<_>>()
            });
            uniform_list("palette-results", lines, rows)
                .track_scroll(&self.scroll)
                .h(px(ROW * lines.min(ROWS) as f32))
                .into_any_element()
        };
        div()
            .id("palette")
            .key_context("Palette")
            .track_focus(&self.focus)
            .role(Role::ComboBox)
            .aria_label("Command palette")
            .aria_value(self.model.query().to_string())
            .aria_placeholder("Search commands")
            .aria_expanded(true)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::dismiss))
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(PaletteEvent::Dismissed)))
            .w(rems(40.))
            .max_w(relative(0.9))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(theme.space.radius)
            .border_1()
            .border_color(theme.colors.border)
            .bg(theme.colors.surface)
            .shadow_lg()
            .child(self.field(&theme))
            .child(
                div()
                    .id("palette-list")
                    .role(Role::ListBox)
                    .aria_label("Commands")
                    .p(theme.space.xs)
                    .child(list),
            )
    }
}

/// The open palette, and where focus goes back to.
struct Open {
    palette: Entity<Palette>,
    restore: Option<FocusHandle>,
    _events: Subscription,
}

/// A window's root: its content, with the palette over it when open.
pub struct WithPalette {
    content: AnyView,
    focus: FocusHandle,
    open: Option<Open>,
}

impl WithPalette {
    pub fn new(content: AnyView, window: &mut Window, cx: &mut Context<WithPalette>) -> Self {
        let focus = cx.focus_handle();
        if window.focused(cx).is_none() {
            window.focus(&focus, cx);
        }
        WithPalette {
            content,
            focus,
            open: None,
        }
    }

    pub fn palette(&self) -> Option<&Entity<Palette>> {
        self.open.as_ref().map(|open| &open.palette)
    }

    fn toggle(&mut self, _: &OpenPalette, window: &mut Window, cx: &mut Context<WithPalette>) {
        if self.open.is_some() {
            self.close(window, cx);
            return;
        }
        let model = Model::new(entries(window, cx), cx.default_global::<Recent>().0.clone());
        let restore = window.focused(cx);
        let palette = cx.new(|cx| Palette::new(model, cx));
        let events = cx.subscribe_in(&palette, window, |root, _, event, window, cx| match event {
            PaletteEvent::Dismissed => root.close(window, cx),
            PaletteEvent::Run(id) => root.run(*id, window, cx),
        });
        window.focus(&palette.focus_handle(cx), cx);
        self.open = Some(Open {
            palette,
            restore,
            _events: events,
        });
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<WithPalette>) {
        if let Some(open) = self.open.take() {
            let back = open.restore.unwrap_or_else(|| self.focus.clone());
            window.focus(&back, cx);
            cx.notify();
        }
    }

    fn run(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<WithPalette>) {
        self.close(window, cx);
        let recent = &mut cx.default_global::<Recent>().0;
        recent.retain(|r| *r != id);
        recent.insert(0, id);
        recent.truncate(model::RECENT);
        let action = commands::find(id).and_then(|c| cx.build_action(c.action, None).ok());
        if let Some(action) = action {
            window.dispatch_action(action, cx);
        }
    }
}

/// The commands that work where focus is now, each with its key.
fn entries(window: &Window, cx: &App) -> Vec<Entry> {
    let os = cx.platform_info().os;
    let stack = window.context_stack();
    commands::COMMANDS
        .iter()
        .filter(|c| c.available(os) && c.group != commands::Group::Hidden)
        .filter(|c| {
            c.when.is_none_or(|when| {
                file::parse_when(when).is_ok_and(|p| p.depth_of(&stack).is_some())
            })
        })
        .filter_map(|c| {
            let action = cx.build_action(c.action, None).ok()?;
            let keys = window
                .highest_precedence_binding_for_action(action.as_ref())
                .map(|binding| keys::display(&binding, os));
            Some(Entry {
                id: c.id,
                title: c.title,
                group: c.group,
                keys,
            })
        })
        .collect()
}

impl Render for WithPalette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let top = window.viewport_size().height * 0.15;
        div()
            .id("window-root")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::toggle))
            .size_full()
            .relative()
            .child(self.content.clone())
            .when_some(self.palette().cloned(), |el, palette| {
                el.child(
                    deferred(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .pt(top)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(palette),
                    )
                    .with_priority(1),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Mode;
    use gpui::{TestAppContext, VisualTestContext};

    struct Content;

    impl Render for Content {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full()
        }
    }

    fn open(cx: &mut TestAppContext) -> (Entity<WithPalette>, &mut VisualTestContext) {
        cx.update(|cx| {
            cx.set_global(Theme::new(Mode::Light));
            keys::init(None, cx);
        });
        let (root, cx) = cx.add_window_view(|window, cx| {
            let content = cx.new(|_| Content);
            WithPalette::new(content.into(), window, cx)
        });
        cx.run_until_parked();
        (root, cx)
    }

    fn shown(root: &Entity<WithPalette>, cx: &mut VisualTestContext) -> Option<Vec<&'static str>> {
        root.read_with(&*cx, |root, cx| {
            root.palette().map(|palette| {
                let model = palette.read(cx).model();
                model
                    .shown()
                    .iter()
                    .map(|s| model.entry(s.entry).id)
                    .collect()
            })
        })
    }

    fn selected(root: &Entity<WithPalette>, cx: &mut VisualTestContext) -> Option<usize> {
        root.read_with(&*cx, |root, cx| {
            root.palette()
                .and_then(|palette| palette.read(cx).model().selected_ix())
        })
    }

    #[gpui::test]
    fn the_palette_opens_filters_and_runs_by_keyboard(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        assert_eq!(shown(&root, cx), None);
        cx.simulate_keystrokes("secondary-k");
        let listed = shown(&root, cx).expect("open");
        assert!(listed.contains(&"toggle-theme") && listed.contains(&"quit"));
        // Its own keys and the commands not here yet are not listed.
        assert!(!listed.contains(&"palette") && !listed.contains(&"palette-next"));
        assert!(!listed.contains(&"new-chat"));
        // The field has focus, and each row shows its key for this system.
        let (focused, quit_keys) = root.read_with(&*cx, |root, cx| {
            let palette = root.palette().unwrap().read(cx);
            let quit = palette
                .model()
                .shown()
                .iter()
                .map(|s| palette.model().entry(s.entry))
                .find(|e| e.id == "quit")
                .unwrap()
                .keys
                .clone();
            (palette.focus.clone(), quit)
        });
        assert!(cx.update(|window, _| focused.is_focused(window)));
        let os = cx.update(|_, cx| cx.platform_info().os);
        let expected = if os == gpui::OperatingSystem::Mac {
            "⌘Q"
        } else {
            "ctrl-Q"
        };
        assert_eq!(quit_keys.as_deref(), Some(expected));

        cx.simulate_keystrokes("t h e m e");
        assert_eq!(shown(&root, cx).unwrap(), ["toggle-theme"]);
        cx.simulate_keystrokes("backspace backspace backspace backspace backspace");
        assert_eq!(shown(&root, cx).unwrap().len(), listed.len());
        cx.simulate_keystrokes("t h e m e enter");
        assert_eq!(shown(&root, cx), None, "closed after running");
        assert_eq!(cx.update(|_, cx| Theme::get(cx).mode), Mode::Dark);
        // Focus is back where it was.
        let back = root.read_with(&*cx, |root, _| root.focus.clone());
        assert!(cx.update(|window, _| back.is_focused(window)));

        // Next time, what ran comes first.
        cx.simulate_keystrokes("secondary-k");
        assert_eq!(shown(&root, cx).unwrap()[0], "toggle-theme");
        cx.simulate_keystrokes("enter");
        assert_eq!(cx.update(|_, cx| Theme::get(cx).mode), Mode::Light);
    }

    #[gpui::test]
    fn arrows_move_and_escape_closes(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        cx.simulate_keystrokes("secondary-k");
        let count = shown(&root, cx).unwrap().len();
        assert_eq!(selected(&root, cx), Some(0));
        cx.simulate_keystrokes("down down");
        assert_eq!(selected(&root, cx), Some(2));
        cx.simulate_keystrokes("up up up");
        assert_eq!(selected(&root, cx), Some(count - 1));
        cx.simulate_keystrokes("escape");
        assert_eq!(shown(&root, cx), None);
        assert_eq!(cx.update(|_, cx| Theme::get(cx).mode), Mode::Light);
        let back = root.read_with(&*cx, |root, _| root.focus.clone());
        assert!(cx.update(|window, _| back.is_focused(window)));
        // The palette's key closes it too.
        cx.simulate_keystrokes("secondary-k");
        assert!(shown(&root, cx).is_some());
        cx.simulate_keystrokes("secondary-k");
        assert_eq!(shown(&root, cx), None);
    }

    #[gpui::test]
    fn nothing_found_runs_nothing(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        cx.simulate_keystrokes("secondary-k z z z z enter");
        assert_eq!(shown(&root, cx), Some(Vec::new()), "still open");
        assert_eq!(cx.update(|_, cx| Theme::get(cx).mode), Mode::Light);
    }
}
