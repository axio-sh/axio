use super::*;
use crate::project::fixture;
#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};

#[test]
fn opt_in_only_and_exclusive() {
    let (root, base) = (fixture(), fixture());
    let mut p = Project::open(&root).unwrap();
    p.chat_mut().note = "note".into();
    assert!(p.drafts.is_none());
    assert!(!Store::available(&base, &p.root));
    assert!(!base.join("desktop").exists());
    assert!(Store::open(&root.join("data"), &p.root, 10).is_err());
    assert!(!root.join("data").exists());
    let mut s = Store::open(&base, &p.root, 10).unwrap();
    assert!(Store::open(&base, &p.root, 10).is_err());
    assert_eq!(s.save(&p, 10).unwrap(), 0);
    assert!(Store::available(&base, &p.root));
    #[cfg(unix)]
    {
        assert_eq!(s.path.metadata().unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            s.path.parent().unwrap().metadata().unwrap().mode() & 0o777,
            0o700
        );
    }
    s.erase().unwrap();
    assert!(!Store::available(&base, &p.root));
    assert_eq!(p.chat().note, "note");
}

#[test]
fn recover_after_process_loss() {
    if let Some(dir) = std::env::var_os("AXIO_TEST_RECOVERY_CHILD") {
        let mut p = Project::open(&Path::new(&dir).join("project")).unwrap();
        p.chat_mut().note = "山 🌤️".into();
        p.chat_mut().agent.session = Some("private-session".into());
        p.new_chat();
        p.chat_mut().note = "next".into();
        p.select("file.rs").unwrap();
        p.edit("my changes".into());
        let mut s = Store::open(&Path::new(&dir).join("data"), &p.root, 10).unwrap();
        assert_eq!(s.save(&p, 10).unwrap(), 0);
        std::process::exit(0);
    }
    let home = fixture();
    let root = home.join("project");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("file.rs"), "original-only").unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "drafts::tests::recover_after_process_loss"])
        .env("AXIO_TEST_RECOVERY_CHILD", &*home)
        .status()
        .unwrap();
    assert!(status.success());
    let mut p = Project::open(&root).unwrap();
    let mut s = Store::open(&home.join("data"), &p.root, 11).unwrap();
    let bytes = stored(&s.path);
    assert!(!bytes.contains("original-only") && !bytes.contains("private-session"));
    p.chat_mut().note = "existing".into();
    assert_eq!(s.restore(&mut p).unwrap(), 3);
    assert_eq!(p.work.chats[0].note, "existing");
    assert_eq!(p.work.chats[1].note, "山 🌤️");
    assert_eq!(p.work.chats[2].note, "next");
    assert!(
        p.work
            .chats
            .iter()
            .all(|c| !c.has_messages() && c.agent.session.is_none())
    );
    assert_eq!(p.buffers["file.rs"].text, "my changes");
    assert_eq!(
        fs::read_to_string(root.join("file.rs")).unwrap(),
        "original-only"
    );
}

#[test]
fn restore_detects_disk_changes_and_never_replaces_an_existing_edit() {
    let (root, base) = (fixture(), fixture());
    let mut p = Project::open(&root).unwrap();
    p.select("README.md").unwrap();
    p.edit("mine".into());
    let mut s = Store::open(&base, &p.root, 10).unwrap();
    s.save(&p, 10).unwrap();
    fs::write(root.join("README.md"), "external").unwrap();
    p.edit("newer".into());
    assert!(s.restore(&mut p).is_err());
    assert_eq!(p.current().unwrap().text, "newer");
    let mut p = Project::open(&root).unwrap();
    s.restore(&mut p).unwrap();
    p.select("README.md").unwrap();
    assert!(p.current().unwrap().dirty());
    assert!(p.save().is_err());
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "external"
    );
    fs::write(root.join("README.md"), "read me").unwrap();
    p.save().unwrap();
    assert_eq!(fs::read_to_string(root.join("README.md")).unwrap(), "mine");
    s.save(&p, 12).unwrap();
    assert!(!s.path.exists());
}

