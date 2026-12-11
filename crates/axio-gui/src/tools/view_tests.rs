use super::{ToolCardView, ToolRowView};
use crate::theme::{Mode, Theme};
use crate::tools::{tests::recorded, tool_rows};
use gpui::{KeyDownEvent, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext};
use serde_json::Value;
use std::path::Path;

fn tree(cx: &mut VisualTestContext) -> Value {
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        serde_json::from_str(&window.debug_a11y_tree_json().unwrap()).unwrap()
    })
}

fn aria<'a>(tree: &'a Value, label: &str) -> Option<&'a Value> {
    tree["nodes"]
        .as_object()
        .unwrap()
        .values()
        .map(|node| &node["aria"])
        .find(|aria| aria["label"].as_str().is_some_and(|s| s.starts_with(label)))
}

fn press(cx: &mut VisualTestContext, key: &str) {
    let keystroke =
        cx.update(|_, cx| Keystroke::parse_with_os(key, cx.platform_info().os).unwrap());
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
}

#[gpui::test]
fn the_card_exposes_its_label_and_toggles_with_enter_and_space(cx: &mut TestAppContext) {
    let rows = tool_rows(&recorded("small.jsonl"), Path::new("/work"));
    let card = rows[0].cards()[0].clone();
    cx.update(|cx| cx.set_global(Theme::new(Mode::Light)));
    let window = cx.add_window(|_, cx| ToolCardView::new(card, cx));
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.simulate_accessibility_activation();

    let label = "Bash cargo test -p parser, failed";
    let closed = tree(&mut cx);
    let toggle = aria(&closed, label).unwrap();
    assert_eq!(toggle["role"], "Button");
    assert_eq!(toggle["expanded"], false);
    assert!(aria(&closed, "Output\n").is_none());

    cx.update(|window, cx| window.focus_next(cx));
    let focused = tree(&mut cx);
    let focus = focused["gpui_focus"].as_str().unwrap();
    assert_eq!(focused["nodes"][focus]["aria"], *toggle);
    press(&mut cx, "enter");
    let open = tree(&mut cx);
    assert_eq!(aria(&open, label).unwrap()["expanded"], true);
    let output = aria(&open, "Output\n").unwrap()["label"].as_str().unwrap();
    assert!(output.ends_with("line 8"));
    assert!(aria(&open, "Show 2 more lines").is_some());

    press(&mut cx, "space");
    let closed = tree(&mut cx);
    assert_eq!(aria(&closed, label).unwrap()["expanded"], false);
    assert!(aria(&closed, "Output\n").is_none());
}

#[gpui::test]
fn expanding_a_read_group_exposes_each_cards_label(cx: &mut TestAppContext) {
    let row = tool_rows(&recorded("tool-cards.jsonl"), Path::new("/work")).remove(0);
    cx.update(|cx| cx.set_global(Theme::new(Mode::Dark)));
    let window = cx.add_window(|_, cx| ToolRowView::new(row, cx));
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.simulate_accessibility_activation();

    let group = "Read 1 file, searched 2 times, done";
    let closed = tree(&mut cx);
    assert_eq!(aria(&closed, group).unwrap()["expanded"], false);
    assert!(aria(&closed, "Read src/main.rs").is_none());

    cx.update(|window, cx| window.focus_next(cx));
    tree(&mut cx);
    press(&mut cx, "enter");
    let open = tree(&mut cx);
    assert_eq!(aria(&open, group).unwrap()["expanded"], true);
    for label in [
        "Read src/main.rs, done",
        "Grep main in src, done",
        "Glob *.rs, done",
    ] {
        let child = aria(&open, label).unwrap();
        assert_eq!(child["role"], "Button");
        assert_eq!(child["expanded"], false);
    }
}
