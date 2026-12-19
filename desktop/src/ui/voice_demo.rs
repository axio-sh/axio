//! Controls compiled only for the offline demonstration and local trial.
use super::*;
use crate::voice::{Input, Mode};
use gpui::MouseButton::Left;

fn source() -> &'static str {
    #[cfg(feature = "voice-local")]
    if speech::microphone() {
        if speech::allowed() { "Mic" } else { "Mic off" }
    } else {
        "Sample"
    }
    #[cfg(not(feature = "voice-local"))]
    "Demo"
}

#[cfg(feature = "voice-local")]
pub(super) fn live_status(
    recording: bool,
    speaking: bool,
    paused: bool,
) -> Option<(&'static str, &'static str)> {
    recording.then_some((
        "Listening",
        if paused {
            "Keep talking"
        } else if speaking {
            "Speak to interrupt"
        } else {
            "Pause for a reply"
        },
    ))
}

fn hold(
    id: &'static str,
    label: &'static str,
    mode: Mode,
    active: bool,
    cx: &mut Context<Axio>,
) -> Stateful<Div> {
    row()
        .id(id)
        .role(Role::Button)
        .aria_label(format!("{label} · {}", source()))
        .focusable()
        .tab_stop(true)
        .h(px(32.))
        .px(px(6.))
        .rounded(px(7.))
        .border_2()
        .border_color(CLEAR)
        .focus_visible(|s| s.border_color(FOCUS_RING))
        .cursor_pointer()
        .hover(|s| s.bg(SURFACE_HOVER))
        .text_color(TEXT_SECONDARY)
        .when(active, |s| {
            s.bg(ACTION_PRIMARY).text_color(ACTION_PRIMARY_TEXT)
        })
        .child(label)
        .on_mouse_down(
            Left,
            cx.listener(move |app, _, window, cx| {
                window.prevent_default();
                app.act(Command::Voice(Input::Press(mode)), window, cx);
            }),
        )
        .on_mouse_up(
            Left,
            cx.listener(move |app, _, window, cx| {
                app.act(Command::Voice(Input::Release(mode)), window, cx);
            }),
        )
        .on_mouse_up_out(
            Left,
            cx.listener(move |app, _, window, cx| {
                if app.voice.pointer_held(mode) {
                    app.act(Command::Voice(Input::Cancel), window, cx);
                }
            }),
        )
        .on_click(
            cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                if event.is_keyboard() {
                    // Keyboard activation returns to the prompt, where
                    // the shortcut can finish the sample or Escape cancels.
                    app.act(Command::Draft, window, cx);
                    app.act(Command::Voice(Input::Toggle(mode)), window, cx);
                }
            }),
        )
}

