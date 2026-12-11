//! Reading the saved sessions under the axio home for the side bar. It is
//! slow work on disk, so the view runs it on the background executor, one
//! sessions folder at a time.
//!
//! Titles, times and counts come from `session::recent`, as `/resume` and
//! ACP's `session/list` take them. The core has no public way to list the
//! sessions folders or to read where a session ran, so both are read here:
//! the folders under `<home>/sessions`, as `session::find` walks them, and
//! the `cwd` of a session's first line.

use super::model::Thread;
use axio_core::session;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

/// The sessions folders, one per folder sessions ran in.
pub fn folders(home: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(home.join("sessions"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect()
}

/// The sessions in `dir` that have anything said in them, newest first.
pub fn folder(dir: &Path) -> Vec<Thread> {
    session::recent(dir, usize::MAX)
        .into_iter()
        .map(|s| {
            let cwd = ran_in(&s.path);
            // A row shows one line; a pasted wall of text need not be kept.
            let first = s.first_prompt.lines().next().unwrap_or("").trim();
            let title = first.chars().take(240).collect();
            Thread::new(s.path, cwd, title, s.modified, s.messages)
        })
        .collect()
}

/// The folder a session ran in, from its first line.
fn ran_in(path: &Path) -> Option<PathBuf> {
    // A first line is a few hundred bytes; a file without one starts with a
    // message, which may be long, so only so much is read.
    let file = std::fs::File::open(path).ok()?;
    let mut line = String::new();
    BufReader::new(file.take(64 * 1024))
        .read_line(&mut line)
        .ok()?;
    let header: serde_json::Value = serde_json::from_str(&line).ok()?;
    if header["type"] != "session" {
        return None;
    }
    header["cwd"].as_str().map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::fixtures::Home;
    use axio_core::session;
    use std::time::{Duration, Instant};

    const MIN: Duration = Duration::from_secs(60);

    #[test]
    fn a_folder_reads_as_threads_newest_first() {
        let home = Home::new("scan-folder");
        let old = home.session("/w/app", "1", &["Fix the parser\nwith care"], 9 * MIN);
        let new = home.session("/w/app", "2", &["Add a test", "And another"], MIN);
        home.session("/w/app", "3", &[], Duration::ZERO); // nothing said yet
        let dir = session::dir_for(&home.0, Path::new("/w/app"));
        let threads = folder(&dir);
        let got: Vec<_> = threads
            .iter()
            .map(|t| (t.path.clone(), t.title.as_str(), t.messages))
            .collect();
        assert_eq!(
            got,
            [(new, "Add a test", 4), (old, "Fix the parser", 2)],
            "the title is the first prompt's first line"
        );
        assert_eq!(threads[0].cwd, Some(PathBuf::from("/w/app")));
        assert!(folder(&home.0.join("sessions/none")).is_empty());
    }

    #[test]
    fn a_session_without_its_first_line_still_lists() {
        let home = Home::new("scan-headless");
        let dir = home.0.join("sessions/-old-");
        home.write(&dir, None, "1", &["From before"], MIN);
        let threads = folder(&dir);
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0].cwd, None);
        assert_eq!(threads[0].title, "From before");
    }

    #[test]
    fn the_folders_are_those_under_sessions() {
        let home = Home::new("scan-folders");
        assert!(folders(&home.0).is_empty(), "no sessions folder yet");
        home.session("/w/a", "1", &["a"], MIN);
        home.session("/w/b", "1", &["b"], MIN);
        std::fs::write(home.0.join("sessions/stray.jsonl"), "").unwrap();
        let mut got = folders(&home.0);
        got.sort();
        assert_eq!(
            got,
            [
                session::dir_for(&home.0, Path::new("/w/a")),
                session::dir_for(&home.0, Path::new("/w/b")),
            ]
        );
    }

    #[test]
    fn five_thousand_sessions_read_in_bounded_time() {
        let home = Home::new("scan-5000");
        for p in 0..50 {
            for t in 0..100 {
                home.session(
                    &format!("/w/project-{p}"),
                    &format!("{t}"),
                    &[&format!("Task {t} of project {p}")],
                    Duration::from_secs(p * 100 + t),
                );
            }
        }
        let start = Instant::now();
        let found: usize = folders(&home.0).iter().map(|d| folder(d).len()).sum();
        let took = start.elapsed();
        assert_eq!(found, 5_000);
        // About 0.3 s here, on one thread in a debug build; the app reads the
        // folders in parallel. The bound leaves room for slow runners.
        assert!(took < Duration::from_secs(5), "{took:?}");
        eprintln!("5,000 sessions read in {took:?}");
    }
}