#[test]
fn no_clock_refresh_on_idle_or_other_edits_and_no_sensitive_copies() {
    let (root, base) = (fixture(), fixture());
    let mut p = Project::open(&root).unwrap();
    let mut s = Store::open(&base, &p.root, 10).unwrap();
    p.chat_mut().note = "old".into();
    s.save(&p, 10).unwrap();
    p.new_chat();
    p.chat_mut().note = "keep".into();
    s.save(&p, 110).unwrap();
    s.save(&p, 10 + TTL).unwrap();
    s.save(&p, 11 + TTL).unwrap();
    let data = stored(&s.path);
    assert!(data.contains("keep") && !data.contains("old"));
    p.chat_mut().note = "password=synthetic".into();
    fs::write(root.join("id_rsa.pub"), "").unwrap();
    p.select("id_rsa.pub").unwrap();
    p.edit("untrusted".into());
    assert!(s.save(&p, 12 + TTL).unwrap() >= 2);
    assert!(!s.path.exists());
    p.chat_mut().note = "new".into();
    s.save(&p, 14 + TTL).unwrap();
    drop(s);
    let s = Store::open(&base, &p.root, 14 + 2 * TTL).unwrap();
    assert!(!s.path.exists());
}

#[test]
#[cfg(unix)]
fn unsafe_and_unreadable_stores_are_never_overwritten() {
    let (root, base) = (fixture(), fixture());
    let p = Project::open(&root).unwrap();
    let path = Store::open(&base, &p.root, 10).unwrap().path.clone();
    let other = base.join("README.md");
    symlink(&other, &path).unwrap();
    assert!(Store::open(&base, &p.root, 11).is_err());
    assert_eq!(fs::read_to_string(&other).unwrap(), "read me");
    fs::remove_file(&path).unwrap();
    fs::write(&path, "unknown format").unwrap();
    #[cfg(unix)]
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(Store::open(&base, &p.root, 12).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "unknown format");
    fs::remove_file(&path).unwrap();
    #[cfg(unix)]
    fs::set_permissions(path.parent().unwrap(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Store::open(&base, &p.root, 13).is_err());
}

#[test]
fn removing_one_project_keeps_all_other_row_targets_stable() {
    let (root, other, base) = (fixture(), fixture(), fixture());
    let mut projects = [
        Project::default(),
        Project::open(&root).unwrap(),
        Project::open(&other).unwrap(),
    ];
    projects[1].chat_mut().note = "private draft".into();
    projects[2].chat_mut().note = "unrelated".into();
    projects[1].enable_recovery(&base, false, None).unwrap();
    projects[1].flush_recovery(false).unwrap();
    assert!(Store::available(&base, &projects[1].root));
    let retained = projects[1].drafts.as_ref().unwrap().store.clone();
    let late = Batch::collect(&projects[1]);
    projects[1].loading = true;
    assert!(projects[1].remove(&base).is_err());
    projects[1].loading = false;
    projects[1].remove(&base).unwrap();
    assert!(retained.lock().unwrap().update(late, now()).is_err());
    assert!(!Store::available(&base, &root.canonicalize().unwrap()));
    assert!(projects[1].root.as_os_str().is_empty() && !projects[1].dirty());
    assert_eq!(projects[2].chat().note, "unrelated");
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "read me"
    );
}

#[test]
fn existing_copies_need_an_explicit_choice_even_when_another_window_wrote_them_late() {
    let (root, base) = (fixture(), fixture());
    let mut p = Project::open(&root).unwrap();
    let mut other = Project::open(&root).unwrap();
    p.enable_recovery(&base, false, None).unwrap();
    p.chat_mut().note = "old".into();
    p.flush_recovery(true).unwrap();
    drop(p);
    assert!(other.enable_recovery(&base, false, None).is_err());
    assert!(other.drafts.is_none());
    assert_eq!(other.enable_recovery(&base, true, None).unwrap(), 1);
    assert_eq!(other.chat().note, "old");
    other.forget(&base).unwrap();
    assert!(other.drafts.is_none());
    assert_eq!(other.chat().note, "old");
}

#[test]
fn abandoned_staging_file_is_discovered_and_cleaned_without_restoring_partial_text() {
    let (root, base) = (fixture(), fixture());
    let p = Project::open(&root).unwrap();
    let path = Store::open(&base, &p.root, 0)
        .unwrap()
        .path
        .with_file_name("pending");
    fs::write(&path, "half").unwrap();
    #[cfg(unix)]
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(Store::available(&base, &p.root));
    let s = Store::open(&base, &p.root, 1).unwrap();
    assert!(s.entries.is_empty());
    assert!(!path.exists());
}

