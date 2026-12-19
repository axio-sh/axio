// Exercise the actual asynchronous history reader in an isolated window.
// The Python fixture supplies a bundled CLI, project and private data folder.
use super::{AnyWindowHandle, AsyncApp, Axio, Command, WindowHandle};
use crate::saved::{Direction::Older, Part};
use std::time::{Duration, Instant};

async fn load(handle: WindowHandle<Axio>, cx: &mut AsyncApp, command: Command) {
    handle
        .update(cx, |app, w, cx| {
            app.act(command, w, cx);
            assert!(app.project().loading);
        })
        .unwrap();
    wait_loaded(handle, cx).await;
}

async fn wait_loaded(handle: WindowHandle<Axio>, cx: &mut AsyncApp) {
    let deadline = Instant::now() + Duration::from_secs(25);
    while handle
        .read_with(cx, |app, _| app.project().loading || app.page_find.busy())
        .unwrap()
    {
        assert!(Instant::now() < deadline, "saved chat read timed out");
        cx.background_executor()
            .timer(Duration::from_millis(10))
            .await;
    }
    AnyWindowHandle::from(handle)
        .update(cx, |_, w, cx| w.draw(cx).clear(cx))
        .unwrap();
}

pub async fn run(handle: WindowHandle<Axio>, cx: &mut AsyncApp) {
    if std::env::args_os().nth(4).as_deref() == Some(std::ffi::OsStr::new("--restart")) {
        verify_restart(handle, cx).await;
        return;
    }
    let index = handle
        .update(cx, |app, _, _| {
            assert!(app.project().catalog.is_none());
            assert!(app.editor.insert(app.editor.draft_stamp(), "unsent text"));
            app.index
        })
        .unwrap();
    wait_loaded(handle, cx).await;
    handle
        .update(cx, |app, w, cx| {
            w.focus(&app.chat_browser.focus, cx);
            w.focus_next(cx);
        })
        .unwrap();
    let key = |cx: &mut AsyncApp, name| super::list_key(handle, cx, name);
    wait_loaded(handle, cx).await;
    key(cx, "down"); // Load saved chats
    key(cx, "enter");
    wait_loaded(handle, cx).await;
    handle
        .read_with(cx, |app, _| {
            let p = app.project();
            let rows = p.saved_rows("");
            assert_eq!(rows.len(), 50);
            assert_eq!(rows[0].id, "day-52");
            assert_eq!(rows[49].id, "day-03");
            assert_eq!(p.chat().note, "unsent text");
        })
        .unwrap();
    handle
        .update(cx, |app, w, cx| {
            assert!(
                app.chat_browser.focus.contains_focused(w, cx),
                "loading the first page lost keyboard focus"
            );
        })
        .unwrap();
    key(cx, "up"); // First result to Older chats
    key(cx, "enter");
    wait_loaded(handle, cx).await;
    handle
        .read_with(cx, |app, _| {
            let page = app.project().catalog.as_ref().unwrap();
            assert_eq!(page.offset, 50);
            assert_eq!(page.rows.len(), 3);
            assert_eq!(page.rows[2].id, "day-00");
        })
        .unwrap();
    handle
        .update(cx, |app, w, cx| {
            assert!(
                app.chat_browser.focus.contains_focused(w, cx),
                "page change lost keyboard focus"
            );
        })
        .unwrap();
    key(cx, "up"); // First result to Newer chats
    key(cx, "enter");
    wait_loaded(handle, cx).await;
    handle
        .update(cx, |app, w, cx| {
            assert_eq!(app.project().catalog.as_ref().unwrap().offset, 0);
            app.act(Command::Search, w, cx);
            app.field.set("island", 4, 6, "", cx);
        })
        .unwrap();
    handle
        .update(cx, |app, w, cx| {
            app.act(Command::SearchSaved, w, cx);
            assert!(app.project().loading);
            app.field.set("different", 4, 9, "", cx);
        })
        .unwrap();
    wait_loaded(handle, cx).await;
    handle
        .update(cx, |app, _, cx| {
            assert!(app.project().saved_matches.is_none());
            assert_eq!(app.field.text(), "different");
            app.field.set("island", 4, 6, "", cx);
        })
        .unwrap();
    load(handle, cx, Command::SearchSaved).await;
    load(handle, cx, Command::SavedPage(index, Older)).await;
    handle
        .read_with(cx, |app, _| {
            assert_eq!(app.field.text(), "island");
            assert_eq!(app.project().saved_rows("island").len(), 3);
            assert_eq!(app.project().catalog.as_ref().unwrap().offset, 0);
        })
        .unwrap();
    load(handle, cx, Command::Restore(index, "day-00".into())).await;
    handle
        .update(cx, |app, w, cx| {
            let p = app.project();
            assert_eq!(p.chat().agent.session.as_deref(), Some("day-00"));
            assert!(!p.work.running());
            assert_eq!(p.work.chats[0].note, "unsent text");
            assert_eq!(p.chat().prompts(), ["island 00"]);
            assert!(p.chat().prompt_preview("spoofed").is_none());
            assert_eq!(app.find_count, "1 of 1");
            app.act(Command::CloseFind, w, cx);
            let parts = (0..205)
                .flat_map(|i| {
                    [
                        Part::Question(format!("Tide {i} ☃")),
                        Part::Reply(if i == 0 {
                            "Reply quoting Tide 3 ☃".into()
                        } else {
                            format!("Answer {i}")
                        }),
                    ]
                })
                .collect();
            app.project_mut().chat_mut().transcript = Some(parts);
            app.sync_transcript();
            assert_eq!(app.project().chat().saved_start(), 210);
            assert!(
                app.transcript
                    .raw
                    .borrow()
                    .text
                    .contains("Show earlier messages")
            );
            assert!(!app.transcript.raw.borrow().text.contains("Tide 5 ☃"));
            app.follow("axio:earlier/210", w, cx);
            assert_eq!(app.project().chat().saved_start(), 10);
            assert!(app.transcript.raw.borrow().text.contains("Tide 5 ☃"));
            assert_eq!(app.transcript.raw.borrow().scroll, 0);
            app.follow("axio:earlier/210", w, cx);
            assert_eq!(app.project().chat().saved_start(), 10);
            app.find_saved_prompt("Tide 3 ☃", w, cx);
            assert_eq!(app.find_count, "2 of 2");
            let view = app.transcript.raw.borrow();
            assert_eq!(&view.text[view.range()], "Tide 3 ☃");
            assert_eq!(view.range().start, view.text.rfind("Tide 3 ☃").unwrap());
            assert!(!view.text.contains("Show earlier messages"));
            assert_eq!(view.text.matches("Tide 5 ☃").count(), 1);
        })
        .unwrap();
    handle
        .update(cx, |app, w, cx| {
            app.act(Command::CloseFind, w, cx);
            let data = crate::drafts::data_dir().unwrap();
            app.project_mut()
                .enable_organization(&data, crate::drafts::now())
                .unwrap();
            app.act(Command::Rename, w, cx);
            app.field.set("Lagoon 山", 5, 8, "", cx);
            app.act(Command::ApplyTitle, w, cx);
            assert_eq!(app.project().chat().label(), "Lagoon 山");
            app.act(Command::Pin, w, cx);
        })
        .unwrap();
    load(handle, cx, Command::Restore(index, "day-52".into())).await;
    handle
        .update(cx, |app, w, cx| {
            assert_eq!(
                app.project().chat().agent.session.as_deref(),
                Some("day-52")
            );
            app.act(Command::Archive, w, cx);
            assert!(app.project().work.chats.iter().any(|c| c.archived));
        })
        .unwrap();
    eprintln!(
        "History trial passed. Browsed and searched 53 saved sessions, restored an older chat and revealed an early question in 410 fixture parts."
    );
}

