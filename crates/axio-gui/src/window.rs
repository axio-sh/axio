//! The session window: a saved session, read-only, in a scrolling list.

use crate::bench::{self, Bench, Phase};
use crate::components::{self, Tone};
use crate::theme::{Mode, Theme};
use crate::transcript::{Item, Transcript};
use axio_core::front_end::{Event, FrontEnd};
use axio_core::text;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, ListAlignment, ListState, SharedString,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, list, prelude::*, px, size,
};
use std::path::PathBuf;

/// Where a window's session is in loading.
enum State {
    Loading,
    Ready,
    Failed(String),
}

pub struct SessionView {
    transcript: Transcript,
    list: ListState,
    state: State,
    /// What the theme button chose; `None` follows the system.
    chosen: Option<Mode>,
    bench: Option<Bench>,
}

impl SessionView {
    pub fn new(
        path: PathBuf,
        cwd: PathBuf,
        chosen: Option<Mode>,
        bench: Option<Bench>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SessionView {
        // Reading a long session takes a while; the window opens first.
        let load = cx
            .background_executor()
            .spawn(async move { Transcript::load(&path, &cwd) });
        cx.spawn(async move |view, cx| {
            let loaded = load.await;
            view.update(cx, |view, cx| view.show(loaded, cx)).ok();
        })
        .detach();
        cx.observe_window_appearance(window, |view, window, cx| {
            if view.chosen.is_none() {
                cx.set_global(Theme::new(Mode::of(window.appearance())));
                cx.notify();
            }
        })
        .detach();
        SessionView {
            transcript: Transcript::default(),
            list: ListState::new(0, ListAlignment::Top, px(800.)),
            state: State::Loading,
            chosen,
            bench,
        }
    }

    fn show(&mut self, loaded: Result<Transcript, String>, cx: &mut Context<Self>) {
        match loaded {
            Ok(transcript) => {
                self.list.reset(transcript.items.len());
                self.transcript = transcript;
                self.state = State::Ready;
            }
            Err(e) => self.state = State::Failed(e),
        }
        cx.notify();
    }

    fn toggle_mode(&mut self, cx: &mut Context<Self>) {
        let mode = Theme::get(cx).mode.other();
        self.chosen = Some(mode);
        cx.set_global(Theme::new(mode));
        cx.notify();
    }

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        let title = self
            .transcript
            .first_prompt()
            .map_or("Saved session".to_string(), |p| text::clip(p, 90));
        let facts = match &self.state {
            State::Loading => "opening…".to_string(),
            State::Failed(_) => "could not be read".to_string(),
            State::Ready => format!(
                "{} message{} · read-only",
                self.transcript.messages,
                if self.transcript.messages == 1 {
                    ""
                } else {
                    "s"
                }
            ),
        };
        let label = match theme.mode {
            Mode::Light => "Dark",
            Mode::Dark => "Light",
        };
        let toggle = components::button(
            theme,
            "theme",
            label,
            cx.listener(|view, _: &ClickEvent, _, cx| view.toggle_mode(cx)),
        );
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space.md)
            .px(theme.space.xl)
            .py(theme.space.md)
            .border_b_1()
            .border_color(theme.colors.border)
            .bg(theme.colors.surface)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .child(components::text(theme, Tone::Title, title).truncate())
                    .child(components::text(theme, Tone::Muted, facts)),
            )
            .child(toggle)
            .into_any_element()
    }

    fn row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        let Some(item) = self.transcript.items.get(ix) else {
            return div().into_any_element();
        };
        let row = |leading: &'static str, body: AnyElement| {
            components::list_row(theme, leading, body).into_any_element()
        };
        match item {
            Item::Prompt(prompt) => row(
                "You",
                components::panel(theme)
                    .bg(theme.colors.raised)
                    .child(components::text(theme, Tone::Body, prompt.clone()))
                    .into_any_element(),
            ),
            Item::Reply(reply) => row(
                "axio",
                components::text(theme, Tone::Body, reply.trim().to_string()).into_any_element(),
            ),
            Item::Tool { title, detail } => row(
                "",
                div()
                    .flex()
                    .flex_row()
                    .gap(theme.space.sm)
                    .child(components::text(theme, Tone::Body, title.clone()).flex_shrink_0())
                    .child(
                        components::text(theme, Tone::Code, detail.clone())
                            .min_w(px(0.))
                            .truncate(),
                    )
                    .into_any_element(),
            ),
            Item::Output {
                preview,
                more,
                error,
            } => {
                let tone = if *error { Tone::Error } else { Tone::Code };
                let more = match more {
                    0 => None,
                    1 => Some("1 more line".to_string()),
                    n => Some(format!("{n} more lines")),
                };
                row(
                    "",
                    div()
                        .flex()
                        .flex_col()
                        .child(components::text(theme, tone, preview.clone()))
                        .when_some(more, |el, more| {
                            el.child(components::text(theme, Tone::Muted, more))
                        })
                        .into_any_element(),
                )
            }
            Item::Image => row(
                "",
                components::text(theme, Tone::Muted, "an image").into_any_element(),
            ),
            Item::Stopped => row(
                "",
                components::text(theme, Tone::Muted, "Stopped by the user.").into_any_element(),
            ),
            Item::Compacted => row(
                "",
                components::text(
                    theme,
                    Tone::Muted,
                    "The conversation was compacted here: the agent went on from a summary of everything above.",
                )
                .into_any_element(),
            ),
            Item::Notice { text, error } => row(
                "",
                components::text(
                    theme,
                    if *error { Tone::Error } else { Tone::Muted },
                    text.clone(),
                )
                .into_any_element(),
            ),
        }
    }

    /// The speed kit's next step, run at the start of a frame.
    fn step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ready = matches!(self.state, State::Ready);
        let Some(bench) = self.bench.as_mut() else {
            return;
        };
        let next = match bench.phase {
            Phase::Start => Phase::Start,
            Phase::Window => {
                bench::mark("window");
                if ready { Phase::Shown } else { Phase::Loading }
            }
            Phase::Loading => Phase::Loading,
            Phase::Shown => {
                bench::mark(&format!("shown {}", self.transcript.items.len()));
                bench::mark("scroll");
                Phase::Scroll(bench.scroll_frames)
            }
            Phase::Scroll(0) if bench.stream.is_empty() => Phase::Idle,
            Phase::Scroll(0) => {
                bench::mark("stream");
                Phase::Stream(0)
            }
            Phase::Scroll(left) => {
                self.list.scroll_by(px(bench::SCROLL_STEP));
                Phase::Scroll(left - 1)
            }
            Phase::Stream(at) if at >= bench.stream.len() => Phase::Idle,
            Phase::Stream(at) => {
                let end = (at + bench::PIECES_PER_FRAME).min(bench.stream.len());
                let before = self.transcript.items.len();
                for piece in &bench.stream[at..end] {
                    self.transcript.event(Event::Text(piece.as_str()));
                }
                let after = self.transcript.items.len();
                // The last row grew, and new rows may follow it.
                let from = before.saturating_sub(1);
                self.list.splice(from..before, after - from);
                self.list.scroll_to_end();
                Phase::Stream(end)
            }
            Phase::Idle => Phase::Idle,
        };
        bench.phase = next;
        match next {
            Phase::Idle => bench::mark("idle"),
            Phase::Start | Phase::Loading => {}
            _ => {
                cx.notify();
                schedule_step(window, cx);
            }
        }
    }
}

