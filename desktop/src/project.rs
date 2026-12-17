use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

const LIMIT: u64 = 1024 * 1024;
const CONFLICT: &str =
    "The file changed outside Axio. Your draft is safe. Save a copy to keep both versions.";

#[derive(Default)]
pub struct Project {
    pub work: crate::work::Work,
    pub root: PathBuf,
    pub folder: PathBuf,
    pub entries: Vec<(String, bool)>,
    pub active: Option<String>,
    pub buffers: BTreeMap<String, Buffer>,
    pub selected: usize,
    pub collapsed: bool,
    pub dock: Option<Dock>,
    pub review: bool,
    pub catalog: Option<Vec<crate::saved::Saved>>,
    pub loading: bool,
    pub comparing: bool,
    pub snapshot: Option<Result<crate::changes::Snapshot, &'static str>>,
    pub patch: Option<usize>,
    pub stale: bool,
    pub truncated: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dock {
    Files,
    Editor,
    Changes,
}

#[derive(Default)]
pub struct Chat {
    pub agent: crate::agent::Agent,
    pub scroll: gpui::ScrollHandle,
    pub cursor: usize,
    pub note: String,
    pub title: String,
    pub pinned: bool,
    pub archived: bool,
    pub transcript: Option<Vec<crate::saved::Part>>,
}

impl Chat {
    pub fn label(&self) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        let prompt = self.agent.history.first().map_or(&self.note, |a| &a.prompt);
        let first = prompt
            .lines()
            .map(str::trim)
            .find(|s| !s.is_empty())
            .unwrap_or("New chat");
        first.chars().filter(|c| !c.is_control()).take(80).collect()
    }
}

pub struct Buffer {
    pub original: String,
    pub text: String,
}
impl Buffer {
    pub fn dirty(&self) -> bool {
        self.text != self.original
    }
}

