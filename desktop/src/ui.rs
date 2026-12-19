mod browse;
pub(crate) use browse::Browser;
mod dock;
mod picker;
mod sidebar;
#[cfg(feature = "voice-demo")]
mod voice_demo;
use super::*;
pub(super) fn dock_width(wanted: gpui::Pixels, available: gpui::Pixels) -> Option<gpui::Pixels> {
    (available >= px(802.)).then(|| wanted.clamp(px(386.), available - px(416.)))
}
use gpui::{
    AnyElement, Div, FontWeight, PathBuilder, Render, Role, Stateful, Toggled, WindowControlArea,
    canvas, div, linear_color_stop, linear_gradient, rgb,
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

pub(super) fn clamp_height(height: gpui::Pixels, wanted: gpui::Pixels) -> gpui::Pixels {
    wanted.min(height - px(CHROME + CHAT_MINIMUM)).max(px(102.))
}
fn grid_size(
    width: gpui::Pixels,
    height: gpui::Pixels,
    cell: gpui::Size<gpui::Pixels>,
) -> (u16, u16) {
    (
        ((height - px(48.)) / cell.height).clamp(2., 120.) as u16,
        (width / cell.width).clamp(25., 320.) as u16,
    )
}
fn terminal_cell(cx: &App, scale: f32) -> gpui::Size<gpui::Pixels> {
    let system = cx.text_system();
    let font = system.resolve_font(&gpui::font(mono_family()));
    let font_size = px(13.) * scale;
    let width = system
        .advance(font, font_size, '0')
        .map_or(px(8.) * scale, |s| s.width);
    let height = system.ascent(font, font_size) + system.descent(font, font_size).abs();
    size(
        width.max(px(1.)),
        px(f32::from(height).max(18. * scale).ceil()),
    )
}

struct ResizeTerminal;

// Vertical space outside the text view: border and padding (14), gap
// (2), controls (35), context (33) and bottom margin (14).
const PROMPT_CHROME: f32 = 98.;

fn chat_layout(
    viewport: gpui::Pixels,
    panel: bool,
    expanded: bool,
    extra: gpui::Pixels,
    (content, line): (gpui::Pixels, gpui::Pixels),
    requested: Option<gpui::Pixels>,
) -> (gpui::Pixels, gpui::Pixels) {
    let room = viewport - px(CHROME) - extra;
    if expanded {
        return (px(0.), room);
    }
    let minimum_terminal = if panel { px(102.) } else { px(0.) };
    let available = room - minimum_terminal - px(PROMPT_CHROME);
    // Leave room for a line of conversation when possible. The native
    // scroller takes over at eight lines or when the window is short.
    let editor = (content.min(line * 8.) + px(24.))
        .min(available - px(32.))
        .max(px(46.).max(line + px(24.)));
    let terminal = if panel {
        requested
            .map_or_else(
                || terminal_height(viewport, false),
                |h| clamp_height(viewport, h),
            )
            .min(room - editor - px(PROMPT_CHROME + 72.))
            .max(minimum_terminal)
    } else {
        px(0.)
    };
    (editor, terminal)
}

// The empty conversation has a title and a hint, plus a mark on tall layouts.
fn greeting(room: gpui::Pixels, panel: bool, scale: f32) -> (bool, bool) {
    let room = room / scale.max(1.);
    (room >= px(110.), !panel && room >= px(162.))
}

struct ResizeSidebar;
pub(super) fn sidebar_width(wanted: gpui::Pixels, viewport: gpui::Pixels) -> gpui::Pixels {
    let minimum = px(198.);
    wanted.clamp(minimum, (viewport - px(510.)).clamp(minimum, px(420.)))
}

pub fn mono_family() -> &'static str {
    if cfg!(target_os = "windows") {
        "Consolas"
    } else if cfg!(target_os = "macos") {
        "Menlo"
    } else {
        "DejaVu Sans Mono"
    }
}