async fn verify_restart(handle: WindowHandle<Axio>, cx: &mut AsyncApp) {
    let index = handle
        .read_with(cx, |app, _| {
            let p = app.project();
            assert!(p.catalog.is_none() && p.organized.is_empty());
            assert!(p.chat().note.is_empty() && p.drafts.is_none());
            assert_eq!(p.organized_keys().len(), 2);
            app.index
        })
        .unwrap();
    load(handle, cx, Command::LoadSaved).await;
    handle
        .update(cx, |app, w, cx| {
            let p = app.project();
            let rows = p.saved_rows("");
            assert_eq!(rows.len(), 50);
            assert_eq!(rows[0].id, "day-00");
            assert_eq!(p.saved_label(rows[0]), "Lagoon 山");
            assert!(!rows.iter().any(|row| row.id == "day-52"));
            app.act(Command::Search, w, cx);
            app.field.set("lagoon", 4, 6, "", cx);
        })
        .unwrap();
    load(handle, cx, Command::SearchSaved).await;
    handle
        .read_with(cx, |app, _| {
            assert_eq!(app.project().saved_rows("lagoon").len(), 1)
        })
        .unwrap();
    load(handle, cx, Command::Restore(index, "day-00".into())).await;
    handle
        .update(cx, |app, w, cx| {
            let chat = app.project().chat();
            assert!(chat.pinned);
            assert_eq!(chat.label(), "Lagoon 山");
            assert_eq!(chat.prompts(), ["island 00"]);
            app.act(Command::Rename, w, cx);
            app.field.set("", 5, 0, "", cx);
            app.act(Command::ApplyTitle, w, cx);
            assert_eq!(app.project().chat().label(), "island 00");
            assert!(app.project().chat().pinned);
            assert_eq!(app.project().organized_keys().len(), 2);
            app.act(Command::Pin, w, cx);
            assert_eq!(app.project().organized_keys().len(), 1);
            app.act(Command::Archived, w, cx);
            app.act(Command::Restore(index, "day-52".into()), w, cx);
            assert!(app.project().loading);
            app.act(Command::Archived, w, cx);
        })
        .unwrap();
    wait_loaded(handle, cx).await;
    handle
        .update(cx, |app, w, cx| {
            assert_eq!(
                app.project().chat().agent.session.as_deref(),
                Some("day-00")
            );
            assert!(app.project().has_archives());
            app.act(Command::Archived, w, cx);
        })
        .unwrap();
    load(handle, cx, Command::Restore(index, "day-52".into())).await;
    handle
        .update(cx, |app, _, _| {
            assert!(!app.archived && !app.project().chat().archived);
            assert_eq!(app.project().chat().prompts(), ["island 52"]);
            assert!(app.project().organized_keys().is_empty());
            app.project_mut()
                .forget_organization(&crate::drafts::data_dir().unwrap())
                .unwrap();
            assert!(app.project().organization.is_none());
        })
        .unwrap();
    browse_pages(handle, cx, index).await;
    eprintln!(
        "Organization trial passed. Restored a pinned chat beyond page one by its local name, unarchived a second chat and removed local settings."
    );
}

