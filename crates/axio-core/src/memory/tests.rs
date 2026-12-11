use super::*;
use std::fs;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("axio-memory-core-{}", random_id().unwrap()));
        fs::create_dir(&root).unwrap();
        Self(root.canonicalize().unwrap())
    }

    fn store(&self) -> Store<'_> {
        Store::new(&self.0)
    }

    fn memory(&self) -> PathBuf {
        self.0.join("memory")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn only_one_writer_can_commit_the_same_revision() {
    let f = Fixture::new();
    let store = f.store();
    let scope = Scope::global();
    let revision = store.read(&scope).unwrap().revision;
    let barrier = std::sync::Barrier::new(2);
    let winners = std::thread::scope(|threads| {
        let handles = ["One preference", "Another preference"].map(|text| {
            let (barrier, store, scope) = (&barrier, &store, &scope);
            threads.spawn(move || {
                barrier.wait();
                store.add(scope, revision, text)
            })
        });
        handles.map(|handle| handle.join().unwrap())
    });
    assert_eq!(winners.iter().filter(|r| r.is_ok()).count(), 1);
    let error = winners.into_iter().find_map(Result::err).unwrap();
    assert!(error.contains("revision"), "{error}");
    let snapshot = store.read(&scope).unwrap();
    assert_eq!(snapshot.revision, 1);
    assert_eq!(snapshot.entries.len(), 1);
    let id = &snapshot.entries[0].id;
    assert!(store.edit(&scope, revision, id, "stale edit").is_err());
    assert!(store.remove(&scope, revision, id).is_err());
    assert!(store.delete_all(&scope, revision).is_err());
    assert_eq!(store.read(&scope).unwrap(), snapshot);
}

#[test]
fn enforces_all_three_limits_without_truncation() {
    let f = Fixture::new();
    let store = f.store();
    let scope = Scope::global();
    for i in 0..100 {
        store.add(&scope, i, "Small entry").unwrap();
    }
    assert!(
        store
            .add(&scope, 100, "Overflow")
            .unwrap_err()
            .contains("100 entries")
    );
    let snapshot = store.read(&scope).unwrap();
    assert_eq!(snapshot.revision, 100);
    assert_eq!(snapshot.entries.len(), 100);

    let scope = Scope::project(&f.0).unwrap();
    let text = "好".repeat(1000);
    for i in 0..8 {
        store.add(&scope, i, &text).unwrap();
    }
    assert!(
        store
            .add(&scope, 8, "x")
            .unwrap_err()
            .contains("8000 characters")
    );
    let snapshot = store.read(&scope).unwrap();
    let id = &snapshot.entries[0].id;
    assert!(
        store
            .edit(&scope, 8, id, &(text + "a"))
            .unwrap_err()
            .contains("1000 characters")
    );
    assert_eq!(store.read(&scope).unwrap(), snapshot);
}

#[test]
fn tombstones_block_identical_proposal_text_only_in_the_deleted_scope() {
    let f = Fixture::new();
    let store = f.store();
    let scope = Scope::global();
    let project = Scope::project(&f.0).unwrap();
    let entry = store.add(&scope, 0, "Prefer fewer alerts").unwrap();
    assert!(!store.was_deleted(&scope, &entry.text).unwrap());
    store.remove(&scope, 1, &entry.id).unwrap();
    assert!(store.was_deleted(&scope, &entry.text).unwrap());
    assert!(!store.was_deleted(&project, &entry.text).unwrap());
    let newer = store.add(&scope, 2, "Prefer quiet hours").unwrap();
    store.delete_all(&scope, 3).unwrap();
    assert!(store.was_deleted(&scope, &entry.text).unwrap());
    assert!(store.was_deleted(&scope, &newer.text).unwrap());
    let path = f.0.join("memory/tombstones.json");
    let bytes = fs::read(&path).unwrap();
    fs::write(&path, b"{}").unwrap();
    let kept = store.add(&scope, 4, "Keep this entry").unwrap();
    assert!(store.remove(&scope, 5, &kept.id).is_err());
    assert!(store.was_deleted(&scope, &entry.text).is_err());
    assert_eq!(store.read(&scope).unwrap().entries, [kept]);
    assert_eq!(fs::read(&path).unwrap(), b"{}");
    assert!(!String::from_utf8(bytes).unwrap().contains("Prefer"));
}

#[test]
fn resolved_homes_and_canonical_project_scopes_stay_separate() {
    let f = Fixture::new();
    let user_home = f.0.join("user");
    let custom_home = f.0.join("custom");
    let project = f.0.join("project");
    fs::create_dir(&project).unwrap();
    let default_home = crate::context::agent_dir(None, Some(&user_home));
    let override_home = crate::context::agent_dir(Some(custom_home.as_os_str()), Some(&user_home));
    let default = Store::new(&default_home);
    let custom = Store::new(&override_home);
    let global = Scope::global();
    assert!(default.read(&global).unwrap().entries.is_empty());
    assert!(!default_home.exists());
    assert!(!custom_home.exists());

    let first = default.add(&global, 0, "Default preference").unwrap();
    let another = custom.add(&global, 0, "Override preference").unwrap();
    let project_fact = custom
        .add(
            &Scope::project(&project.join("..").join("project")).unwrap(),
            0,
            "Project fact",
        )
        .unwrap();
    assert_eq!(default.read(&global).unwrap().entries, [first]);
    assert_eq!(custom.read(&global).unwrap().entries, [another]);
    let scoped = custom.read(&Scope::project(&project).unwrap()).unwrap();
    assert_eq!(scoped.project_root.as_ref(), Some(&project));
    assert_eq!(scoped.entries, [project_fact]);

    let hash: String = crypto::sha256(project.to_str().unwrap().as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert!(default_home.join("memory/global.json").is_file());
    assert!(custom_home.join("memory/global.json").is_file());
    assert!(
        custom_home
            .join("memory/projects")
            .join(format!("{hash}.json"))
            .is_file()
    );
}

#[test]
fn edit_preserves_identity_and_deletion_respects_scope() {
    let f = Fixture::new();
    let store = f.store();
    let global = Scope::global();
    let project = Scope::project(&f.0).unwrap();
    let initial = store.add(&global, 0, "Original preference").unwrap();
    let project_fact = store.add(&project, 0, "Project fact").unwrap();
    store
        .edit(&global, 1, &initial.id, "Revised preference")
        .unwrap();
    let edited = store.read(&global).unwrap();
    assert_eq!(edited.version, 1);
    assert_eq!(edited.revision, 2);
    assert_eq!(edited.entries[0].id, initial.id);
    assert_eq!(edited.entries[0].created_ms, initial.created_ms);
    assert!(edited.entries[0].updated_ms >= initial.updated_ms);
    assert_eq!(edited.entries[0].provenance, Provenance::Person);
    assert_eq!(edited.entries[0].text, "Revised preference");

    assert!(
        store
            .remove(&project, 1, &initial.id)
            .unwrap_err()
            .contains("not found")
    );
    assert_eq!(store.delete_all(&global, 2).unwrap(), 1);
    assert!(store.read(&global).unwrap().entries.is_empty());
    assert_eq!(store.read(&project).unwrap().entries, [project_fact]);
    let tombstones = fs::read_to_string(f.memory().join("tombstones.json")).unwrap();
    assert!(tombstones.contains(&initial.id));
    assert!(!tombstones.contains("Revised preference"));
}

#[test]
fn malformed_wrong_shape_and_oversize_files_are_preserved() {
    let f = Fixture::new();
    let store = f.store();
    let scope = Scope::global();
    store.add(&scope, 0, "Initial entry").unwrap();
    let file = f.memory().join("global.json");
    let oversized = vec![b'x'; 256 * 1024];
    for (fixture, message) in [
        (b"{\n".as_slice(), "invalid memory"),
        (
            br#"{"version":1,"revision":1,"entries":{}}"#,
            "invalid memory",
        ),
        (
            br#"{"version":2,"revision":1,"entries":[]}"#,
            "invalid memory",
        ),
        (
            br#"{"version":1,"revision":1,"entries":[],"unknown":true}"#,
            "invalid memory",
        ),
        (
            br#"{"version":1,"revision":1,"entries":[],"project_root":"/other"}"#,
            "invalid memory",
        ),
        (
            br#"{"version":1,"revision":1,"revision":2,"entries":[]}"#,
            "invalid memory",
        ),
        (&oversized, "too large"),
    ] {
        fs::write(&file, fixture).unwrap();
        assert!(
            store
                .add(&scope, 1, "Do not overwrite")
                .unwrap_err()
                .contains(message)
        );
        assert!(store.read(&scope).unwrap_err().contains(message));
        assert_eq!(fs::read(&file).unwrap(), fixture);
    }
}

#[test]
fn refused_writes_do_not_disclose_secret_text_or_change_disk() {
    let f = Fixture::new();
    let store = f.store();
    let scope = Scope::global();
    let id = store.add(&scope, 0, "Use normal values").unwrap().id;
    let file = f.memory().join("global.json");
    let before = fs::read(&file).unwrap();
    for (fixture, rule) in [
        (
            "-----BEGIN OPENSSH PRIVATE KEY-----\nsynthetic-material",
            "private key",
        ),
        ("sk-ant-api03-FIXTURE00000000000000000", "API key"),
        ("sk-proj-FIXTURE00000000000000000000", "API key"),
        ("sk-or-v1-FIXTURE0000000000000000000", "API key"),
        ("sk-FIXTURE222222222222222222222", "API key"),
        (
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "API key",
        ),
        (
            "eyJhbGciOiJub25lIn0.eyJzdWIiOiJmaXh0dXJlIn0.c2lnbmF0dXJl",
            "JWT",
        ),
        ("p4OeX8PrWn6U_z2Km7Jbc5H0QsA9FtYl", "high-entropy"),
        ("Password = fake-passphrase", "credential assignment"),
        ("\"api_key\": \"fake-value\"", "credential assignment"),
        ("OLLAMA_CLOUD_API_KEY=foo", "credential assignment"),
        ("Authorization: Bearer fake-auth", "credential assignment"),
        (
            "https://synthetic-user:synthetic-pass@example.invalid/route",
            "URL credentials",
        ),
    ] {
        for error in [
            store.add(&scope, 1, fixture).unwrap_err(),
            store.edit(&scope, 1, &id, fixture).unwrap_err(),
        ] {
            assert!(error.contains(rule), "missing rule {rule}: {error}");
            assert!(!error.contains(fixture), "refusal echoed a fixture");
            assert_eq!(fs::read(&file).unwrap(), before);
        }
    }
}

#[cfg(unix)]
#[test]
fn unix_permissions_and_atomic_file_replacement() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let f = Fixture::new();
    let store = f.store();
    let scope = Scope::global();
    let id = store.add(&scope, 0, "Original contents").unwrap().id;
    store
        .add(&Scope::project(&f.0).unwrap(), 0, "Project fact")
        .unwrap();
    let file = f.memory().join("global.json");
    let old = fs::File::open(&file).unwrap();
    store.edit(&scope, 1, &id, "Edited contents").unwrap();
    let new = fs::metadata(&file).unwrap();
    assert_ne!(old.metadata().unwrap().ino(), new.ino());
    let old: Snapshot = serde_json::from_reader(old).unwrap();
    assert_eq!(old.entries[0].text, "Original contents");
    let mode = |path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(f.memory()), 0o700);
    assert_eq!(mode(f.memory().join("projects")), 0o700);
    for path in [file.clone(), f.memory().join(".lock")] {
        assert_eq!(mode(path), 0o600);
    }
    for file in fs::read_dir(f.memory().join("projects")).unwrap() {
        assert_eq!(mode(file.unwrap().path()), 0o600);
    }
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(store.read(&scope).unwrap_err().contains("0600"));
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    store.remove(&scope, 2, &id).unwrap();
    assert_eq!(mode(f.memory().join("tombstones.json")), 0o600);
}

