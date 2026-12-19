//! Keyboard shortcuts and the rules for where focus and ⌘W go.

use super::*;

// Tab belongs to the shell and to a file being edited. Everywhere else,
// the prompt included, it moves focus. In a picker it steps through results.
const MOVES_FOCUS: &str = "!Terminal && !FileEditor && !Picker";

macro_rules! shortcut {
    ($key:literal) => {
        shortcut!($key, cfg!(target_os = "macos"), false)
    };
    (terminal $key:literal) => {
        shortcut!($key, cfg!(target_os = "macos"), true)
    };
    ($key:literal,$mac:expr,$grid:expr) => {{
        if $mac {
            concat!("cmd-", $key)
        } else if $grid && matches!($key, "c" | "v" | "f") {
            concat!("ctrl-shift-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    }};
}
fn bind(key: &'static str, action: impl gpui::Action, context: Option<&str>) -> KeyBinding {
    let context = if !cfg!(target_os = "macos")
        && key.starts_with("ctrl-")
        && (!key.contains("shift") || key == "ctrl-shift-f")
        && !key.contains("alt")
        && context.is_none()
        && key != "ctrl-tab"
    {
        Some("!TerminalGrid")
    } else {
        context
    };
    KeyBinding::new(key, action, context)
}
pub const fn hint(mac: &'static str, pc: &'static str) -> &'static str {
    if cfg!(target_os = "macos") { mac } else { pc }
}
pub fn bindings() -> Vec<KeyBinding> {
    vec![
        #[cfg(feature = "voice-demo")]
        bind(shortcut!("shift-i"), DemoDictate, Some("VoicePrompt")),
        #[cfg(feature = "voice-demo")]
        bind(shortcut!("shift-u"), DemoQuestion, Some("VoicePrompt")),
        #[cfg(feature = "voice-demo")]
        bind("escape", DemoCancel, Some("VoicePrompt && Holding")),
        bind(
            shortcut!("alt-f"),
            ShowReplace,
            Some("FileEditor || FindBar || ReplaceBar"),
        ),
        bind("escape", CloseFind, Some("ReplaceBar")),
        bind("enter", ReplaceOne, Some("ReplaceBar")),
        bind(shortcut!(terminal "f"), ShowFind, Some("TerminalGrid")),
        bind("escape", CloseFind, Some("TerminalReader")),
        bind(shortcut!("f"), ShowFind, Some("!Terminal")),
        bind(shortcut!("g"), FindNext, Some("!Terminal")),
        bind(shortcut!("shift-g"), FindPrevious, Some("!Terminal")),
        bind("enter", FindNext, Some("FindBar")),
        bind("shift-enter", FindPrevious, Some("FindBar")),
        bind("escape", CloseFind, Some("FindBar || DocumentFind")),
        bind(shortcut!("p"), QuickOpen, None),
        bind(shortcut!("shift-f"), ProjectSearch, None),
        bind(shortcut!("shift-p"), Commands, None),
        bind(shortcut!(","), Settings, None),
        bind(shortcut!("="), LargerText, Some("Axio")),
        bind(shortcut!("shift-="), LargerText, Some("Axio")),
        bind(shortcut!("+"), LargerText, Some("Axio")),
        bind(shortcut!("-"), SmallerText, Some("Axio")),
        bind(shortcut!("0"), DefaultText, Some("Axio")),
        bind(shortcut!("alt-n"), NewFile, None),
        bind(shortcut!("alt-a"), NextReview, None),
        bind(shortcut!("alt-u"), NextUnread, None),
        bind("up", PickPrevious, Some("Picker")),
        bind("down", PickNext, Some("Picker")),
        bind("enter", PickSelected, Some("Picker")),
        bind(shortcut!("enter"), PickSelected, Some("Picker")),
        bind("tab", PickNext, Some("Picker")),
        bind("shift-tab", PickPrevious, Some("Picker")),
        bind("escape", CancelField, Some("Picker")),
        bind(shortcut!("o"), Open, None),
        bind(shortcut!("k"), FindChat, None),
        bind(shortcut!("n"), StartChat, None),
        bind(shortcut!("l"), FocusChat, None),
        bind(shortcut!("shift-l"), JumpLatest, None),
        bind("enter", SubmitField, Some("ChatField")),
        bind(shortcut!("shift-e"), FocusFile, None),
        bind(shortcut!("1"), ShowFiles, None),
        bind(shortcut!("2"), ShowChanges, None),
        bind("escape", CancelField, Some("ChatField")),
        bind(shortcut!("j"), ShowTerminal, None),
        bind(shortcut!("alt-up"), TallerTerminal, None),
        bind(shortcut!("alt-down"), ShorterTerminal, None),
        #[cfg(not(feature = "voice-demo"))]
        bind(shortcut!("enter"), AskAgent, Some("!Picker")),
        #[cfg(feature = "voice-demo")]
        bind(shortcut!("enter"), AskAgent, Some("ChatField")),
        #[cfg(feature = "voice-local")]
        bind(
            shortcut!("enter"),
            AskAgent,
            Some("VoicePrompt && AgentDraft && !Holding"),
        ),
        #[cfg(feature = "voice-demo")]
        bind(shortcut!("shift-enter"), DemoStatus, Some("VoicePrompt")),
        bind(shortcut!("."), StopAgent, None),
        bind(shortcut!("shift-r"), Reload, None),
        bind(shortcut!("s"), Save, None),
        bind(shortcut!("shift-s"), CopyTo, None),
        bind(shortcut!("shift-a"), ActivityList, None),
        bind(shortcut!("shift-]"), NextFile, None),
        bind(shortcut!("shift-["), PreviousFile, None),
        bind(shortcut!("alt-w"), CloseFile, None),
        bind(shortcut!("shift-t"), ReopenFile, None),
        bind(shortcut!("shift-d"), Review, None),
        bind(shortcut!("b"), Sidebar, None),
        bind(shortcut!("alt-left"), Narrower, None),
        bind(shortcut!("alt-right"), Wider, None),
        bind(shortcut!("w"), Close, None),
        bind(shortcut!("shift-w"), CloseWindow, None),
        bind("tab", FocusNext, Some(MOVES_FOCUS)),
        bind("shift-tab", FocusPrevious, Some(MOVES_FOCUS)),
        bind("enter", ActivateLink, Some("Transcript")),
        bind("ctrl-tab", NextRegion, None),
        bind("ctrl-shift-tab", PreviousRegion, None),
        bind(shortcut!("q"), Quit, None),
        bind(shortcut!("x"), Cut, None),
        #[cfg(not(target_os = "macos"))]
        bind(shortcut!(terminal "c"), Copy, Some("TerminalGrid")),
        #[cfg(not(target_os = "macos"))]
        bind(shortcut!(terminal "v"), Paste, Some("TerminalGrid")),
        bind(shortcut!("c"), Copy, None),
        bind(shortcut!("v"), Paste, None),
        bind(shortcut!("a"), SelectAll, None),
        bind(shortcut!("z"), Undo, None),
        bind(shortcut!("shift-z"), Redo, None),
        #[cfg(not(target_os = "macos"))]
        bind("ctrl-y", Redo, None),
    ]
}

/// The parts of the window that ⌃Tab moves between, in reading order.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Region {
    Sidebar,
    Chat,
    Dock,
    Terminal,
}

pub fn next_region(current: Region, shown: &[Region], forward: bool) -> Option<Region> {
    let at = shown.iter().position(|r| *r == current);
    let count = shown.len();
    let next = match (at, forward) {
        (Some(i), true) => (i + 1) % count.max(1),
        (Some(i), false) => (i + count - 1) % count.max(1),
        (None, true) => 0,
        (None, false) => count.saturating_sub(1),
    };
    shown.get(next).copied()
}

/// What ⌘W closes.
#[derive(PartialEq, Debug)]
pub enum Closes {
    Terminal,
    Dock,
    Window,
}

// The pane holding the keyboard goes first, then the dock, then the terminal.
// The window closes only once it shows nothing but the chat.
pub fn closes(terminal_has_focus: bool, dock: bool, terminal: bool) -> Closes {
    if terminal && terminal_has_focus {
        Closes::Terminal
    } else if dock {
        Closes::Dock
    } else if terminal {
        Closes::Terminal
    } else {
        Closes::Window
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{KeyContext, Keymap, Keystroke};

    // The action a key runs where the given key contexts apply, outermost first.
    fn bound(key: &'static str, contexts: &[&str]) -> Option<String> {
        let stack: Vec<_> = contexts
            .iter()
            .map(|c| KeyContext::parse(c).unwrap())
            .collect();
        let mut stroke = Keystroke::parse(key).unwrap();
        if !cfg!(target_os = "macos") && stroke.modifiers.platform {
            stroke.modifiers.platform = false;
            stroke.modifiers.control = true;
            if contexts.iter().any(|s| s.contains("TerminalGrid"))
                && matches!(key, "cmd-c" | "cmd-v" | "cmd-f")
            {
                stroke.modifiers.shift = true;
            }
        }
        let (found, _) = Keymap::new(bindings()).bindings_for_input(&[stroke], &stack);
        found.first().map(|b| b.action().name().to_owned())
    }
    #[cfg(feature = "voice-local")]
    #[test]
    fn the_agent_shortcut_requires_an_enabled_idle_draft() {
        assert_eq!(
            bound("cmd-enter", &["Axio", "VoicePrompt AgentDraft"]),
            action("AskAgent")
        );
        assert_eq!(bound("cmd-enter", &["Axio", "VoicePrompt Holding"]), None);
        assert_eq!(bound("cmd-enter", &["Axio", "VoicePrompt"]), None);
    }

    fn action(name: &str) -> Option<String> {
        Some(format!("axio::{name}"))
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn redo_also_accepts_control_y_outside_the_shell() {
        assert_eq!(bound("ctrl-y", &["Axio", "FileEditor"]), action("Redo"));
        assert_eq!(bound("ctrl-y", &["Axio", "Terminal TerminalGrid"]), None);
    }

    #[test]
    fn output_find_is_local_to_the_grid_and_escape_returns_to_live() {
        assert_eq!(
            bound("cmd-f", &["Axio", "Terminal TerminalGrid"]),
            action("ShowFind")
        );
        assert_eq!(
            bound("escape", &["Axio", "TerminalReader"]),
            action("CloseFind")
        );
        assert_eq!(bound("escape", &["Axio", "Terminal TerminalGrid"]), None);
    }

    #[test]
    fn file_navigation_works_from_native_editors() {
        assert_eq!(
            bound("escape", &["Axio", "FileEditor DocumentFind"]),
            action("CloseFind")
        );
        assert_eq!(bound("escape", &["Axio", "FileEditor"]), None);
        for (key, action_name) in [
            ("cmd-shift-]", "NextFile"),
            ("cmd-shift-[", "PreviousFile"),
            ("cmd-shift-t", "ReopenFile"),
            ("cmd-alt-w", "CloseFile"),
        ] {
            assert_eq!(bound(key, &["Axio", "FileEditor"]), action(action_name));
        }
        assert_eq!(bound("cmd-w", &["Axio", "FileEditor"]), action("Close"));
    }

    #[test]
    fn activity_is_available_from_all_panes() {
        for area in [
            "FileEditor",
            "Terminal TerminalGrid",
            "Transcript",
            "VoicePrompt",
        ] {
            assert_eq!(
                bound("cmd-shift-a", &["Axio", area]),
                action("ActivityList")
            );
        }
    }

    #[test]
    fn replace_shortcut_does_not_steal_shell_or_chat_input() {
        assert_eq!(
            bound("cmd-alt-f", &["Axio", "FileEditor"]),
            action("ShowReplace")
        );
        assert_eq!(bound("cmd-alt-f", &["Axio", "Terminal TerminalGrid"]), None);
        assert_eq!(bound("cmd-alt-f", &["Axio", "Transcript"]), None);
        assert_eq!(
            bound("escape", &["Axio", "ReplaceBar"]),
            action("CloseFind")
        );
        assert_eq!(
            bound("enter", &["Axio", "ReplaceBar"]),
            action("ReplaceOne")
        );
    }

    #[test]
    fn text_size_keys_work_from_editor_search_chat_and_terminal() {
        for area in [
            "FileEditor",
            "VoicePrompt",
            "Picker",
            "Terminal TerminalGrid",
            "Transcript",
        ] {
            for (key, name) in [
                ("cmd-=", "LargerText"),
                ("cmd-shift-=", "LargerText"),
                ("cmd--", "SmallerText"),
                ("cmd-0", "DefaultText"),
            ] {
                assert_eq!(bound(key, &["Axio", area]), action(name), "{key} in {area}");
            }
        }
    }

    #[test]
    fn picker_has_global_shortcuts_and_local_navigation() {
        for area in ["FileEditor", "VoicePrompt", "Terminal", "Transcript"] {
            assert_eq!(bound("cmd-,", &["Axio", area]), action("Settings"));
            assert_eq!(bound("cmd-alt-a", &["Axio", area]), action("NextReview"));
            assert_eq!(bound("cmd-alt-u", &["Axio", area]), action("NextUnread"));
            assert_eq!(bound("cmd-p", &["Axio", area]), action("QuickOpen"));
            assert_eq!(
                bound("cmd-shift-f", &["Axio", area]),
                action("ProjectSearch")
            );
            assert_eq!(bound("cmd-shift-p", &["Axio", area]), action("Commands"));
            for key in ["up", "down"] {
                assert_eq!(bound(key, &["Axio", area]), None);
            }
        }
        for (key, name) in [
            ("up", "PickPrevious"),
            ("down", "PickNext"),
            ("enter", "PickSelected"),
            ("cmd-enter", "PickSelected"),
            ("tab", "PickNext"),
            ("shift-tab", "PickPrevious"),
            ("escape", "CancelField"),
        ] {
            assert_eq!(bound(key, &["Axio", "Picker"]), action(name));
        }
    }

    #[test]
    fn find_shortcuts_belong_to_content_and_return_stays_local() {
        for area in ["FileEditor", "Transcript", "Axio"] {
            assert_eq!(bound("cmd-f", &[area]), action("ShowFind"));
            assert_eq!(bound("cmd-g", &[area]), action("FindNext"));
            assert_eq!(bound("cmd-shift-g", &[area]), action("FindPrevious"));
        }
        for (key, name) in [
            ("enter", "FindNext"),
            ("shift-enter", "FindPrevious"),
            ("escape", "CloseFind"),
        ] {
            assert_eq!(bound(key, &["Axio", "FindBar"]), action(name));
        }
        assert_eq!(bound("cmd-f", &["Axio", "Terminal"]), None);
        assert_eq!(bound("enter", &["Axio", "FileEditor"]), None);
    }

    #[test]
    fn chat_shortcuts_follow_the_usual_keys() {
        assert_eq!(bound("cmd-shift-l", &["Axio"]), action("JumpLatest"));
        assert_eq!(
            bound("enter", &["Axio", "ChatField"]),
            action("SubmitField")
        );
        assert_eq!(bound("cmd-n", &["Axio"]), action("StartChat"));
        assert_eq!(bound("cmd-l", &["Axio"]), action("FocusChat"));
        assert_eq!(bound("cmd-shift-e", &["Axio"]), action("FocusFile"));
        assert_eq!(bound("cmd-w", &["Axio"]), action("Close"));
        assert_eq!(bound("cmd-shift-w", &["Axio"]), action("CloseWindow"));
        assert_eq!(bound("cmd-shift-n", &["Axio"]), None);
    }

    #[test]
    fn tab_moves_focus_except_where_it_is_typed() {
        for place in [&["Axio"][..], &["Axio", "ChatField"]] {
            assert_eq!(bound("tab", place), action("FocusNext"));
            assert_eq!(bound("shift-tab", place), action("FocusPrevious"));
        }
        for place in [&["Axio", "Terminal"][..], &["Axio", "FileEditor"]] {
            assert_eq!(bound("tab", place), None);
            assert_eq!(bound("shift-tab", place), None);
        }
    }

    #[test]
    fn return_follows_a_link_only_in_the_conversation() {
        assert_eq!(
            bound("enter", &["Axio", "Transcript"]),
            action("ActivateLink")
        );
        assert_eq!(bound("enter", &["Axio"]), None);
        assert_eq!(bound("tab", &["Axio", "Transcript"]), action("FocusNext"));
    }

    #[test]
    fn region_keys_work_from_the_terminal_and_the_file_editor() {
        for place in [
            &["Axio"][..],
            &["Axio", "Terminal"],
            &["Axio", "FileEditor"],
        ] {
            assert_eq!(bound("ctrl-tab", place), action("NextRegion"));
            assert_eq!(bound("ctrl-shift-tab", place), action("PreviousRegion"));
        }
    }

    #[test]
    fn regions_cycle_in_reading_order_and_skip_hidden_ones() {
        use Region::*;
        let all = [Sidebar, Chat, Dock, Terminal];
        assert_eq!(next_region(Sidebar, &all, true), Some(Chat));
        assert_eq!(next_region(Terminal, &all, true), Some(Sidebar));
        assert_eq!(next_region(Sidebar, &all, false), Some(Terminal));
        assert_eq!(next_region(Chat, &[Chat, Terminal], true), Some(Terminal));
        // Focus was in a region that has since been hidden.
        assert_eq!(next_region(Dock, &[Sidebar, Chat], true), Some(Sidebar));
        assert_eq!(next_region(Dock, &[Sidebar, Chat], false), Some(Chat));
        assert_eq!(next_region(Chat, &[Chat], true), Some(Chat));
        assert_eq!(next_region(Chat, &[], true), None);
    }

    #[test]
    fn close_takes_a_pane_before_the_window() {
        assert_eq!(closes(true, true, true), Closes::Terminal);
        assert_eq!(closes(false, true, true), Closes::Dock);
        assert_eq!(closes(false, false, true), Closes::Terminal);
        assert_eq!(closes(true, true, false), Closes::Dock);
        assert_eq!(closes(false, false, false), Closes::Window);
    }

    #[cfg(feature = "voice-demo")]
    #[test]
    fn demo_keys_stay_in_the_prompt_and_escape_only_cancels_a_hold() {
        assert_eq!(bound("cmd-enter", &["Axio", "VoicePrompt"]), None);
        assert_eq!(
            bound("cmd-shift-enter", &["Axio", "VoicePrompt"]),
            action("DemoStatus")
        );
        assert_eq!(bound("cmd-shift-enter", &["Axio", "Terminal"]), None);
        assert_eq!(
            bound("cmd-enter", &["Axio", "ChatField"]),
            action("AskAgent")
        );
        assert_eq!(
            bound("cmd-shift-i", &["Axio", "VoicePrompt"]),
            action("DemoDictate")
        );
        assert_eq!(
            bound("cmd-shift-u", &["Axio", "VoicePrompt"]),
            action("DemoQuestion")
        );
        assert_eq!(bound("cmd-shift-i", &["Axio", "FileEditor"]), None);
        assert_eq!(bound("cmd-shift-u", &["Axio", "Terminal"]), None);
        assert_eq!(bound("escape", &["Axio", "VoicePrompt"]), None);
        assert_eq!(
            bound("escape", &["Axio", "VoicePrompt Holding"]),
            action("DemoCancel")
        );
    }
}

#[test]
fn desktop_shortcuts_leave_control_keys_to_the_shell() {
    assert_eq!(shortcut!("c", false, true), "ctrl-shift-c");
    assert_eq!(shortcut!("v", false, true), "ctrl-shift-v");
    assert_eq!(shortcut!("f", false, false), "ctrl-f");
    assert_eq!(shortcut!("s", true, false), "cmd-s");
}
