//! The side bar: the saved sessions under the axio home as projects, each
//! the folder its sessions ran in, with their threads under them, newest
//! first. A filter box narrows it, projects open, close and pin, and the
//! keyboard does all of it. Choosing a thread emits [`OpenSession`]; the
//! side bar opens nothing itself.
//!
//! Sessions are read on the background executor, one sessions folder per
//! task, and each folder shows as it arrives. Pins last as long as the
//! window: keeping them comes with the settings the app shares with the
//! terminal.

#[cfg(test)]
mod fixtures;
mod model;
mod scan;

pub use model::{Heading, Model, Project, Row, Thread, ago, ago_words};

use crate::components::{self, Tone};
use crate::theme::Theme;
use gpui::{
    AnyElement, App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, FontWeight,
    KeyBinding, KeyDownEvent, Pixels, Role, ScrollStrategy, SharedString, Task,
    UniformListScrollHandle, Window, actions, div, prelude::*, px, relative, uniform_list,
};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

// Sizes the theme does not have yet (the design note's list width, row
// height, gap between rows, nesting indent and focus ring).
const WIDTH: Pixels = px(264.);
const ROW: Pixels = px(30.);
const INDENT: Pixels = px(18.);
const RING: Pixels = px(2.);
const GAP: Pixels = px(1.);

actions!(
    sidebar,
    [
        /// The next row; from the filter, into the list.
        SelectNext,
        SelectPrev,
        /// Close the project, or go up from a thread to its project.
        Collapse,
        /// Open the project, or go down into its threads.
        Expand,
        /// Open the thread, or open or close the project.
        Confirm,
        /// Pin the project under the cursor, or unpin it.
        TogglePin,
        FocusFilter,
        /// Clear the filter; when it is clear, back to the list.
        ClearFilter,
    ]
);

/// The side bar's keys. Up, Down and Enter work from the search field too;
/// Down takes the cursor into the list. ⌘⇧K (Ctrl-Shift-K) reaches the field
/// from inside the side bar; the window routes it from elsewhere.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, Some("Sidebar")),
        KeyBinding::new("up", SelectPrev, Some("Sidebar")),
        KeyBinding::new("enter", Confirm, Some("Sidebar")),
        KeyBinding::new(SEARCH_KEY, FocusFilter, Some("Sidebar")),
        KeyBinding::new("left", Collapse, Some("List")),
        KeyBinding::new("right", Expand, Some("List")),
        KeyBinding::new("p", TogglePin, Some("List")),
        KeyBinding::new("/", FocusFilter, Some("List")),
        KeyBinding::new("escape", ClearFilter, Some("SidebarSearch")),
    ]);
}

const SEARCH_KEY: &str = if cfg!(target_os = "macos") {
    "cmd-shift-k"
} else {
    "ctrl-shift-k"
};

/// The person chose a thread: the session file to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenSession {
    pub path: PathBuf,
}

pub struct Sidebar {
    home: PathBuf,
    model: Model,
    /// Sessions are still being read.
    reading: bool,
    list_focus: FocusHandle,
    filter_focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The read in progress; a new one drops it.
    _reading: Option<Task<()>>,
}

impl EventEmitter<OpenSession> for Sidebar {}

impl Focusable for Sidebar {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.list_focus.clone()
    }
}

impl Sidebar {
    /// The side bar over the sessions under `home`, which it starts reading.
    pub fn new(home: PathBuf, cx: &mut Context<Self>) -> Sidebar {
        let mut sidebar = Sidebar {
            home,
            model: Model::default(),
            reading: true,
            list_focus: cx.focus_handle(),
            filter_focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            _reading: None,
        };
        sidebar.reload(cx);
        sidebar
    }

    pub fn model(&self) -> &Model {
        &self.model
    }

    pub fn is_reading(&self) -> bool {
        self.reading
    }