#[test]
fn an_idle_writer_does_not_claim_a_missing_copy_or_clobber_external_changes() {
    let (root, base) = (fixture(), fixture());
    let mut p = Project::open(&root).unwrap();
    let mut s = Store::open(&base, &p.root, 0).unwrap();
    p.chat_mut().note = "first".into();
    s.save(&p, 1).unwrap();
    fs::remove_file(&s.path).unwrap();
    assert!(s.save(&p, 2).is_err());
    fs::write(&s.path, "other").unwrap();
    #[cfg(unix)]
    fs::set_permissions(&s.path, fs::Permissions::from_mode(0o600)).unwrap();
    p.chat_mut().note = "different".into();
    assert!(s.save(&p, 3).is_err());
    assert_eq!(fs::read_to_string(&s.path).unwrap(), "other");
}

#[test]
fn large_and_sensitive_drafts_are_skipped_without_suppressing_normal_prose() {
    for text in [
        "passphrase = example",
        "api key: example",
        "-----BEGIN PRIVATE KEY-----",
        "Bearer example",
        "TOKEN: example",
    ] {
        assert!(sensitive("p:1", text));
    }
    assert!(!sensitive(
        "p:1",
        "Walk through the task-runner and ask-user screens"
    ));
    let (root, base) = (fixture(), fixture());
    let mut p = Project::open(&root).unwrap();
    p.chat_mut().note = "n".repeat(65537);
    p.new_chat();
    p.chat_mut().note = "visible".into();
    let mut s = Store::open(&base, &p.root, 0).unwrap();
    assert_eq!(s.save(&p, 1).unwrap(), 1);
    assert_eq!(s.entries.len(), 1);
    assert_eq!(s.entries["p:1"].0.text, "visible");
}
fn stored(path: &Path) -> String {
    let raw = fs::read(path).unwrap();
    #[cfg(windows)]
    let raw = windows::protect(raw, false).unwrap();
    String::from_utf8(raw).unwrap()
}

#[cfg(unix)]
#[test]
fn dropping_the_store_releases_the_lease_even_during_a_child_launch() {
    let (root, base) = (fixture(), fixture());
    let p = Project::open(&root).unwrap();
    let s = Store::open(&base, &p.root, 10).unwrap();
    // A child between fork and exec shares this open file description.
    let inherited = s.directory.try_clone().unwrap();
    assert!(Store::open(&base, &p.root, 11).is_err());
    drop(s);
    let next = Store::open(&base, &p.root, 12).unwrap();
    drop(inherited);
    assert!(Store::open(&base, &p.root, 13).is_err());
    drop(next);
}

#[test]
fn layout_is_opt_in_and_restores_only_safe_tabs_from_current_disk() {
    let (root, data) = (fixture(), fixture());
    for name in [
        "plan.md",
        "skip.txt",
        "main.rs",
        "gone.txt",
        "id_rsa",
        "notes.txt",
    ] {
        fs::write(root.join(name), "original-only").unwrap();
    }
    let mut p = Project::open(&root).unwrap();
    for name in [
        "plan.md",
        "skip.txt",
        "main.rs",
        "gone.txt",
        "id_rsa",
        "notes.txt",
    ] {
        p.select(name).unwrap();
    }
    p.select("main.rs").unwrap();
    p.positions.insert("main.rs".into(), 6);
    p.enable_recovery(&data, false, None).unwrap();
    p.flush_recovery(false).unwrap();
    assert!(!Store::available(&data, &p.root));
    p.forget(&data).unwrap();
    p.enable_recovery(&data, false, Some(Panes::default()))
        .unwrap();
    p.panes.as_mut().unwrap().dock = 555;
    p.flush_recovery(true).unwrap();
    let store = p.drafts.as_ref().unwrap().store.lock().unwrap();
    let raw = stored(&store.path);
    assert!(!raw.contains("original-only") && !raw.contains("id_rsa"));
    drop(store);
    drop(p);
    fs::write(root.join("main.rs"), "a🌳").unwrap();
    fs::remove_file(root.join("gone.txt")).unwrap();
    fs::remove_file(root.join("skip.txt")).unwrap();
    fs::hard_link(root.join("id_rsa"), root.join("skip.txt")).unwrap();
    let mut q = Project::open(&root).unwrap();
    assert!(
        q.enable_recovery(&data, false, Some(Panes::default()))
            .is_err()
    );
    assert!(q.tabs.is_empty());
    q.enable_recovery(&data, true, Some(Panes::default()))
        .unwrap();
    assert_eq!(q.tabs, ["plan.md", "main.rs", "notes.txt"]);
    assert_eq!(q.active.as_deref(), Some("main.rs"));
    assert_eq!(q.current().unwrap().text, "a🌳");
    assert_eq!(q.positions["main.rs"], 3);
    assert_eq!(q.panes.unwrap().dock, 555);
    assert!(!q.dirty() && !q.work.busy());
    q.forget(&data).unwrap();
    assert!(q.panes.is_none() && !Store::available(&data, &q.root));
}

