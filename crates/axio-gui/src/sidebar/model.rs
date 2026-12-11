//! The side bar's model, in plain Rust: saved sessions grouped into projects
//! by the folder they ran in, newest first, narrowed by a filter, with pinned
//! and collapsed projects and a cursor. The view draws [`Model::rows`] and
//! sends it the keys.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A saved session, as the side bar lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub path: PathBuf,
    /// The folder the session ran in, from its first line; `None` when the
    /// session does not say.
    pub cwd: Option<PathBuf>,
    /// The first line of the first prompt.
    pub title: String,
    pub modified: SystemTime,
    pub messages: usize,
    /// The title in lower case, for the filter.
    lower: String,
}

impl Thread {
    pub fn new(
        path: PathBuf,
        cwd: Option<PathBuf>,
        title: String,
        modified: SystemTime,
        messages: usize,
    ) -> Thread {
        let lower = title.to_lowercase();
        Thread {
            path,
            cwd,
            title,
            modified,
            messages,
            lower,
        }
    }

    /// The project it belongs to: where it ran, or else its own folder.
    fn key(&self) -> &Path {
        match &self.cwd {
            Some(cwd) => cwd,
            None => self.path.parent().unwrap_or(&self.path),
        }
    }
}

/// The threads that ran in one folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    /// The folder, or the sessions' own folder when they do not say.
    pub key: PathBuf,
    /// The folder's name, as the list shows it.
    pub name: String,
    /// Indexes into the model's threads, newest first.
    threads: Vec<usize>,
    /// The name and path in lower case, for the filter.
    lower: String,
}

impl Project {
    /// `key` is where the threads ran (`cwd`), or the sessions folder that
    /// holds them, named like `-Users-me-app-`.
    fn new(key: &Path, cwd: bool) -> Project {
        let base = key.file_name().map_or_else(
            || key.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let name = if cwd {
            base
        } else {
            base.trim_matches('-').to_string()
        };
        let lower = format!("{name}\n{}", key.display()).to_lowercase();
        Project {
            key: key.to_path_buf(),
            name,
            threads: Vec::new(),
            lower,
        }
    }

    pub fn len(&self) -> usize {
        self.threads.len()
    }

    pub fn is_empty(&self) -> bool {
        self.threads.is_empty()
    }
}

/// The titles over the two groups of projects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heading {
    Pinned,
    Projects,
}

/// One line of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Heading(Heading),
    /// A project's header: whether its threads show under it, and how many
    /// of them the filter lets through.
    Project {
        project: usize,
        open: bool,
        shown: usize,
    },
    /// The `thread`th of a project's threads, newest first.
    Thread {
        project: usize,
        thread: usize,
    },
}

/// What the cursor is on, kept by identity so it stays put when rows move.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Project(PathBuf),
    Thread(PathBuf),
}

#[derive(Default)]
pub struct Model {
    threads: Vec<Thread>,
    projects: Vec<Project>,
    /// Pinned projects' keys. Kept in memory until settings can keep them.
    pinned: HashSet<PathBuf>,
    collapsed: HashSet<PathBuf>,
    query: String,
    words: Vec<String>,
    rows: Vec<Row>,
    /// Each row's place among its siblings and their number; none for a
    /// heading.
    places: Vec<Option<(usize, usize)>>,
    cursor: Option<Target>,
    selected: Option<usize>,
}

impl Model {
    /// Puts in the sessions found in one sessions folder, in place of those
    /// from it before. Each thread's file is in `folder`.
    pub fn set_folder(&mut self, folder: &Path, threads: Vec<Thread>) {
        self.threads.retain(|t| t.path.parent() != Some(folder));
        self.threads.extend(threads);
        self.regroup();
    }

    /// Drops the sessions of folders that are no longer there.
    pub fn retain_folders(&mut self, folders: &[PathBuf]) {
        let before = self.threads.len();
        self.threads.retain(|t| {
            t.path
                .parent()
                .is_some_and(|f| folders.iter().any(|k| k == f))
        });
        if self.threads.len() != before {
            self.regroup();
        }
    }