fn row() -> Div {
    div().flex().items_center()
}
fn column() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
fn muted(label: impl Into<gpui::SharedString>) -> Div {
    div()
        .text_size(type_size(12.))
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
    Settings,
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
    #[cfg(feature = "voice-local")]
    Wave,
    #[cfg(feature = "voice-local")]
    Speaker,
    #[cfg(feature = "voice-local")]
    Muted,
    Stop,
    Expand,
    Down,
}
fn icon(which: Icon) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let lines: &[&[(i8, i8)]] = match which {
                #[cfg(feature = "voice-local")]
                Icon::Wave => &[
                    &[(2, 7), (2, 11)],
                    &[(5, 4), (5, 14)],
                    &[(9, 1), (9, 17)],
                    &[(13, 5), (13, 13)],
                    &[(16, 7), (16, 11)],
                ],
                #[cfg(feature = "voice-local")]
                Icon::Speaker => &[
                    &[(1, 6), (5, 6), (9, 3), (9, 15), (5, 12), (1, 12), (1, 6)],
                    &[(12, 6), (13, 8), (13, 10), (12, 12)],
                    &[(14, 3), (16, 6), (16, 12), (14, 15)],
                ],
                #[cfg(feature = "voice-local")]
                Icon::Muted => &[
                    &[(1, 6), (5, 6), (9, 3), (9, 15), (5, 12), (1, 12), (1, 6)],
                    &[(12, 7), (16, 11)],
                    &[(12, 11), (16, 7)],
                ],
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
                Icon::Settings => &[
                    &[(1, 5), (4, 5)],
                    &[(9, 5), (17, 5)],
                    &[(4, 3), (8, 3), (8, 7), (4, 7), (4, 3)],
                    &[(1, 13), (10, 13)],
                    &[(14, 13), (17, 13)],
                    &[(10, 11), (14, 11), (14, 15), (10, 15), (10, 11)],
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
pub(super) fn project_label(projects: &[Project], index: usize) -> String {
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
            button(
                "show",
                keys::hint("Show in Finder", "Show project folder"),
                Icon::Reveal,
                Command::Reveal,
                cx,
            )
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
                    .text_size(type_size(28.))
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
    fn file_tabs(&self, cx: &mut Context<Self>) -> Div {
        let p = self.project();
        let mut strip = row()
            .id("file-tabs")
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .track_scroll(&self.tabs_scroll)
            .gap(px(3.));
        for (i, path) in p.tabs.iter().enumerate() {
            let current = Some(path) == p.active.as_ref();
            let dirty = p.buffers[path].dirty();
            let title = name(Path::new(path));
            let label = if dirty {
                format!("{path}, unsaved")
            } else {
                path.clone()
            };
            strip = strip.child(
                button(
                    ("file-tab", i),
                    title,
                    Icon::File,
                    Command::File(path.clone()),
                    cx,
                )
                .max_w(px(174.))
                .aria_label(label)
                .aria_selected(current)
                .when(current, |s| {
                    s.bg(SURFACE_SELECTED).font_weight(FontWeight::MEDIUM)
                })
                .when(!current, |s| s.text_color(TEXT_SECONDARY))
                .when(dirty, |s| s.child(dot(STATUS_INFO_FG))),
            );
        }
        row()
            .h(px(40.))
            .flex_shrink_0()
            .gap(px(4.))
            .px(px(7.))
            .bg(SURFACE_PANEL)
            .child(strip)
            .child(
                button(
                    "close-file",
                    "Close file",
                    Icon::Close,
                    Command::CloseFile,
                    cx,
                )
                .aria_label(format!(
                    "Close file {}",
                    p.active.as_deref().unwrap_or_default()
                )),
            )
    }

    fn file(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let b = self.project().current().unwrap();
        let info = if self.project().review {
            if b.dirty() {
                "Reviewing edits"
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
            .when_some(b.conflict.as_ref(), |d, state| {
                d.child(
                    div()
                        .bg(STATUS_WARNING_BG)
                        .text_color(STATUS_WARNING_FG)
                        .px(px(12.))
                        .py(px(7.))
                        .flex_shrink_0()
                        .child(match state {
                            project::Conflict::Unavailable => {
                                "File unavailable. Save a copy to keep this buffer."
                            }
                            project::Conflict::Changed(_) if self.project().review => {
                                "Comparing with the changed file on disk."
                            }
                            project::Conflict::Changed(_) => {
                                "Changed on disk. Review, save a copy or reload."
                            }
                        }),
                )
            })
            .when(self.project().tabs.len() > 1, |d| {
                d.child(self.file_tabs(cx))
            })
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
                    .when(b.dirty() && b.conflict.is_none(), |s| {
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
                    .when(!self.project().review, |s| {
                        s.key_context(if self.find == Some(find::Surface::Document) {
                            "FileEditor DocumentFind"
                        } else {
                            "FileEditor"
                        })
                    })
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
                    .when(
                        !self.project().review && self.document.selection().is_some(),
                        |s| {
                            s.child(
                                button(
                                    "add-selection",
                                    "Add selection",
                                    Icon::Chat,
                                    Command::AddSelection,
                                    cx,
                                )
                                .aria_label("Add selected file text to the draft"),
                            )
                        },
                    )
                    .when(
                        self.project().review || self.document.selection().is_none(),
                        |s| s.child(muted(info).truncate()),
                    )
                    .child(div().flex_1())
                    .child(muted(format!(
                        "Ln {}, Col {}   ·   UTF-8",
                        self.document.line(),
                        self.document.column()
                    ))),
            )
            .into_any_element()
    }
}

impl Render for Axio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.is_window_active()
            && self.picker.is_none()
            && !self.work().expanded
            && (self.project().dock.is_none() || !self.compact(window))
        {
            self.project_mut().chat_mut().unread = false;
        }
        let scale = self.text_size.factor();
        window.set_rem_size(px(16.) * scale);
        self.sync_transcript();
        let viewport = window.viewport_size();
        let width = sidebar_width(self.sidebar_width, viewport.width);
        let area = viewport.width - if self.sidebar { width } else { px(0.) } - px(46.);
        let mut extra = if self.find.is_some() { px(42.) } else { px(0.) };
        if self.replacement.is_some() {
            extra += px(42.);
        }
        if self.manage && self.index != 0 {
            extra += px(43.);
        }
        if self.notice.error {
            extra += px(80.);
        } else if !self.notice.text.is_empty() {
            extra += px(44.);
        }
        if self.work().running() && !self.project().chat().note.is_empty() && !self.work().expanded
        {
            extra += px(22.);
        }
        let prompt = if self.index == 0 || self.work().expanded {
            (px(0.), px(0.))
        } else {
            self.editor.prompt_height()
        };
        let (editor_height, term_height) = chat_layout(
            viewport.height,
            self.work().panel,
            self.work().expanded,
            extra,
            prompt,
            self.terminal_height,
        );
        if self.work().panel
            && self.output.is_none()
            && let Some(t) = self.work_mut().shell.as_mut()
        {
            let (rows, cols) = grid_size(area, term_height, terminal_cell(cx, scale));
            t.resize(rows, cols);
        }
        let p = self.project();
        let space = area + px(30.);
        let dock_size = dock_width(self.dock_width, space);
        let split = p.dock.is_some() && dock_size.is_some();
        let chat_visible = p.dock.is_none() || split;
        let on = |on: bool| if on { Toggled::True } else { Toggled::False };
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
                        .aria_expanded(self.manage)
                        .aria_toggled(on(self.manage))
                        .when(self.manage, |s| s.bg(SURFACE_SELECTED)),
                )
                .when(p.work.expanded, |s| {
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
                        .aria_toggled(on(matches!(p.dock, Some(Dock::Files | Dock::Editor))))
                        .when(matches!(p.dock, Some(Dock::Files | Dock::Editor)), |s| {
                            s.bg(SURFACE_SELECTED)
                        })
                        .when(p.buffers.values().any(project::Buffer::dirty), |s| {
                            s.child(dot(STATUS_INFO_FG))
                        }),
                )
                .child(
                    button("changes", "Changes", Icon::Diff, Command::Changes, cx)
                        .aria_toggled(on(p.dock == Some(Dock::Changes)))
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
            .aria_toggled(on(p.work.panel))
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
                    let room = viewport.height
                        - px(CHROME + PROMPT_CHROME)
                        - extra
                        - term_height
                        - editor_height;
                    self.conversation(editor_height, room, window, cx)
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
            .when_some(self.find, |s, surface| {
                let name = match surface {
                    find::Surface::Document if p.review => "Review",
                    find::Surface::Document => "File",
                    find::Surface::Terminal => "Output",
                    _ if self.find_pages().is_some() && self.page_find.indexed() => "All pages",
                    _ if self.find_pages().is_some() => "This page",
                    _ => "Conversation",
                };
                s.child(
                    row()
                        .h(px(42.))
                        .flex_shrink_0()
                        .px(px(10.))
                        .gap(px(6.))
                        .bg(SURFACE_RAISED)
                        .child(muted(name))
                        .child(
                            div()
                                .key_context("FindBar")
                                .flex_1()
                                .min_w_0()
                                .h(px(30.))
                                .child(self.find_box.view.clone()),
                        )
                        .child(muted(self.find_count.clone()))
                        .when(
                            surface == find::Surface::Document
                                && !p.review
                                && self.replacement.is_none(),
                            |s| {
                                s.child(
                                    button("show-replace", "", Icon::Pen, Command::ShowReplace, cx)
                                        .aria_label("Find and replace in file"),
                                )
                            },
                        )
                        .child(button(
                            "find-prev",
                            "Previous",
                            Icon::Up,
                            Command::FindPrevious,
                            cx,
                        ))
                        .child(button(
                            "find-next",
                            "Next",
                            Icon::Down,
                            Command::FindNext,
                            cx,
                        ))
                        .child(button(
                            "find-close",
                            "Done",
                            Icon::Close,
                            Command::CloseFind,
                            cx,
                        )),
                )
            })
            .when_some(self.replacement.as_ref(), |s, field| {
                s.child(
                    row()
                        .h(px(42.))
                        .flex_shrink_0()
                        .px(px(10.))
                        .gap(px(6.))
                        .bg(SURFACE_RAISED)
                        .child(
                            div()
                                .key_context("ReplaceBar")
                                .flex_1()
                                .min_w_0()
                                .h(px(30.))
                                .child(field.view.clone()),
                        )
                        .child(button(
                            "replace",
                            "Replace",
                            Icon::Pen,
                            Command::ReplaceOne,
                            cx,
                        ))
                        .child(button(
                            "replace-all",
                            "Replace all",
                            Icon::Pen,
                            Command::ReplaceAll,
                            cx,
                        )),
                )
            })
            .when(self.manage && self.index != 0, |s| s.child(tools))
            .when_some(self.picker.as_ref(), |d, picker| {
                d.child(self.picker_panel(picker, cx))
            })
            .when(self.picker.is_none() && !p.work.expanded, |d| {
                d.child(content)
            })
            // Above the terminal, because the shell keeps Tab once it has focus.
            .when(self.notice.error, |d| {
                d.child(
                    row()
                        .id("error")
                        .role(Role::Alert)
                        .flex_shrink_0()
                        .pl(px(18.))
                        .pr(px(8.))
                        .py(px(4.))
                        .gap(px(10.))
                        .bg(STATUS_DANGER_BG)
                        .border_t_1()
                        .border_color(STATUS_DANGER_FG)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .id("error-text")
                                .max_h(px(70.))
                                .overflow_y_scroll()
                                .text_color(STATUS_DANGER_FG)
                                .child(self.notice.text.clone()),
                        )
                        .child(
                            button("dismiss", "Dismiss", Icon::Close, Command::Dismiss, cx)
                                .aria_label("Dismiss error"),
                        ),
                )
            })
            .when(self.picker.is_none() && p.work.panel, |d| {
                d.child(self.terminal_panel(term_height, window, cx))
            })
            .when(!self.notice.text.is_empty() && !self.notice.error, |d| {
                d.child(
                    div()
                        .id("notice-text")
                        .max_h(px(44.))
                        .overflow_y_scroll()
                        .px(px(18.))
                        .py(px(10.))
                        .bg(STATUS_INFO_BG)
                        .child(self.notice.text.clone()),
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
            .text_size(type_size(13.))
            .track_focus(&self.focus)
            .map(|view| {
                #[cfg(axio_appkit)]
                let view = view
                    .on_action(|_: &Undo, _, cx| editor::history(false, cx))
                    .on_action(|_: &Redo, _, cx| editor::history(true, cx));
                view
            })
            .on_action(handle!(ShowTerminal, Terminal))
            .on_action(handle!(TallerTerminal, TallerTerminal))
            .on_action(handle!(ShorterTerminal, ShorterTerminal))
            .on_action(handle!(ResetTerminal, ResetTerminal))
            .on_action(handle!(ShowFiles, Files))
            .on_action(handle!(ShowChanges, Changes))
            .on_action(handle!(FindChat, Search))
            .on_action(handle!(JumpLatest, Latest))
            .on_action(cx.listener(|app, _: &SubmitField, window, cx| {
                if app.input == Some(Field::Rename) {
                    app.act(Command::ApplyTitle, window, cx);
                } else if app.input == Some(Field::Search) && !app.archived {
                    let query = app.field.text();
                    if query.trim().is_empty() {
                        return;
                    }
                    let first = app.projects.iter().enumerate().skip(1).find_map(|(i, p)| {
                        if p.root.as_os_str().is_empty() {
                            return None;
                        }
                        p.matching(&query, app.archived).first().map(|&n| (i, n))
                    });
                    if let Some((i, n)) = first {
                        app.act(Command::Chat(i, n), window, cx);
                    } else if app.index != 0 {
                        let query = query.trim().to_lowercase();
                        if let Some(row) = app.project().saved_rows(&query).first() {
                            app.act(Command::Restore(app.index, row.id.clone()), window, cx);
                        } else {
                            app.act(Command::SearchSaved, window, cx);
                        }
                    }
                }
            }))
            .on_action(handle!(QuickOpen, QuickOpen))
            .on_action(handle!(ProjectSearch, ProjectSearch))
            .on_action(handle!(Commands, Commands))
            .on_action(handle!(Settings, Settings))
            .on_action(handle!(NewFile, NewFile))
            .on_action(handle!(NextReview, NextReview))
            .on_action(handle!(NextUnread, NextUnread))
            .on_action(cx.listener(|app, _: &PickPrevious, _, cx| {
                app.update_picker(-1, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &PickNext, _, cx| {
                app.update_picker(1, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &PickSelected, window, cx| {
                app.choose(window, cx);
            }))
            .on_action(handle!(ShowFind, ShowFind))
            .on_action(handle!(ShowReplace, ShowReplace))
            .on_action(handle!(ReplaceOne, ReplaceOne))
            .on_action(handle!(FindNext, FindNext))
            .on_action(handle!(FindPrevious, FindPrevious))
            .on_action(handle!(CloseFind, CloseFind))
            .on_action(handle!(StartChat, NewChat))
            .on_action(handle!(CancelField, CancelField))
            .on_action(handle!(AskAgent, Ask))
            .on_action(handle!(StopAgent, Stop))
            .on_action(handle!(Open, Pick))
            .on_action(handle!(Save, Save))
            .on_action(handle!(CopyTo, CopyTo))
            .on_action(handle!(ActivityList, ActivityList))
            .on_action(handle!(DraftRecovery, DraftRecovery))
            .on_action(handle!(RemoveProject, RemoveProject))
            .on_action(handle!(SaveDraft, SaveDraft))
            .on_action(handle!(RecoverDraft, RecoverDraft))
            .on_action(handle!(Recover, Recover))
            .on_action(handle!(NextFile, NextFile))
            .on_action(handle!(PreviousFile, PreviousFile))
            .on_action(handle!(CloseFile, CloseFile))
            .on_action(handle!(ReopenFile, ReopenFile))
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
            .on_action(handle!(LargerText, LargerText))
            .on_action(handle!(SmallerText, SmallerText))
            .on_action(handle!(DefaultText, DefaultText))
            .on_action(handle!(Narrower, Narrower))
            .on_action(handle!(Wider, Wider))
            .when(self.sidebar, |s| {
                s.child(self.navigation(width, viewport.height < px(600.), window, cx))
                    .child(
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
fn terminal_line(
    screen: &vt100::Screen,
    y: u16,
    focused: bool,
    selection: Option<terminal::Selection>,
) -> gpui::StyledText {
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
        if selection.is_some_and(|sel| sel.contains((y, x))) {
            fg = ACTION_PRIMARY_TEXT;
            bg = ACTION_PRIMARY;
        } else if focused && screen.scrollback() == 0 && !screen.hide_cursor() && cursor == (y, x) {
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
            .child(div().font_weight(FontWeight::MEDIUM).child(terminal::SHELL))
            .child(
                muted(match shell.exit {
                    Some(code) => format!("Exited {code}"),
                    None if screen.scrollback() > 0 => format!("{} lines up", screen.scrollback()),
                    None => name(&self.project().root),
                })
                .truncate(),
            )
            .child(div().flex_1());
        if let Some(reader) = &self.output {
            return column()
                .h(height)
                .w_full()
                .flex_shrink_0()
                .bg(SURFACE_SUNKEN)
                .border_t_2()
                .border_color(FOCUS_RING)
                .child(
                    row()
                        .h(px(40.))
                        .px(px(10.))
                        .gap(px(6.))
                        .flex_shrink_0()
                        .child(icon(Icon::Terminal))
                        .child(
                            muted(if shell.running() {
                                "Snapshot · shell running"
                            } else {
                                "Snapshot · exited"
                            })
                            .truncate(),
                        )
                        .child(div().flex_1())
                        .child(button(
                            "refresh-output",
                            "Refresh",
                            Icon::Reload,
                            Command::FindOutput,
                            cx,
                        ))
                        .child(button(
                            "live-output",
                            "Back to shell",
                            Icon::Terminal,
                            Command::CloseFind,
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .key_context("TerminalReader")
                        .child(reader.view.clone()),
                )
                .into_any_element();
        }
        title = title
            .child(
                button("find-output", "Find", Icon::Search, Command::FindOutput, cx)
                    .aria_label("Find and copy terminal output"),
            )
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
        let cell = terminal_cell(cx, self.text_size.factor());
        let origin = self.grid_origin.clone();
        let (rows, cols) = screen.size();
        let locate = move |app: &Axio, position: gpui::Point<gpui::Pixels>| {
            let delta = position - app.grid_origin.get();
            (
                ((delta.y / cell.height) as u16).min(rows.get() - 1),
                ((delta.x / cell.width) as u16).min(cols.get() - 1),
            )
        };
        let content = column()
            .id("terminal-grid")
            .track_focus(&self.terminal_focus)
            // Tab goes to the shell here, so ⌃Tab is the way out.
            .key_context("Terminal TerminalGrid")
            .role(Role::Terminal)
            .aria_label("Project shell")
            .when(window.is_a11y_active(), |s| s.aria_value(screen.contents()))
            .flex_1()
            .px(px(13.))
            .overflow_hidden()
            .font_family(mono_family())
            .text_size(type_size(13.))
            .line_height(cell.height)
            .cursor_text()
            .child(
                canvas(
                    move |bounds, _, _| origin.set(bounds.origin),
                    |_, _, _, _| {},
                )
                .w_full()
                .h(px(0.)),
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |app, e: &gpui::MouseDownEvent, window, cx| {
                    let at = locate(app, e.position);
                    if let Some(t) = &mut app.work_mut().shell {
                        t.anchor = Some(at);
                        t.selection = (e.click_count >= 2)
                            .then(|| terminal::Selection::word(t.parser.screen(), at));
                    }
                    window.focus(&app.terminal_focus, cx);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |app, e: &gpui::MouseMoveEvent, _, cx| {
                if !e.dragging() {
                    return;
                }
                let at = locate(app, e.position);
                if let Some(t) = &mut app.work_mut().shell
                    && let Some(start) = t.anchor
                {
                    let next = Some(terminal::Selection::between(t.parser.screen(), start, at));
                    if t.selection != next {
                        t.selection = next;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|app, _, _, _| {
                    if let Some(t) = &mut app.work_mut().shell {
                        t.anchor = None;
                    }
                }),
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                cx.listener(|app, _, _, _| {
                    if let Some(t) = &mut app.work_mut().shell {
                        t.anchor = None;
                    }
                }),
            )
            .on_key_down(cx.listener(|app, e: &gpui::KeyDownEvent, window, cx| {
                if let Some(t) = &mut app.work_mut().shell
                    && terminal::scroll_key(&e.keystroke, t.parser.screen_mut())
                {
                    t.clear_selection();
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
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
            .on_action(cx.listener(|app, _: &SelectAll, window, cx| {
                app.act(Command::SelectOutput, window, cx)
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
                        app.fail("Paste a single line or use a program with bracketed paste.");
                        cx.notify();
                    }
                }
            }))
            .on_action(cx.listener(|app, _: &Copy, _, cx| {
                if let Some(t) = &app.work().shell {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                        t.selection.map_or_else(
                            || t.parser.screen().contents(),
                            |s| s.text(t.parser.screen()),
                        ),
                    ));
                }
            }))
            .on_scroll(cx.listener(|app, e: &gpui::ScrollEvent, _, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(18.)).y);
                if let Some(t) = &mut app.work_mut().shell
                    && dy.abs() >= 1.
                {
                    t.clear_selection();
                    let screen = t.parser.screen_mut();
                    let offset = (screen.scrollback() as isize + (dy / 12.).round() as isize).max(0)
                        as usize;
                    screen.set_scrollback(offset);
                    cx.notify();
                }
            }))
            .children((0..screen.size().0.get()).map(|y| {
                div()
                    .h(cell.height)
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .child(terminal_line(screen, y, focused, shell.selection))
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
            .when(!self.work().expanded, |panel| {
                panel.child(
                    div()
                        .id("resize-terminal")
                        .w_full()
                        .h(px(6.))
                        .flex_shrink_0()
                        .cursor_row_resize()
                        .hover(|s| s.bg(SURFACE_GRIP))
                        .on_click(cx.listener(|app, e: &gpui::ClickEvent, _, cx| {
                            if e.click_count() == 2 {
                                app.terminal_height = None;
                                cx.notify();
                            }
                        }))
                        .on_drag(ResizeTerminal, |_, _, _, cx| cx.new(|_| gpui::EmptyView))
                        .on_drag_move::<ResizeTerminal>(cx.listener(
                            |app, ev: &gpui::DragMoveEvent<ResizeTerminal>, w, cx| {
                                let height = w.viewport_size().height;
                                app.terminal_height = Some(clamp_height(
                                    height,
                                    height - ev.event.position.y - px(4.),
                                ));
                                cx.notify();
                            },
                        )),
                )
            })
            .child(title)
            .child(content)
            .into_any_element()
    }

    #[cfg(not(feature = "voice-demo"))]
    fn prompt_controls(&self, _window: &Window, cx: &mut Context<Self>) -> Div {
        let p = self.project();
        let a = &p.chat().agent;
        let work = self.work();
        let model = if work::scripted() {
            "Offline fixture"
        } else if a.chatgpt {
            "ChatGPT · gpt-6-luna"
        } else {
            "Default model"
        };
        let mut controls = row().pb(px(3.)).px(px(5.)).gap(px(6.));
        let can_send = p.allows_turn(agent::Mode::ReadOnly);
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
            .when(can_send && !p.chat().note.trim().is_empty(), |s| {
                s.child(muted(keys::hint("⌘↩", "Ctrl+Enter")).mr(px(4.)))
            })
            .child(if a.running() {
                button("stop", "Stop", Icon::Stop, Command::Stop, cx).bg(ACTION_DANGER)
            } else if work.active_count() > 1 {
                button(
                    "running",
                    "Activity",
                    Icon::History,
                    Command::ActivityList,
                    cx,
                )
                .bg(STATUS_SUCCESS_BG)
            } else if let Some(i) = work.chats.iter().position(|chat| chat.agent.running())
                && (!can_send || p.chat().note.trim().is_empty())
            {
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
                    .role(Role::Label)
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
                primary(button("send", "Send", Icon::Up, Command::Ask, cx)).aria_label(keys::hint(
                    "Send for confirmation, Command Return",
                    "Send for confirmation, Control Enter",
                ))
            });
        controls
    }

    fn composer_actions(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some((run, r)) = self.project().chat().agent.pending_review() else {
            return self.prompt_controls(window, cx);
        };
        let request = r.request;
        let primary_action = if r.open {
            button(
                "approve",
                if r.shell() { "Run…" } else { "Apply…" },
                Icon::Check,
                Command::DecideAction(run, request, true),
                cx,
            )
        } else {
            button(
                "review-action",
                if r.shell() {
                    "Review command"
                } else {
                    "Review change"
                },
                if r.shell() {
                    Icon::Terminal
                } else {
                    Icon::Diff
                },
                Command::ReviewAction(run, request, true),
                cx,
            )
        };
        row()
            .h(px(35.))
            .px(px(5.))
            .gap(px(4.))
            .child(button("stop", "", Icon::Stop, Command::Stop, cx).aria_label("Stop turn"))
            .when(r.open, |s| {
                s.child(button(
                    "back-chat",
                    "Chat",
                    Icon::Chat,
                    Command::ReviewAction(run, request, false),
                    cx,
                ))
            })
            .child(div().flex_1())
            .child(button(
                "decline",
                "Decline",
                Icon::Close,
                Command::DecideAction(run, request, false),
                cx,
            ))
            .child(primary(primary_action))
    }

    fn conversation(
        &self,
        editor_height: gpui::Pixels,
        room: gpui::Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let work = self.work();
        let p = self.project();
        let empty = !p.chat().has_messages();
        let (show_greeting, show_mark) = greeting(room, work.panel, self.text_size.factor());
        let messages = if empty && !show_greeting {
            column()
        } else if empty {
            column()
                .w_full()
                .justify_center()
                .items_center()
                .gap(px(14.))
                .pt(px(20.))
                .pb(px(14.))
                .when(show_mark, |s| s.child(mark(40.)))
                .child(
                    div()
                        .text_center()
                        .text_size(type_size(26.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if cfg!(feature = "voice-local") {
                            "What’s on your mind?"
                        } else {
                            "What should we work on?"
                        }),
                )
                .child(muted({
                    #[cfg(feature = "voice-local")]
                    if self.voice.hands_free.is_some() {
                        "Pause when you finish. Say “stop listening” to end."
                    } else if !speech::microphone() {
                        keys::hint(
                            "Try the audio sample or type a question with ⇧⌘Return.",
                            "Try the audio sample or type a question with Ctrl+Shift+Enter.",
                        )
                    } else if self.replies.muted {
                        "Start a hands-free conversation. Replies are muted."
                    } else {
                        if speech::has_echo_control() {
                            "Talk hands-free or type a question. You can interrupt by speaking."
                        } else {
                            "Talk hands-free. Listening resumes after each reply."
                        }
                    }
                    #[cfg(not(feature = "voice-local"))]
                    "Ask about your code or open a file to edit it."
                }))
        } else {
            // Return follows the link that Tab has selected in here.
            column()
                .key_context("Transcript")
                .w_full()
                .mb(px(8.))
                .border_2()
                .border_color(if self.transcript.focused(window, cx) {
                    FOCUS_RING
                } else {
                    CLEAR
                })
                .on_action(cx.listener(|app, _: &ActivateLink, _, _| {
                    app.transcript.activate();
                }))
                .child(self.transcript.view.clone())
        };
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
                    .aria_label(format!(
                        "{} · {}",
                        keys::hint("Show in Finder", "Show project folder"),
                        p.root.display()
                    ))
                    .text_size(type_size(12.))
                    .min_w_0()
                    .flex_shrink(1.),
            )
            .child(div().flex_1())
            .when(
                !empty
                    && p.chat().note.is_empty()
                    && p.dock.is_none()
                    && window.viewport_size().width > px(840.) * self.text_size.factor(),
                |s| s.child(muted("↑  Recall prompt").mr(px(8.))),
            )
            .child(dot(STATUS_INFO_FG))
            .child(
                muted(if p.chat().agent.reviewing() {
                    "Review each action"
                } else if p.chat().agent.running() {
                    "Read-only agent"
                } else if cfg!(feature = "voice-local") {
                    "On this device"
                } else {
                    "Read only by default"
                })
                .text_color(STATUS_INFO_FG)
                .flex_shrink_0(),
            );
        #[cfg(feature = "voice-demo")]
        let context = {
            let status;
            let feedback = match &self.voice_message {
                Some(VoiceMessage::Status) => {
                    status = work::workspace_status(&self.projects, self.index);
                    Some(status.as_str())
                }
                Some(VoiceMessage::Text(text)) => Some(text.as_str()),
                None => None,
            };
            #[cfg(feature = "voice-local")]
            let message = if let Some(session) = self.voice.hands_free {
                Some(if self.voice.active.is_some_and(|h| h.released) {
                    "Transcribing · Mic off · Esc to end"
                } else if self.voice.active.is_some() && speech::microphone() {
                    "Starting microphone · Esc to end"
                } else if self.voice.active.is_some() && self.replies.speaking {
                    "Speaking · Generated interruption · Mic off"
                } else if self.voice.active.is_some() {
                    "Generated speech · Mic off · Esc to end"
                } else if self.replies.speaking
                    && (!session.can_interrupt || !speech::has_echo_control())
                {
                    "Speaking · Mic off · Choose Speak now to interrupt"
                } else if self.replies.speaking {
                    feedback.unwrap_or("Speaking · Mic off · Esc to end")
                } else if self.replies.busy() {
                    "Thinking · Mic off · Esc to end"
                } else {
                    feedback.unwrap_or("Getting ready to listen · Esc to end")
                })
            } else if self.voice.active.is_some_and(|h| h.released) {
                Some("Transcribing on this device · Esc to cancel")
            } else if self.recording {
                Some("● Recording · Release to finish · Esc to cancel")
            } else if self.voice.active.is_some() && speech::microphone() {
                Some("Starting microphone · Keep holding · Esc to cancel")
            } else if self.voice.active.is_some() {
                Some("Generated audio · Release or repeat shortcut · Esc to cancel")
            } else if self.replies.speaking {
                Some(feedback.unwrap_or("Speaking · Esc to stop"))
            } else if self.replies.busy() {
                Some("Replying on this device · Esc to stop")
            } else {
                feedback
            };
            #[cfg(not(feature = "voice-local"))]
            let message = if self.voice.pointer_held(voice::Mode::Dictate) {
                Some("Release to insert · Esc to cancel")
            } else if self.voice.pointer_held(voice::Mode::Question) {
                Some("Release to ask about local agents · Esc to cancel")
            } else if self.voice.holding(voice::Mode::Dictate) {
                Some(keys::hint(
                    "Sample dictation · ⇧⌘I to finish · Esc to cancel",
                    "Sample dictation · Ctrl+Shift+I to finish · Esc to cancel",
                ))
            } else if self.voice.holding(voice::Mode::Question) {
                Some(keys::hint(
                    "Sample question · ⇧⌘U to finish · Esc to cancel",
                    "Sample question · Ctrl+Shift+U to finish · Esc to cancel",
                ))
            } else {
                feedback
            };
            #[cfg(feature = "voice-local")]
            let live = self.voice.hands_free.and_then(|_| {
                voice_demo::live_status(self.recording, self.replies.speaking, self.replies.paused)
            });
            #[cfg(feature = "voice-local")]
            let bar = live.map(|(state, hint)| {
                row()
                    .h(px(33.))
                    .flex_shrink_0()
                    .gap(px(9.))
                    .child(
                        row()
                            .gap(px(6.))
                            .rounded(px(9.))
                            .px(px(8.))
                            .py(px(2.))
                            .bg(STATUS_DANGER_BG)
                            .child(dot(STATUS_DANGER_FG))
                            .child(
                                muted(state)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(STATUS_DANGER_FG),
                            ),
                    )
                    .child(muted(hint).text_color(TEXT_PRIMARY))
                    .child(div().flex_1())
                    .child(muted("Esc to end"))
            });
            let fallback = || match message {
                Some(text) => row().h(px(33.)).flex_shrink_0().child(
                    muted(text.to_owned())
                        .truncate()
                        .when(text.starts_with("●"), |s| s.text_color(STATUS_DANGER_FG)),
                ),
                None => context,
            };
            #[cfg(feature = "voice-local")]
            {
                bar.unwrap_or_else(fallback)
            }
            #[cfg(not(feature = "voice-local"))]
            {
                fallback()
            }
        };
        #[cfg(feature = "voice-local")]
        let context = if self.agent_draft_ready() && !work::scripted() {
            row()
                .h(px(33.))
                .flex_shrink_0()
                .child(button(
                    "agent-model",
                    if p.chat().agent.chatgpt {
                        "ChatGPT"
                    } else {
                        "Default model"
                    },
                    Icon::Down,
                    Command::Model,
                    cx,
                ))
                .child(div().flex_1())
                .child(
                    button("agent-send", "Send to agent…", Icon::Up, Command::Ask, cx).aria_label(
                        keys::hint(
                            "Send draft to agent for confirmation, Command Return",
                            "Send draft to agent for confirmation, Control Enter",
                        ),
                    ),
                )
        } else {
            context
        };
        let prompt = div()
            .w_full()
            .h(editor_height)
            .child(self.editor.view.clone());
        #[cfg(feature = "voice-demo")]
        let prompt = self.voice_prompt(prompt, cx);
        let composer = input(6., self.editor.focused(window, cx))
            .rounded(px(13.))
            .gap(px(2.))
            .flex_shrink_0()
            .w_full()
            .child(prompt)
            .when(work.running() && !p.chat().note.is_empty(), |s| {
                s.child(
                    muted(if p.allows_turn(agent::Mode::ReadOnly) {
                        "Another chat is running · read only available"
                    } else {
                        "Draft kept · wait for an active turn to finish"
                    })
                    .ml(px(8.)),
                )
            })
            .child(self.composer_actions(window, cx));
        // The conversation spans the pane so its scroller sits at the edge.
        // It keeps its own text in the same column as the composer.
        let column_width = |d: Div| d.w_full().max_w(px(736.)).flex_shrink_0();
        column()
            .flex_1()
            .items_center()
            .pb(px(14.))
            .when(empty && !work.panel, |s| s.justify_center())
            .child(if empty {
                messages
                    .max_w(px(736.))
                    .px(px(20.))
                    .overflow_hidden()
                    .when(work.panel, |s| s.flex_1())
                    .when(!work.panel, |s| s.h(px(162.)))
            } else {
                messages.flex_1()
            })
            .child(column_width(
                column().px(px(20.)).child(composer).child(context),
            ))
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

#[test]
fn long_prompts_keep_their_controls_and_leave_room_for_the_terminal() {
    for height in [470., 774., 1440.] {
        for (panel, expanded) in [(false, false), (true, false), (true, true)] {
            for extra in [0., 43., 43. + 44. + 22., 43. + 80. + 22.] {
                let layout = |lines: usize| {
                    chat_layout(
                        px(height),
                        panel,
                        expanded,
                        px(extra),
                        (px(lines as f32 * 18.), px(18.)),
                        None,
                    )
                };
                let (one, _) = layout(1);
                let (eight, _) = layout(8);
                assert_eq!(layout(8), layout(20));
                if expanded {
                    assert_eq!(layout(1), (px(0.), px(height - CHROME - extra)));
                    continue;
                }
                assert_eq!(one, px(46.));
                if extra == 0. {
                    assert_eq!(eight, px(168.));
                }
                assert!(eight >= one);
                for lines in [1, 8, 20] {
                    let (editor, terminal) = layout(lines);
                    assert!(editor + terminal + px(98. + extra + CHROME) <= px(height));
                    if panel {
                        assert!(terminal >= px(102.));
                    } else {
                        assert_eq!(terminal, px(0.));
                    }
                }
            }
        }
    }
}

#[test]
fn short_transcripts_drop_the_empty_greeting_before_it_clips() {
    assert_eq!(greeting(px(32.), false, 1.), (false, false));
    assert_eq!(greeting(px(110.), true, 1.), (true, false));
    assert_eq!(greeting(px(130.), false, 1.), (true, false));
    assert_eq!(greeting(px(162.), false, 1.), (true, true));
    assert_eq!(greeting(px(900.), true, 1.), (true, false));
    assert_eq!(greeting(px(150.), false, 1.5), (false, false));
    assert_eq!(greeting(px(210.), false, 1.5), (true, false));
    assert_eq!(greeting(px(310.), false, 1.5), (true, true));
}

#[test]
fn terminal_size_respects_the_prompt_and_measured_cells() {
    assert_eq!(
        grid_size(px(812.), px(448.), size(px(8.), px(20.))),
        (20, 101)
    );
    assert_eq!(
        grid_size(px(802.), px(228.), size(px(10.), px(18.))),
        (10, 80)
    );
    for h in [470., 774., 1440.] {
        let limits = |requested| {
            chat_layout(
                px(h),
                true,
                false,
                px(0.),
                (px(144.), px(18.)),
                Some(px(requested)),
            )
        };
        let (prompt, big) = limits(3000.);
        assert_eq!(prompt, px(168.));
        assert!(big + prompt + px(CHROME + PROMPT_CHROME + 72.) <= px(h) || big == px(102.));
        assert_eq!(limits(-300.).1, px(102.));
        assert!(big >= px(102.));
    }
}

#[test]
fn large_text_never_clips_the_first_editable_line() {
    for (width, height) in [(730., 470.), (1180., 774.), (2560., 1440.)] {
        for scale in [0.85, 1., 1.5] {
            let line = px(20. * scale);
            for extra in [0., 43., 145.] {
                for lines in [1., 8., 20.] {
                    for requested in [None, Some(px(5.)), Some(px(1800.))] {
                        let (editor, term) = chat_layout(
                            px(height),
                            true,
                            false,
                            px(extra),
                            (line * lines, line),
                            requested,
                        );
                        assert!(editor >= line + px(24.), "editor={editor:?} line={line:?}");
                        assert!(editor + term + px(CHROME + PROMPT_CHROME + extra) <= px(height));
                        let space = px(width) - sidebar_width(px(420.), px(width)) - px(46.);
                        let (rows, cols) =
                            grid_size(space, term, size(px(8. * scale), px(18. * scale)));
                        assert!(rows >= 2 && cols >= 25);
                    }
                }
            }
        }
    }
}