#[test]
fn workspace_preserves_dirt_and_respects_draft_only_choice_and_expiry() {
    let (root, data) = (fixture(), fixture());
    for name in ["b", "a"] {
        fs::write(root.join(name), "disk").unwrap();
    }
    let mut p = Project::open(&root).unwrap();
    p.enable_recovery(&data, false, Some(Panes::default()))
        .unwrap();
    p.select("b").unwrap();
    p.edit("dirty".into());
    p.select("a").unwrap();
    p.flush_recovery(true).unwrap();
    drop(p);
    let mut q = Project::open(&root).unwrap();
    q.enable_recovery(&data, true, Some(Panes::default()))
        .unwrap();
    assert_eq!(q.tabs, ["b", "a"]);
    assert_eq!(q.buffers["b"].text, "dirty");
    assert_eq!(q.active.as_deref(), Some("a"));
    drop(q);
    let mut r = Project::open(&root).unwrap();
    r.enable_recovery(&data, true, None).unwrap();
    assert_eq!(r.tabs, ["b"]);
    assert!(r.panes.is_none());
    drop(r);
    let s = Store::open(&data, &root.canonicalize().unwrap(), now() + TTL + 1).unwrap();
    assert!(!s.path.exists());
}

#[test]
fn malformed_layout_never_opens_paths_or_suppresses_valid_prompts() {
    let (root, data) = (fixture(), fixture());
    let mut p = Project::open(&root).unwrap();
    p.enable_recovery(&data, false, Some(Panes::default()))
        .unwrap();
    p.chat_mut().note = "keep me".into();
    p.flush_recovery(true).unwrap();
    let path = p
        .drafts
        .as_ref()
        .unwrap()
        .store
        .lock()
        .unwrap()
        .path
        .clone();
    drop(p);
    let mut doc: Value = serde_json::from_str(&stored(&path)).unwrap();
    doc["layout"]["state"]["tabs"] = json!([["../other", 0]]);
    let bytes = serde_json::to_vec(&doc).unwrap();
    #[cfg(windows)]
    let bytes = windows::protect(bytes, true).unwrap();
    fs::write(&path, bytes).unwrap();
    let mut q = Project::open(&root).unwrap();
    assert_eq!(
        q.enable_recovery(&data, true, Some(Panes::default()))
            .unwrap(),
        1
    );
    assert!(q.tabs.is_empty());
    assert_eq!(q.chat().note, "keep me");
}

#[test]
fn switching_recovery_modes_preserves_drafts_and_rejects_late_layout_copies() {
    let (root, data) = (fixture(), fixture());
    let mut p = Project::open(&root).unwrap();
    p.select("README.md").unwrap();
    p.chat_mut().note = "unsent".into();
    p.enable_recovery(&data, false, None).unwrap();
    p.set_layout(Some(Panes::default())).unwrap();
    let stale = Batch::collect(&p);
    let path = p
        .drafts
        .as_ref()
        .unwrap()
        .store
        .lock()
        .unwrap()
        .path
        .clone();
    assert!(stored(&path).contains("README.md"));
    p.set_layout(None).unwrap();
    let store = p.drafts.as_ref().unwrap().store.lock().unwrap();
    assert!(!store.accepts(&stale));
    assert!(store.accepts(&Batch::collect(&p)));
    store.unchanged().unwrap();
    let raw = stored(&path);
    assert!(raw.contains("unsent") && !raw.contains("README.md"));
}

