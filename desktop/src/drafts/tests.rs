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
    projects[1].enable_recovery(&base, false).unwrap();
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
    p.enable_recovery(&base, false).unwrap();
    p.chat_mut().note = "old".into();
    p.flush_recovery(true).unwrap();
    drop(p);
    assert!(other.enable_recovery(&base, false).is_err());
    assert!(other.drafts.is_none());
    assert_eq!(other.enable_recovery(&base, true).unwrap(), 1);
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
