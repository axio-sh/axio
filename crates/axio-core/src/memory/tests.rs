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
