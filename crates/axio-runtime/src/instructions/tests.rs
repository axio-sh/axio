use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{Limits, Places, Skip, Source, load};

/// A private folder removed on drop. Its path is canonical, as a
/// workspace's is.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "axio-instructions-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        Scratch(fs::canonicalize(path).unwrap())
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn put(&self, name: &str, text: &str) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn folder(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(&path).unwrap();
        path
    }

    /// Personal instructions in `config`, with the scratch folder as home.
    fn places(&self) -> Places {
        Places {
            config: Some(self.path("config")),
            home: Some(self.0.clone()),
            data: None,
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn names(loaded: &super::Instructions) -> Vec<(&str, Source)> {
    loaded
        .files
        .iter()
        .map(|file| (file.name.as_str(), file.source))
        .collect()
}

#[test]
fn files_load_from_the_repository_root_to_the_working_directory() {
    let scratch = Scratch::new();
    scratch.put("AGENTS.md", "Above the repository.");
    scratch.put("config/AGENTS.md", "Personal.");
    scratch.folder("repo/.git");
    scratch.put("repo/AGENTS.md", "Root.");
    scratch.put("repo/a/AGENTS.md", "Nested.");
    scratch.put("repo/a/b/c/AGENTS.md", "Below the working directory.");
    let work = scratch.folder("repo/a/b");
    let loaded = load(&work, &scratch.places(), Limits::default());
    assert_eq!(
        names(&loaded),
        [
            ("~/config/AGENTS.md", Source::Personal),
            ("../../AGENTS.md", Source::Project),
            ("../AGENTS.md", Source::Project),
        ]
    );
    let texts: Vec<&str> = loaded.files.iter().map(|file| file.text.as_str()).collect();
    assert_eq!(texts, ["Personal.", "Root.", "Nested."]);
    assert_eq!(loaded.files[1].path, scratch.path("repo/AGENTS.md"));
    assert!(loaded.skipped.is_empty());

    // A worktree's `.git` file marks a root as a folder does.
    scratch.put("repo/a/.git", "gitdir: elsewhere");
    let loaded = load(&work, &Places::default(), Limits::default());
    assert_eq!(names(&loaded), [("../AGENTS.md", Source::Project)]);
}

#[test]
fn outside_a_repository_the_walk_stops_at_home() {
    let scratch = Scratch::new();
    scratch.put("AGENTS.md", "Above home.");
    scratch.put("home/AGENTS.md", "Home.");
    scratch.put("home/x/AGENTS.md", "Project.");
    let work = scratch.folder("home/x/y");
    let places = Places {
        home: Some(scratch.path("home")),
        ..Places::default()
    };
    let loaded = load(&work, &places, Limits::default());
    assert_eq!(
        names(&loaded),
        [
            ("../../AGENTS.md", Source::Project),
            ("../AGENTS.md", Source::Project)
        ]
    );
    // Outside both, only the working directory's own file loads.
    scratch.put("elsewhere/AGENTS.md", "Here.");
    let loaded = load(&scratch.path("elsewhere"), &places, Limits::default());
    assert_eq!(names(&loaded), [("AGENTS.md", Source::Project)]);
    // Empty files and missing ones contribute nothing.
    scratch.put("elsewhere/AGENTS.md", " \n");
    let loaded = load(&scratch.path("elsewhere"), &places, Limits::default());
    assert!(loaded.files.is_empty() && loaded.skipped.is_empty());
}

#[test]
fn a_file_over_its_limit_is_cut_and_marked() {
    let scratch = Scratch::new();
    // A three-byte character straddles the limit.
    let text = format!("{}€{}", "a".repeat(99), "b".repeat(200));
    scratch.put("AGENTS.md", &text);
    let limits = Limits {
        file: 100,
        total: 1_000,
    };
    let loaded = load(&scratch.0, &Places::default(), limits);
    let file = &loaded.files[0];
    assert!(file.truncated);
    assert_eq!(file.size, text.len() as u64);
    assert_eq!(file.text, "a".repeat(99));
    assert!(loaded.skipped.is_empty());
}

#[test]
fn the_total_limit_drops_files_farthest_from_the_work_first() {
    let scratch = Scratch::new();
    scratch.put("config/AGENTS.md", &"p".repeat(40));
    scratch.folder("repo/.git");
    scratch.put("repo/AGENTS.md", &"r".repeat(60));
    scratch.put("repo/a/AGENTS.md", &"n".repeat(50));
    let limits = Limits {
        file: 1_000,
        total: 100,
    };
    let loaded = load(&scratch.folder("repo/a"), &scratch.places(), limits);
    assert_eq!(
        names(&loaded),
        [
            ("~/config/AGENTS.md", Source::Personal),
            ("AGENTS.md", Source::Project)
        ]
    );
    assert_eq!(loaded.skipped.len(), 1);
    assert_eq!(loaded.skipped[0].name, "../AGENTS.md");
    assert_eq!(loaded.skipped[0].reason, Skip::Total);
}

#[test]
fn unreadable_files_are_skipped_and_reported() {
    let scratch = Scratch::new();
    scratch.folder("repo/.git");
    fs::write(scratch.path("repo/AGENTS.md"), b"bad \xff byte").unwrap();
    scratch.folder("repo/a/AGENTS.md");
    let loaded = load(
        &scratch.path("repo/a"),
        &Places::default(),
        Limits::default(),
    );
    assert!(loaded.files.is_empty());
    let skipped: Vec<(&str, Skip)> = loaded
        .skipped
        .iter()
        .map(|skipped| (skipped.name.as_str(), skipped.reason))
        .collect();
    assert_eq!(
        skipped,
        [
            ("../AGENTS.md", Skip::Text),
            ("AGENTS.md", Skip::Unreadable)
        ]
    );
}

#[cfg(unix)]
#[test]
fn a_link_may_lead_only_inside_its_own_folder() {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::new();
    scratch.folder("repo/.git");
    scratch.put("repo/docs/agents.md", "Linked within the root.");
    symlink("docs/agents.md", scratch.path("repo/AGENTS.md")).unwrap();
    scratch.put("outside.md", "Outside the folder.");
    scratch.folder("repo/a");
    symlink("../../outside.md", scratch.path("repo/a/AGENTS.md")).unwrap();
    let loaded = load(
        &scratch.path("repo/a"),
        &Places::default(),
        Limits::default(),
    );
    assert_eq!(names(&loaded), [("../AGENTS.md", Source::Project)]);
    assert_eq!(loaded.files[0].text, "Linked within the root.");
    assert_eq!(loaded.skipped.len(), 1);
    assert_eq!(loaded.skipped[0].name, "AGENTS.md");
    assert_eq!(loaded.skipped[0].reason, Skip::Link);
    // A sibling folder is outside the file's own folder too.
    scratch.put("repo/b/AGENTS.md", "Sibling.");
    fs::remove_file(scratch.path("repo/a/AGENTS.md")).unwrap();
    symlink("../b/AGENTS.md", scratch.path("repo/a/AGENTS.md")).unwrap();
    let loaded = load(
        &scratch.path("repo/a"),
        &Places::default(),
        Limits::default(),
    );
    assert_eq!(loaded.skipped[0].reason, Skip::Link);
}

#[cfg(unix)]
#[test]
fn a_personal_file_may_link_within_home() {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::new();
    let outer = Scratch::new();
    scratch.put("dotfiles/agents.md", "Mine.");
    scratch.folder("config");
    symlink(
        scratch.path("dotfiles/agents.md"),
        scratch.path("config/AGENTS.md"),
    )
    .unwrap();
    let work = scratch.folder("work");
    let loaded = load(&work, &scratch.places(), Limits::default());
    assert_eq!(names(&loaded), [("~/config/AGENTS.md", Source::Personal)]);

    outer.put("agents.md", "Not under home.");
    fs::remove_file(scratch.path("config/AGENTS.md")).unwrap();
    symlink(outer.path("agents.md"), scratch.path("config/AGENTS.md")).unwrap();
    let loaded = load(&work, &scratch.places(), Limits::default());
    assert!(loaded.files.is_empty());
    assert_eq!(loaded.skipped[0].reason, Skip::Link);
    assert_eq!(loaded.skipped[0].source, Source::Personal);
}

#[test]
fn nothing_is_read_from_a_missing_personal_folder() {
    let scratch = Scratch::new();
    let places = Places {
        config: Some(scratch.path("missing")),
        home: Some(PathBuf::from(Path::new("/nonexistent-home"))),
        data: None,
    };
    let loaded = load(&scratch.0, &places, Limits::default());
    assert!(loaded.files.is_empty() && loaded.skipped.is_empty());
    assert!(!scratch.path("missing").exists());
}