fn schedule_step(window: &mut Window, cx: &mut Context<SessionView>) {
    let view = cx.entity();
    window.on_next_frame(move |window, cx| view.update(cx, |view, cx| view.step(window, cx)));
}

impl Render for SessionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(bench) = self.bench.as_mut() {
            match bench.phase {
                Phase::Start => {
                    bench.phase = Phase::Window;
                    schedule_step(window, cx);
                }
                Phase::Loading if !matches!(self.state, State::Loading) => {
                    bench.phase = Phase::Shown;
                    schedule_step(window, cx);
                }
                _ => {}
            }
        }
        let header = self.header(cx);
        let theme = Theme::get(cx);
        let body = match &self.state {
            State::Loading => div()
                .flex_1()
                .p(theme.space.xl)
                .child(components::text(theme, Tone::Muted, "Opening the session…"))
                .into_any_element(),
            State::Failed(e) => div()
                .flex_1()
                .p(theme.space.xl)
                .child(components::panel(theme).child(components::text(
                    theme,
                    Tone::Error,
                    e.clone(),
                )))
                .into_any_element(),
            State::Ready => list(
                self.list.clone(),
                cx.processor(|view, ix: usize, _: &mut Window, cx: &mut Context<Self>| {
                    view.row(ix, cx)
                }),
            )
            .flex_1()
            .w_full()
            .into_any_element(),
        };
        let theme = Theme::get(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.colors.background)
            .text_color(theme.colors.text)
            .font_family(theme.font.sans.clone())
            .child(header)
            .child(body)
    }
}