fn link(app: &Axio, name: &str) -> String {
    crate::transcript::blocks(app.project().chat(), false)
        .into_iter()
        .flat_map(|block| block.runs)
        .find(|run| run.text == name)
        .and_then(|run| run.href)
        .unwrap_or_else(|| panic!("Missing {name} link"))
}

async fn browse_pages(handle: WindowHandle<Axio>, cx: &mut AsyncApp, index: usize) {
    load(handle, cx, Command::Restore(index, "day-51".into())).await;
    find_all(handle, cx).await;
    let (earlier, selected) = handle
        .update(cx, |app, w, cx| {
            let text = app.transcript.raw.borrow().text.clone();
            assert!(text.contains("Last reply") && !text.contains("Old question 山"));
            let href = link(app, "Show earlier messages");
            assert_eq!(app.editor.text(), "my pending edits");
            app.follow(&href, w, cx);
            assert!(app.project().loading);
            (href, app.project().selected)
        })
        .unwrap();
    wait_loaded(handle, cx).await;
    handle
        .update(cx, |app, w, cx| {
            assert!(app.transcript.raw.borrow().text.contains("Deep blue."));
            assert_eq!(app.editor.text(), "my pending edits");
            app.follow(&earlier, w, cx);
            assert!(
                !app.project().loading,
                "old links cannot navigate the new page"
            );
            let next = link(app, "Show newer messages");
            app.follow(&next, w, cx);
        })
        .unwrap();
    wait_loaded(handle, cx).await;
    handle
        .update(cx, |app, w, cx| {
            assert!(app.transcript.raw.borrow().text.contains("Last reply"));
            app.act(Command::Search, w, cx);
            app.field.set("Old question 山", 4, 14, "", cx);
        })
        .unwrap();
    load(handle, cx, Command::SearchSaved).await;
    handle
        .update(cx, |app, w, cx| {
            assert!(
                app.project()
                    .matching("old question 山", false)
                    .contains(&selected)
            );
            app.act(Command::Chat(index, selected), w, cx);
            assert!(app.project().loading);
        })
        .unwrap();
    wait_loaded(handle, cx).await;
    handle
        .update(cx, |app, w, cx| {
            assert_eq!(app.find_count, "1 of 1");
            let text = app.transcript.raw.borrow();
            assert_eq!(&text.text[text.range()], "Old question 山");
            drop(text);
            app.act(Command::CloseFind, w, cx);
            assert_eq!(app.editor.text(), "my pending edits");
            let latest = link(app, "Jump to latest");
            app.follow(&latest, w, cx);
            assert!(app.project().loading);
            app.act(Command::NewChat, w, cx);
        })
        .unwrap();
    wait_loaded(handle, cx).await;
    handle
        .update(cx, |app, w, cx| {
            assert_ne!(app.project().selected, selected);
            app.act(Command::Chat(index, selected), w, cx);
            app.sync_transcript();
            assert!(app.transcript.raw.borrow().text.contains("Old question 山"));
            assert_eq!(app.editor.text(), "my pending edits");
            app.act(Command::Latest, w, cx);
        })
        .unwrap();
    wait_loaded(handle, cx).await;
    handle
        .read_with(cx, |app, _| {
            assert!(app.transcript.raw.borrow().text.contains("Last reply"));
            assert_eq!(app.editor.text(), "my pending edits");
        })
        .unwrap();
    handle
        .update(cx, |app, w, cx| {
            let previous = link(app, "Show earlier messages");
            app.follow(&previous, w, cx);
        })
        .unwrap();
    wait_loaded(handle, cx).await;
    handle
        .update(cx, |app, w, cx| app.act(Command::Draft, w, cx))
        .unwrap();
    let key = |cx: &mut AsyncApp, key| super::list_key(handle, cx, key);
    let draft = |cx: &AsyncApp| handle.read_with(cx, |app, _| app.editor.text()).unwrap();
    key(cx, crate::keys::hint("cmd-z", "ctrl-z"));
    assert_eq!(draft(cx), "");
    key(cx, "up");
    assert_eq!(draft(cx), "New question");
    key(cx, "up");
    assert_eq!(draft(cx), "Old question 山");
    key(cx, "down");
    key(cx, "down");
    assert_eq!(draft(cx), "");
    eprintln!(
        "Transcript pages passed. Read earlier and newer messages, found an older question, preserved a draft and rejected stale navigation."
    );
}