impl Axio {
    pub(super) fn prompt_controls(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let width = window.viewport_size().width;
        let sidebar = if self.sidebar {
            sidebar_width(self.sidebar_width, width)
        } else {
            px(0.)
        };
        let compact = self.project().dock.is_some()
            || width - sidebar < px(720.) * self.text_size.factor()
            || work::scripted();
        let typed = !self.project().chat().note.trim().is_empty();
        let controls = row().h(px(35.)).gap(px(3.)).text_size(type_size(12.));
        #[cfg(feature = "voice-local")]
        let (controls, mute) = {
            let mute = button(
                "reply-voice",
                if compact {
                    ""
                } else if self.replies.muted {
                    "Unmute"
                } else {
                    "Mute"
                },
                if self.replies.muted {
                    Icon::Muted
                } else {
                    Icon::Speaker
                },
                Command::ToggleReplies,
                cx,
            )
            .on_mouse_down(Left, |_, window, _| window.prevent_default())
            .aria_label(if self.replies.muted {
                "Unmute spoken replies"
            } else {
                "Mute spoken replies"
            });
            if self.voice.hands_free.is_some() {
                return controls
                    .child(
                        button(
                            "end-conversation",
                            if compact { "End" } else { "End conversation" },
                            Icon::Stop,
                            Command::Voice(Input::Cancel),
                            cx,
                        )
                        .on_mouse_down(Left, |_, window, _| window.prevent_default())
                        .aria_label("End conversation")
                        .bg(ACTION_DANGER),
                    )
                    .child(div().flex_1())
                    .when(self.replies.busy(), |s| {
                        s.child(
                            button("speak-now", "Speak now", Icon::Wave, Command::SpeakNow, cx)
                                .on_mouse_down(Left, |_, window, _| window.prevent_default()),
                        )
                    })
                    .child(mute);
            }
            let available = speech::microphone() || speech::conversation_sample();
            let controls = controls.when(available, |s| {
                s.child(
                    button(
                        "start-conversation",
                        if compact {
                            "Talk"
                        } else {
                            "Start conversation"
                        },
                        Icon::Wave,
                        Command::StartConversation,
                        cx,
                    )
                    .aria_label("Start conversation")
                    .on_mouse_down(Left, |_, window, _| window.prevent_default())
                    .bg(if typed {
                        ACTION_SECONDARY
                    } else {
                        ACTION_PRIMARY
                    }),
                )
            });
            (controls, mute)
        };
        let controls = controls
            .when(!compact || !cfg!(feature = "voice-local"), |s| {
                s.child(
                    muted(if self.voice.active.is_some() {
                        "Esc"
                    } else {
                        source()
                    })
                    .w(px(46.))
                    .ml(px(6.))
                    .flex_shrink_0(),
                )
            })
            .child(hold(
                "dictate",
                "Hold to dictate",
                Mode::Dictate,
                self.voice.holding(Mode::Dictate),
                cx,
            ))
            .child(hold(
                "question",
                "Hold to ask",
                Mode::Question,
                self.voice.holding(Mode::Question),
                cx,
            ))
            .child(div().flex_1());
        #[cfg(feature = "voice-local")]
        let controls = controls
            .when(self.replies.busy(), |s| {
                s.child(
                    button(
                        "silence",
                        if compact || speech::microphone() || speech::conversation_sample() {
                            ""
                        } else {
                            "Stop reply"
                        },
                        Icon::Stop,
                        Command::Voice(Input::Cancel),
                        cx,
                    )
                    .aria_label("Stop reply"),
                )
            })
            .child(mute);
        controls
            .when(self.project().chat().agent.running(), |s| {
                s.child(button("stop", "Stop", Icon::Stop, Command::Stop, cx))
            })
            .when(
                work::scripted()
                    && self.project().allows_turn(agent::Mode::ReadOnly)
                    && !self.project().chat().note.trim().is_empty(),
                |s| s.child(button("fixture", "Run fixture", Icon::Up, Command::Ask, cx)),
            )
            .child(
                button(
                    "ask-text",
                    if compact { "" } else { "Ask text" },
                    if typed { Icon::Up } else { Icon::Chat },
                    Command::Voice(Input::Typed),
                    cx,
                )
                .when(typed, |s| {
                    s.bg(ACTION_PRIMARY).text_color(ACTION_PRIMARY_TEXT)
                })
                .when(!compact && typed, |s| {
                    s.child(div().child(keys::hint("⇧⌘↩", "Ctrl+Shift+Enter")))
                })
                .aria_label(if cfg!(feature = "voice-local") {
                    keys::hint(
                        "Ask text · Command Shift Return",
                        "Ask text · Control Shift Enter",
                    )
                } else {
                    keys::hint(
                        "Ask about local agents · Command Shift Return",
                        "Ask about local agents · Control Shift Enter",
                    )
                }),
            )
    }

    pub(super) fn voice_prompt(&self, view: Div, cx: &mut Context<Self>) -> Div {
        let busy = self.voice.active.is_some();
        #[cfg(feature = "voice-local")]
        let busy = busy || self.replies.busy() || self.voice.hands_free.is_some();
        #[cfg(feature = "voice-local")]
        let agent_draft = self.agent_draft_ready();
        #[cfg(not(feature = "voice-local"))]
        let agent_draft = false;
        let context = if busy {
            "VoicePrompt Holding"
        } else if agent_draft {
            "VoicePrompt AgentDraft"
        } else {
            "VoicePrompt"
        };
        view.key_context(context)
            .on_action(cx.listener(|app, _: &DemoDictate, window, cx| {
                app.act(Command::Voice(Input::Toggle(Mode::Dictate)), window, cx);
            }))
            .on_action(cx.listener(|app, _: &DemoQuestion, window, cx| {
                app.act(Command::Voice(Input::Toggle(Mode::Question)), window, cx);
            }))
            .on_action(cx.listener(|app, _: &DemoStatus, window, cx| {
                app.act(Command::Voice(Input::Typed), window, cx);
            }))
            .on_action(cx.listener(|app, _: &DemoCancel, window, cx| {
                app.act(Command::Voice(Input::Cancel), window, cx);
            }))
    }
}

#[cfg(all(feature = "voice-local", test))]
#[test]
fn voice_indicator_distinguishes_playback_from_a_live_mic_and_a_pause() {
    assert_eq!(
        live_status(true, true, true),
        Some(("Listening", "Keep talking"))
    );
    assert_eq!(
        live_status(true, true, false),
        Some(("Listening", "Speak to interrupt"))
    );
    assert_eq!(
        live_status(true, false, false),
        Some(("Listening", "Pause for a reply"))
    );
    assert_eq!(live_status(false, true, false), None);
    assert_eq!(live_status(false, true, true), None);
}
