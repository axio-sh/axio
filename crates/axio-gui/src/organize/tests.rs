use super::disk::MAX_BYTES;
use super::*;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Barrier, mpsc};
use std::time::{Duration, UNIX_EPOCH};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let dir = std::env::temp_dir().join(format!(
                "axio-organize-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn store(&self) -> PathBuf {
        self.0.join("organization.json")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn thread(id: &Path, activity: u64) -> Thread<'_> {
    Thread {
        id,
        title: "Review launch",
        project: "Beacon",
        branch: "release",
        last_activity: UNIX_EPOCH + Duration::from_secs(activity),
    }
}

fn rows<'a>(groups: &'a [Group<'a>]) -> Vec<&'a Path> {
    groups
        .iter()
        .flat_map(|group| group.rows.iter().map(|row| row.thread.id))
        .collect()
}

#[test]
fn snooze_retains_new_attention_across_reopen_until_the_fake_clock_wakes_it() {
    let fixture = Fixture::new();
    let id = Path::new("one.jsonl");
    let mut now = 100;
    let mut store = Store::default();

    store.set_attention(id, Attention::UnreadResult).unwrap();
    store.snooze_until(id, now + 20).unwrap();
    assert_eq!(store.attention(id, now), Attention::Quiet);

    now += 5;
    store.set_attention(id, Attention::NeedsYou).unwrap();
    store.save(&fixture.store()).unwrap();
    let (mut store, warning) = Store::load(&fixture.store()).unwrap();
    assert!(warning.is_none());
    assert_eq!(store.attention(id, now), Attention::Quiet);
    now += 14;
    assert_eq!(store.attention(id, now), Attention::Quiet);
    now += 1;
    assert_eq!(store.attention(id, now), Attention::NeedsYou);
    let groups = store.groups([thread(id, 8)], Filter::default(), now);
    assert_eq!(groups[0].rows[0].snoozed_until, None);

    store.settle(id).unwrap();
    assert_eq!(store.attention(id, now), Attention::Quiet);
    assert!(store.groups([thread(id, 8)], Filter::default(), now)[0].rows[0].settled);
    store.set_attention(id, Attention::Failed).unwrap();
    assert_eq!(store.attention(id, now), Attention::Failed);
    assert!(!store.groups([thread(id, 8)], Filter::default(), now)[0].rows[0].settled);
}

#[test]
fn settling_a_snoozed_thread_discards_pending_attention_and_the_deadline() {
    let id = Path::new("one.jsonl");
    let mut store = Store::default();
    store.snooze_until(id, 30).unwrap();
    store.set_attention(id, Attention::Failed).unwrap();
    store.settle(id).unwrap();
    let groups = store.groups([thread(id, 8)], Filter::default(), 20);
    let row = &groups[0].rows[0];
    assert_eq!(row.attention, Attention::Quiet);
    assert_eq!(row.snoozed_until, None);
    assert!(row.settled);
    assert_eq!(store.attention(id, 30), Attention::Quiet);
}

#[test]
fn category_moves_enforce_two_levels_and_deletion_only_unassigns_threads() {
    let one = Path::new("one.jsonl");
    let two = Path::new("two.jsonl");
    let three = Path::new("three.jsonl");
    let mut store = Store::default();
    let roots = store.create_category("Plans", None, 2).unwrap();
    let child = store.create_category("Next", Some(roots), 0).unwrap();
    let other = store.create_category("Notes", None, 1).unwrap();
    assert_eq!(
        store.create_category("Too deep", Some(child), 0),
        Err(ChangeError::CategoryDepth)
    );
    assert_eq!(
        store.move_category(roots, Some(other), 0),
        Err(ChangeError::CategoryDepth)
    );
    assert_eq!(
        store.move_category(roots, Some(roots), 0),
        Err(ChangeError::CategoryDepth)
    );
    store.move_category(child, Some(other), 0).unwrap();
    store.categorize(one, Some(roots)).unwrap();
    store.categorize(one, Some(child)).unwrap();
    store.categorize(two, Some(other)).unwrap();
    store.categorize(three, Some(roots)).unwrap();
    store.set_archived(two, true).unwrap();

    let fixture = Fixture::new();
    store.save(&fixture.store()).unwrap();
    let (mut store, warning) = Store::load(&fixture.store()).unwrap();
    assert!(warning.is_none());

    let catalog = [thread(one, 2), thread(two, 1), thread(three, 0)];
    let groups = store.groups(catalog, Filter::default(), 0);
    assert!(
        matches!(groups[1].kind, GroupKind::Category(category) if category.id == child && category.parent == Some(other))
    );
    assert_eq!(rows(&groups), [one, three]);

    store.delete_category(other).unwrap();
    let groups = store.groups(
        catalog,
        Filter {
            archive: Archive::All,
            ..Filter::default()
        },
        0,
    );
    assert!(matches!(groups[0].kind, GroupKind::Category(category) if category.id == roots));
    assert!(matches!(groups[1].kind, GroupKind::Uncategorized));
    assert_eq!(rows(&groups), [three, one, two]);
    assert!(groups[1].rows[1].archived);
    assert_eq!(
        store.categorize(one, Some(child)),
        Err(ChangeError::UnknownCategory)
    );
    assert!(store.create_category("New", None, 0).unwrap() > other);
}

#[test]
fn archived_pins_reappear_with_the_same_id_on_reopen() {
    let fixture = Fixture::new();
    let path = fixture.store();
    let id = Path::new("project/one.jsonl");
    let other = Path::new("elsewhere/one.jsonl");
    let catalog = [thread(id, 0), thread(other, 1)];
    let mut store = Store::default();
    store.set_pinned(id, true).unwrap();
    store.set_archived(id, true).unwrap();
    store.save(&path).unwrap();

    let (mut store, warning) = Store::load(&path).unwrap();
    assert!(warning.is_none());
    assert_eq!(rows(&store.groups(catalog, Filter::default(), 0)), [other]);
    let groups = store.groups(
        catalog,
        Filter {
            archive: Archive::Archived,
            ..Filter::default()
        },
        0,
    );
    assert!(matches!(groups[0].kind, GroupKind::Pinned));
    assert_eq!(rows(&groups), [id]);
    assert!(groups[0].rows[0].archived);

    store.set_archived(id, false).unwrap();
    store.save(&path).unwrap();
    let (store, _) = Store::load(&path).unwrap();
    let groups = store.groups(catalog, Filter::default(), 0);
    assert!(matches!(groups[0].kind, GroupKind::Pinned));
    assert_eq!(rows(&groups), [id, other]);
}

#[test]
fn ordering_is_stable_and_search_checks_title_project_and_branch() {
    let a = Path::new("a.jsonl");
    let b = Path::new("b.jsonl");
    let c = Path::new("c.jsonl");
    let d = Path::new("d.jsonl");
    let e = Path::new("e.jsonl");
    let f = Path::new("f.jsonl");
    let g = Path::new("g.jsonl");
    let mut store = Store::default();
    let later = store.create_category("Later", None, 5).unwrap();
    let first = store.create_category("First", None, 0).unwrap();
    store.categorize(a, Some(first)).unwrap();
    store.categorize(b, Some(first)).unwrap();
    store.categorize(c, Some(first)).unwrap();
    store.categorize(d, Some(later)).unwrap();
    store.categorize(e, Some(later)).unwrap();
    store.categorize(f, Some(later)).unwrap();
    store.set_pinned(a, true).unwrap();
    store.set_pinned(f, true).unwrap();
    store.set_order(c, Some(2)).unwrap();
    store.set_order(a, Some(u32::MAX)).unwrap();
    let catalog = [
        thread(e, 6),
        thread(b, 10),
        thread(d, 6),
        thread(c, 0),
        thread(f, 20),
        Thread {
            branch: "beta",
            ..thread(a, 0)
        },
        thread(g, 30),
    ];
    let want = [a, f, c, b, d, e, g];
    for input in [catalog.to_vec(), catalog.into_iter().rev().collect()] {
        assert_eq!(rows(&store.groups(input, Filter::default(), 0)), want);
    }
    let fixture = Fixture::new();
    store.save(&fixture.store()).unwrap();
    let (store, warning) = Store::load(&fixture.store()).unwrap();
    assert!(warning.is_none());
    assert_eq!(rows(&store.groups(catalog, Filter::default(), 0)), want);
    let filtered = store.groups(
        catalog,
        Filter {
            search: "reVIEW bEACOn bETA",
            ..Filter::default()
        },
        0,
    );
    assert_eq!(filtered.len(), 1);
    assert_eq!(rows(&filtered), [a]);
}

#[test]
fn malformed_and_newer_files_are_moved_aside_byte_for_byte() {
    let fixture = Fixture::new();
    let path = fixture.store();
    let cases: &[(&[u8], InvalidFile)] = &[
        (b"{broken", InvalidFile::Malformed),
        (br#"{"version":99,"future":"fields"}"#, InvalidFile::UnsupportedVersion(99)),
        (br#"{"version":1,"next_category_id":2,"categories":[{"id":1,"name":"Cycle","parent":1,"order":0}],"threads":[]}"#, InvalidFile::Malformed),
    ];
    for &(bytes, reason) in cases {
        fs::write(&path, bytes).unwrap();
        let (empty, warning) = Store::load(&path).unwrap();
        assert_eq!(empty, Store::default());
        let warning = warning.unwrap();
        assert_eq!(warning.reason, reason);
        assert!(!path.exists());
        assert_eq!(fs::read(&warning.preserved_at).unwrap(), bytes);
        empty.save(&path).unwrap();
        assert_eq!(fs::read(&warning.preserved_at).unwrap(), bytes);
    }
}

#[test]
fn store_refuses_over_limit_files_and_entries() {
    let fixture = Fixture::new();
    let path = fixture.store();

    fs::File::create(&path)
        .unwrap()
        .set_len(MAX_BYTES as u64 + 1)
        .unwrap();
    let (empty, warning) = Store::load(&path).unwrap();
    assert_eq!(empty, Store::default());
    let recovery = warning.unwrap();
    assert_eq!(recovery.reason, InvalidFile::TooLarge);
    assert_eq!(
        fs::metadata(recovery.preserved_at).unwrap().len(),
        MAX_BYTES as u64 + 1
    );

    let mut store = Store::default();
    store.create_category("One", None, 0).unwrap();
    for index in 1..MAX_ENTRIES {
        store
            .set_pinned(Path::new(&index.to_string()), true)
            .unwrap();
    }
    assert_eq!(
        store.set_pinned(Path::new("overflow"), true),
        Err(ChangeError::TooManyEntries)
    );
    store.set_archived(Path::new("1"), true).unwrap();
    store.set_pinned(Path::new("1"), false).unwrap();
    store.save(&path).unwrap();
    assert_eq!(Store::load(&path).unwrap().0, store);

    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let threads = value["threads"].as_array_mut().unwrap();
    threads.push(threads[0].clone());
    fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    let (empty, warning) = Store::load(&path).unwrap();
    assert_eq!(empty, Store::default());
    assert_eq!(warning.unwrap().reason, InvalidFile::TooManyEntries);
}

#[test]
fn oversized_save_leaves_the_previous_snapshot_intact() {
    let fixture = Fixture::new();
    let path = fixture.store();
    let mut store = Store::default();
    store.save(&path).unwrap();
    let before = fs::read(&path).unwrap();
    store
        .create_category(&"a".repeat(MAX_BYTES), None, 0)
        .unwrap();
    assert!(store.save(&path).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 2);
}

#[test]
fn independent_writers_publish_whole_snapshots_and_the_last_save_wins() {
    let fixture = Fixture::new();
    let path = fixture.store();
    Store::default().save(&path).unwrap();
    let both_read = Barrier::new(2);
    let (saved, written) = mpsc::channel();
    let a = Path::new("a.jsonl");
    let b = Path::new("b.jsonl");

    std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            let (mut store, _) = Store::load(&path).unwrap();
            store.set_pinned(a, true).unwrap();
            both_read.wait();
            store.save(&path).unwrap();
            saved.send(()).unwrap();
        });
        let second = scope.spawn({
            let path = &path;
            let both_read = &both_read;
            move || {
                let (mut store, _) = Store::load(path).unwrap();
                store.set_pinned(b, true).unwrap();
                both_read.wait();
                written.recv().unwrap();
                assert_ne!(Store::load(path).unwrap().0, store);
                store.save(path).unwrap();
                store
            }
        });
        first.join().unwrap();
        let expected = second.join().unwrap();
        let (store, warning) = Store::load(&path).unwrap();
        assert!(warning.is_none());
        assert_eq!(store, expected);
        let groups = store.groups([thread(a, 1), thread(b, 0)], Filter::default(), 0);
        assert_eq!(rows(&groups), [b, a]);
    });
}

#[cfg(unix)]
#[test]
fn file_is_private_and_non_unicode_paths_round_trip_without_colliding() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let path = fixture.store();
    let a = Path::new(std::ffi::OsStr::from_bytes(b"same-\xff.jsonl"));
    let b = Path::new(std::ffi::OsStr::from_bytes(b"same-\xfe.jsonl"));
    let mut store = Store::default();
    store.set_pinned(a, true).unwrap();
    store.set_archived(b, true).unwrap();
    store.save(&path).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(Store::load(&path).unwrap().0, store);
}
