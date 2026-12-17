mod dock;
mod sidebar;
use super::*;
pub(super) fn dock_width(wanted: gpui::Pixels, available: gpui::Pixels) -> Option<gpui::Pixels> {
    (available >= px(802.)).then(|| wanted.clamp(px(386.), available - px(416.)))
}
use gpui::{
    AnyElement, Div, FontWeight, PathBuilder, Render, Role, Stateful, WindowControlArea, canvas,
    div, linear_color_stop, linear_gradient, rgb,
};

use theme::*;

// Window padding, the page border and the header above the workspace.
const CHROME: f32 = 68.;
// The composer, its context row and four lines of transcript.
const CHAT_MINIMUM: f32 = 216.;
pub(super) fn terminal_height(viewport: gpui::Pixels, expanded: bool) -> gpui::Pixels {
    let room = viewport - px(CHROME);
    if expanded {
        return room;
    }
    // On a short window the terminal yields before the composer is hidden.
    (viewport * 0.405)
        .min(px(370.))
        .min(room - px(CHAT_MINIMUM))
        .max(px(102.))
}

struct ResizeSidebar;
pub(super) fn sidebar_width(wanted: gpui::Pixels, viewport: gpui::Pixels) -> gpui::Pixels {
    let minimum = px(198.);
    wanted.clamp(minimum, (viewport - px(510.)).clamp(minimum, px(420.)))
}

fn row() -> Div {
    div().flex().items_center()
}
fn column() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
fn muted(label: impl Into<gpui::SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(TEXT_MUTED)
        .child(label.into())
}
fn dot(color: gpui::Rgba) -> Div {
    div().size(px(7.)).flex_shrink_0().rounded_full().bg(color)
}
fn mark(d: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let at = |x: f32, y: f32| bounds.origin + point(px(x * d / 48.), px(y * d / 48.));
            // The product mark keeps its own colours on every surface.
            for (color, pts) in [
                (0xb7d3ff, [(0., 41.), (19., 7.), (29., 7.), (10., 41.)]),
                (0x507df8, [(19., 7.), (29., 7.), (48., 41.), (38., 41.)]),
                (0x81a9ff, [(14., 41.), (24., 23.), (34., 41.), (24., 38.)]),
            ] {
                let mut b = PathBuilder::fill();
                b.move_to(at(pts[0].0, pts[0].1));
                for (x, y) in &pts[1..] {
                    b.line_to(at(*x, *y));
                }
                b.close();
                if let Ok(path) = b.build() {
                    window.paint_path(path, rgb(color))
                }
            }
        },
    )
    .size(px(d))
    .flex_shrink_0()
}