async fn find_all(handle: WindowHandle<Axio>, cx: &mut AsyncApp) {
    handle
        .update(cx, |app, w, cx| {
            assert!(
                app.editor
                    .insert(app.editor.draft_stamp(), "my pending edits")
            );
            app.act(Command::ShowFind, w, cx);
            app.find_box.set("cafe\u{301} tide", 6, 0, "", cx);
            app.update_find(0);
            assert_eq!(app.find_count, "Enter to search all");
            app.act(Command::FindNext, w, cx);
        })
        .unwrap();
    wait_loaded(handle, cx).await;
    handle
        .update(cx, |app, _, cx| {
            let view = app.transcript.raw.borrow();
            assert_eq!(
                &view.text[view.range()],
                "Café tide",
                "Find must reach visible reply text on earlier pages"
            );
            drop(view);
            assert_eq!(app.find_count, "1 of 1");
            app.find_box.set("tide", 6, 4, "", cx);
            app.update_find(0);
            assert_eq!(app.find_count, "1 of 2");
        })
        .unwrap();
    AnyWindowHandle::from(handle)
        .update(cx, |_, w, cx| w.draw(cx).clear(cx))
        .unwrap();
    let key = |cx: &mut AsyncApp, key| super::list_key(handle, cx, key);
    for (step, page, count, near) in [
        ("enter", 1, "2 of 3", "Near "),
        ("enter", 2, "3 of 3", "Far "),
        ("enter", 1, "1 of 3", "Café "),
        ("shift-enter", 2, "3 of 3", "Far "),
        ("shift-enter", 1, "2 of 3", "Near "),
    ] {
        key(cx, step);
        wait_loaded(handle, cx).await;
        handle
            .update(cx, |app, w, cx| {
                assert!(app.find_box.focused(w, cx), "Find lost keyboard focus");
                assert_eq!(app.find_count, count);
                assert_eq!(app.find_pages().unwrap().page, page);
                let d = app.transcript.raw.borrow();
                assert_eq!(&d.text[d.range()], "tide");
                assert!(d.text[..d.range().start].ends_with(near));
                assert_eq!(app.editor.text(), "my pending edits");
            })
            .unwrap();
    }
    // The text field can change just before its asynchronous edit signal.
    handle
        .update(cx, |app, w, cx| {
            app.find_box.set("Last reply", 6, 0, "", cx);
            app.act(Command::FindNext, w, cx);
        })
        .unwrap();
    wait_loaded(handle, cx).await;
    handle
        .update(cx, |app, w, cx| {
            assert_eq!(
                app.find_count, "1 of 1",
                "a changed query cannot borrow cached counts"
            );
            let d = app.transcript.raw.borrow();
            assert_eq!(&d.text[d.range()], "Last reply");
            drop(d);
            let mut turn = crate::agent::Answer::default();
            turn.text = "Fresh tide".into();
            turn.status = "Complete";
            app.project_mut().chat_mut().agent.history.push(turn);
            app.sync_transcript();
            app.find_box.set("tide", 6, 4, "", cx);
            app.update_find(0);
            app.act(Command::FindNext, w, cx);
        })
        .unwrap();
    wait_loaded(handle, cx).await;
    for (step, count, near) in [
        ("shift-enter", "4 of 4", "Fresh "),
        ("enter", "1 of 4", "Café "),
    ] {
        key(cx, step);
        wait_loaded(handle, cx).await;
        handle
            .read_with(cx, |app, _| {
                assert_eq!(app.find_count, count);
                let d = app.transcript.raw.borrow();
                assert!(d.text[..d.range().start].ends_with(near));
            })
            .unwrap();
    }
    let position = handle
        .update(cx, |app, w, cx| {
            app.project_mut().chat_mut().agent.history.pop();
            app.sync_transcript();
            app.find_box.set("Far tide", 6, 0, "", cx);
            app.update_find(0);
            app.act(Command::FindNext, w, cx);
            assert!(app.page_find.busy());
            app.find_box.set("invisible", 6, 0, "", cx);
            app.update_find(0);
            assert!(!app.page_find.busy());
            app.act(Command::FindNext, w, cx);
            let d = app.transcript.raw.borrow();
            (d.scroll, d.range())
        })
        .unwrap();
    wait_loaded(handle, cx).await;
    handle
        .update(cx, |app, w, cx| {
            assert_eq!(
                app.find_count, "No matches",
                "a hidden URL must not change the page"
            );
            assert_eq!(app.find_pages().unwrap().page, 1);
            let d = app.transcript.raw.borrow();
            assert_eq!((d.scroll, d.range()), position);
            drop(d);
            app.find_box.set("Far tide", 6, 0, "", cx);
            app.update_find(0);
            app.act(Command::FindNext, w, cx);
            assert!(app.page_find.busy());
            app.act(Command::CloseFind, w, cx);
            assert!(!app.page_find.busy());

            app.act(Command::Latest, w, cx);
        })
        .unwrap();
    wait_loaded(handle, cx).await;
    eprintln!(
        "Conversation Find passed. Searched older replies, wrapped in both directions and cancelled a pending search."
    );
}