#[cfg(unix)]
#[test]
fn symlinks_to_files_directories_and_lock_are_refused() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let f = Fixture::new();
    let store = f.store();
    let scope = Scope::global();
    let target = f.0.join("untouched");
    fs::create_dir(&target).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).unwrap();
    symlink(&target, f.memory()).unwrap();
    assert!(store.add(&scope, 0, "Do not write").is_err());
    assert!(store.read(&scope).is_err());
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    fs::remove_file(f.memory()).unwrap();

    let id = store.add(&scope, 0, "Create the store").unwrap().id;
    let file = f.memory().join("global.json");
    let original = fs::read(&file).unwrap();
    let outside = target.join("outside.json");
    fs::rename(&file, &outside).unwrap();
    symlink(&outside, &file).unwrap();
    assert!(store.add(&scope, 1, "Do not write").is_err());
    assert!(store.read(&scope).is_err());
    assert_eq!(fs::read(&outside).unwrap(), original);
    fs::remove_file(&file).unwrap();
    symlink(target.join("missing"), &file).unwrap();
    assert!(store.add(&scope, 1, "Do not write").is_err());
    assert!(!target.join("missing").exists());
    fs::remove_file(&file).unwrap();
    fs::rename(&outside, &file).unwrap();

    symlink(&target, f.memory().join("projects")).unwrap();
    assert!(
        store
            .add(&Scope::project(&f.0).unwrap(), 0, "Do not write")
            .is_err()
    );
    symlink(&file, f.memory().join("tombstones.json")).unwrap();
    assert!(store.remove(&scope, 1, &id).is_err());
    assert_eq!(fs::read(&file).unwrap(), original);

    fs::remove_file(f.memory().join(".lock")).unwrap();
    fs::write(&outside, b"untouched").unwrap();
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o600)).unwrap();
    symlink(&outside, f.memory().join(".lock")).unwrap();
    assert!(store.add(&scope, 1, "Do not write").is_err());
    assert_eq!(fs::read(&outside).unwrap(), b"untouched");
    assert_eq!(fs::read(&file).unwrap(), original);
    assert_eq!(fs::read_dir(&target).unwrap().count(), 1);
}

#[test]
fn stale_edit_cannot_overwrite_a_scope_changed_by_another_process() {
    let f = Fixture::new();
    let store = f.store();
    let scope = Scope::global();
    let entry = store.add(&scope, 0, "Original preference").unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "memory::tests::child_writer_fixture",
        ])
        .env("AXIO_MEMORY_TEST_FIXTURE", &f.0)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        store
            .edit(&scope, 1, &entry.id, "Stale edit")
            .unwrap_err()
            .contains("revision changed")
    );
    let snapshot = store.read(&scope).unwrap();
    assert_eq!(snapshot.revision, 2);
    assert_eq!(snapshot.entries[0], entry);
    assert_eq!(snapshot.entries[1].text, "Concurrent preference");
}

#[test]
#[ignore = "run by the cross-process writer test in its temporary store"]
fn child_writer_fixture() {
    let home = std::env::var_os("AXIO_MEMORY_TEST_FIXTURE").expect("test fixture home");
    let store = Store::new(Path::new(&home));
    store
        .add(&Scope::global(), 1, "Concurrent preference")
        .unwrap();
}
