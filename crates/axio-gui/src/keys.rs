//! Commands and their keys, on GPUI's own action and keymap system: each
//! command that works is a GPUI action, its default keys are `KeyBinding`s
//! with key context predicates, and the user's file is merged over them
//! with GPUI's `Unbind` for the defaults it takes keys from.
//!
//! [`init`] binds the defaults at once and reads `~/.axio/keybindings.json`
//! on the background executor, so start-up never waits on the disk; the
//! user's keys apply when it is read. The format is in [`file`].

pub mod commands;
pub mod file;

use crate::theme::Theme;
use file::{Binding, Merged, Problem};
use gpui::{App, Global, KeyBinding, KeyBindingContextPredicate, OperatingSystem, Unbind, actions};
use std::path::PathBuf;
use std::rc::Rc;

actions!(
    axio,
    [
        /// Open the command palette, or close it when open.
        OpenPalette,
        /// Switch between the light and dark themes.
        ToggleTheme,
        CloseWindow,
        Minimise,
        ToggleFullScreen,
        Hide,
        HideOthers,
        Quit,
    ]
);

/// The keys in effect and what the user file said, as a global.
#[derive(Default)]
pub struct Keys {
    pub merged: Merged,
    /// Whether the user file has been read (or found missing).
    pub loaded: bool,
}

impl Global for Keys {}

impl Keys {
    pub fn get(cx: &App) -> &Keys {
        cx.global::<Keys>()
    }

    pub fn problems(&self) -> &[Problem] {
        &self.merged.problems
    }
}

/// `~/.axio/keybindings.json`, with the home folder the core uses.
pub fn user_file() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|home| PathBuf::from(home).join(".axio").join("keybindings.json"))
}

/// Registers the app-wide commands, binds the default keys, and reads
/// the user's file (when given) in the background.
pub fn init(user: Option<PathBuf>, cx: &mut App) {
    register(cx);
    let os = cx.platform_info().os;
    let defaults = file::defaults(os);
    bind(&defaults, cx);
    cx.set_global(Keys {
        merged: Merged {
            bindings: defaults,
            ..Merged::default()
        },
        loaded: user.is_none(),
    });
    let Some(path) = user else {
        return;
    };
    let read = cx
        .background_executor()
        .spawn(async move { file::load(&path, os) });
    cx.spawn(async move |cx| {
        let merged = read.await;
        cx.update(|cx| apply(merged, cx));
    })
    .detach();
}

/// The user file's result, over the defaults already bound.
fn apply(merged: Merged, cx: &mut App) {
    for problem in &merged.problems {
        eprintln!("axio: {problem}");
    }
    let unbind = merged
        .unbound
        .iter()
        .filter_map(|b| load(b, Box::new(Unbind(b.command.action.into())), cx));
    let user = merged
        .bindings
        .iter()
        .filter(|b| b.source != file::Source::Default)
        .filter_map(|b| build(b, cx));
    let bindings: Vec<KeyBinding> = unbind.chain(user).collect();
    cx.bind_keys(bindings);
    cx.set_global(Keys {
        merged,
        loaded: true,
    });
}

fn bind(bindings: &[Binding], cx: &mut App) {
    let bindings: Vec<KeyBinding> = bindings.iter().filter_map(|b| build(b, cx)).collect();
    cx.bind_keys(bindings);
}

fn build(binding: &Binding, cx: &App) -> Option<KeyBinding> {
    let action = cx.build_action(binding.command.action, None).ok()?;
    load(binding, action, cx)
}

fn load(binding: &Binding, action: Box<dyn gpui::Action>, cx: &App) -> Option<KeyBinding> {
    let when: Option<Rc<KeyBindingContextPredicate>> = binding.when.clone().map(Rc::new);
    KeyBinding::load(&binding.keys, action, when, false, None, cx).ok()
}

/// What the app-wide commands do. A view that handles one itself (the
/// session window's theme button keeps its own choice) takes precedence,
/// since GPUI runs these at the end of dispatch.
fn register(cx: &mut App) {
    cx.on_action(|_: &ToggleTheme, cx| {
        let mode = Theme::get(cx).mode.other();
        cx.set_global(Theme::new(mode));
        cx.refresh_windows();
    });
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &CloseWindow, cx| {
        if let Some(window) = cx.active_window() {
            window
                .update(cx, |_, window, _| window.remove_window())
                .ok();
        }
    });
    cx.on_action(|_: &Minimise, cx| {
        if let Some(window) = cx.active_window() {
            window
                .update(cx, |_, window, _| window.minimize_window())
                .ok();
        }
    });
    cx.on_action(|_: &ToggleFullScreen, cx| {
        if let Some(window) = cx.active_window() {
            window
                .update(cx, |_, window, _| window.toggle_fullscreen())
                .ok();
        }
    });
}