#[derive(Clone, Copy)]
enum Icon {
    Branch,
    Check,
    History,
    Search,
    Close,
    Chat,
    Pin,
    Archive,
    More,
    Folder,
    Note,
    Sidebar,
    File,
    Reload,
    Up,
    Diff,
    Copy,
    Save,
    Pen,
    Reveal,
    Moon,
    Terminal,
    Stop,
    Expand,
    Down,
}
fn icon(which: Icon) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let lines: &[&[(i8, i8)]] = match which {
                Icon::Branch => &[
                    &[(4, 6), (4, 12)],
                    &[(2, 2), (6, 2), (6, 6), (2, 6), (2, 2)],
                    &[(2, 12), (6, 12), (6, 16), (2, 16), (2, 12)],
                    &[(6, 13), (12, 10), (14, 6)],
                    &[(12, 2), (16, 2), (16, 6), (12, 6), (12, 2)],
                ],
                Icon::Check => &[&[(2, 9), (7, 14), (16, 4)]],
                Icon::History => &[
                    &[
                        (2, 8),
                        (3, 5),
                        (6, 3),
                        (10, 2),
                        (14, 4),
                        (16, 8),
                        (15, 12),
                        (12, 15),
                        (8, 16),
                        (4, 14),
                    ],
                    &[(1, 4), (2, 8), (6, 7)],
                    &[(9, 5), (9, 9), (12, 11)],
                ],
                Icon::Search => &[
                    &[
                        (7, 2),
                        (10, 3),
                        (12, 6),
                        (12, 9),
                        (9, 12),
                        (6, 12),
                        (3, 10),
                        (2, 7),
                        (3, 4),
                        (7, 2),
                    ],
                    &[(11, 11), (16, 16)],
                ],
                Icon::Close => &[&[(4, 4), (14, 14)], &[(14, 4), (4, 14)]],
                Icon::Chat => &[&[
                    (2, 3),
                    (16, 3),
                    (16, 13),
                    (8, 13),
                    (4, 16),
                    (4, 13),
                    (2, 13),
                    (2, 3),
                ]],
                Icon::Archive => &[
                    &[(2, 3), (16, 3), (16, 6), (2, 6), (2, 3)],
                    &[(3, 6), (3, 15), (15, 15), (15, 6)],
                    &[(7, 9), (11, 9)],
                ],
                Icon::Pin => &[
                    &[
                        (7, 3),
                        (15, 3),
                        (15, 5),
                        (13, 6),
                        (13, 9),
                        (15, 11),
                        (15, 12),
                        (7, 12),
                        (7, 11),
                        (9, 9),
                        (9, 6),
                        (7, 5),
                        (7, 3),
                    ],
                    &[(11, 12), (11, 16)],
                ],
                Icon::More => &[&[(2, 9), (5, 9)], &[(8, 9), (11, 9)], &[(14, 9), (17, 9)]],
                Icon::Terminal => &[
                    &[(1, 3), (17, 3), (17, 15), (1, 15), (1, 3)],
                    &[(4, 6), (7, 9), (4, 12)],
                    &[(9, 12), (14, 12)],
                ],
                Icon::Stop => &[&[(4, 4), (14, 4), (14, 14), (4, 14), (4, 4)]],
                Icon::Expand => &[
                    &[(2, 8), (2, 3), (7, 3)],
                    &[(11, 3), (16, 3), (16, 8)],
                    &[(2, 11), (2, 15), (7, 15)],
                    &[(11, 15), (16, 15), (16, 11)],
                ],
                Icon::Down => &[&[(4, 7), (9, 12), (14, 7)]],
                Icon::Folder => &[
                    &[(2, 14), (2, 3), (7, 3), (9, 5), (15, 5), (15, 7)],
                    &[(2, 14), (4, 7), (16, 7), (14, 14), (2, 14)],
                ],
                Icon::Note => &[
                    &[(9, 3), (3, 3), (3, 15), (15, 15), (15, 9)],
                    &[(7, 11), (8, 8), (14, 2), (16, 4), (10, 10), (7, 11)],
                ],
                Icon::Sidebar => &[
                    &[(2, 3), (16, 3), (16, 15), (2, 15), (2, 3)],
                    &[(7, 3), (7, 15)],
                ],
                Icon::File => &[
                    &[(4, 2), (10, 2), (14, 6), (14, 16), (4, 16), (4, 2)],
                    &[(10, 2), (10, 6), (14, 6)],
                    &[(6, 9), (12, 9)],
                    &[(6, 12), (10, 12)],
                ],
                Icon::Reload => &[
                    &[
                        (15, 7),
                        (12, 4),
                        (8, 3),
                        (5, 4),
                        (3, 7),
                        (3, 11),
                        (6, 14),
                        (10, 15),
                        (14, 13),
                        (15, 11),
                    ],
                    &[(15, 3), (15, 7), (11, 7)],
                ],
                Icon::Up => &[&[(4, 8), (9, 3), (14, 8)], &[(9, 3), (9, 15)]],
                Icon::Diff => &[
                    &[(2, 5), (8, 5)],
                    &[(5, 2), (5, 8)],
                    &[(2, 15), (16, 3)],
                    &[(10, 13), (16, 13)],
                ],
                Icon::Copy => &[
                    &[(6, 6), (15, 6), (15, 16), (6, 16), (6, 6)],
                    &[(3, 12), (3, 2), (12, 2), (12, 4)],
                ],
                Icon::Save => &[
                    &[(3, 3), (12, 3), (15, 6), (15, 15), (3, 15), (3, 3)],
                    &[(6, 15), (6, 10), (12, 10), (12, 15)],
                    &[(6, 3), (6, 7), (11, 7), (11, 3)],
                ],
                Icon::Pen => &[
                    &[(3, 15), (4, 11), (13, 2), (16, 5), (7, 14), (3, 15)],
                    &[(11, 4), (14, 7)],
                ],
                Icon::Reveal => &[
                    &[(9, 3), (15, 3), (15, 9)],
                    &[(15, 3), (7, 11)],
                    &[(6, 4), (3, 4), (3, 15), (14, 15), (14, 12)],
                ],
                Icon::Moon => &[&[
                    (10, 2),
                    (6, 3),
                    (3, 6),
                    (3, 11),
                    (6, 14),
                    (10, 15),
                    (14, 13),
                    (16, 9),
                    (13, 10),
                    (10, 9),
                    (8, 6),
                    (10, 2),
                ]],
            };
            let mut path = PathBuilder::stroke(px(1.25));
            let at = |(x, y): (i8, i8)| bounds.origin + point(px(x as f32), px(y as f32));
            for line in lines {
                path.move_to(at(line[0]));
                for &p in &line[1..] {
                    path.line_to(at(p));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, ICON)
            }
        },
    )
    .size(px(18.))
    .flex_shrink_0()
}

