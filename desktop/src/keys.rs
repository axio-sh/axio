//! Keyboard shortcuts and the rules for where focus and ⌘W go.

use super::*;

// Tab belongs to the shell and to a file being edited. Everywhere else,
// the prompt included, it moves focus.
const MOVES_FOCUS: &str = "!Terminal && !FileEditor";

pub fn bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("cmd-o", Open, None),
        KeyBinding::new("cmd-k", FindChat, None),
        KeyBinding::new("cmd-n", StartChat, None),
        KeyBinding::new("cmd-l", FocusChat, None),
        KeyBinding::new("cmd-shift-e", FocusFile, None),
        KeyBinding::new("cmd-1", ShowFiles, None),
        KeyBinding::new("cmd-2", ShowChanges, None),
        KeyBinding::new("escape", CancelField, Some("ChatField")),
        KeyBinding::new("cmd-j", ShowTerminal, None),
        KeyBinding::new("cmd-enter", AskAgent, None),
        KeyBinding::new("cmd-.", StopAgent, None),
        KeyBinding::new("cmd-shift-r", Reload, None),
        KeyBinding::new("cmd-s", Save, None),
        KeyBinding::new("cmd-shift-s", CopyTo, None),
        KeyBinding::new("cmd-shift-d", Review, None),
        KeyBinding::new("cmd-b", Sidebar, None),
        KeyBinding::new("cmd-alt-left", Narrower, None),
        KeyBinding::new("cmd-alt-right", Wider, None),
        KeyBinding::new("cmd-w", Close, None),
        KeyBinding::new("cmd-shift-w", CloseWindow, None),
        KeyBinding::new("tab", FocusNext, Some(MOVES_FOCUS)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(MOVES_FOCUS)),
        KeyBinding::new("enter", ActivateLink, Some("Transcript")),
        KeyBinding::new("ctrl-tab", NextRegion, None),
        KeyBinding::new("ctrl-shift-tab", PreviousRegion, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-x", Cut, None),
        KeyBinding::new("cmd-c", Copy, None),
        KeyBinding::new("cmd-v", Paste, None),
        KeyBinding::new("cmd-a", SelectAll, None),
        KeyBinding::new("cmd-z", Undo, None),
        KeyBinding::new("cmd-shift-z", Redo, None),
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
        let (found, _) =
            Keymap::new(bindings()).bindings_for_input(&[Keystroke::parse(key).unwrap()], &stack);
        found.first().map(|b| b.action().name().to_owned())
    }
    fn action(name: &str) -> Option<String> {
        Some(format!("axio::{name}"))
    }

    #[test]
    fn chat_shortcuts_follow_the_usual_keys() {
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
}
