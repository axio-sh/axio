pub mod history;
// Dispatch only to the fixture window. No desktop input injection, clipboard
// access, live provider or microphone is needed.
use super::{Axio, Command};
use gpui::{
    AnyWindowHandle, AsyncApp, Bounds, ClipboardItem, EntityInputHandler, Keystroke,
    MouseDownEvent, MouseUpEvent, PlatformInput, WindowHandle, px,
};

pub fn run(handle: WindowHandle<Axio>, cx: &mut AsyncApp) {
    let data = std::path::PathBuf::from(std::env::var_os("AXIO_DIR").unwrap())
        .canonicalize()
        .unwrap();
    let root = data.parent().unwrap();
    assert!(data.join("review.json").is_file());
    handle
        .read_with(cx, |app, _| {
            assert_eq!(app.project().root, root.join("project"))
        })
        .unwrap();
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn axio_trial_request_tree();
        }
        // The trial runs on the main thread after the window opens.
        unsafe { axio_trial_request_tree() };
        let send = accessible(handle, cx, "Send · type a prompt first");
        assert_eq!(send["role"], "Label");
    }
    let option = std::env::args_os().nth(3).unwrap();
    if option == "--test-reopen" {
        handle
            .update(cx, |app, w, cx| {
                assert!(app.project().recoverable && app.project().tabs.is_empty());
                assert!(app.editor.text().is_empty() && app.project().drafts.is_none());
                app.begin_recovery(&data, true, true, w, cx);
                let p = app.project();
                assert_eq!(p.tabs, ["wave.txt", "New Notes.md"]);
                assert_eq!(p.active.as_deref(), Some("New Notes.md"));
                assert_eq!(app.document.text(), "qa");
                assert_eq!(app.document.cursor(), 1);
                assert_eq!(app.editor.text(), "keep my draft");
                assert_eq!(app.sidebar_width, px(287.));
                assert_eq!(app.dock_width, px(463.));
                assert_eq!(app.text_size.percent(), 110);
                assert!(!p.work.busy() && p.work.shell.is_none());
                assert!(p.work.chats.iter().all(|c| c.agent.history.is_empty()));
            })
            .unwrap();
        browse_lists(handle, cx);
        eprintln!(
            "Reopen trial passed. Restored layout, tabs, cursor, prompt and file edit without sending, saving or starting a task."
        );
        return;
    }
    assert_eq!(option, "--test-save");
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

    let larger = super::keys::hint("cmd-=", "ctrl-=");
    let smaller = super::keys::hint("cmd--", "ctrl--");
    let actual = super::keys::hint("cmd-0", "ctrl-0");
    let check_size = |cx: &mut AsyncApp, expected: u8, line: f32| {
        window.update(cx, |_, w, cx| w.draw(cx).clear(cx)).unwrap();
        handle
            .update(cx, |app, w, cx| {
                assert_eq!(app.text_size.percent(), expected);
                assert!(app.editor.focused(w, cx));
                assert_eq!(app.editor.prompt_height().1, px(line));
                let caret = app.editor.view.update(cx, |pane, cx| {
                    pane.bounds_for_range(2..2, Bounds::default(), w, cx)
                        .unwrap()
                });
                assert_eq!(caret.size.height, px(line));
                assert_eq!(app.editor.cursor(), 4);
            })
            .unwrap();
    };
    for _ in 0..6 {
        key(cx, larger);
    }
    check_size(cx, 150, 30.);
    for _ in 0..8 {
        key(cx, smaller);
    }
    check_size(cx, 85, 17.);
    key(cx, actual);
    check_size(cx, 100, 20.);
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

    key(cx, super::keys::hint("cmd-shift-e", "ctrl-shift-e"));
    window.update(cx, |_, w, cx| w.draw(cx).clear(cx)).unwrap();
    handle
        .update(cx, |app, w, cx| {
            assert!(
                app.file_browser.focus.contains_focused(w, cx),
                "Focus file should let arrows browse"
            );
            assert!(!app.file_browser.focus.is_focused(w));
        })
        .unwrap();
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
    key(cx, larger);
    key(cx, actual);
    handle
        .update(cx, |app, _, _| {
            assert_eq!(app.document.raw.borrow().range(), 0..6);
        })
        .unwrap();
    handle
        .update(cx, |app, w, cx| {
            app.act(Command::AddSelection, w, cx);
            assert!(app.editor.focused(w, cx));
            assert!(!app.work().running());
        })
        .unwrap();
    assert_eq!(draft(cx), "wave\n\nwave.txt:1\n```\nlagoon\n```\n");
    key(cx, undo);
    assert_eq!(draft(cx), "wave");
    handle
        .update(cx, |app, w, cx| {
            app.act(Command::FocusFile, w, cx);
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
    handle
        .update(cx, |app, w, cx| {
            app.document.select_all();
            app.document.view.update(cx, |pane, cx| {
                pane.paste(ClipboardItem::new_string("sea\nx\nbay\n".into()), w, cx);
            });
            app.act(Command::Review, w, cx);
            assert!(app.project().review);
            assert_eq!(app.document.text(), "lagoon\nsea\nx\nlagoon\nbay\n");
            app.document.select_all();
            let doc = app.document.raw.borrow();
            assert_eq!(&doc.text[doc.range()], "lagoon\nsea\nx\nlagoon\nbay\n");
            assert_eq!(doc.review_marks, b"-+ -+");
            assert!(!doc.editable());
        })
        .unwrap();
    window.update(cx, |_, w, cx| w.draw(cx).clear(cx)).unwrap();
    handle
        .update(cx, |app, w, cx| {
            app.act(Command::Review, w, cx);
            assert!(!app.project().review);
            assert!(app.document.raw.borrow().review_marks.is_empty());
        })
        .unwrap();
    assert_eq!(file(cx), "sea\nx\nbay\n");
    key(cx, undo);
    assert_eq!(file(cx), "lagoon\nx\nlagoon\n");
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
    key(cx, super::keys::hint("cmd-shift-p", "ctrl-shift-p"));
    handle
        .update(cx, |app, _, cx| {
            app.field.set("Larger text", 16, 11, "", cx);
            app.update_picker(0, cx);
        })
        .unwrap();
    key(cx, larger);
    handle
        .update(cx, |app, w, cx| {
            assert!(app.picker.is_some() && app.field.focused(w, cx));
            assert_eq!(app.field.text(), "Larger text");
            assert_eq!(app.text_size.percent(), 110);
        })
        .unwrap();
    key(cx, "enter");
    handle
        .read_with(cx, |app, _| {
            assert!(app.picker.is_none());
            assert_eq!(app.text_size.percent(), 120);
        })
        .unwrap();
    key(cx, actual);
    key(cx, super::keys::hint("cmd-,", "ctrl-,"));
    key(cx, smaller);
    handle
        .read_with(cx, |app, _| {
            let settings = app.picker.as_ref().unwrap();
            assert!(settings.entries.iter().any(|e| e.label.contains("90%")));
        })
        .unwrap();
    key(cx, actual);
    handle
        .update(cx, |app, _, _| {
            let settings = app.picker.as_ref().unwrap();
            assert!(
                settings
                    .entries
                    .iter()
                    .any(|e| matches!(e.command, Command::DraftRecovery))
            );
            assert!(
                !settings
                    .entries
                    .iter()
                    .any(|e| matches!(e.command, Command::RemoveProject | Command::Ask))
            );
            app.sidebar_width = px(386.);
            app.terminal_height = Some(px(170.));
        })
        .unwrap();
    key(cx, "escape");
    let act = |cx: &mut AsyncApp, cmd| {
        handle.update(cx, |app, w, cx| app.act(cmd, w, cx)).unwrap();
        window.update(cx, |_, w, cx| w.draw(cx).clear(cx)).unwrap();
        handle
            .read_with(cx, |app, _| app.transcript.raw.borrow().text.clone())
            .unwrap()
    };
    handle
        .update(cx, |app, _, _| {
            let p = app.project_mut();
            p.change_scope = super::changes::Scope::Untracked;
            p.snapshot = Some(super::changes::inspect_scope(&p.root, p.change_scope));
            assert_eq!(
                p.snapshot.as_ref().unwrap().as_ref().unwrap().files.len(),
                1
            );
        })
        .unwrap();
    act(cx, Command::Changes);
    act(cx, Command::Patch(0));
    let patch_target = handle
        .read_with(cx, |app, _| app.project().patch_target(app.index).unwrap())
        .unwrap();
    act(cx, Command::AddPatch(patch_target.clone()));
    assert_eq!(
        draft(cx),
        "wave.txt · Untracked patch (snapshot)\n```diff\n@@ -0,0 +1,3 @@\n+lagoon\n+x\n+lagoon\n```\n"
    );
    key(cx, undo);
    assert_eq!(draft(cx), "");
    handle
        .read_with(cx, |app, _| {
            assert!(app.project().chat().agent.history.is_empty())
        })
        .unwrap();
    act(cx, Command::ChangedLines);
    handle
        .update(cx, |app, _, cx| {
            assert_eq!(app.picker.as_ref().unwrap().entries.len(), 3);
            app.field.set("wave.txt:2", 16, 10, "", cx);
            app.update_picker(0, cx);
        })
        .unwrap();
    key(cx, larger);
    key(cx, actual);
    handle
        .update(cx, |app, w, cx| {
            assert!(
                app.picker
                    .as_ref()
                    .is_some_and(|picker| picker.changed_lines)
            );
            assert!(app.field.focused(w, cx));
            assert_eq!(app.field.text(), "wave.txt:2");
        })
        .unwrap();
    key(cx, "enter");
    handle
        .update(cx, |app, w, cx| {
            assert!(app.picker.is_none());
            assert!(app.document.focused(w, cx));
            assert_eq!((app.document.line(), app.document.column()), (2, 1));
        })
        .unwrap();
    act(cx, Command::AddPatch(patch_target));
    assert_eq!(draft(cx), "");
    let (run, request) = handle
        .update(cx, |app, _, _| start_review(app.project_mut()))
        .unwrap();
    act(cx, Command::ResetLayout);
    handle
        .read_with(cx, |app, _| {
            assert_eq!(app.sidebar_width, px(242.));
            assert_eq!(app.terminal_height, None);
        })
        .unwrap();
    act(cx, Command::NewChat);
    handle
        .update(cx, |app, _, _| {
            assert!(app.project().chat().agent.pending_review().is_none());
            assert!(app.editor.insert(app.editor.draft_stamp(), "keep my draft"));
        })
        .unwrap();
    key(cx, super::keys::hint("cmd-alt-a", "ctrl-alt-a"));
    let preview = act(cx, Command::ActivityList);
    handle
        .read_with(cx, |app, _| {
            let p = app.project();
            assert!(p.chat().agent.reviewing());
            assert_eq!(p.work.chats.last().unwrap().note, "keep my draft");
            let first = &app.picker.as_ref().unwrap().entries[0];
            assert!(matches!(first.command, Command::Chat(_, n) if n == p.selected));
        })
        .unwrap();
    act(cx, Command::CancelField);
    assert!(preview.contains("+island"));
    let (other_run, other_request) = handle
        .update(cx, |app, _, _| {
            let mut other = super::Project::open(&root.join("other")).unwrap();
            other.collapsed = true;
            let review = start_review(&mut other);
            app.projects.push(other);
            review
        })
        .unwrap();
    assert_ne!(run, other_run);
    use super::picker::Filter;
    act(cx, Command::ActivityFilter(Filter::Review));
    handle
        .update(cx, |app, _, cx| {
            assert_eq!(app.picker.as_ref().unwrap().total, 2);
            app.field.set("other", 10, 5, "", cx);
            app.update_picker(0, cx);
            assert_eq!(app.picker.as_ref().unwrap().total, 1);
        })
        .unwrap();
    act(cx, Command::ActivityFilter(Filter::Unread));
    handle
        .read_with(cx, |app, _| {
            assert_eq!(app.field.text(), "other");
            assert_eq!(app.picker.as_ref().unwrap().total, 0);
        })
        .unwrap();
    act(cx, Command::ActivityFilter(Filter::Running));
    handle
        .read_with(cx, |app, _| {
            assert_eq!(app.field.text(), "other");
            assert_eq!(app.picker.as_ref().unwrap().total, 1);
        })
        .unwrap();
    key(cx, "escape");
    act(cx, Command::NextReview);
    // A stale click from the other project cannot answer this request.
    act(cx, Command::DecideAction(run, request, false));
    handle
        .read_with(cx, |app, _| {
            assert_eq!(app.index, 2);
            assert!(!app.project().collapsed);
            let (id, proposal) = app.project().chat().agent.pending_review().unwrap();
            assert_eq!(id, other_run);
            assert!(proposal.open);
        })
        .unwrap();
    act(cx, Command::NextReview);
    handle
        .read_with(cx, |app, _| assert_eq!(app.index, 1))
        .unwrap();
    let preview = act(cx, Command::ReviewAction(run, request, true));
    assert!(preview.contains("Review changes to wave.txt") && preview.contains("+island"));
    assert!(!preview.contains("Check the proposed edit"));
    let chat = act(cx, Command::ReviewAction(run, request, false));
    assert!(chat.contains("Check the proposed edit") && !chat.contains("+island"));
    act(cx, Command::ReviewAction(run, request, true));
    act(cx, Command::DecideAction(run, request, false));
    handle
        .update(cx, |app, _, _| {
            let a = &mut app.project_mut().chat_mut().agent;
            pump_until(a, |a| !a.running());
            assert_eq!(a.history.last().unwrap().status, "Tool refused");
            assert!(!a.decide(run, request, true));
        })
        .unwrap();
    act(cx, Command::NextReview);
    act(cx, Command::DecideAction(other_run, other_request, false));
    handle
        .update(cx, |app, _, _| {
            assert_eq!(app.index, 2);
            let a = &mut app.project_mut().chat_mut().agent;
            pump_until(a, |a| !a.running());
            assert_eq!(a.history.last().unwrap().status, "Tool refused");
        })
        .unwrap();
    handle
        .update(cx, |app, _, _| {
            app.projects[1].collapsed = true;
            app.projects[1].work.chats[0].unread = true;
        })
        .unwrap();
    let next_unread = super::keys::hint("cmd-alt-u", "ctrl-alt-u");
    key(cx, next_unread);
    handle
        .read_with(cx, |app, _| {
            assert_eq!((app.index, app.project().selected), (1, 0));
            assert!(!app.project().collapsed);
            assert!(!app.project().chat().unread);
            assert_eq!(
                app.project().work.chats.last().unwrap().note,
                "keep my draft"
            );
        })
        .unwrap();
    key(cx, next_unread);
    handle
        .read_with(cx, |app, _| {
            assert_eq!((app.index, app.project().selected), (1, 0))
        })
        .unwrap();
    let new_file = super::keys::hint("cmd-alt-n", "ctrl-alt-n");
    let enter_path = |cx: &mut AsyncApp, path: &str| {
        handle
            .update(cx, |app, _, cx| {
                assert_eq!(app.picker.as_ref().unwrap().creating, Some(app.index));
                app.field.set(path, 14, path.encode_utf16().count(), "", cx);
                app.update_picker(0, cx);
            })
            .unwrap();
    };
    key(cx, new_file);
    enter_path(cx, "cancel.txt");
    key(cx, "escape");
    key(cx, new_file);
    enter_path(cx, "wave.txt");
    key(cx, "enter");
    handle
        .read_with(cx, |app, _| {
            assert!(app.notice.error);
            assert!(!app.project().root.join("cancel.txt").exists());
        })
        .unwrap();
    enter_path(cx, "New Notes.md");
    key(cx, "enter");
    assert_eq!(file(cx), "");
    handle
        .read_with(cx, |app, _| {
            assert!(app.picker.is_none() && app.project().editing());
            assert_eq!(app.project().active.as_deref(), Some("New Notes.md"));
            assert!(app.project().root.join("New Notes.md").is_file());
        })
        .unwrap();
    key(cx, "q");
    key(cx, "a");
    key(cx, "left");
    #[cfg(unix)]
    {
        handle
            .update(cx, |app, w, cx| {
                let shell =
                    super::terminal::Terminal::launch(&app.project().root, &data, 16, 80).unwrap();
                app.work_mut().shell = Some(shell);
                app.work_mut().panel = true;
                w.focus(&app.terminal_focus, cx);
            })
            .unwrap();
        let mut columns = Vec::new();
        for (n, percent) in [100, 150, 85, 100].into_iter().enumerate() {
            match n {
                1 => {
                    for _ in 0..5 {
                        key(cx, larger);
                    }
                }
                2 => {
                    for _ in 0..7 {
                        key(cx, smaller);
                    }
                }
                3 => key(cx, actual),
                _ => {}
            }
            window.update(cx, |_, w, cx| w.draw(cx).clear(cx)).unwrap();
            handle
                .update(cx, |app, w, _| {
                    assert!(app.terminal_focus.is_focused(w));
                    assert_eq!(app.text_size.percent(), percent);
                    let shell = app.work_mut().shell.as_mut().unwrap();
                    let (rows, cols) = shell.parser.screen().size();
                    columns.push(cols.get());
                    let expected = format!("size{n} {rows} {cols}");
                    shell
                        .send(format!("printf 'size%d ' {n}; stty size\r").as_bytes())
                        .unwrap();
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                    while !shell.parser.screen().contents().contains(&expected) {
                        shell.pump();
                        assert!(
                            std::time::Instant::now() < deadline,
                            "expected {expected} on {:?}",
                            shell.parser.screen().contents()
                        );
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    eprintln!("Terminal at {percent}% reported {rows} rows and {cols} columns.");
                })
                .unwrap();
            #[cfg(target_os = "macos")]
            {
                let terminal = accessible(handle, cx, "Project shell");
                let visible = handle
                    .read_with(cx, |app, _| {
                        app.work()
                            .shell
                            .as_ref()
                            .unwrap()
                            .parser
                            .screen()
                            .contents()
                    })
                    .unwrap();
                assert!(visible.contains(&format!("size{n} ")));
                assert_eq!(terminal["value"], visible);
            }
        }
        assert!(columns[1] < columns[0] && columns[2] > columns[0]);
        assert_eq!(columns[3], columns[0]);
        handle
            .update(cx, |app, w, cx| {
                app.work_mut().panel = false;
                app.work_mut().shell = None;
                app.act(Command::FocusFile, w, cx);
            })
            .unwrap();
    }
    key(cx, larger);
    handle
        .update(cx, |app, w, cx| {
            app.sidebar_width = px(287.);
            app.dock_width = px(463.);
            app.capture();
            app.begin_recovery(&data, false, true, w, cx);
            assert!(app.project().drafts.is_some());
            app.capture();
            assert_eq!(app.project().flush_recovery(true).unwrap(), 0);
        })
        .unwrap();
    eprintln!(
        "Window trial passed. Filtered Activity, cycled two independent reviews and rejected a stale decision. Created a file, refused overwrite, checked Settings and jumped to a pending review. Reviewed and declined a scripted edit. Added a selection and a patch to a draft, undid each and opened a changed line. Draft and file undo, wrapped selection, page movement, double-click, paste, Quick Open, links, Find and focus."
    );
}

fn start_review(project: &mut super::Project) -> (u64, u64) {
    let engine =
        std::path::PathBuf::from(std::env::var_os("AXIO_TEST_ENGINE").expect("test engine"));
    let data = std::env::var_os("AXIO_DIR").unwrap();
    let script = std::path::Path::new(&data).join("review.json");
    assert!(script.is_file());
    let mut cmd = super::agent::command(&engine, &project.root, None, super::agent::Mode::Review);
    cmd.env_clear()
        .env("HOME", &data)
        .env("AXIO_DIR", &data)
        .env("AXIO_DEV_SCRIPT", script)
        .env("PATH", "/usr/bin:/bin");
    let a = &mut project.chat_mut().agent;
    a.start(cmd, "Check the proposed edit").unwrap();
    pump_until(a, |a| a.pending_review().is_some());
    let (run, r) = a.pending_review().unwrap();
    (run, r.request)
}

fn pump_until(a: &mut super::agent::Agent, done: impl Fn(&super::agent::Agent) -> bool) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(8);
    while !done(a) {
        assert!(
            a.running() && std::time::Instant::now() < end,
            "{}",
            a.activity()
        );
        a.pump();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn list_key(handle: WindowHandle<Axio>, cx: &mut AsyncApp, name: &'static str) {
    AnyWindowHandle::from(handle)
        .update(cx, |_, w, cx| {
            let keystroke = Keystroke::parse(name).unwrap();
            w.dispatch_keystroke(keystroke.clone(), cx);
            w.dispatch_event(PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }), cx);
            w.draw(cx).clear(cx);
        })
        .unwrap();
}

fn browse_lists(handle: WindowHandle<Axio>, cx: &mut AsyncApp) {
    let window = AnyWindowHandle::from(handle);
    let draw = |cx: &mut AsyncApp| window.update(cx, |_, w, cx| w.draw(cx).clear(cx)).unwrap();
    let key = |cx: &mut AsyncApp, name| list_key(handle, cx, name);
    handle
        .update(cx, |app, _, _| {
            app.sidebar = true;
            let p = app.project_mut();
            p.collapsed = false;
            p.work.chats.truncate(1);
            p.selected = 0;
            for n in 1..100 {
                p.new_chat();
                p.chat_mut().title = format!("Chat {n}");
            }
        })
        .unwrap();
    draw(cx);
    handle
        .update(cx, |app, w, cx| {
            w.focus(&app.chat_browser.focus, cx);
            w.focus_next(cx);
        })
        .unwrap();
    draw(cx);
    #[cfg(target_os = "macos")]
    {
        let row = accessible(handle, cx, "Open Chat 99");
        assert!(row["size_of_set"].as_u64().unwrap() >= 100);
        assert!(row["position_in_set"].as_u64().unwrap() > 0);
    }
    key(cx, "end");
    handle
        .update(cx, |app, w, cx| {
            assert_eq!(app.project().selected, 99, "moving must not open a chat");
            assert!(app.chat_browser.scroll.offset().y < px(-2000.));
            assert!(app.chat_browser.focus.contains_focused(w, cx));
        })
        .unwrap();
    key(cx, "home");
    handle
        .read_with(cx, |app, _| {
            assert_eq!(app.chat_browser.scroll.offset().y, px(0.))
        })
        .unwrap();
    key(cx, "down");
    key(cx, "down");
    key(cx, "up");
    key(cx, "tab");
    handle
        .update(cx, |app, w, cx| {
            assert!(
                !app.chat_browser.focus.contains_focused(w, cx),
                "one Tab leaves the list"
            );
        })
        .unwrap();
    key(cx, "shift-tab");
    key(cx, "down");
    key(cx, "enter");
    handle
        .read_with(cx, |app, _| {
            assert_eq!(app.project().selected, 98);
            assert!(app.project().entries.len() >= 102);
        })
        .unwrap();
    let files = super::keys::hint("cmd-1", "ctrl-1");
    key(cx, files);
    draw(cx);
    let check_focus = |cx: &mut AsyncApp, path: &str| {
        handle
            .update(cx, |app, w, cx| {
                assert_eq!(app.project().folder, std::path::Path::new(path));
                assert!(
                    app.file_browser.focus.contains_focused(w, cx),
                    "Files lost focus in {path:?}"
                );
                assert!(!app.file_browser.focus.is_focused(w), "focus a file row");
            })
            .unwrap();
    };
    check_focus(cx, "");
    key(cx, "home");
    key(cx, "enter");
    check_focus(cx, "docs");
    key(cx, "enter");
    check_focus(cx, "");
    key(cx, "end");
    handle
        .update(cx, |app, w, cx| {
            assert!(app.file_browser.focus.contains_focused(w, cx));
            assert!(app.file_browser.scroll.offset().y < px(-2000.));
            assert_ne!(app.project().active.as_deref(), Some("wave.txt"));
        })
        .unwrap();
    key(cx, "tab");
    handle
        .update(cx, |app, w, cx| {
            assert!(!app.file_browser.focus.contains_focused(w, cx));
        })
        .unwrap();
    key(cx, "shift-tab");
    handle
        .read_with(cx, |app, _| {
            assert!(
                app.file_browser.scroll.offset().y > px(-200.),
                "Tab must reveal the focused file"
            )
        })
        .unwrap();
    key(cx, "end");
    key(cx, "enter");
    handle
        .read_with(cx, |app, _| {
            assert_eq!(app.project().active.as_deref(), Some("wave.txt"))
        })
        .unwrap();
    key(cx, files);
    draw(cx);
    key(cx, "home");
    key(cx, "enter");
    check_focus(cx, "docs");
    key(cx, "end");
    key(cx, "enter");
    handle
        .read_with(cx, |app, _| {
            assert_eq!(app.project().active.as_deref(), Some("docs/tide.md"));
            assert_eq!(app.document.text(), "low tide");
        })
        .unwrap();
    eprintln!(
        "Browsed 100 chats and over 100 files, visited a folder and opened its file by keyboard."
    );
}

#[cfg(target_os = "macos")]
fn accessible(handle: WindowHandle<Axio>, cx: &mut AsyncApp, label: &str) -> serde_json::Value {
    let json = AnyWindowHandle::from(handle)
        .update(cx, |_, w, cx| {
            w.draw(cx).clear(cx);
            w.debug_a11y_tree_json()
                .expect("active fixture accessibility tree")
        })
        .unwrap();
    let tree: serde_json::Value = serde_json::from_str(&json).unwrap();
    tree["nodes"]
        .as_object()
        .unwrap()
        .values()
        .map(|node| &node["aria"])
        .find(|node| node["label"].as_str().is_some_and(|s| s.starts_with(label)))
        .unwrap_or_else(|| panic!("missing accessible label {label}"))
        .clone()
}