fn button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<String>,
    glyph: Icon,
    cmd: Command,
    cx: &mut Context<Axio>,
) -> Stateful<Div> {
    let label = label.into();
    let save = matches!(cmd, Command::Save | Command::Ask);
    row()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .focusable()
        .tab_stop(true)
        .border_2()
        .border_color(CLEAR)
        .focus_visible(|s| s.border_color(FOCUS_RING))
        .gap(px(8.))
        .h(px(32.))
        .px(px(7.))
        .rounded(px(7.))
        .flex_shrink_0()
        .cursor_pointer()
        .hover(move |s| {
            s.bg(if save {
                ACTION_PRIMARY_HOVER
            } else {
                SURFACE_HOVER
            })
        })
        .active(move |s| {
            s.bg(if save {
                ACTION_PRIMARY_ACTIVE
            } else {
                SURFACE_ACTIVE
            })
        })
        .child(icon(glyph))
        .when(!label.is_empty(), |d| {
            d.child(div().min_w_0().truncate().child(label))
        })
        .on_click(cx.listener(move |app, _, window, cx| app.act(cmd.clone(), window, cx)))
}
fn question(text: &str) -> Div {
    row().justify_end().flex_shrink_0().child(
        div()
            .max_w(gpui::relative(0.9))
            .rounded(px(13.))
            .bg(SURFACE_PROMPT)
            .px(px(14.))
            .py(px(9.))
            .text_size(px(14.))
            .line_height(px(21.))
            .child(text.to_owned()),
    )
}
// The edge of a text input. The ring is a pixel wider than the resting edge
// and the padding gives that pixel back, so nothing moves when focus arrives.
fn input(padding: f32, focused: bool) -> Div {
    let d = column().bg(SURFACE_INPUT);
    if focused {
        d.border_2().border_color(FOCUS_RING).p(px(padding - 1.))
    } else {
        d.border_1().border_color(BORDER_STRONG).p(px(padding))
    }
}
fn primary(b: Stateful<Div>) -> Stateful<Div> {
    b.bg(ACTION_PRIMARY)
        .text_color(ACTION_PRIMARY_TEXT)
        .font_weight(FontWeight::MEDIUM)
}
fn name(p: &Path) -> String {
    p.file_name()
        .unwrap_or(p.as_os_str())
        .to_string_lossy()
        .into_owned()
}
// Show enough of a checkout path to distinguish same-named projects.
fn project_label(projects: &[Project], index: usize) -> String {
    let root = &projects[index].root;
    for parent in root.ancestors().skip(1) {
        let suffix = root.strip_prefix(parent).unwrap();
        if !projects
            .iter()
            .enumerate()
            .any(|(i, p)| i != index && p.root.ends_with(suffix))
        {
            return suffix.to_string_lossy().into_owned();
        }
    }
    root.display().to_string()
}

fn drag() -> Div {
    row()
        .min_w_0()
        .flex_1()
        .h_full()
        .window_control_area(WindowControlArea::Drag)
}