#[test]
fn layout_retains_the_active_tab_in_a_bounded_set_and_expires_while_idle() {
    let (root, data) = (fixture(), fixture());
    let mut p = Project::open(&root).unwrap();
    for i in 0..20 {
        let name = format!("note-{i}.txt");
        fs::write(root.join(&name), "text").unwrap();
        p.select(&name).unwrap();
    }
    p.select("note-0.txt").unwrap();
    p.panes = Some(Panes::default());
    let mut store = Store::open(&data, &p.root, 12).unwrap();
    store.save(&p, 12).unwrap();
    let doc: Value = serde_json::from_str(&stored(&store.path)).unwrap();
    let tabs = doc["layout"]["state"]["tabs"].as_array().unwrap();
    assert_eq!(tabs.len(), 16);
    assert_eq!(tabs.first().unwrap()[0], "note-0.txt");
    assert_eq!(tabs.last().unwrap()[0], "note-19.txt");
    store.save(&p, 12 + TTL).unwrap();
    store.save(&p, 13 + TTL).unwrap();
    assert!(!store.path.exists());
    p.positions.insert("note-0.txt".into(), 2);
    store.save(&p, 14 + TTL).unwrap();
    assert!(store.path.exists());
}

fn history_row(name: &str) -> crate::saved::Saved {
    crate::saved::Saved {
        id: name.into(),
        title: "private prompt".into(),
        turns: 1,
        state: "ready",
    }
}

#[test]
fn organization_never_keeps_generated_names_drafts_or_session_ids() {
    let (root, base, other) = (fixture(), fixture(), fixture());
    let mut p = Project::open(&root).unwrap();
    let i = p.restore(history_row("identity"), vec![]);
    p.choose_chat(i);
    p.chat_mut().pinned = true;
    p.chat_mut().note = "draft contents".into();
    p.remember_chat(i, 10).unwrap();
    assert!(!base.join("desktop").exists());
    p.enable_organization(&base, 10).unwrap();
    let path = CHAT_FILE.path(&base, &p.root);
    let raw = stored(&path);
    for hidden in ["identity", "private prompt", "draft contents"] {
        assert!(!raw.contains(hidden));
    }
    assert!(raw.contains(&fingerprint(b"identity")));
    assert!(!Store::available(&base, &p.root));
    assert!(p.drafts.is_none());
    let mut second = Project::open(&root).unwrap();
    assert!(second.enable_organization(&base, 10).is_err());
    assert!(second.remove(&base).is_err());
    assert!(path.exists());
    p.chat_mut().custom_title = "Custom 山".into();
    p.remember_chat(i, 11).unwrap();
    p.new_chat();
    p.chat_mut().custom_title = "unsaved chat".into();
    p.remember_chat(p.selected, 12).unwrap();
    assert!(!stored(&path).contains("unsaved chat"));
    drop(p);
    let mut different = Project::open(&other).unwrap();
    different.open_organization(&base, 12).unwrap();
    assert!(different.organization.is_none());
    second.open_organization(&base, 12).unwrap();
    assert!(second.catalog.is_none() && second.organized.is_empty());
    let i = second.restore(history_row("identity"), vec![]);
    second.choose_chat(i);
    assert_eq!(second.chat().label(), "Custom 山");
    assert!(second.chat().pinned && second.chat().custom_title == "Custom 山");
    second.enable_recovery(&base, false, None).unwrap();
    second.forget(&base).unwrap();
    assert!(path.exists());
    second.remove(&base).unwrap();
    assert!(!path.exists());
}

#[test]
fn organization_prunes_each_chat_and_refuses_unrecognized_or_modified_files() {
    let (root, base) = (fixture(), fixture());
    let mut p = Project::open(&root).unwrap();
    p.enable_organization(&base, 10).unwrap();
    let path = CHAT_FILE.path(&base, &p.root);
    for (id, t) in [("old", 11), ("new", 12)] {
        let i = p.restore(history_row(id), vec![]);
        p.choose_chat(i);
        p.chat_mut().pinned = true;
        p.chat_mut().custom_title = "Bearer example".into();
        assert!(p.remember_chat(i, t).unwrap());
    }
    assert!(!stored(&path).contains("Bearer"));
    drop(p);
    let mut p = Project::open(&root).unwrap();
    p.open_organization(&base, 11 + TTL).unwrap();
    assert_eq!(p.organized_keys(), [fingerprint(b"new")]);
    assert!(!stored(&path).contains(&fingerprint(b"old")));
    drop(p);
    let mut p = Project::open(&root).unwrap();
    p.open_organization(&base, 12 + TTL).unwrap();
    assert!(p.organization.is_none() && !path.exists());
    p.enable_organization(&base, 70).unwrap();
    fs::write(&path, b"not a settings file").unwrap();
    let i = p.restore(history_row("old"), vec![]);
    p.work.chats[i].archived = true;
    assert!(p.remember_chat(i, 71).is_err());
    drop(p);
    let mut p = Project::open(&root).unwrap();
    assert!(p.open_organization(&base, 80).is_err());
    assert!(p.enable_organization(&base, 80).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"not a settings file");
    p.forget_organization(&base).unwrap();
    assert!(!path.exists());
}