/// Opens the window and runs until it closes. `chosen` overrides the
/// system's light or dark.
pub fn run(path: PathBuf, cwd: PathBuf, chosen: Option<Mode>, bench: Option<Bench>) {
    gpui_platform::application().run(move |cx: &mut App| {
        let mode = chosen.unwrap_or_else(|| Mode::of(cx.window_appearance()));
        cx.set_global(Theme::new(mode));
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(960.), px(720.)), cx);
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(SharedString::from("axio")),
                ..Default::default()
            }),
            app_id: Some("axio".into()),
            ..Default::default()
        };
        if bench.is_some() {
            // Under a virtual display the window may never be active; the
            // speed kit measures every frame it asks for.
            options.inactive_frame_interval = None;
        }
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| SessionView::new(path, cwd, chosen, bench, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use std::path::Path;

    fn recorded(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/sessions")
            .join(name)
    }

    #[gpui::test]
    async fn a_recorded_session_opens_in_a_window(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::new(Mode::Light)));
        let path = recorded("small.jsonl");
        let window = cx
            .update(|cx| {
                cx.open_window(Default::default(), |window, cx| {
                    cx.new(|cx| {
                        SessionView::new(path, PathBuf::from("/work"), None, None, window, cx)
                    })
                })
            })
            .await
            .unwrap();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let view = window.root(&mut cx).unwrap();
        cx.run_until_parked();
        let (ready, rows, listed) = view.read_with(&cx, |view, _| {
            (
                matches!(view.state, State::Ready),
                view.transcript.items.len(),
                view.list.item_count(),
            )
        });
        assert!(ready);
        assert_eq!((rows, listed), (12, 12));
        // Every row draws, in both themes.
        for _ in 0..2 {
            view.update(&mut cx, |view, cx| {
                for ix in 0..rows {
                    let _ = view.row(ix, cx);
                }
                view.toggle_mode(cx);
            });
            cx.run_until_parked();
        }
        let mode = cx.update(|_, cx| Theme::get(cx).mode);
        assert_eq!(mode, Mode::Light);
        assert_eq!(
            view.read_with(&cx, |view, _| view.chosen),
            Some(Mode::Light)
        );
    }

    #[gpui::test]
    async fn a_session_that_cannot_be_read_says_why(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::new(Mode::Dark)));
        let path = recorded("none.jsonl");
        let window = cx
            .update(|cx| {
                cx.open_window(Default::default(), |window, cx| {
                    cx.new(|cx| {
                        SessionView::new(path, PathBuf::from("/work"), None, None, window, cx)
                    })
                })
            })
            .await
            .unwrap();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let view = window.root(&mut cx).unwrap();
        cx.run_until_parked();
        let failed = view.read_with(&cx, |view, _| match &view.state {
            State::Failed(e) => e.clone(),
            _ => String::new(),
        });
        assert!(failed.contains("none.jsonl"), "{failed}");
    }
}