    /// Reads the sessions again, keeping the filter, pins, closed projects
    /// and the cursor.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.reading = true;
        let home = self.home.clone();
        let background = cx.background_executor().clone();
        self._reading = Some(cx.spawn(async move |view, cx| {
            let found = background.spawn(async move { scan::folders(&home) }).await;
            let reads: Vec<_> = found
                .iter()
                .cloned()
                .map(|dir| {
                    background.spawn(async move {
                        let threads = scan::folder(&dir);
                        (dir, threads)
                    })
                })
                .collect();
            let kept = view.update(cx, |view, cx| {
                view.model.retain_folders(&found);
                cx.notify();
            });
            if kept.is_err() {
                return;
            }
            for read in reads {
                let (dir, threads) = read.await;
                let shown = view.update(cx, |view, cx| {
                    view.model.set_folder(&dir, threads);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
            view.update(cx, |view, cx| {
                view.reading = false;
                cx.notify();
            })
            .ok();
        }));
    }

    fn moved(&mut self, cx: &mut Context<Self>) {
        if let Some(ix) = self.model.selected() {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn select_next(&mut self, _: &SelectNext, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_focus.is_focused(window) {
            window.focus(&self.list_focus, cx);
            if self.model.selected().is_some() {
                return self.moved(cx);
            }
        }
        self.model.next();
        self.moved(cx);
    }

    fn select_prev(&mut self, _: &SelectPrev, window: &mut Window, cx: &mut Context<Self>) {
        if !self.filter_focus.is_focused(window) {
            self.model.prev();
            self.moved(cx);
        }
    }

    fn collapse(&mut self, _: &Collapse, _: &mut Window, cx: &mut Context<Self>) {
        self.model.left();
        self.moved(cx);
    }

    fn expand(&mut self, _: &Expand, _: &mut Window, cx: &mut Context<Self>) {
        self.model.right();
        self.moved(cx);
    }

    fn confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.model.activate() {
            cx.emit(OpenSession { path });
        }
        self.moved(cx);
    }

    fn toggle_pin(&mut self, _: &TogglePin, _: &mut Window, cx: &mut Context<Self>) {
        let project = match self.model.selected().map(|ix| self.model.rows()[ix]) {
            Some(Row::Project { project, .. } | Row::Thread { project, .. }) => project,
            _ => return,
        };
        let key = self.model.projects()[project].key.clone();
        self.model.toggle_pin(&key);
        self.moved(cx);
    }

    fn focus_filter(&mut self, _: &FocusFilter, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.filter_focus, cx);
        cx.notify();
    }

    fn clear_filter(&mut self, _: &ClearFilter, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.query().is_empty() {
            window.focus(&self.list_focus, cx);
        } else {
            self.model.set_query("");
        }
        self.moved(cx);
    }

    /// Typing in the filter box: characters and Backspace. A full text field
    /// (selection, paste, input methods) replaces this once the app has one.
    fn type_in_filter(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        let mut query = self.model.query().to_string();
        if keys.key == "backspace" {
            query.pop();
        } else if let Some(typed) = keys.key_char.as_deref()
            && !keys.modifiers.platform
            && !keys.modifiers.control
            && !typed.chars().any(char::is_control)
        {
            query.push_str(typed);
        } else {
            return;
        }
        cx.stop_propagation();
        self.model.set_query(&query);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn click(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.list_focus, cx);
        self.model.select(ix);
        match self.model.rows().get(ix) {
            Some(Row::Thread { project, thread }) => {
                let path = self.model.thread(*project, *thread).path.clone();
                cx.emit(OpenSession { path });
            }
            Some(Row::Project { project, .. }) => {
                let key = self.model.projects()[*project].key.clone();
                self.model.toggle_open(&key);
            }
            _ => {}
        }
        cx.notify();
    }

    fn click_pin(&mut self, key: &Path, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.model.toggle_pin(key);
        self.moved(cx);
    }

    fn filter_box(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        let accent = theme.colors.accent;
        let focused = self.filter_focus.is_focused(window);
        let query = self.model.query().to_string();
        let caret = focused.then(|| {
            div()
                .flex_shrink_0()
                .w(px(1.))
                .h(theme.font.body)
                .bg(theme.colors.text)
        });
        let line = div().min_w(px(0.)).flex().flex_row().items_center();
        let line = if query.is_empty() {
            line.children(caret)
                .child(components::text(theme, Tone::Muted, "Search threads"))
        } else {
            line.child(components::text(theme, Tone::Body, query.clone()).truncate())
                .children(caret)
        };
        div()
            .id("sidebar-filter")
            .key_context("SidebarSearch")
            .track_focus(&self.filter_focus)
            .role(Role::SearchInput)
            .aria_label("Search threads")
            .aria_value(query)
            .aria_placeholder("Search threads")
            .aria_keyshortcuts(if cfg!(target_os = "macos") {
                "Command+Shift+K"
            } else {
                "Control+Shift+K"
            })
            .on_key_down(cx.listener(Self::type_in_filter))
            .on_click(cx.listener(|view, _: &ClickEvent, window, cx| {
                window.focus(&view.filter_focus, cx);
                cx.notify();
            }))
            .mx(theme.space.sm)
            .mb(theme.space.sm)
            .h(ROW)
            .px(theme.space.sm)
            .flex()
            .flex_row()
            .items_center()
            .rounded(theme.space.radius)
            .border_1()
            .border_color(theme.colors.border)
            .when(focused, |el| el.bg(theme.colors.hover))
            .focus_visible(|s| s.border(RING).border_color(accent))
            .cursor_text()
            .child(line)
            .into_any_element()
    }

    fn rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // The ring shows for the keyboard only, as `focus_visible` does.
        let ring = self.list_focus.is_focused(window) && window.last_input_was_keyboard();
        let now = SystemTime::now();
        range
            .filter_map(|ix| {
                let row = *self.model.rows().get(ix)?;
                let row = self.row(ix, row, ring, now, cx);
                Some(div().h(ROW + GAP).pb(GAP).child(row).into_any_element())
            })
            .collect()
    }

    fn row(
        &self,
        ix: usize,
        row: Row,
        ring: bool,
        now: SystemTime,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::get(cx);
        let selected = self.model.selected() == Some(ix);
        // Quiet text on the selected row's layer is too faint in the light
        // theme, so it takes the body colour there.
        let quiet = if selected {
            theme.colors.text
        } else {
            theme.colors.muted
        };
        let base = || {
            div()
                .h(ROW)
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(theme.space.xs)
                .px(theme.space.sm)
                .font_family(theme.font.sans.clone())
                .line_height(relative(theme.font.line))
        };
        let (raised, hover, accent) =
            (theme.colors.raised, theme.colors.hover, theme.colors.accent);
        let item = |id: SharedString, label: SharedString, level: usize| {
            let place = self.model.place(ix);
            base()
                .id(id)
                .role(Role::TreeItem)
                .aria_label(label)
                .aria_level(level)
                .when_some(place, |el, (at, of)| {
                    el.aria_position_in_set(at).aria_size_of_set(of)
                })
                .aria_selected(selected)
                .when(selected, |el| el.aria_active_descendant().bg(hover))
                .when(selected && ring, |el| el.border(RING).border_color(accent))
                .when(!selected, |el| el.hover(move |s| s.bg(raised)))
                .rounded(theme.space.radius)
                .cursor_pointer()
                .on_click(
                    cx.listener(move |view, _: &ClickEvent, window, cx| view.click(ix, window, cx)),
                )
        };
        match row {
            Row::Heading(heading) => {
                let name = match heading {
                    Heading::Pinned => "Pinned",
                    Heading::Projects => "Projects",
                };
                base()
                    .id(SharedString::from(format!("sidebar-heading-{name}")))
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(name)
                    .items_end()
                    .pb(theme.space.xs)
                    .text_size(theme.font.small)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.colors.muted)
                    .child(name)
                    .into_any_element()
            }
            Row::Project {
                project,
                open,
                shown,
            } => {
                let p = &self.model.projects()[project];
                let pinned = self.model.is_pinned(&p.key);
                let key = p.key.clone();
                let pin = div()
                    .id(SharedString::from(format!("sidebar-pin-{ix}")))
                    .role(Role::Button)
                    .aria_label(SharedString::from(format!(
                        "{} {}",
                        if pinned { "Unpin" } else { "Pin" },
                        p.name
                    )))
                    .aria_keyshortcuts("P")
                    .flex_shrink_0()
                    .px(theme.space.xs)
                    .rounded(theme.space.radius)
                    .text_size(theme.font.small)
                    .text_color(quiet)
                    .hover(move |s| s.bg(raised))
                    .when(!selected, |el| {
                        el.opacity(0.)
                            .group_hover("sidebar-project", |s| s.opacity(1.))
                    })
                    .on_click(
                        cx.listener(move |view, _: &ClickEvent, _, cx| view.click_pin(&key, cx)),
                    )
                    .child(if pinned { "Unpin" } else { "Pin" });
                item(
                    SharedString::from(format!("sidebar-project-{ix}")),
                    project_label(&p.name, shown, self.model.filtering()).into(),
                    1,
                )
                .group("sidebar-project")
                .aria_expanded(open)
                .debug_selector(|| format!("sidebar-row-{ix}"))
                .child(
                    div()
                        .w(px(12.))
                        .flex_shrink_0()
                        .text_size(theme.font.small)
                        .text_color(quiet)
                        .child(if open { "▾" } else { "▸" }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(theme.font.body)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.colors.text)
                        .child(p.name.clone()),
                )
                .when(!open || self.model.filtering(), |el| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .text_size(theme.font.small)
                            .text_color(quiet)
                            .child(shown.to_string()),
                    )
                })
                .child(pin)
                .into_any_element()
            }
            Row::Thread { project, thread } => {
                let t = self.model.thread(project, thread);
                let title = if t.title.is_empty() {
                    "Untitled session".to_string()
                } else {
                    t.title.clone()
                };
                let label = format!("{title}, {}", ago_words(t.modified, now));
                item(
                    SharedString::from(format!("sidebar-thread-{ix}")),
                    label.into(),
                    2,
                )
                .debug_selector(|| format!("sidebar-row-{ix}"))
                .pl(INDENT + theme.space.sm)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(theme.font.body)
                        .text_color(if t.title.is_empty() {
                            quiet
                        } else {
                            theme.colors.text
                        })
                        .child(title),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(theme.font.small)
                        .text_color(quiet)
                        .child(ago(t.modified, now)),
                )
                .into_any_element()
            }
        }
    }

    fn body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        // Rows appear as they are read: no spinner, and no words until a
        // read has found nothing.
        let note = if !self.model.rows().is_empty() {
            None
        } else if self.model.filtering() {
            Some(format!("No threads match “{}”", self.model.query().trim()))
        } else if self.reading {
            Some(String::new())
        } else {
            Some("No projects yet.".to_string())
        };
        let ring = self.list_focus.is_focused(window)
            && window.last_input_was_keyboard()
            && self.model.selected().is_none();
        let list = div()
            .id("sidebar-list")
            .key_context("List")
            .track_focus(&self.list_focus)
            .role(Role::Tree)
            .aria_label("Projects and threads")
            .flex_1()
            .min_h(px(0.))
            .px(theme.space.xs)
            .rounded(theme.space.radius)
            .when(ring, |el| el.border(RING).border_color(theme.colors.accent));
        match note {
            Some(words) => list
                .px(theme.space.md)
                .py(theme.space.sm)
                .child(components::text(theme, Tone::Muted, words)),
            None => list.child(
                uniform_list(
                    "sidebar-rows",
                    self.model.rows().len(),
                    cx.processor(Self::rows),
                )
                .track_scroll(&self.scroll)
                .size_full(),
            ),
        }
        .into_any_element()
    }
}