impl Axio {
    fn draft(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.project();
        let action = if self.index == 0 {
            button(
                "choose",
                if p.chat().note.is_empty() {
                    "Open project"
                } else {
                    "Move draft to project…"
                },
                Icon::Folder,
                Command::Pick,
                cx,
            )
        } else {
            button("show", "Show in Finder", Icon::Reveal, Command::Reveal, cx)
        };
        column()
            .flex_1()
            .w_full()
            .items_center()
            .justify_center()
            .px(px(26.))
            .child(mark(48.))
            .child(
                div()
                    .text_size(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .mt(px(18.))
                    .mb(px(32.))
                    .child(if self.index == 0 {
                        "What should we work on?"
                    } else {
                        "What’s the next change?"
                    }),
            )
            .child(
                input(6., self.editor.focused(window, cx))
                    .w_full()
                    .max_w(px(728.))
                    .rounded(px(16.))
                    .gap(px(4.))
                    .child(div().w_full().h(px(88.)).child(self.editor.view.clone()))
                    .child(
                        row()
                            .px(px(5.))
                            .pb(px(4.))
                            .gap(px(8.))
                            .child(action)
                            .child(div().flex_1())
                            .child(if p.chat().note.is_empty() {
                                muted("Local draft").mr(px(10.)).into_any_element()
                            } else {
                                primary(button(
                                    "write",
                                    "Save draft…",
                                    Icon::Save,
                                    Command::Save,
                                    cx,
                                ))
                                .into_any_element()
                            }),
                    ),
            )
            .child(
                row()
                    .mt(px(14.))
                    .gap(px(12.))
                    .h(px(32.))
                    .text_color(TEXT_SECONDARY)
                    .when(self.index == 0 && self.sample.is_some(), |s| {
                        s.child(button(
                            "try",
                            "Try Nocturne",
                            Icon::Moon,
                            Command::Sample,
                            cx,
                        ))
                    })
                    .when(self.index != 0, |s| {
                        s.child(muted("Pick a file in the sidebar to edit it."))
                    }),
            )
            .into_any_element()
    }
    fn file(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let b = self.project().current().unwrap();
        let info = if self.project().review {
            if b.dirty() {
                "Reviewing edits since opening or saving"
            } else {
                "No edits to review"
            }
        } else if b.dirty() {
            "Unsaved edits"
        } else {
            "Unmodified"
        };
        column()
            .flex_1()
            .w_full()
            .bg(SURFACE_SUNKEN)
            .child(
                row()
                    .h(px(48.))
                    .px(px(7.))
                    .gap(px(3.))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(BORDER_DEFAULT)
                    .child(if self.project().review {
                        button("edit", "Edit", Icon::Pen, Command::Review, cx)
                    } else {
                        button("review", "Review", Icon::Diff, Command::Review, cx)
                    })
                    .child(div().flex_1())
                    .child(button(
                        "reload-file",
                        "Reload",
                        Icon::Reload,
                        Command::Reload,
                        cx,
                    ))
                    .child(button("copy", "Copy…", Icon::Copy, Command::CopyTo, cx))
                    .when(b.dirty(), |s| {
                        s.child(primary(button(
                            "save",
                            "Save",
                            Icon::Save,
                            Command::Save,
                            cx,
                        )))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    // Tab indents a file being edited. A review is read-only,
                    // so there it moves focus like anywhere else.
                    .when(!self.project().review, |s| s.key_context("FileEditor"))
                    .border_2()
                    .border_color(if self.document.focused(window, cx) {
                        FOCUS_RING
                    } else {
                        CLEAR
                    })
                    .child(self.document.view.clone()),
            )
            .child(
                row()
                    .flex_shrink_0()
                    .h(px(36.))
                    .border_t_1()
                    .border_color(BORDER_DEFAULT)
                    .px(px(18.))
                    .gap(px(8.))
                    .child(dot(if b.dirty() {
                        STATUS_INFO_FG
                    } else {
                        STATUS_NEUTRAL_FG
                    }))
                    .child(muted(info))
                    .child(div().flex_1())
                    .child(muted(format!(
                        "{} lines   ·   UTF-8",
                        b.text.lines().count()
                    ))),
            )
            .into_any_element()
    }
}

impl Render for Axio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let width = sidebar_width(self.sidebar_width, viewport.width);
        let area = viewport.width - if self.sidebar { width } else { px(0.) } - px(46.);
        let term_height = terminal_height(viewport.height, self.work().expanded);
        if self.work().panel
            && let Some(t) = self.work_mut().shell.as_mut()
        {
            t.resize(
                ((f32::from(term_height) - 48.) / 18.).clamp(3., 120.) as u16,
                (f32::from(area) / 7.85).clamp(25., 320.) as u16,
            );
        }
        let p = self.project();
        let space = area + px(30.);
        let dock_size = dock_width(self.dock_width, space);
        let split = p.dock.is_some() && dock_size.is_some();
        let chat_visible = p.dock.is_none() || split;
        let title = if self.index == 0 {
            "Scratchpad".into()
        } else {
            p.chat().label()
        };
        let mut head = row()
            .flex_shrink_0()
            .h(px(49.))
            .border_b_1()
            .border_color(BORDER_SUBTLE)
            .px(px(11.))
            .gap(px(4.))
            .when(!self.sidebar, |h| {
                h.pl(px(82.)).child(
                    button("reopen", "", Icon::Sidebar, Command::Sidebar, cx)
                        .aria_label("Show sidebar"),
                )
            })
            .child(
                drag().pl(px(6.)).gap(px(8.)).child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                ),
            );
        if self.index != 0 {
            head = head
                .child(
                    button("manage", "", Icon::More, Command::Manage, cx)
                        .aria_label("Chat options")
                        .when(self.manage, |s| s.bg(SURFACE_SELECTED)),
                )
                .when(!chat_visible || p.work.expanded, |s| {
                    s.child(
                        button("chat", "", Icon::Chat, Command::Draft, cx)
                            .aria_label("Return to chat"),
                    )
                })
                .when(
                    p.chat().agent.running() && (!chat_visible || p.work.expanded),
                    |s| {
                        s.child(
                            button("stop-head", "Stop", Icon::Stop, Command::Stop, cx)
                                .bg(ACTION_DANGER),
                        )
                    },
                )
                .child(
                    button("files", "Files", Icon::Folder, Command::Files, cx)
                        .when(matches!(p.dock, Some(Dock::Files | Dock::Editor)), |s| {
                            s.bg(SURFACE_SELECTED)
                        })
                        .when(p.buffers.values().any(project::Buffer::dirty), |s| {
                            s.child(dot(STATUS_INFO_FG))
                        }),
                )
                .child(
                    button("changes", "Changes", Icon::Diff, Command::Changes, cx)
                        .when(p.dock == Some(Dock::Changes), |s| s.bg(SURFACE_SELECTED)),
                );
        }
        head = head.child(
            button(
                "terminal",
                "Terminal",
                Icon::Terminal,
                Command::Terminal,
                cx,
            )
            .when(p.work.panel, |s| s.bg(SURFACE_SELECTED))
            .when(
                !p.work.panel
                    && p.work
                        .shell
                        .as_ref()
                        .is_some_and(terminal::Terminal::running),
                |s| s.child(dot(STATUS_SUCCESS_FG)),
            ),
        );
        let tools = row()
            .flex_shrink_0()
            .h(px(43.))
            .px(px(12.))
            .gap(px(3.))
            .bg(SURFACE_RAISED)
            .child(button(
                "pin",
                if p.chat().pinned { "Unpin" } else { "Pin" },
                Icon::Pin,
                Command::Pin,
                cx,
            ))
            .child(button("rename", "Rename", Icon::Pen, Command::Rename, cx))
            .when(!p.chat().agent.running(), |s| {
                s.child(button(
                    "archive",
                    "Archive",
                    Icon::Archive,
                    Command::Archive,
                    cx,
                ))
            })
            .child(div().flex_1())
            .when(p.chat().agent.session.is_some(), |s| {
                s.child(
                    button("copy-id", "Copy ID", Icon::Copy, Command::CopySession, cx)
                        .aria_label("Copy session ID"),
                )
            })
            .when(p.chat().agent.session.is_none(), |s| {
                s.child(muted("This window").truncate())
            });
        // Stretch the columns to the row and clip them. Centring let a tall
        // transcript grow past both edges, over the header and the terminal.
        let content = div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .overflow_hidden()
            .when(chat_visible, |s| {
                s.child(if self.index == 0 {
                    self.draft(window, cx)
                } else {
                    self.conversation(window, cx)
                })
            })
            .when(split, |s| s.child(dock::divider(cx)))
            .when(p.dock.is_some(), |s| {
                s.child(self.dock(dock_size, window, cx))
            });
        let page = column()
            .flex_1()
            .h_full()
            .bg(SURFACE_PANEL)
            .overflow_hidden()
            .rounded(px(12.))
            .border_1()
            .border_color(BORDER_SUBTLE)
            .child(head)
            .when(self.manage && self.index != 0, |s| s.child(tools))
            .when(!p.work.expanded, |d| d.child(content))
            .when(p.work.panel, |d| {
                d.child(self.terminal_panel(term_height, window, cx))
            })
            .when(!self.notice.is_empty(), |d| {
                d.child(
                    div()
                        .px(px(18.))
                        .py(px(10.))
                        .bg(STATUS_INFO_BG)
                        .child(self.notice.clone()),
                )
            });
        macro_rules! handle {
            ($action:ty,$cmd:ident) => {
                cx.listener(|app, _: &$action, window, cx| app.act(Command::$cmd, window, cx))
            };
        }
        row()
            .size_full()
            .key_context("Axio")
            .bg(SURFACE_CANVAS)
            .text_color(TEXT_PRIMARY)
            .text_size(px(13.))
            .track_focus(&self.focus)
            .on_action(|_: &Undo, _, cx| editor::history(false, cx))
            .on_action(|_: &Redo, _, cx| editor::history(true, cx))
            .on_action(handle!(ShowTerminal, Terminal))
            .on_action(handle!(ShowFiles, Files))
            .on_action(handle!(ShowChanges, Changes))
            .on_action(handle!(FindChat, Search))
            .on_action(handle!(StartChat, NewChat))
            .on_action(handle!(CancelField, CancelField))
            .on_action(handle!(AskAgent, Ask))
            .on_action(handle!(StopAgent, Stop))
            .on_action(handle!(Open, Pick))
            .on_action(handle!(Save, Save))
            .on_action(handle!(CopyTo, CopyTo))
            .on_action(handle!(Review, Review))
            .on_action(handle!(Reload, Reload))
            .on_action(handle!(FocusChat, Draft))
            .on_action(handle!(FocusFile, FocusFile))
            .on_action(cx.listener(|app, _: &FocusNext, window, cx| {
                app.act(Command::Step(true), window, cx)
            }))
            .on_action(cx.listener(|app, _: &FocusPrevious, window, cx| {
                app.act(Command::Step(false), window, cx)
            }))
            .on_action(cx.listener(|app, _: &NextRegion, window, cx| {
                app.act(Command::Region(true), window, cx)
            }))
            .on_action(cx.listener(|app, _: &PreviousRegion, window, cx| {
                app.act(Command::Region(false), window, cx)
            }))
            .on_action(handle!(Sidebar, Sidebar))
            .on_action(handle!(Close, Close))
            .on_action(handle!(CloseWindow, CloseWindow))
            .on_action(handle!(Quit, CloseWindow))
            .on_action(handle!(Narrower, Narrower))
            .on_action(handle!(Wider, Wider))
            .when(self.sidebar, |s| {
                s.child(self.navigation(width, cx)).child(
                    div()
                        .id("sidebar-divider")
                        .w(px(6.))
                        .h_full()
                        .flex_shrink_0()
                        .cursor_col_resize()
                        .hover(|s| s.bg(SURFACE_GRIP))
                        .on_drag(ResizeSidebar, |_, _, _, cx| cx.new(|_| gpui::EmptyView))
                        .on_drag_move::<ResizeSidebar>(cx.listener(
                            |app, ev: &gpui::DragMoveEvent<ResizeSidebar>, window, cx| {
                                app.sidebar_width = sidebar_width(
                                    ev.event.position.x + px(3.),
                                    window.viewport_size().width,
                                );
                                cx.notify();
                            },
                        )),
                )
            })
            .child(
                row()
                    .h_full()
                    .min_w_0()
                    .flex_1()
                    .py(px(7.))
                    .pr(px(7.))
                    .when(!self.sidebar, |s| s.pl(px(7.)))
                    .child(page),
            )
    }
}

