// Dispatch only to the fixture window. No desktop input injection, clipboard
// access, running agent or microphone is needed.
use super::{Axio, Command};
use gpui::{
    AnyWindowHandle, AsyncApp, Bounds, ClipboardItem, EntityInputHandler, Keystroke,
    MouseDownEvent, MouseUpEvent, PlatformInput, WindowHandle, px,
};

pub fn run(handle: WindowHandle<Axio>, cx: &mut AsyncApp) {
    let window = AnyWindowHandle::from(handle);
    let key = |cx: &mut AsyncApp, name: &'static str| {
        window
            .update(cx, |_, w, cx| {
                w.draw(cx).clear(cx);
                assert!(
                    w.dispatch_keystroke(Keystroke::parse(name).unwrap(), cx),
                    "Unhandled key {name}"
                );
            })
            .unwrap();
    };
    let draft = |cx: &AsyncApp| handle.read_with(cx, |app, _| app.editor.text()).unwrap();
    let undo = super::keys::hint("cmd-z", "ctrl-z");
    let redo = super::keys::hint("cmd-shift-z", "ctrl-y");
    for k in ["w", "a", "v", "e"] {
        key(cx, k);
    }
    assert_eq!(draft(cx), "wave");
    key(cx, undo);
    assert_eq!(draft(cx), "");
    key(cx, redo);
    assert_eq!(draft(cx), "wave");

    let text = "wave ".repeat(80);
    handle
        .update(cx, |app, _, _| {
            let stamp = app.editor.draft_stamp();
            assert!(app.editor.insert(stamp, &text));
            assert!(!app.editor.insert(stamp, "stale"));
        })
        .unwrap();
    key(cx, "up");
    let moved = handle.read_with(cx, |app, _| app.editor.cursor()).unwrap();
    assert!(
        moved > 0 && moved < draft(cx).len(),
        "Up should move one wrapped row, got {moved}"
    );
    key(cx, "shift-down");
    handle
        .update(cx, |app, _, _| {
            let d = app.editor.raw.borrow();
            assert_eq!(d.range(), moved..d.text.len());
        })
        .unwrap();
    key(cx, undo);
    assert_eq!(draft(cx), "wave");
    handle
        .update(cx, |app, _, _| {
            assert!(app.editor.insert(app.editor.draft_stamp(), "\r\nx\r\nwave"));
        })
        .unwrap();
    key(cx, "up");
    assert_eq!(
        handle.read_with(cx, |app, _| app.editor.cursor()).unwrap(),
        7
    );
    key(cx, "up");
    assert_eq!(
        handle.read_with(cx, |app, _| app.editor.cursor()).unwrap(),
        4
    );
    key(cx, "shift-down");
    key(cx, "shift-down");
    handle
        .update(cx, |app, _, _| {
            let d = app.editor.raw.borrow();
            assert_eq!(&d.text[d.range()], "\r\nx\r\nwave");
        })
        .unwrap();
    key(cx, undo);
    assert_eq!(draft(cx), "wave");

    // Cross page boundaries on one logical line with no hard line breaks.
    handle
        .update(cx, |app, _, _| {
            assert!(
                app.editor
                    .insert(app.editor.draft_stamp(), &"river ".repeat(500))
            );
        })
        .unwrap();
    key(cx, "ctrl-home");
    key(cx, "pagedown");
    let page = handle.read_with(cx, |app, _| app.editor.cursor()).unwrap();
    assert!(page > 0 && page < draft(cx).len());
    key(cx, "shift-pageup");
    handle
        .update(cx, |app, _, _| {
            assert_eq!(app.editor.raw.borrow().range(), 0..page);
        })
        .unwrap();
    key(cx, undo);
    assert_eq!(draft(cx), "wave");

    handle
        .update(cx, |app, w, cx| {
            app.act(Command::File("wave.txt".into()), w, cx);
            assert!(app.document.focused(w, cx));
            assert_eq!(app.document.text(), "lagoon\nx\nlagoon\n");
        })
        .unwrap();
    window
        .update(cx, |view, w, cx| {
            w.draw(cx).clear(cx);
            let editor = view
                .downcast::<Axio>()
                .unwrap()
                .read(cx)
                .document
                .view
                .clone();
            let mut position = editor.update(cx, |pane, cx| {
                pane.bounds_for_range(2..2, Bounds::default(), w, cx)
                    .unwrap()
                    .origin
            });
            position.y += px(8.);
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position,
                    click_count: 2,
                    ..Default::default()
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position,
                    click_count: 2,
                    ..Default::default()
                }),
                cx,
            );
        })
        .unwrap();
    let file = |cx: &AsyncApp| handle.read_with(cx, |app, _| app.document.text()).unwrap();
    handle
        .update(cx, |app, _, _| {
            assert_eq!(app.document.raw.borrow().range(), 0..6);
        })
        .unwrap();
    for k in ["s", "e", "a"] {
        key(cx, k);
    }
    assert_eq!(file(cx), "sea\nx\nlagoon\n");
    handle
        .update(cx, |app, w, cx| {
            app.document.view.update(cx, |pane, cx| {
                pane.paste(ClipboardItem::new_string("!".into()), w, cx);
            });
        })
        .unwrap();
    key(cx, "x");
    assert_eq!(file(cx), "sea!x\nx\nlagoon\n");
    key(cx, undo);
    assert_eq!(file(cx), "sea!\nx\nlagoon\n");
    key(cx, undo);
    assert_eq!(file(cx), "sea\nx\nlagoon\n");
    key(cx, undo);
    assert_eq!(file(cx), "lagoon\nx\nlagoon\n");
    handle
        .update(cx, |app, _, _| {
            assert_eq!(app.document.raw.borrow().range(), 0..6);
        })
        .unwrap();
    key(cx, super::keys::hint("cmd-p", "ctrl-p"));
    handle
        .update(cx, |app, w, cx| {
            assert!(app.picker.is_some());
            app.field.set(":3:5", 7, 4, "", cx);
            app.choose(w, cx);
            assert_eq!((app.document.line(), app.document.column()), (3, 5));
            app.follow("wave.txt:1:3", w, cx);
            assert_eq!((app.document.line(), app.document.column()), (1, 3));
            app.follow("wave.txt:1:99", w, cx);
            assert_eq!((app.document.line(), app.document.column()), (1, 3));
        })
        .unwrap();
    key(cx, super::keys::hint("cmd-f", "ctrl-f"));
    handle
        .update(cx, |app, _, cx| {
            app.find_box.set("lagoon", 6, 6, "", cx);
            app.update_find(0);
            assert_eq!(app.find_count, "1 of 2");
        })
        .unwrap();
    key(cx, super::keys::hint("cmd-g", "ctrl-g"));
    handle
        .update(cx, |app, _, _| {
            assert_eq!(app.find_count, "2 of 2");
            assert_eq!(app.document.raw.borrow().range(), 9..15);
        })
        .unwrap();
    key(cx, "escape");
    key(cx, super::keys::hint("cmd-l", "ctrl-l"));
    key(cx, undo);
    assert_eq!(draft(cx), "");
    assert_eq!(file(cx), "lagoon\nx\nlagoon\n");
    eprintln!(
        "Window trial passed. Draft and file undo, wrapped selection, page movement, double-click, paste, Quick Open, links, Find and focus."
    );
}