/// A project row's name for screen readers.
fn project_label(name: &str, threads: usize, filtering: bool) -> String {
    let what = match (threads, filtering) {
        (1, false) => "1 thread".to_string(),
        (n, false) => format!("{n} threads"),
        (1, true) => "1 matching thread".to_string(),
        (n, true) => format!("{n} matching threads"),
    };
    format!("{name}, {what}")
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let filter = self.filter_box(window, cx);
        let body = self.body(window, cx);
        let theme = Theme::get(cx);
        div()
            .id("sidebar")
            .key_context("Sidebar")
            .role(Role::Navigation)
            .aria_label("Sessions")
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(Self::collapse))
            .on_action(cx.listener(Self::expand))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::toggle_pin))
            .on_action(cx.listener(Self::focus_filter))
            .on_action(cx.listener(Self::clear_filter))
            .w(WIDTH)
            .h_full()
            .flex()
            .flex_col()
            .pt(theme.space.sm)
            .bg(theme.colors.background)
            .border_r_1()
            .border_color(theme.colors.border)
            .text_color(theme.colors.text)
            .child(filter)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::Home;
    use super::*;
    use crate::theme::{Mode, Theme};
    use gpui::{Entity, TestAppContext, VisualTestContext, point};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    const MIN: Duration = Duration::from_secs(60);

    /// Two projects: app (newest, two threads) and lib (one thread).
    fn home(name: &str) -> Home {
        let home = Home::new(name);
        home.session("/w/app", "a1", &["Fix the parser"], 5 * MIN);
        home.session("/w/app", "a2", &["Add a lexer test"], MIN);
        home.session("/w/lib", "l1", &["Speed up the parser"], 3 * MIN);
        home
    }

    struct Open {
        view: Entity<Sidebar>,
        opened: Rc<RefCell<Vec<PathBuf>>>,
    }

    async fn open(home: &Home, cx: &mut TestAppContext) -> (Open, VisualTestContext) {
        cx.update(|cx| {
            cx.set_global(Theme::new(Mode::Light));
            bind_keys(cx);
        });
        let path = home.0.clone();
        let window = cx
            .update(|cx| {
                cx.open_window(Default::default(), |_, cx| {
                    cx.new(|cx| Sidebar::new(path, cx))
                })
            })
            .await
            .unwrap();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let view = window.root(&mut cx).unwrap();
        let opened = Rc::new(RefCell::new(Vec::new()));
        let seen = opened.clone();
        cx.update(|_, cx| {
            cx.subscribe(&view, move |_, event: &OpenSession, _| {
                seen.borrow_mut().push(event.path.clone())
            })
            .detach();
        });
        cx.run_until_parked();
        (Open { view, opened }, cx)
    }

    fn titles(open: &Open, cx: &mut VisualTestContext) -> Vec<String> {
        open.view.read_with(cx, |view, _| {
            let m = view.model();
            m.rows()
                .iter()
                .enumerate()
                .map(|(ix, row)| {
                    let mark = if m.selected() == Some(ix) { ">" } else { " " };
                    let text = match *row {
                        Row::Heading(h) => format!("# {h:?}"),
                        Row::Project { project, open, .. } => format!(
                            "{} {}",
                            if open { "v" } else { ">" },
                            m.projects()[project].name
                        ),
                        Row::Thread { project, thread } => {
                            format!("  {}", m.thread(project, thread).title)
                        }
                    };
                    format!("{mark}{text}")
                })
                .collect()
        })
    }

    fn focus_list(open: &Open, cx: &mut VisualTestContext) {
        let view = open.view.clone();
        cx.update(|window, cx| {
            let handle = view.read(cx).list_focus.clone();
            window.focus(&handle, cx);
        });
        cx.run_until_parked();
    }

    #[gpui::test]
    async fn sessions_are_read_in_the_background_and_listed_by_project(cx: &mut TestAppContext) {
        let home = home("view-list");
        let (open, mut cx) = open(&home, cx).await;
        assert!(!open.view.read_with(&cx, |v, _| v.is_reading()));
        assert_eq!(
            titles(&open, &mut cx),
            [
                " # Projects",
                " v app",
                "   Add a lexer test",
                "   Fix the parser",
                " v lib",
                "   Speed up the parser",
            ]
        );
        // A session saved later shows on the next read.
        home.session("/w/new", "n1", &["Brand new"], Duration::ZERO);
        open.view.update(&mut cx, |v, cx| v.reload(cx));
        cx.run_until_parked();
        assert_eq!(titles(&open, &mut cx)[1], " v new");
    }

    #[gpui::test]
    async fn an_empty_home_reads_as_no_sessions(cx: &mut TestAppContext) {
        let home = Home::new("view-empty");
        let (open, cx) = open(&home, cx).await;
        let (reading, rows) = open
            .view
            .read_with(&cx, |v, _| (v.is_reading(), v.model().rows().len()));
        assert!(!reading);
        assert_eq!(rows, 0);
    }

    #[gpui::test]
    async fn the_keys_move_open_close_and_pin(cx: &mut TestAppContext) {
        let home = home("view-keys");
        let (open, mut cx) = open(&home, cx).await;
        focus_list(&open, &mut cx);
        cx.simulate_keystrokes("down down enter");
        assert_eq!(
            *open.opened.borrow(),
            [home.0.join("sessions/--w-app-/a2.jsonl")]
        );
        cx.simulate_keystrokes("left left");
        assert_eq!(titles(&open, &mut cx)[1], ">> app");
        cx.simulate_keystrokes("right right down");
        assert_eq!(titles(&open, &mut cx)[3], ">  Fix the parser");
        // P pins the cursor's project, wherever the cursor is in it.
        cx.simulate_keystrokes("down down p");
        assert_eq!(
            titles(&open, &mut cx)[..3],
            [" # Pinned", " v lib", ">  Speed up the parser"]
        );
        cx.simulate_keystrokes("p");
        assert_eq!(titles(&open, &mut cx)[0], " # Projects");
        assert_eq!(
            open.opened.borrow().len(),
            1,
            "only Enter on a thread opens"
        );
    }

    #[gpui::test]
    async fn the_filter_narrows_the_list_and_enter_opens_the_first_match(cx: &mut TestAppContext) {
        let home = home("view-filter");
        let (open, mut cx) = open(&home, cx).await;
        focus_list(&open, &mut cx);
        cx.simulate_keystrokes("/");
        cx.simulate_input("Parsers");
        cx.simulate_keystrokes("backspace");
        let query = open
            .view
            .read_with(&cx, |v, _| v.model().query().to_string());
        assert_eq!(query, "Parser");
        assert_eq!(
            titles(&open, &mut cx),
            [
                " # Projects",
                " v app",
                ">  Fix the parser",
                " v lib",
                "   Speed up the parser",
            ]
        );
        // Typing never moves the cursor out of the filter: p and / are text.
        cx.simulate_input(" p/");
        let query = open
            .view
            .read_with(&cx, |v, _| v.model().query().to_string());
        assert_eq!(query, "Parser p/");
        cx.simulate_keystrokes("escape");
        assert!(titles(&open, &mut cx).len() == 6, "escape clears");
        cx.simulate_input("speed");
        cx.simulate_keystrokes("enter");
        assert_eq!(
            *open.opened.borrow(),
            [home.0.join("sessions/--w-lib-/l1.jsonl")]
        );
        // Down goes into the list without moving off the first match; then
        // Up and Down are the list's.
        cx.simulate_keystrokes("escape down down");
        let in_list = cx.update(|window, cx| open.view.read(cx).list_focus.is_focused(window));
        assert!(in_list);
    }

    #[gpui::test]
    async fn a_click_on_a_thread_opens_it_and_on_a_project_closes_it(cx: &mut TestAppContext) {
        let home = home("view-click");
        let (open, mut cx) = open(&home, cx).await;
        let row = cx.debug_bounds("sidebar-row-3").expect("row 3 drawn");
        cx.simulate_click(row.center(), Default::default());
        assert_eq!(
            *open.opened.borrow(),
            [home.0.join("sessions/--w-app-/a1.jsonl")]
        );
        let header = cx.debug_bounds("sidebar-row-1").expect("row 1 drawn");
        cx.simulate_click(
            point(header.left() + px(20.), header.center().y),
            Default::default(),
        );
        assert_eq!(titles(&open, &mut cx)[1], ">> app");
    }

    #[test]
    fn a_project_says_how_many_threads_it_holds() {
        assert_eq!(project_label("app", 1, false), "app, 1 thread");
        assert_eq!(project_label("app", 3, false), "app, 3 threads");
        assert_eq!(project_label("app", 2, true), "app, 2 matching threads");
    }
}