#[cfg(test)]
#[test]
fn sidebar_leaves_space_for_review_at_the_minimum_window_width() {
    assert_eq!(sidebar_width(px(410.), px(730.)), px(220.));
    assert_eq!(sidebar_width(px(36.), px(1080.)), px(198.));
    assert_eq!(sidebar_width(px(310.), px(950.)), px(310.));
    assert_eq!(sidebar_width(px(720.), px(1600.)), px(420.));
}

#[cfg(test)]
#[test]
fn terminal_leaves_the_composer_and_some_transcript_visible() {
    for height in [470., 560., 774., 1400.] {
        let terminal = terminal_height(px(height), false);
        let chat = px(height) - px(CHROME) - terminal;
        assert!(chat >= px(CHAT_MINIMUM), "{height}: chat is {chat:?}");
        assert!(terminal >= px(102.), "{height}: terminal is {terminal:?}");
    }
    assert_eq!(terminal_height(px(470.), false), px(186.));
    assert_eq!(terminal_height(px(1400.), false), px(370.));
    assert_eq!(terminal_height(px(774.), true), px(706.));
}

fn ansi_color(color: vt100::Color, base: gpui::Rgba) -> gpui::Rgba {
    const PALETTE: [u32; 16] = [
        0x282c36, 0xff8895, 0x81dcb1, 0xe7c075, 0x78aaff, 0xcba4ff, 0x72d6e3, 0xdadfe8, 0x8590a7,
        0xffa8a5, 0xa7f2ca, 0xffda89, 0x98c0ff, 0xe1bfff, 0xadf4f5, 0xffffff,
    ];
    rgb(match color {
        vt100::Color::Default => return base,
        vt100::Color::Rgb(r, g, b) => (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b),
        vt100::Color::Idx(n) if n < 16 => PALETTE[n as usize],
        vt100::Color::Idx(n) if n >= 232 => u32::from(8 + (n - 232) * 10) * 0x010101,
        vt100::Color::Idx(n) => {
            let c = |k: u8| if k == 0 { 0 } else { 55 + 40 * u32::from(k) };
            let v = n - 16;
            c(v / 36) << 16 | c(v / 6 % 6) << 8 | c(v % 6)
        }
    })
}
fn terminal_line(screen: &vt100::Screen, y: u16, focused: bool) -> gpui::StyledText {
    let mut s = String::new();
    let mut styles: Vec<(std::ops::Range<usize>, gpui::HighlightStyle)> = Vec::new();
    let cursor = screen.cursor_position();
    for x in 0..screen.size().1.get() {
        let Some(c) = screen.cell(y, x) else { continue };
        if c.is_wide_continuation() {
            continue;
        }
        let from = s.len();
        s.push_str(if c.has_contents() { c.contents() } else { " " });
        let mut fg = ansi_color(c.fgcolor(), TEXT_TERMINAL);
        let mut bg = ansi_color(c.bgcolor(), SURFACE_TERMINAL);
        if c.inverse() {
            std::mem::swap(&mut fg, &mut bg);
        }
        if focused && screen.scrollback() == 0 && !screen.hide_cursor() && cursor == (y, x) {
            fg = SURFACE_TERMINAL;
            bg = STATUS_INFO_FG;
        }
        let style = gpui::HighlightStyle {
            color: Some(fg.into()),
            background_color: Some(bg.into()),
            font_weight: c.bold().then_some(FontWeight::BOLD),
            ..Default::default()
        };
        if let Some((range, prev)) = styles.last_mut()
            && *prev == style
        {
            range.end = s.len();
        } else {
            styles.push((from..s.len(), style));
        }
    }
    gpui::StyledText::new(s).with_highlights(styles)
}