fn problem(reason: &str) -> io::Error {
    io::Error::other(reason)
}
fn visible(p: &Path) -> bool {
    !p.as_os_str().is_empty()
        && p.components().all(|c| {
            matches!(c,Component::Normal(part)
        if part.to_str().is_some_and(|n| !n.starts_with('.') && !n.chars().any(char::is_control)))
        })
}
fn regular(root: &Path, name: &str) -> io::Result<PathBuf> {
    let file = root.join(name);
    if !visible(Path::new(name))
        || file.canonicalize()? != file
        || !file.symlink_metadata()?.is_file()
    {
        return Err(problem("Choose a regular file inside the project."));
    }
    Ok(file)
}
fn read_text(path: &Path) -> io::Result<String> {
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > LIMIT {
        return Err(problem("The editor opens files up to 1 MiB."));
    }
    let text =
        String::from_utf8(data).map_err(|_| problem("Only UTF-8 text files are supported."))?;
    if text.contains('\0') {
        return Err(problem("This looks like a binary file."));
    }
    Ok(text)
}
impl Project {
    pub fn chat(&self) -> &Chat {
        &self.work.chats[self.selected]
    }
    pub fn chat_mut(&mut self) -> &mut Chat {
        &mut self.work.chats[self.selected]
    }
    pub fn choose_chat(&mut self, index: usize) {
        self.collapsed = false;
        self.selected = index;
        self.chat_mut().archived = false;
        self.work.expanded = false;
    }
    pub fn restore(&mut self, row: crate::saved::Saved, text: String) -> usize {
        if let Some(i) = self
            .work
            .chats
            .iter()
            .position(|c| c.agent.session.as_ref() == Some(&row.id))
        {
            return i;
        }
        let mut chat = Chat {
            title: row.title,
            transcript: Some(crate::saved::timeline(&text)),
            ..Default::default()
        };
        chat.agent.session = Some(row.id);
        chat.scroll.scroll_to_bottom();
        self.work.chats.push(chat);
        self.work.chats.len() - 1
    }
    pub fn new_chat(&mut self) {
        let mut next = Chat::default();
        next.agent.chatgpt = self.chat().agent.chatgpt;
        self.work.chats.push(next);
        self.choose_chat(self.work.chats.len() - 1);
    }
    pub fn archive_chat(&mut self) {
        if self.chat().agent.running() {
            return;
        }
        self.chat_mut().archived = true;
        if let Some(&i) = self.matching("", false).first() {
            self.choose_chat(i);
        } else {
            self.new_chat();
        }
    }
    pub fn matching(&self, query: &str, archived: bool) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        let project_match = self.root.to_string_lossy().to_lowercase().contains(&query);
        let mut rows: Vec<_> = self
            .work
            .chats
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, chat)| {
                chat.archived == archived
                    && (project_match || chat.label().to_lowercase().contains(&query))
            })
            .map(|(i, _)| i)
            .collect();
        rows.sort_by_key(|&i| !self.work.chats[i].pinned);
        rows
    }
    pub fn review_draft(&mut self, path: &str) -> bool {
        if !self.buffers.get(path).is_some_and(Buffer::dirty) {
            return false;
        }
        self.active = Some(path.into());
        self.dock = Some(Dock::Editor);
        self.review = true;
        self.work.expanded = false;
        true
    }
    pub fn editing(&self) -> bool {
        self.dock == Some(Dock::Editor) && self.active.is_some()
    }
    pub fn take_draft(&mut self, scratch: &mut Project) -> bool {
        if !self.chat().note.is_empty() {
            return false;
        }
        self.chat_mut().note = std::mem::take(&mut scratch.chat_mut().note);
        true
    }
    pub fn open(root: &Path) -> io::Result<Self> {
        let mut project = Self {
            root: root.canonicalize()?,
            ..Self::default()
        };
        project.browse(Path::new(""))?;
        Ok(project)
    }
    pub fn browse(&mut self, folder: &Path) -> io::Result<()> {
        let dir = self.root.join(folder);
        if self.root.as_os_str().is_empty()
            || (!folder.as_os_str().is_empty() && !visible(folder))
            || dir.canonicalize()? != dir
        {
            return Err(problem("Choose a directory inside the project."));
        }
        let mut entries = Vec::new();
        for item in fs::read_dir(dir)? {
            let entry = item?;
            let path = folder.join(entry.file_name());
            if !visible(&path) {
                continue;
            }
            let ty = entry.file_type()?;
            if ty.is_file() || ty.is_dir() {
                entries.push((path.to_string_lossy().into_owned(), ty.is_dir()))
            }
            if entries.len() > 500 {
                break;
            }
        }
        entries.sort_by_cached_key(|(path, dir)| (!dir, path.to_lowercase()));
        self.truncated = entries.len() > 500;
        entries.truncate(500);
        self.entries = entries;
        self.folder = folder.to_owned();
        Ok(())
    }
    pub fn select(&mut self, name: &str) -> io::Result<()> {
        if self.root.as_os_str().is_empty() {
            return Err(problem("Open a project first."));
        }
        if !self.buffers.get(name).is_some_and(Buffer::dirty) {
            self.load(name)?;
        }
        self.active = Some(name.into());
        Ok(())
    }
    fn load(&mut self, name: &str) -> io::Result<()> {
        let text = read_text(&regular(&self.root, name)?)?;
        self.buffers.insert(
            name.into(),
            Buffer {
                original: text.clone(),
                text,
            },
        );
        Ok(())
    }
    pub fn reload(&mut self) -> io::Result<()> {
        let name = self
            .active
            .clone()
            .ok_or_else(|| problem("Select a file first."))?;
        self.load(&name)
    }
    pub fn current(&self) -> Option<&Buffer> {
        self.buffers.get(self.active.as_ref()?)
    }
    pub fn edit(&mut self, text: String) {
        match &self.active {
            Some(name) => self.buffers.get_mut(name).unwrap().text = text,
            None => self.chat_mut().note = text,
        }
    }
    pub fn dirty(&self) -> bool {
        self.work.chats.iter().any(|c| !c.note.is_empty())
            || self.buffers.values().any(Buffer::dirty)
    }
    pub fn save(&mut self) -> io::Result<()> {
        let name = self
            .active
            .as_ref()
            .ok_or_else(|| problem("Select a file first."))?;
        let buf = self.buffers.get_mut(name).unwrap();
        if !buf.dirty() {
            return Ok(());
        }
        let path = regular(&self.root, name)?;
        if buf.text.len() as u64 > LIMIT || buf.text.contains('\0') {
            return Err(problem("Only UTF-8 text up to 1 MiB can be saved."));
        }
        let meta = path.symlink_metadata()?;
        if meta.nlink() != 1 || meta.permissions().readonly() {
            return Err(problem("Read-only or linked file. Use Save copy instead."));
        }
        // Stage next to the destination so a failed write cannot truncate it.
        let temp = path.with_file_name(format!(".axio-{}-{}.tmp", std::process::id(), meta.ino()));
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        let result = (|| {
            out.write_all(buf.text.as_bytes())?;
            out.set_permissions(meta.permissions())?;
            out.sync_all()?;
            if regular(&self.root, name)? != path || read_text(&path)? != buf.original {
                return Err(problem(CONFLICT));
            }
            fs::rename(&temp, &path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result?;
        buf.original.clone_from(&buf.text);
        Ok(())
    }
}
pub fn save_copy(path: &Path, text: &str) -> io::Result<()> {
    if text.contains('\0') || text.len() as u64 > LIMIT {
        return Err(problem("Only UTF-8 text up to 1 MiB can be saved."));
    }
    let mut out = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    if let Err(e) = out.write_all(text.as_bytes()).and_then(|_| out.sync_all()) {
        let _ = fs::remove_file(path);
        return Err(e);
    }
    Ok(())
}

// Show one replacement block, including intervening unchanged lines.
pub fn diff(original: &str, working: &str) -> String {
    let a: Vec<_> = original.split_inclusive('\n').collect();
    let b: Vec<_> = working.split_inclusive('\n').collect();
    let first = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
    let tail = a[first..]
        .iter()
        .rev()
        .zip(b[first..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut result = String::new();
    for (mark, lines) in [
        ("  ", &a[..first]),
        ("- ", &a[first..a.len() - tail]),
        ("+ ", &b[first..b.len() - tail]),
        ("  ", &a[a.len() - tail..]),
    ] {
        for line in lines {
            result.push_str(mark);
            result.push_str(line);
            if !line.ends_with('\n') {
                result.push_str(" ⏎ missing\n")
            }
        }
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn opens_files_and_preserves_edits_across_switches() {
        let root = fixture();
        let mut project = Project::open(&root).unwrap();
        project.select("src/clock.rs").unwrap();
        project.edit("local draft 🌗".into());
        project.select("README.md").unwrap();
        project.select("src/clock.rs").unwrap();
        assert_eq!(project.current().unwrap().text, "local draft 🌗");
        assert!(project.dirty());
        assert_eq!(
            fs::read_to_string(root.join("src/clock.rs")).unwrap(),
            "before"
        );
        project.save().unwrap();
        assert!(!project.dirty());
        assert_eq!(
            fs::read_to_string(root.join("src/clock.rs")).unwrap(),
            "local draft 🌗"
        );
    }

    #[test]
    fn newer_disk_version_blocks_save_and_preserves_both() {
        let root = fixture();
        let mut project = Project::open(&root).unwrap();
        project.select("README.md").unwrap();
        project.edit("draft".into());
        fs::write(root.join("README.md"), "external").unwrap();
        assert!(project.save().is_err());
        assert_eq!(project.current().unwrap().text, "draft");
        assert_eq!(
            fs::read_to_string(root.join("README.md")).unwrap(),
            "external"
        );
    }

    #[test]
    fn restricts_selection_to_listed_text_files() {
        let root = fixture();
        std::os::unix::fs::symlink(root.join("README.md"), root.join("alias")).unwrap();
        fs::write(root.join("binary"), [0, 255]).unwrap();
        fs::write(root.join(".env"), "fixture").unwrap();
        let mut project = Project::open(&root).unwrap();
        for name in ["../clock", "alias", "binary", ".env"] {
            assert!(project.select(name).is_err());
        }
    }
}

#[cfg(test)]
pub(crate) struct Fixture(std::path::PathBuf);
#[cfg(test)]
impl std::ops::Deref for Fixture {
    type Target = std::path::Path;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
#[cfg(test)]
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[cfg(test)]
pub(crate) fn fixture() -> Fixture {
    static ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "axio-window-{}-{}",
        std::process::id(),
        ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir(&path).unwrap();
    let root = Fixture(path);
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("README.md"), "read me").unwrap();
    std::fs::write(root.join("src/clock.rs"), "before").unwrap();
    root
}

#[cfg(test)]
#[test]
fn diff_keeps_unchanged_suffix_and_reports_added_lines() {
    assert_eq!(
        diff("one\ntwo\nthree\n", "one\n2\n2b\nthree\n"),
        "  one\n- two\n+ 2\n+ 2b\n  three\n"
    );
}

#[cfg(test)]
#[test]
fn saving_drafts_never_clobbers_existing_files_or_writes_binary_text() {
    let root = fixture();
    let path = root.join("Notes.md");
    assert!(save_copy(&path, "hello\0tail").is_err());
    assert!(!path.exists());
    save_copy(&path, "first 🌙").unwrap();
    assert!(save_copy(&path, "second").is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "first 🌙");
    assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
}

#[cfg(test)]
#[test]
fn detects_external_deletion_and_retains_unsaved_file_for_recovery() {
    let root = fixture();
    let mut project = Project::open(&root).unwrap();
    project.select("README.md").unwrap();
    project.edit("pending".into());
    fs::remove_file(root.join("README.md")).unwrap();
    project.browse(Path::new("")).unwrap();
    assert!(project.save().is_err());
    assert!(!root.join("README.md").exists());
    project.active = None;
    project.select("README.md").unwrap();
    assert_eq!(project.current().unwrap().text, "pending");
}

#[cfg(test)]
#[test]
fn reloading_after_conflict_is_explicit_and_local_to_one_file() {
    let root = fixture();
    let mut project = Project::open(&root).unwrap();
    project.select("src/clock.rs").unwrap();
    project.edit("keep".to_owned());
    project.select("README.md").unwrap();
    project.edit("old draft".to_owned());
    fs::write(root.join("README.md"), "replacement").unwrap();
    assert!(project.save().is_err());
    project.select("README.md").unwrap();
    assert_eq!(project.current().unwrap().text, "old draft");
    project.reload().unwrap();
    assert_eq!(project.current().unwrap().text, "replacement");
    assert!(!project.current().unwrap().dirty());
    project.edit("retain on read failure".to_owned());
    fs::remove_file(root.join("README.md")).unwrap();
    assert!(project.reload().is_err());
    assert_eq!(project.current().unwrap().text, "retain on read failure");
    project.select("src/clock.rs").unwrap();
    assert_eq!(project.current().unwrap().text, "keep");
}

#[cfg(test)]
#[test]
fn moving_the_scratch_draft_into_a_project_never_overwrites_another_draft() {
    let mut scratch = Project::default();
    scratch.chat_mut().note = "question".into();
    let mut target = Project::default();
    target.chat_mut().note = "other".into();
    assert!(!target.take_draft(&mut scratch));
    assert_eq!(target.chat().note, "other");
    assert_eq!(scratch.chat().note, "question");
    target.chat_mut().note.clear();
    assert!(target.take_draft(&mut scratch));
    assert_eq!(target.chat().note, "question");
    assert!(scratch.chat().note.is_empty());
}

#[test]
fn new_chat_preserves_both_the_previous_draft_and_loaded_file() {
    let root = fixture();
    let mut p = Project::open(&root).unwrap();
    p.select("README.md").unwrap();
    p.edit("unsaved".into());
    p.chat_mut().note = "unfinished".into();
    p.new_chat();
    assert_eq!(p.chat().note, "");
    assert_eq!(p.current().unwrap().text, "unsaved");
    assert!(p.dirty());
    p.chat_mut().note = "second".into();
    p.choose_chat(0);
    assert_eq!(p.chat().note, "unfinished");
    p.choose_chat(1);
    assert_eq!(p.chat().note, "second");
}

#[test]
fn sidebar_search_and_archive_do_not_delete_drafts() {
    let mut p = Project::default();
    p.chat_mut().note = "initial".into();
    p.new_chat();
    p.chat_mut().title = "Review time zones".into();
    p.chat_mut().pinned = true;
    assert_eq!(p.matching("", false), [1, 0]);
    assert_eq!(p.matching("TIME", false), [1]);
    p.archive_chat();
    assert_ne!(p.selected, 1);
    assert!(p.matching("time", false).is_empty());
    assert_eq!(p.matching("time", true), [1]);
    p.choose_chat(1);
    assert!(!p.chat().archived);
    assert!(p.dirty());
}

#[test]
fn reopening_a_saved_chat_leaves_a_draft_in_its_original_chat() {
    let mut p = Project::default();
    p.chat_mut().note = "not sent".into();
    let row = crate::saved::Saved {
        id: "local-01".into(),
        title: "Night shift".into(),
        state: "ready",
        turns: 2,
    };
    let i = p.restore(row.clone(), "first export".into());
    assert_eq!(p.selected, 0);
    assert_eq!(p.chat().note, "not sent");
    p.choose_chat(i);
    assert_eq!(p.chat().agent.session.as_deref(), Some("local-01"));
    assert_eq!(
        p.chat().transcript.as_ref().unwrap(),
        &[crate::saved::Part::Text("first export".into())]
    );
    assert_eq!(p.chat().label(), "Night shift");
    p.chat_mut().note = "follow-up".into();
    assert_eq!(p.restore(row, "second export".into()), i);
    assert_eq!(p.chat().note, "follow-up");
    assert_eq!(p.work.chats.len(), 2);
}

#[test]
fn review_from_changes_is_scoped_to_a_dirty_buffer_and_preserves_disk() {
    let root = fixture();
    let mut p = Project::open(&root).unwrap();
    p.select("README.md").unwrap();
    p.edit("local".into());
    p.select("src/clock.rs").unwrap();
    assert!(!p.review_draft("src/clock.rs"));
    assert!(p.review_draft("README.md"));
    assert!(p.editing() && p.review);
    assert_eq!(p.current().unwrap().text, "local");
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "read me"
    );
    assert!(!p.review_draft("../outside"));
}