    /// Groups the threads into projects, both newest first.
    fn regroup(&mut self) {
        let newest_first = |a: &Thread, b: &Thread| {
            b.modified
                .cmp(&a.modified)
                .then_with(|| a.path.cmp(&b.path))
        };
        let mut order: Vec<usize> = (0..self.threads.len()).collect();
        order.sort_by(|&a, &b| newest_first(&self.threads[a], &self.threads[b]));
        let mut at: HashMap<&Path, usize> = HashMap::new();
        let mut projects: Vec<Project> = Vec::new();
        for ix in order {
            let thread = &self.threads[ix];
            let key = thread.key();
            // Threads come newest first, so a project's first is its newest
            // and projects come in the order of their newest threads.
            let p = *at.entry(key).or_insert_with(|| {
                projects.push(Project::new(key, thread.cwd.is_some()));
                projects.len() - 1
            });
            projects[p].threads.push(ix);
        }
        self.projects = projects;
        self.rebuild();
    }

    /// Lays out the rows again and finds the cursor in them.
    fn rebuild(&mut self) {
        self.rows.clear();
        self.places.clear();
        let (pinned, rest): (Vec<usize>, Vec<usize>) =
            (0..self.projects.len()).partition(|&p| self.pinned.contains(&self.projects[p].key));
        for (heading, group) in [(Heading::Pinned, pinned), (Heading::Projects, rest)] {
            let mut first = true;
            for p in group {
                let project = &self.projects[p];
                let shown: Vec<usize> = (0..project.threads.len())
                    .filter(|&t| self.matches(project, &self.threads[project.threads[t]]))
                    .collect();
                if shown.is_empty() {
                    continue;
                }
                if first {
                    self.rows.push(Row::Heading(heading));
                    self.places.push(None);
                    first = false;
                }
                let open = self.filtering() || !self.collapsed.contains(&project.key);
                let of = shown.len();
                self.rows.push(Row::Project {
                    project: p,
                    open,
                    shown: of,
                });
                self.places.push(None); // counted below, once the group is known
                if open {
                    for (at, thread) in shown.into_iter().enumerate() {
                        self.rows.push(Row::Thread { project: p, thread });
                        self.places.push(Some((at + 1, of)));
                    }
                }
            }
        }
        // A project's place is among the projects under the same heading.
        let mut group = Vec::new();
        for ix in 0..=self.rows.len() {
            match self.rows.get(ix) {
                Some(Row::Project { .. }) => group.push(ix),
                Some(Row::Thread { .. }) => {}
                Some(Row::Heading(_)) | None => {
                    let of = group.len();
                    for (at, &row) in group.iter().enumerate() {
                        self.places[row] = Some((at + 1, of));
                    }
                    group.clear();
                }
            }
        }
        self.locate();
    }

    fn matches(&self, project: &Project, thread: &Thread) -> bool {
        self.words
            .iter()
            .all(|w| thread.lower.contains(w.as_str()) || project.lower.contains(w.as_str()))
    }

    /// The row the cursor's target is on now: its thread, else that
    /// thread's project when the thread is out of sight, else the first row
    /// that can be chosen.
    fn locate(&mut self) {
        let Some(target) = self.cursor.clone() else {
            self.selected = None;
            return;
        };
        let found = self.find(&target).or_else(|| match &target {
            Target::Thread(path) => {
                let thread = self.threads.iter().find(|t| &t.path == path)?;
                self.find(&Target::Project(thread.key().to_path_buf()))
            }
            Target::Project(_) => None,
        });
        let found = found.or_else(|| self.selectable(0..self.rows.len()).next());
        self.selected = found;
        self.cursor = found.map(|ix| self.target(ix).expect("a selectable row"));
    }

    fn find(&self, target: &Target) -> Option<usize> {
        (0..self.rows.len()).find(|&ix| self.target(ix).as_ref() == Some(target))
    }

    /// What row `ix` stands for, if it can hold the cursor.
    fn target(&self, ix: usize) -> Option<Target> {
        match *self.rows.get(ix)? {
            Row::Heading(_) => None,
            Row::Project { project, .. } => {
                Some(Target::Project(self.projects[project].key.clone()))
            }
            Row::Thread { project, thread } => {
                Some(Target::Thread(self.thread(project, thread).path.clone()))
            }
        }
    }

    fn selectable(
        &self,
        range: impl DoubleEndedIterator<Item = usize>,
    ) -> impl DoubleEndedIterator<Item = usize> {
        range.filter(|&ix| !matches!(self.rows[ix], Row::Heading(_)))
    }

    fn set_cursor(&mut self, ix: Option<usize>) {
        if let Some(ix) = ix {
            self.selected = Some(ix);
            self.cursor = self.target(ix);
        }
    }

    pub fn projects(&self) -> &[Project] {
        &self.projects
    }