impl Axio {
    fn terminal_panel(
        &self,
        height: gpui::Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shell = self.work().shell.as_ref().unwrap();
        let screen = shell.parser.screen();
        let focused = self.terminal_focus.is_focused(window) && shell.running();
        let mut title = row()
            .px(px(12.))
            .h(px(40.))
            .flex_shrink_0()
            .gap(px(7.))
            .child(icon(Icon::Terminal))
            .child(div().font_weight(FontWeight::MEDIUM).child("zsh"))
            .child(
                muted(match shell.exit {
                    Some(code) => format!("Exited {code}"),
                    None if screen.scrollback() > 0 => format!("{} lines up", screen.scrollback()),
                    None => name(&self.project().root),
                })
                .truncate(),
            )
            .child(div().flex_1());
        title = title
            .child(if shell.running() {
                button("int", "Interrupt", Icon::Stop, Command::Interrupt, cx)
            } else {
                button("newsh", "Restart", Icon::Reload, Command::Restart, cx)
            })
            .child(
                button("max", "", Icon::Expand, Command::Expand, cx).aria_label(
                    if self.work().expanded {
                        "Restore split"
                    } else {
                        "Expand terminal"
                    },
                ),
            )
            .child(
                button("hide-term", "", Icon::Down, Command::Terminal, cx)
                    .aria_label("Hide terminal"),
            );
        let content = column()
            .id("terminal-grid")
            .track_focus(&self.terminal_focus)
            // Tab goes to the shell here, so ⌃Tab is the way out.
            .key_context("Terminal")
            .role(Role::Terminal)
            .aria_label("Project shell")
            .flex_1()
            .px(px(13.))
            .overflow_hidden()
            .font_family("Menlo")
            .text_size(px(13.))
            .line_height(px(18.))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|app, _, window, cx| {
                    window.focus(&app.terminal_focus, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|app, e: &gpui::KeyDownEvent, window, cx| {
                if let Some(bytes) = app
                    .work()
                    .shell
                    .as_ref()
                    .and_then(|t| terminal::key_bytes(&e.keystroke, t.parser.screen()))
                {
                    app.send_keys(&bytes, window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|app, _: &Paste, window, cx| {
                if let Some(s) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    if let Some(bytes) = app
                        .work()
                        .shell
                        .as_ref()
                        .and_then(|t| terminal::paste_bytes(&s, t.parser.screen()))
                    {
                        app.send_keys(&bytes, window, cx);
                    } else {
                        app.notice =
                            "Paste a single line or use a program with bracketed paste.".into();
                        cx.notify();
                    }
                }
            }))
            .on_action(cx.listener(|app, _: &Copy, _, cx| {
                if let Some(t) = &app.work().shell {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                        t.parser.screen().contents(),
                    ));
                }
            }))
            .on_scroll(cx.listener(|app, e: &gpui::ScrollEvent, _, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(18.)).y);
                if let Some(t) = &mut app.work_mut().shell
                    && dy.abs() >= 1.
                {
                    let screen = t.parser.screen_mut();
                    let offset = (screen.scrollback() as isize + (dy / 12.).round() as isize).max(0)
                        as usize;
                    screen.set_scrollback(offset);
                    cx.notify();
                }
            }))
            .children((0..screen.size().0.get()).map(|y| {
                div()
                    .h(px(18.))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .child(terminal_line(screen, y, focused))
            }));
        column()
            .w_full()
            .h(height)
            .flex_shrink_0()
            .bg(SURFACE_TERMINAL)
            .border_t_2()
            .border_color(if self.terminal_focus.is_focused(window) {
                FOCUS_RING
            } else {
                BORDER_DEFAULT
            })
            .child(title)
            .child(content)
            .into_any_element()
    }

    fn conversation(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let work = self.work();
        let a = &self.project().chat().agent;
        let mut messages = column()
            .id(format!("turns-{}-{}", self.index, self.project().selected))
            .track_scroll(&self.project().chat().scroll)
            .flex_1()
            .overflow_y_scroll()
            .w_full()
            .gap(px(19.))
            .pt(px(20.))
            .pb(px(14.));
        let p = self.project();
        let empty = a.history.is_empty() && p.chat().transcript.is_none();
        if let Some(history) = &p.chat().transcript {
            let start = history.len().saturating_sub(200);
            messages = messages.child(
                row()
                    .gap(px(10.))
                    .child(icon(Icon::History))
                    .child(muted(if start > 0 {
                        "Recent saved messages"
                    } else {
                        "Earlier in this chat"
                    }))
                    .child(div().flex_1().h(px(1.)).bg(BORDER_DEFAULT)),
            );
            for part in &history[start..] {
                messages = messages.child(match part {
                    saved::Part::Question(text) => question(text),
                    saved::Part::Reply(text) => column()
                        .flex_shrink_0()
                        .gap(px(7.))
                        .child(
                            row()
                                .gap(px(8.))
                                .child(mark(18.))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child("Axio")),
                        )
                        .child(
                            div()
                                .text_size(px(14.))
                                .line_height(px(22.))
                                .child(text.clone()),
                        ),
                    saved::Part::Text(text) => div()
                        .text_size(px(14.))
                        .line_height(px(22.))
                        .child(text.clone()),
                    saved::Part::Interrupted => row()
                        .gap(px(7.))
                        .child(dot(STATUS_WARNING_FG))
                        .child(muted("Stopped before finishing").text_color(STATUS_WARNING_FG)),
                });
            }
        }
        if empty {
            messages = messages
                .justify_center()
                .items_center()
                .gap(px(14.))
                .when(!work.panel, |s| s.child(mark(40.)))
                .child(
                    div()
                        .text_size(px(26.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("What should we work on?"),
                )
                .child(muted("Ask about your code or open a file to edit it."));
        }
        for (i, answer) in a.history.iter().enumerate() {
            messages = messages.child(
                column()
                    .gap(px(10.))
                    .flex_shrink_0()
                    .child(question(&answer.prompt))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(mark(18.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("Axio"))
                            .child(
                                muted(answer.status)
                                    .when(answer.complete(), |s| s.text_color(STATUS_SUCCESS_FG)),
                            )
                            .child(div().flex_1())
                            .when(!answer.text.is_empty(), |s| {
                                s.child(
                                    button(
                                        format!("copy-reply-{i}"),
                                        "",
                                        Icon::Copy,
                                        Command::CopyAnswer(i),
                                        cx,
                                    )
                                    .aria_label("Copy reply"),
                                )
                            }),
                    )
                    .when(
                        !answer.complete() && !a.running() && self.project().chat().note.is_empty(),
                        |s| {
                            s.child(row().child(button(
                                format!("reuse-{i}"),
                                "Use prompt again",
                                Icon::Pen,
                                Command::ReusePrompt(i),
                                cx,
                            )))
                        },
                    )
                    .when(!answer.tools.is_empty(), |s| {
                        s.child(muted(answer.tools.join("  ·  ")))
                    })
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(22.))
                            .child(answer.text.clone()),
                    ),
            );
        }
        let model = if work::scripted() {
            "Offline fixture"
        } else if a.chatgpt {
            "ChatGPT · gpt-6-luna"
        } else {
            "Default model"
        };
        let mut controls = row().pb(px(3.)).px(px(5.)).gap(px(6.));
        if work::scripted() || a.running() {
            controls = controls.child(muted(model).ml(px(8.)));
        } else {
            controls = controls.child(
                button("model", model, Icon::Down, Command::Model, cx)
                    .aria_label("Switch between default model and ChatGPT"),
            );
        }
        controls = controls
            .child(div().flex_1())
            .when(!work.running() && !p.chat().note.trim().is_empty(), |s| {
                s.child(muted("⌘↩").mr(px(4.)))
            })
            .child(if a.running() {
                button("stop", "Stop", Icon::Stop, Command::Stop, cx).bg(ACTION_DANGER)
            } else if let Some(i) = work.chats.iter().position(|chat| chat.agent.running()) {
                button(
                    "running",
                    "View run",
                    Icon::Chat,
                    Command::Chat(self.index, i),
                    cx,
                )
                .bg(STATUS_SUCCESS_BG)
            } else if p.chat().note.trim().is_empty() {
                row()
                    .id("send-empty")
                    .role(Role::Button)
                    .aria_label("Send · type a prompt first")
                    .h(px(32.))
                    .px(px(10.))
                    .gap(px(6.))
                    .rounded(px(8.))
                    .bg(SURFACE_DISABLED)
                    .text_color(TEXT_MUTED)
                    .child(icon(Icon::Up))
                    .child("Send")
            } else {
                primary(button("send", "Send", Icon::Up, Command::Ask, cx))
                    .aria_label("Send for confirmation, Command Return")
            });
        let label = project_label(&self.projects, self.index);
        let location = match &p.snapshot {
            Some(Ok(s)) if !p.stale && !s.branch.is_empty() => format!("{label} · {}", s.branch),
            Some(Ok(s)) if !p.stale && !s.base.is_empty() => format!("{label} · {}", s.base),
            _ => label,
        };
        let context = row()
            .gap(px(7.))
            .h(px(33.))
            .flex_shrink_0()
            .child(
                button("finder", location, Icon::Folder, Command::Reveal, cx)
                    .aria_label(format!("Show {} in Finder", p.root.display()))
                    .text_size(px(12.))
                    .min_w_0()
                    .flex_shrink(1.),
            )
            .child(div().flex_1())
            .child(muted("This Mac").flex_shrink_0())
            .child(muted("·"))
            .child(
                muted("Read-only agent")
                    .text_color(STATUS_INFO_FG)
                    .flex_shrink_0(),
            );
        let composer = input(6., self.editor.focused(window, cx))
            .rounded(px(13.))
            .gap(px(2.))
            .flex_shrink_0()
            .w_full()
            .child(
                div()
                    .w_full()
                    .h(px(if work.panel {
                        46.
                    } else if empty {
                        80.
                    } else {
                        62.
                    }))
                    .child(self.editor.view.clone()),
            )
            .when(work.running() && !p.chat().note.is_empty(), |s| {
                s.child(muted("Draft only · send when the turn ends").ml(px(8.)))
            })
            .child(controls);
        column()
            .flex_1()
            .items_center()
            .px(px(20.))
            .pb(px(14.))
            .child(
                column()
                    .w_full()
                    .max_w(px(736.))
                    .flex_1()
                    .when(empty && !work.panel, |s| s.justify_center())
                    .child(messages.when(empty && !work.panel, |s| s.flex_none().h(px(162.))))
                    .child(composer)
                    .child(context),
            )
            .into_any_element()
    }
}

#[test]
fn side_by_side_never_squeezes_the_composer_or_file_actions() {
    assert_eq!(dock_width(px(480.), px(740.)), None);
    assert_eq!(dock_width(px(700.), px(920.)), Some(px(504.)));
    assert_eq!(dock_width(px(100.), px(920.)), Some(px(386.)));
}

#[test]
fn identical_folders_on_different_checkouts_get_distinct_labels() {
    let roots = ["/alpha/work/clock", "/beta/work/clock", "/beta/work/docs"].map(|p| Project {
        root: p.into(),
        ..Default::default()
    });
    assert_eq!(project_label(&roots, 0), "alpha/work/clock");
    assert_eq!(project_label(&roots, 1), "beta/work/clock");
    assert_eq!(project_label(&roots, 2), "docs");
}