#[test]
fn remembered_chats_stay_visible_across_pages_without_duplicates_or_archives() {
    let (root, base) = (fixture(), fixture());
    let mut p = Project::open(&root).unwrap();
    p.enable_organization(&base, 10).unwrap();
    for id in ["first", "old", "archived"] {
        let i = p.restore(history_row(id), vec![]);
        let c = &mut p.work.chats[i];
        c.pinned = true;
        c.archived = id == "archived";
        c.custom_title = format!("Lagoon {id}");
        p.remember_chat(i, 11).unwrap();
    }
    drop(p);
    let mut p = Project::open(&root).unwrap();
    p.open_organization(&base, 12).unwrap();
    assert!(p.saved_rows("").is_empty());
    p.organized = ["first", "old", "archived"].map(history_row).to_vec();
    let rows = p.saved_rows("");
    assert_eq!(
        rows.iter().map(|s| p.saved_label(s)).collect::<Vec<_>>(),
        ["Lagoon first", "Lagoon old"]
    );
    assert_eq!(p.saved_rows("lagoon old").len(), 1);
    let i = p.restore(history_row("first"), vec![]);
    p.choose_chat(i);
    assert_eq!(p.saved_rows("").len(), 1);
    p.forget_organization(&base).unwrap();
    assert!(p.saved_rows("").is_empty());
    assert!(p.chat().pinned);
}

#[test]
fn organization_preflight_keeps_draft_copies_if_settings_changed() {
    let (root, base) = (fixture(), fixture());
    let mut p = Project::open(&root).unwrap();
    p.enable_organization(&base, 10).unwrap();
    p.enable_recovery(&base, false, None).unwrap();
    p.chat_mut().note = "unsent example".into();
    p.flush_recovery(false).unwrap();
    let draft = DRAFT_FILE.path(&base, &p.root);
    let before = fs::read(&draft).unwrap();
    fs::write(
        CHAT_FILE.path(&base, &p.root),
        b"changed outside the window",
    )
    .unwrap();
    assert!(p.remove(&base).is_err());
    assert_eq!(fs::read(draft).unwrap(), before);
    assert!(p.drafts.is_some() && p.organization.is_some());
}

#[test]
fn organization_capacity_is_atomic_and_sessionless_choices_wait_for_an_id() {
    let (root, base) = (fixture(), fixture());
    let mut p = Project::open(&root).unwrap();
    p.chat_mut().pinned = true;
    p.remember_chat(0, 9).unwrap();
    assert!(p.chat().remember_pending);
    p.enable_organization(&base, 10).unwrap();
    assert!(p.organized_keys().is_empty());
    p.chat_mut().agent.session = Some("assigned".into());
    p.remember_chat(0, 11).unwrap();
    assert!(!p.chat().remember_pending);
    assert_eq!(p.organized_keys(), [fingerprint(b"assigned")]);
    for n in 1..MAX_COUNT {
        let i = p.restore(history_row(&n.to_string()), vec![]);
        p.work.chats[i].pinned = true;
    }
    p.forget_organization(&base).unwrap();
    p.enable_organization(&base, 12).unwrap();
    let path = CHAT_FILE.path(&base, &p.root);
    let before = fs::read(&path).unwrap();
    let i = p.restore(history_row("extra"), vec![]);
    p.work.chats[i].archived = true;
    assert!(p.remember_chat(i, 13).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(p.organized_keys().len(), MAX_COUNT);
    p.chat_mut().pinned = false;
    p.remember_chat(0, 14).unwrap();
    p.remember_chat(i, 15).unwrap();
    assert_eq!(p.organized_keys().len(), MAX_COUNT);
}