/// How a binding reads on `os`, as GPUI shows keystrokes (`⌘K`, `ctrl-K`).
pub fn display(binding: &KeyBinding, os: OperatingSystem) -> String {
    binding
        .keystrokes()
        .iter()
        .map(|k| k.inner().display(os).to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Mode;
    use gpui::{
        Context, FocusHandle, KeyContext, TestAppContext, VisualTestContext, Window, div,
        prelude::*,
    };

    struct Root {
        focus: FocusHandle,
    }

    impl Render for Root {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .key_context("Thread")
                .track_focus(&self.focus)
                .size_full()
        }
    }

    fn open(cx: &mut TestAppContext) -> &mut VisualTestContext {
        let (_, cx) = cx.add_window_view(|window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            Root { focus }
        });
        cx.run_until_parked();
        cx
    }

    /// A user file in its own temporary folder, removed on drop.
    struct UserFile(PathBuf);

    impl UserFile {
        fn new(name: &str, text: &str) -> UserFile {
            let dir =
                std::env::temp_dir().join(format!("axio-gui-keys-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("keybindings.json"), text).unwrap();
            UserFile(dir)
        }

        fn path(&self) -> PathBuf {
            self.0.join("keybindings.json")
        }
    }

    impl Drop for UserFile {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    #[gpui::test]
    fn the_table_matches_the_declared_actions(cx: &mut TestAppContext) {
        // Declaring a command's GPUI action is what turns it on; the table
        // must say so too, or a key would point at nothing.
        cx.update(|cx| {
            for command in commands::COMMANDS {
                let declared = cx.build_action(command.action, None).is_ok();
                let on = !matches!(command.status, commands::Status::Later(_));
                assert_eq!(declared, on, "{}", command.id);
            }
        });
    }

    #[gpui::test]
    fn defaults_work_before_the_user_file_is_read(cx: &mut TestAppContext) {
        let file = UserFile::new("early", "[]");
        cx.update(|cx| {
            cx.set_global(Theme::new(Mode::Light));
            init(Some(file.path()), cx);
            assert!(!Keys::get(cx).loaded);
            let binding = cx
                .key_bindings()
                .borrow()
                .bindings_for_action(&OpenPalette)
                .count();
            assert_eq!(binding, 1);
        });
        cx.run_until_parked();
        cx.update(|cx| assert!(Keys::get(cx).loaded));
    }

    #[gpui::test]
    fn a_user_key_takes_a_defaults_key_through_gpui(cx: &mut TestAppContext) {
        let file = UserFile::new(
            "take",
            r#"[
  { "key": "secondary-k", "command": "toggle-theme" },
  { "key": "secondary-j", "command": "nothing-here" }
]"#,
        );
        cx.update(|cx| {
            cx.set_global(Theme::new(Mode::Light));
            init(Some(file.path()), cx);
        });
        cx.run_until_parked();
        let cx = open(cx);
        cx.simulate_keystrokes("secondary-k");
        let mode = cx.update(|_, cx| Theme::get(cx).mode);
        assert_eq!(mode, Mode::Dark);
        let (palette_key, problems) = cx.update(|window, cx| {
            (
                window.highest_precedence_binding_for_action(&OpenPalette),
                Keys::get(cx)
                    .problems()
                    .iter()
                    .map(|p| (p.line, p.kind))
                    .collect::<Vec<_>>(),
            )
        });
        assert!(palette_key.is_none(), "the palette lost its key");
        assert_eq!(
            problems,
            [
                (Some(2), file::Kind::Conflict),
                (Some(3), file::Kind::Error)
            ]
        );
    }

    #[gpui::test]
    fn a_freed_key_does_nothing(cx: &mut TestAppContext) {
        let file = UserFile::new(
            "free",
            r#"[{ "key": "secondary-k", "command": null },
               { "key": "secondary-y", "command": "toggle-theme", "when": "Thread" }]"#,
        );
        cx.update(|cx| {
            cx.set_global(Theme::new(Mode::Light));
            init(Some(file.path()), cx);
        });
        cx.run_until_parked();
        let cx = open(cx);
        cx.simulate_keystrokes("secondary-k");
        assert_eq!(cx.update(|_, cx| Theme::get(cx).mode), Mode::Light);
        // A key scoped to a context the focus is in works.
        cx.simulate_keystrokes("secondary-y");
        assert_eq!(cx.update(|_, cx| Theme::get(cx).mode), Mode::Dark);
        assert!(cx.update(|window, _| {
            window
                .highest_precedence_binding_for_action(&OpenPalette)
                .is_none()
        }));
    }

    #[test]
    fn answers_win_over_the_composer_while_an_agent_asks() {
        let when = |id| file::parse_when(commands::find(id).unwrap().when.unwrap()).unwrap();
        let (allow, send_next) = (when("allow"), when("send-and-next"));
        let stack = |asking: bool| {
            let mut root = KeyContext::default();
            root.add("Workspace");
            if asking {
                root.add("Asking");
            }
            let thread = KeyContext::parse("Thread").unwrap();
            let composer = KeyContext::parse("Composer").unwrap();
            vec![root, thread, composer]
        };
        // As GPUI matches a binding: at any depth of the focus's contexts.
        let holds = |p: &KeyBindingContextPredicate, asking| p.depth_of(&stack(asking)).is_some();
        assert!(holds(&allow, true) && !holds(&send_next, true));
        assert!(!holds(&allow, false) && holds(&send_next, false));
        let (reject, stop) = (when("reject"), when("stop"));
        assert!(holds(&reject, true) && !holds(&stop, true));
        assert!(!holds(&reject, false) && holds(&stop, false));
    }

    #[test]
    fn titles_are_sentence_case() {
        // Names keep their case; nothing else is capitalised after the
        // first word.
        for command in commands::COMMANDS {
            for word in command.title.split(' ').skip(1) {
                assert!(
                    !word.starts_with(|c: char| c.is_uppercase()),
                    "{}: {}",
                    command.id,
                    command.title
                );
            }
            assert!(command.title.starts_with(|c: char| c.is_uppercase()));
            assert!(!command.title.ends_with('.'));
        }
    }
}