    /// A project's `ix`th thread, newest first.
    pub fn thread(&self, project: usize, ix: usize) -> &Thread {
        &self.threads[self.projects[project].threads[ix]]
    }

    pub fn thread_count(&self) -> usize {
        self.threads.len()
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Row `ix`'s place among its siblings, counting from 1, and how many
    /// siblings there are.
    pub fn place(&self, ix: usize) -> Option<(usize, usize)> {
        self.places.get(ix).copied().flatten()
    }

    /// The row the cursor is on.
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn filtering(&self) -> bool {
        !self.words.is_empty()
    }

    /// Shows only threads with every word of `query` in their title or in
    /// their project's name or path, case aside, under open projects. The
    /// cursor goes to the first.
    pub fn set_query(&mut self, query: &str) {
        self.query = query.to_string();
        self.words = query.split_whitespace().map(str::to_lowercase).collect();
        if self.filtering() {
            self.cursor = None;
            self.rebuild();
            let first =
                (0..self.rows.len()).find(|&ix| matches!(self.rows[ix], Row::Thread { .. }));
            self.set_cursor(first);
        } else {
            self.rebuild();
        }
    }

    pub fn is_pinned(&self, key: &Path) -> bool {
        self.pinned.contains(key)
    }

    pub fn toggle_pin(&mut self, key: &Path) {
        if !self.pinned.remove(key) {
            self.pinned.insert(key.to_path_buf());
        }
        self.rebuild();
    }

    /// Opens or closes a project, unless the filter holds every project open.
    pub fn toggle_open(&mut self, key: &Path) {
        if self.filtering() {
            return;
        }
        if !self.collapsed.remove(key) {
            self.collapsed.insert(key.to_path_buf());
        }
        self.rebuild();
    }

    /// Puts the cursor on row `ix`, unless it is a heading.
    pub fn select(&mut self, ix: usize) {
        if self.target(ix).is_some() {
            self.set_cursor(Some(ix));
        }
    }

    pub fn next(&mut self) {
        let from = self.selected.map_or(0, |ix| ix + 1);
        let next = self.selectable(from..self.rows.len()).next();
        self.set_cursor(next);
    }

    pub fn prev(&mut self) {
        let to = self.selected.unwrap_or(self.rows.len());
        let prev = self.selectable(0..to).next_back();
        self.set_cursor(prev);
    }

    /// Closes the project under the cursor, or goes up from a thread to its
    /// project.
    pub fn left(&mut self) {
        match self.selected.map(|ix| self.rows[ix]) {
            Some(Row::Project {
                project,
                open: true,
                ..
            }) => {
                let key = self.projects[project].key.clone();
                self.toggle_open(&key);
            }
            Some(Row::Thread { project, .. }) => {
                let key = self.projects[project].key.clone();
                let up = self.find(&Target::Project(key));
                self.set_cursor(up);
            }
            _ => {}
        }
    }

    /// Opens the project under the cursor, or goes down into an open one.
    pub fn right(&mut self) {
        let Some(ix) = self.selected else { return };
        match self.rows[ix] {
            Row::Project {
                project,
                open: false,
                ..
            } => {
                let key = self.projects[project].key.clone();
                self.toggle_open(&key);
            }
            Row::Project { open: true, .. } => {
                if let Some(Row::Thread { .. }) = self.rows.get(ix + 1) {
                    self.set_cursor(Some(ix + 1));
                }
            }
            _ => {}
        }
    }

    /// Enter: the session to open when the cursor is on a thread; on a
    /// project, opens or closes it.
    pub fn activate(&mut self) -> Option<PathBuf> {
        match self.rows[self.selected?] {
            Row::Thread { project, thread } => Some(self.thread(project, thread).path.clone()),
            Row::Project { project, .. } => {
                let key = self.projects[project].key.clone();
                self.toggle_open(&key);
                None
            }
            Row::Heading(_) => None,
        }
    }
}

/// How long ago, as a row shows it: `now`, `5m`, `3h`, `2d`, `4w`.
pub fn ago(then: SystemTime, now: SystemTime) -> String {
    let (n, unit) = elapsed(then, now);
    match unit {
        Unit::Now => "now".to_string(),
        Unit::Minute => format!("{n}m"),
        Unit::Hour => format!("{n}h"),
        Unit::Day => format!("{n}d"),
        Unit::Week => format!("{n}w"),
    }
}

/// How long ago in words, for screen readers.
pub fn ago_words(then: SystemTime, now: SystemTime) -> String {
    let (n, unit) = elapsed(then, now);
    let unit = match unit {
        Unit::Now => return "just now".to_string(),
        Unit::Minute => "minute",
        Unit::Hour => "hour",
        Unit::Day => "day",
        Unit::Week => "week",
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

enum Unit {
    Now,
    Minute,
    Hour,
    Day,
    Week,
}

/// Whole units since `then`; a time ahead of the clock counts as now.
fn elapsed(then: SystemTime, now: SystemTime) -> (u64, Unit) {
    let secs = now.duration_since(then).map_or(0, |d| d.as_secs());
    match secs {
        0..60 => (0, Unit::Now),
        60..3_600 => (secs / 60, Unit::Minute),
        3_600..86_400 => (secs / 3_600, Unit::Hour),
        86_400..604_800 => (secs / 86_400, Unit::Day),
        _ => (secs / 604_800, Unit::Week),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + secs)
    }

    fn thread(cwd: &str, name: &str, title: &str, secs: u64) -> Thread {
        let folder = format!("/home/.axio/sessions/{}", cwd.replace('/', "-"));
        Thread::new(
            PathBuf::from(format!("{folder}/{name}.jsonl")),
            Some(PathBuf::from(cwd)),
            title.into(),
            at(secs),
            2,
        )
    }

    fn folder_of(t: &Thread) -> PathBuf {
        t.path.parent().unwrap().to_path_buf()
    }

    /// A model of three projects: app (newest), lib, and old.
    fn model() -> Model {
        let mut m = Model::default();
        let groups = [
            vec![
                thread("/w/app", "a1", "Fix the parser", 100),
                thread("/w/app", "a2", "Add a test for the lexer", 500),
            ],
            vec![thread("/w/lib", "l1", "Speed up the parser", 300)],
            vec![thread("/w/old", "o1", "Rename things", 10)],
        ];
        for threads in groups {
            let folder = folder_of(&threads[0]);
            m.set_folder(&folder, threads);
        }
        m
    }

    /// The rows as text, for comparing whole lists.
    fn lines(m: &Model) -> Vec<String> {
        m.rows()
            .iter()
            .enumerate()
            .map(|(ix, row)| {
                let mark = if m.selected() == Some(ix) { ">" } else { " " };
                let text = match *row {
                    Row::Heading(Heading::Pinned) => "# Pinned".to_string(),
                    Row::Heading(Heading::Projects) => "# Projects".to_string(),
                    Row::Project {
                        project,
                        open,
                        shown,
                    } => format!(
                        "{} {} ({shown})",
                        if open { "v" } else { ">" },
                        m.projects()[project].name
                    ),
                    Row::Thread { project, thread } => {
                        format!("  {}", m.thread(project, thread).title)
                    }
                };
                format!("{mark}{text}")
            })
            .collect()
    }

    #[test]
    fn projects_and_their_threads_go_newest_first() {
        let m = model();
        assert_eq!(
            lines(&m),
            [
                " # Projects",
                " v app (2)",
                "   Add a test for the lexer",
                "   Fix the parser",
                " v lib (1)",
                "   Speed up the parser",
                " v old (1)",
                "   Rename things",
            ]
        );
        assert_eq!(m.thread_count(), 4);
        // Each row's place among its siblings, for screen readers.
        let places: Vec<_> = (0..m.rows().len()).map(|ix| m.place(ix)).collect();
        assert_eq!(
            places,
            [
                None,
                Some((1, 3)),
                Some((1, 2)),
                Some((2, 2)),
                Some((2, 3)),
                Some((1, 1)),
                Some((3, 3)),
                Some((1, 1))
            ]
        );
        assert_eq!(m.projects()[0].key, PathBuf::from("/w/app"));
        assert_eq!(m.projects()[0].len(), 2);
        assert_eq!(m.selected(), None);
    }

    #[test]
    fn sessions_from_two_folders_of_one_project_are_one_project() {
        // Two paths that make the same folder name (`/w/a-b` and `/w/a/b`)
        // stay apart, and a project is whatever its sessions say they ran in.
        let mut m = Model::default();
        let one = Thread::new(
            "/s/-w-a-b-/1.jsonl".into(),
            Some("/w/a-b".into()),
            "one".into(),
            at(1),
            1,
        );
        let two = Thread::new(
            "/s/-w-a-b-/2.jsonl".into(),
            Some("/w/a/b".into()),
            "two".into(),
            at(2),
            1,
        );
        let three = Thread::new(
            "/s/elsewhere/3.jsonl".into(),
            Some("/w/a/b".into()),
            "three".into(),
            at(3),
            1,
        );
        m.set_folder(Path::new("/s/-w-a-b-"), vec![one, two]);
        m.set_folder(Path::new("/s/elsewhere"), vec![three]);
        assert_eq!(
            lines(&m),
            [
                " # Projects",
                " v b (2)",
                "   three",
                "   two",
                " v a-b (1)",
                "   one"
            ]
        );
    }

    #[test]
    fn a_session_that_does_not_say_where_it_ran_goes_under_its_folder() {
        let mut m = Model::default();
        let t = Thread::new("/s/-w-x-/1.jsonl".into(), None, "old one".into(), at(1), 1);
        m.set_folder(Path::new("/s/-w-x-"), vec![t]);
        assert_eq!(m.projects()[0].key, PathBuf::from("/s/-w-x-"));
        assert_eq!(m.projects()[0].name, "w-x");
    }

    #[test]
    fn a_folder_read_again_replaces_its_sessions_and_a_gone_one_goes() {
        let mut m = model();
        let app = folder_of(&thread("/w/app", "a1", "", 0));
        m.set_folder(&app, vec![thread("/w/app", "a3", "Only this now", 50)]);
        assert_eq!(m.thread_count(), 3);
        assert_eq!(
            lines(&m)[1..4],
            [" v lib (1)", "   Speed up the parser", " v app (1)"]
        );
        let lib = folder_of(&thread("/w/lib", "l1", "", 0));
        m.retain_folders(&[app, lib]);
        assert_eq!(m.thread_count(), 2);
        assert!(!lines(&m).iter().any(|l| l.contains("old")));
    }

    #[test]
    fn the_filter_keeps_threads_with_every_word_in_title_or_project() {
        let mut m = model();
        m.set_query("PARSER");
        assert_eq!(
            lines(&m),
            [
                " # Projects",
                " v app (1)",
                ">  Fix the parser",
                " v lib (1)",
                "   Speed up the parser",
            ]
        );
        // A project's name counts as words of each of its threads.
        m.set_query("lib parser");
        assert_eq!(
            lines(&m),
            [" # Projects", " v lib (1)", ">  Speed up the parser"]
        );
        m.set_query("app");
        assert_eq!(lines(&m).len(), 4);
        m.set_query("nothing like this");
        assert!(lines(&m).is_empty());
        assert_eq!(m.selected(), None);
        m.set_query("  ");
        assert!(!m.filtering());
        assert_eq!(lines(&m).len(), 8);
    }

    #[test]
    fn the_filter_shows_matches_in_closed_projects_and_keeps_them_closed_after() {
        let mut m = model();
        m.toggle_open(Path::new("/w/lib"));
        assert!(lines(&m).contains(&" > lib (1)".to_string()));
        m.set_query("speed");
        assert_eq!(
            lines(&m),
            [" # Projects", " v lib (1)", ">  Speed up the parser"]
        );
        // Closing does nothing while filtering: every match stays in sight.
        m.toggle_open(Path::new("/w/lib"));
        assert_eq!(lines(&m).len(), 3);
        // The cursor's thread is out of sight again, so it goes up to lib.
        m.set_query("");
        assert_eq!(lines(&m)[4], ">> lib (1)");
    }

    #[test]
    fn pinned_projects_come_first_under_their_own_heading() {
        let mut m = model();
        m.toggle_pin(Path::new("/w/old"));
        assert!(m.is_pinned(Path::new("/w/old")));
        assert_eq!(
            lines(&m),
            [
                " # Pinned",
                " v old (1)",
                "   Rename things",
                " # Projects",
                " v app (2)",
                "   Add a test for the lexer",
                "   Fix the parser",
                " v lib (1)",
                "   Speed up the parser",
            ]
        );
        // A filter that leaves no pinned thread leaves no Pinned heading.
        m.set_query("parser");
        assert_eq!(lines(&m)[0], " # Projects");
        m.set_query("");
        m.toggle_pin(Path::new("/w/old"));
        assert_eq!(lines(&m)[0], " # Projects");
        assert_eq!(lines(&m).len(), 8);
    }

    #[test]
    fn up_and_down_move_over_projects_and_threads_but_not_headings() {
        let mut m = model();
        m.next();
        assert_eq!(m.selected(), Some(1));
        m.prev();
        assert_eq!(m.selected(), Some(1), "the top stays the top");
        for _ in 0..20 {
            m.next();
        }
        assert_eq!(m.selected(), Some(7), "the bottom stays the bottom");
        let mut fresh = model();
        fresh.prev();
        assert_eq!(fresh.selected(), Some(7), "up from nothing is the last");
        m.toggle_pin(Path::new("/w/lib"));
        // The cursor stays on its thread wherever the thread went.
        assert_eq!(lines(&m)[m.selected().unwrap()], ">  Rename things");
        m.select(2);
        assert_eq!(m.selected(), Some(2));
        m.next();
        assert_eq!(m.selected(), Some(4), "the heading between is skipped");
        m.select(3);
        assert_eq!(m.selected(), Some(4), "a heading cannot be selected");
    }

    #[test]
    fn left_and_right_close_open_and_move_between_a_project_and_its_threads() {
        let mut m = model();
        m.select(3); // "Fix the parser", in app
        m.left();
        assert_eq!(m.selected(), Some(1), "from a thread up to its project");
        m.left();
        assert_eq!(lines(&m)[..3], [" # Projects", ">> app (2)", " v lib (1)"]);
        m.left();
        assert_eq!(lines(&m)[1], ">> app (2)", "closed stays closed");
        m.right();
        assert_eq!(lines(&m)[1], ">v app (2)");
        m.right();
        assert_eq!(
            m.selected(),
            Some(2),
            "into the open project's first thread"
        );
        m.right();
        assert_eq!(m.selected(), Some(2), "a thread has nothing to its right");
        // Closing a project from outside takes the cursor up to it.
        m.toggle_open(Path::new("/w/app"));
        assert_eq!(m.selected(), Some(1));
    }

    #[test]
    fn enter_opens_a_thread_and_opens_or_closes_a_project() {
        let mut m = model();
        assert_eq!(m.activate(), None, "nothing selected, nothing happens");
        m.select(2);
        assert_eq!(
            m.activate(),
            Some(PathBuf::from("/home/.axio/sessions/-w-app/a2.jsonl"))
        );
        m.select(1);
        assert_eq!(m.activate(), None);
        assert_eq!(lines(&m)[1], ">> app (2)");
        assert_eq!(m.activate(), None);
        assert_eq!(lines(&m)[1], ">v app (2)");
    }

    #[test]
    fn times_read_as_the_desktop_app_wrote_them() {
        let now = at(10 * 7 * 86_400);
        let ago_secs = |secs: u64| ago(now - Duration::from_secs(secs), now);
        assert_eq!(ago_secs(0), "now");
        assert_eq!(ago_secs(59), "now");
        assert_eq!(ago_secs(60), "1m");
        assert_eq!(ago_secs(3_599), "59m");
        assert_eq!(ago_secs(3_600), "1h");
        assert_eq!(ago_secs(86_399), "23h");
        assert_eq!(ago_secs(86_400), "1d");
        assert_eq!(ago_secs(6 * 86_400), "6d");
        assert_eq!(ago_secs(7 * 86_400), "1w");
        assert_eq!(ago_secs(30 * 86_400), "4w");
        // A clock set back shows a session from the future as new.
        assert_eq!(ago(now + Duration::from_secs(90), now), "now");
        let words = |secs: u64| ago_words(now - Duration::from_secs(secs), now);
        assert_eq!(words(5), "just now");
        assert_eq!(words(60), "1 minute ago");
        assert_eq!(words(2 * 3_600), "2 hours ago");
        assert_eq!(words(86_400), "1 day ago");
        assert_eq!(words(21 * 86_400), "3 weeks ago");
    }

    #[test]
    fn five_thousand_threads_filter_quickly() {
        let mut m = Model::default();
        for p in 0..50 {
            let cwd = format!("/w/project-{p}");
            let threads: Vec<Thread> = (0..100)
                .map(|t| {
                    thread(
                        &cwd,
                        &format!("t{t}"),
                        &format!("Task {t} in project {p}: parse the input"),
                        (p * 100 + t) as u64,
                    )
                })
                .collect();
            let folder = folder_of(&threads[0]);
            m.set_folder(&folder, threads);
        }
        assert_eq!(m.thread_count(), 5_000);
        let start = std::time::Instant::now();
        for query in ["p", "pa", "par", "pars", "parse", "parse 7", "parse 77", ""] {
            m.set_query(query);
        }
        // Eight keystrokes over 5,000 threads; a debug build on a slow
        // runner is far inside this.
        let took = start.elapsed();
        assert!(took < Duration::from_millis(500), "{took:?}");
        assert_eq!(m.rows().len(), 1 + 50 + 5_000);
    }
}
