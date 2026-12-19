use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
#[cfg(all(unix, test))]
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

const LIMIT: u64 = 1024 * 1024;
const CONFLICT: &str =
    "The file changed outside Axio. Your draft is safe. Save a copy to keep both versions.";

// Parse the location separately from resolving the path. Only files already
// admitted by the project browser or link resolver can be opened.
pub fn position_suffix(s: &str) -> Option<(&str, usize, usize)> {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit());
    let number = |part: &str| part.parse::<usize>().ok().filter(|n| *n > 0);
    let (head, last) = s.rsplit_once(':')?;
    if !digits(last) {
        return None;
    }
    if let Some((path, line)) = head.rsplit_once(':')
        && digits(line)
    {
        return Some((path, number(line)?, number(last)?));
    }
    Some((head, number(last)?, 1))
}

#[derive(Default)]
pub struct Project {
    pub drafts: Option<crate::drafts::Recovery>,
    pub recoverable: bool,
    pub organization: Option<crate::drafts::Organization>,
    pub organization_unavailable: bool,
    pub organized: Vec<crate::saved::Saved>,
    pub positions: BTreeMap<String, usize>,
    pub panes: Option<crate::drafts::Panes>,
    pub work: crate::work::Work,
    pub root: PathBuf,
    pub folder: PathBuf,
    pub entries: Vec<(String, bool)>,
    pub active: Option<String>,
    pub buffers: BTreeMap<String, Buffer>,
    pub tabs: Vec<String>,
    pub closed: Vec<String>,
    pub selected: usize,
    pub collapsed: bool,
    pub dock: Option<Dock>,
    pub review: bool,
    pub catalog: Option<crate::saved::Page>,
    pub saved_matches: Option<(String, crate::saved::Page)>,
    pub loading: bool,
    pub comparing: bool,
    pub change_scope: crate::changes::Scope,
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
    #[cfg(feature = "voice-local")]
    pub dialogue: crate::conversation::Dialogue,
    pub agent: crate::agent::Agent,
    pub cursor: usize,
    pub note: String,
    pub title: String,
    pub unread: bool,
    pub custom_title: String,
    pub remember_pending: bool,
    pub pinned: bool,
    pub archived: bool,
    pub transcript: Option<Vec<crate::saved::Part>>,
    pub earlier_parts: usize,
    pub saved_cursor: Option<crate::saved::Cursor>,
    pub saved_recall: Vec<String>,
}

const RECENT_PARTS: usize = 200;

impl Chat {
    pub fn saved_code_link(&self, part: usize, block: usize) -> String {
        let mut link = format!("axio:saved-code/{part}/{block}");
        if let Some(c) = &self.saved_cursor {
            link.push_str(&format!("/{}/{}", c.page, c.snapshot));
        }
        link
    }

    pub fn saved_start(&self) -> usize {
        self.transcript.as_ref().map_or(0, |parts| {
            parts
                .len()
                .saturating_sub(RECENT_PARTS)
                .saturating_sub(self.earlier_parts)
        })
    }

    pub fn earlier(&mut self, before: usize) -> bool {
        if before == 0 || before != self.saved_start() {
            return false;
        }
        self.earlier_parts += before.min(RECENT_PARTS);
        true
    }

    pub fn reveal_prompt(&mut self, query: &str) {
        let start = self.saved_start();
        if let Some(parts) = &self.transcript
            && let Some(at) = parts[..start].iter().position(|part|
                matches!(part, crate::saved::Part::Question(text) if text.to_lowercase().contains(query))
            )
        {
            self.earlier_parts += ((start - at).div_ceil(RECENT_PARTS) * RECENT_PARTS).min(start);
        }
    }

    // Follow the transcript order, including spoken and restored questions.
    // Drafts and answers never enter recall.
    pub fn prompts(&self) -> Vec<&str> {
        self.questions(false)
    }

    pub fn recall(&self) -> Vec<&str> {
        self.questions(true)
    }

    fn questions(&self, recall: bool) -> Vec<&str> {
        use crate::saved::Part;
        let mut questions = Vec::new();
        if recall && self.saved_cursor.is_some() {
            questions.extend(self.saved_recall.iter().map(String::as_str));
        } else if let Some(parts) = &self.transcript {
            for part in parts {
                match part {
                    Part::Question(text) => questions.push(text.as_str()),
                    Part::Fragment {
                        question: true,
                        text,
                        ..
                    } if !recall => questions.push(text.as_str()),
                    _ => {}
                }
            }
        }
        for i in 0..=self.agent.history.len() {
            #[cfg(feature = "voice-local")]
            questions.extend(
                self.dialogue
                    .turns
                    .iter()
                    .filter(|t| t.after == i)
                    .map(|t| t.question.as_str()),
            );
            if let Some(answer) = self.agent.history.get(i) {
                questions.push(answer.prompt.as_str());
            }
        }
        questions.retain(|s| !s.trim().is_empty());
        questions.dedup();
        questions
    }

    // Match the question only. A reply may quote private file contents.
    pub fn prompt_preview(&self, query: &str) -> Option<String> {
        if query.is_empty() {
            return None;
        }
        self.prompts().into_iter().find_map(|prompt| {
            let lower = prompt.to_lowercase();
            let pos = lower.find(query)?;
            // Case folding can expand a Unicode scalar. Count the original
            // characters instead of slicing the original at a folded offset.
            let mut length = 0;
            let before = prompt
                .chars()
                .take_while(|c| {
                    length += c.to_lowercase().map(char::len_utf8).sum::<usize>();
                    length <= pos
                })
                .count();
            let mut start = before.saturating_sub(8);
            if start > 0 {
                // Keep the end of a long identifier if there is no word break.
                if let Some(space) = prompt
                    .chars()
                    .skip(start)
                    .take(before - start)
                    .position(char::is_whitespace)
                {
                    start += space + 1;
                }
            }
            let snippet: String = prompt
                .chars()
                .skip(start)
                .take(60)
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect();
            Some(if start > 0 {
                format!("…{snippet}")
            } else {
                snippet
            })
        })
    }

    pub fn has_messages(&self) -> bool {
        #[cfg(feature = "voice-local")]
        if !self.dialogue.turns.is_empty() {
            return true;
        }
        !self.agent.history.is_empty() || self.transcript.is_some()
    }
    pub fn label(&self) -> String {
        if !self.custom_title.is_empty() {
            return self.custom_title.clone();
        }
        if !self.title.is_empty() {
            return self.title.clone();
        }
        let prompt = self.agent.history.first().map_or(&self.note, |a| &a.prompt);
        #[cfg(feature = "voice-local")]
        let prompt = self
            .dialogue
            .turns
            .first()
            .filter(|t| t.after == 0)
            .map_or(prompt, |t| &t.question);
        let first = prompt
            .lines()
            .map(str::trim)
            .find(|s| !s.is_empty())
            .unwrap_or("New chat");
        first.chars().filter(|c| !c.is_control()).take(80).collect()
    }
}

#[derive(PartialEq)]
pub enum Conflict {
    Changed(String),
    Unavailable,
}

pub struct Buffer {
    pub recovered_base: Option<String>,
    pub conflict: Option<Conflict>,
    pub original: String,
    pub text: String,
}
impl Buffer {
    pub fn baseline(&self) -> &str {
        match &self.conflict {
            Some(Conflict::Changed(text)) => text,
            _ => &self.original,
        }
    }
    pub fn dirty(&self) -> bool {
        self.recovered_base.is_some() || self.text != self.original
    }
}

fn problem(reason: &str) -> io::Error {
    io::Error::other(reason)
}
pub(super) fn visible(p: &Path) -> bool {
    !p.as_os_str().is_empty()
        && p.components().all(|part| {
            let Component::Normal(name) = part else {
                return false;
            };
            let Some(name) = name.to_str() else {
                return false;
            };
            #[cfg(windows)]
            if !crate::disk::windows_name(name) {
                return false;
            }
            !name.starts_with('.') && !name.chars().any(char::is_control)
        })
}
pub(super) fn regular(root: &Path, name: &str) -> io::Result<PathBuf> {
    let file = root.join(name);
    if !visible(Path::new(name))
        || file.canonicalize()? != file
        || !file.symlink_metadata()?.is_file()
        || !crate::disk::plain(&file.symlink_metadata()?)
    {
        return Err(problem("Choose a regular file inside the project."));
    }
    Ok(file)
}
pub(super) fn read_text(path: &Path) -> io::Result<String> {
    let file = crate::disk::read(path)?;
    if !file.metadata()?.is_file() {
        return Err(problem("Choose a regular text file."));
    }
    read_bounded(file)
}

pub fn read_copy(path: &Path) -> io::Result<String> {
    let supported = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("txt"));
    if !supported
        || !path
            .file_name()
            .is_some_and(|name| visible(Path::new(name)))
        || !path.symlink_metadata()?.is_file()
    {
        return Err(problem("Choose a regular .txt or .md draft copy."));
    }
    let text = read_text(path)?;
    if text.is_empty() {
        return Err(problem("That draft copy is empty."));
    }
    Ok(text)
}

fn read_bounded(file: fs::File) -> io::Result<String> {
    let mut data = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut data)?;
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
        self.chat_mut().unread = false;
        self.work.expanded = false;
    }
    pub fn restore(&mut self, row: crate::saved::Saved, parts: Vec<crate::saved::Part>) -> usize {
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
            transcript: Some(parts),
            ..Default::default()
        };
        self.apply_organization(&mut chat, &row.id);
        chat.agent.session = Some(row.id);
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
    pub fn saved_page(&self, query: &str) -> Option<&crate::saved::Page> {
        if query.is_empty() {
            self.catalog.as_ref()
        } else {
            self.saved_matches
                .as_ref()
                .filter(|(q, _)| q == query)
                .map(|(_, page)| page)
        }
    }

    pub fn saved_hit(&self, chat: &Chat, query: &str) -> bool {
        !query.is_empty()
            && chat.saved_cursor.is_some()
            && self.saved_page(query).is_some_and(|page| {
                page.rows
                    .iter()
                    .any(|row| Some(&row.id) == chat.agent.session.as_ref())
            })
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
                    && (project_match
                        || chat.label().to_lowercase().contains(&query)
                        || chat.prompt_preview(&query).is_some()
                        || self.saved_hit(chat, &query))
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
        self.check_disk();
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
        #[cfg(all(feature = "voice-local", not(axio_apple_voice)))]
        crate::local::exclude_project(&project.root);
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
                entries.push((relative_name(&path), ty.is_dir()))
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
    pub fn create_file(&mut self, name: &str) -> io::Result<()> {
        let path = Path::new(name);
        if self.root.as_os_str().is_empty()
            || name.len() > 4096
            || name.trim() != name
            || !visible(path)
            || relative_name(path) != name
            || !name.split('/').all(crate::disk::windows_name)
        {
            return Err(problem("Use a visible project path such as src/notes.txt."));
        }
        let folder = path.parent().ok_or_else(|| problem("Enter a file name."))?;
        let parent = self.root.join(folder);
        if !parent.is_dir() || parent.canonicalize()? != parent {
            return Err(problem("Choose an existing folder inside this project."));
        }
        if self.buffers.contains_key(name) {
            return Err(problem("That file already has an open tab."));
        }
        // Exclusive creation is the only write. Never truncate a file that appeared while typing.
        drop(crate::disk::create(&self.root.join(path))?);
        self.stale = true;
        self.select(name)?;
        self.review = false;
        self.work.expanded = false;
        self.dock = Some(Dock::Editor);
        let _ = self.browse(folder);
        Ok(())
    }
    pub fn select(&mut self, name: &str) -> io::Result<()> {
        if self.root.as_os_str().is_empty() {
            return Err(problem("Open a project first."));
        }
        if self.buffers.get(name).is_some_and(Buffer::dirty) {
            self.active = Some(name.into());
            self.check_disk();
            return Ok(());
        }
        if let Err(error) = self.load(name) {
            // A previously opened file can disappear. Its last good buffer
            // must stay reachable for copying or closing, even when clean.
            let Some(buffer) = self.buffers.get_mut(name) else {
                return Err(error);
            };
            buffer.conflict = Some(Conflict::Unavailable);
        }
        self.activate_file(name);
        Ok(())
    }
    pub(super) fn activate_file(&mut self, name: &str) {
        if !self.tabs.iter().any(|tab| tab == name) {
            self.tabs.push(name.into());
            self.closed.retain(|tab| tab != name);
        }
        self.active = Some(name.into());
    }
    pub fn adjacent(&self, forward: bool) -> Option<&str> {
        let active = self.active.as_ref()?;
        let i = self.tabs.iter().position(|tab| tab == active)?;
        let len = self.tabs.len();
        Some(&self.tabs[(i + if forward { 1 } else { len - 1 }) % len])
    }
    pub fn close_file(&mut self) -> io::Result<()> {
        let active = self
            .active
            .as_ref()
            .ok_or_else(|| problem("No open file."))?;
        if self.current().is_some_and(Buffer::dirty) {
            return Err(problem(
                "Save or reload this file before closing it. Hide the pane to keep your edits.",
            ));
        }
        let i = self.tabs.iter().position(|tab| tab == active).unwrap();
        self.buffers.remove(active);
        self.closed.push(self.tabs.remove(i));
        if self.closed.len() > 32 {
            self.closed.remove(0);
        }
        self.active = self.tabs.get(i).or_else(|| self.tabs.last()).cloned();
        self.check_disk();
        self.review = false;
        self.dock = Some(if self.active.is_some() {
            Dock::Editor
        } else {
            Dock::Files
        });
        Ok(())
    }
    fn load(&mut self, name: &str) -> io::Result<()> {
        let text = read_text(&regular(&self.root, name)?)?;
        self.install_text(name, text);
        Ok(())
    }
    pub(super) fn install_text(&mut self, name: &str, text: String) {
        self.buffers.insert(
            name.into(),
            Buffer {
                recovered_base: None,
                conflict: None,
                original: text.clone(),
                text,
            },
        );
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
    // Never swap out a live editor on activation. A changed version is
    // available for review until the owner reloads it explicitly.
    pub fn check_disk(&mut self) -> bool {
        let Some(name) = self.active.as_ref() else {
            return false;
        };
        let Some(buffer) = self.buffers.get_mut(name) else {
            return false;
        };
        let next = match regular(&self.root, name).and_then(|path| read_text(&path)) {
            Ok(text)
                if buffer
                    .recovered_base
                    .as_ref()
                    .is_some_and(|base| *base == crate::drafts::fingerprint(text.as_bytes())) =>
            {
                buffer.original = text;
                buffer.recovered_base = None;
                None
            }
            Ok(text) if buffer.recovered_base.is_none() && text == buffer.original => None,
            Ok(text) => Some(Conflict::Changed(text)),
            Err(_) => Some(Conflict::Unavailable),
        };
        if next == buffer.conflict {
            return false;
        }
        buffer.conflict = next;
        true
    }
    pub fn save(&mut self) -> io::Result<()> {
        self.check_disk();
        if self.current().is_some_and(|b| b.conflict.is_some()) {
            return Err(problem(CONFLICT));
        }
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
        if !crate::disk::single(&path, &meta) || meta.permissions().readonly() {
            return Err(problem("Read-only or linked file. Use Save copy instead."));
        }
        // Stage next to the destination so a failed write cannot truncate it.
        let temp = path.with_file_name(format!(
            ".axio-{}-{}.tmp",
            std::process::id(),
            crate::drafts::fingerprint(name.as_bytes())
        ));
        let mut out = crate::disk::create(&temp)?;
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
    let mut out = crate::disk::create(path)?;
    if let Err(e) = out.write_all(text.as_bytes()).and_then(|_| out.sync_all()) {
        let _ = fs::remove_file(path);
        return Err(e);
    }
    Ok(())
}

// The view's text is the selectable content. Neither Find nor Copy sees
// a change marker, even when the source itself starts with "+ " or "- ".
pub struct Review {
    pub text: String,
    // One ASCII tag per logical line. Bit 7 denotes a missing line ending.
    pub marks: Vec<u8>,
}

pub const NO_EOL: u8 = 0x80;

fn review_lines(s: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (i, c) in s.match_indices(['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}']) {
        if c == "\r" && s[i + 1..].starts_with('\n') {
            continue;
        }
        let end = i + c.len();
        lines.push(&s[start..end]);
        start = end;
    }
    if start < s.len() {
        lines.push(&s[start..]);
    }
    lines
}

pub fn diff(original: &str, working: &str) -> Review {
    let rows = crate::changes::line_edits(&review_lines(original), &review_lines(working));
    let mut text = String::new();
    let mut marks = Vec::with_capacity(rows.len());
    for (tag, line) in rows {
        if marks.last().is_some_and(|mark| mark & NO_EOL != 0) {
            text.push('\n');
        }
        text.push_str(line);
        let ended = line.ends_with(['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}']);
        marks.push(if ended { tag } else { tag | NO_EOL });
    }
    Review { text, marks }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn file_tabs_keep_open_order_wrap_and_cannot_discard_edits() {
        let root = fixture();
        let mut p = Project::open(&root).unwrap();
        assert!(p.adjacent(true).is_none());
        p.select("src/clock.rs").unwrap();
        p.edit("new 🐚".into());
        p.select("README.md").unwrap();
        assert!(p.select("missing").is_err());
        p.select("src/clock.rs").unwrap();
        assert_eq!(p.tabs, ["src/clock.rs", "README.md"]);
        assert_eq!(p.adjacent(false), Some("README.md"));
        assert!(p.close_file().is_err());
        assert_eq!(p.current().unwrap().text, "new 🐚");
        p.select("README.md").unwrap();
        assert_eq!(p.adjacent(true), Some("src/clock.rs"));
        p.close_file().unwrap();
        assert_eq!(p.active.as_deref(), Some("src/clock.rs"));
        assert_eq!(p.current().unwrap().text, "new 🐚");
        assert_eq!(p.closed.last().unwrap(), "README.md");
        p.select("README.md").unwrap();
        assert!(p.closed.is_empty());
        p.close_file().unwrap();
        p.reload().unwrap();
        p.close_file().unwrap();
        assert!(p.tabs.is_empty() && p.active.is_none() && !p.editing());
        assert_eq!(
            fs::read_to_string(root.join("src/clock.rs")).unwrap(),
            "before"
        );
    }

    #[test]
    fn draft_recovery_only_opens_explicit_regular_text_copies() {
        let root = fixture();
        let path = root.join("saved.md");
        save_copy(&path, "Working draft 🌿\n").unwrap();
        assert_eq!(read_copy(&path).unwrap(), "Working draft 🌿\n");
        for name in [
            ".hidden.md",
            "keys.pem",
            "empty.txt",
            "binary.txt",
            "invalid.txt",
            "too-big.md",
            #[cfg(unix)]
            "alias.md",
            "src",
        ] {
            let file = root.join(name);
            match name {
                "src" => {}
                #[cfg(unix)]
                "alias.md" => std::os::unix::fs::symlink(&path, &file).unwrap(),
                "binary.txt" => fs::write(&file, [1, 0, 2]).unwrap(),
                "invalid.txt" => fs::write(&file, [255]).unwrap(),
                "empty.txt" => fs::write(&file, []).unwrap(),
                "too-big.md" => fs::File::create(&file).unwrap().set_len(LIMIT + 1).unwrap(),
                _ => fs::write(&file, "test").unwrap(),
            }
            assert!(read_copy(&file).is_err(), "{name}");
        }
    }

    #[test]
    fn external_edits_are_visible_before_save_and_never_replace_a_draft() {
        let root = fixture();
        let path = root.join("README.md");
        let mut p = Project::open(&root).unwrap();
        p.select("README.md").unwrap();
        fs::write(&path, "new disk").unwrap();
        p.check_disk();
        assert!(p.current().unwrap().conflict.is_some());
        assert!(
            p.save().is_err(),
            "a stale clean tab cannot report a successful save"
        );
        p.edit("mine".into());
        p.select("src/clock.rs").unwrap();
        fs::write(&path, "later disk").unwrap();
        p.select("README.md").unwrap();
        assert_eq!(p.current().unwrap().baseline(), "later disk");
        assert_eq!(p.current().unwrap().text, "mine");
        assert!(p.save().is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "later disk");
        fs::remove_file(&path).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("src/clock.rs"), &path).unwrap();
        p.check_disk();
        assert!(matches!(
            p.current().unwrap().conflict,
            Some(Conflict::Unavailable)
        ));
        assert_eq!(p.current().unwrap().baseline(), "read me");
        #[cfg(unix)]
        fs::remove_file(&path).unwrap();
        fs::write(&path, "read me").unwrap();
        p.check_disk();
        assert!(p.current().unwrap().conflict.is_none());
        p.save().unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "mine");
    }

    #[test]
    fn disappeared_clean_tab_stays_reachable_for_copy_or_close() {
        let root = fixture();
        let mut p = Project::open(&root).unwrap();
        p.select("README.md").unwrap();
        p.select("src/clock.rs").unwrap();
        fs::remove_file(root.join("README.md")).unwrap();
        p.select("README.md").unwrap();
        assert!(matches!(
            p.current().unwrap().conflict,
            Some(Conflict::Unavailable)
        ));
        assert_eq!(p.current().unwrap().text, "read me");
        p.close_file().unwrap();
        assert_eq!(p.active.as_deref(), Some("src/clock.rs"));
        assert!(p.select("README.md").is_err());
    }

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
        #[cfg(unix)]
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
fn independent_edits_keep_middle_lines_once() {
    let review = diff(
        "one\n+ literal\ntwo\n雪\nlast\n",
        "new\n+ literal\ntwo\n雪\nend\n",
    );
    assert_eq!(review.text, "one\nnew\n+ literal\ntwo\n雪\nlast\nend\n");
    assert_eq!(review.marks, b"-+   -+");
}

#[cfg(test)]
#[test]
fn diff_keeps_unchanged_suffix_and_reports_added_lines() {
    let review = diff("one\ntwo\nthree\n", "one\n2\n2b\nthree\n");
    assert_eq!(review.text, "one\ntwo\n2\n2b\nthree\n");
    assert_eq!(review.marks, b" -++ ");
}

#[cfg(test)]
#[test]
fn review_keeps_line_endings_and_marks_missing_newlines_outside_the_source() {
    let review = diff("a\r\nb\rc\u{2028}d\u{85}old", "a\r\nb\rc\u{2028}d\u{85}new");
    assert_eq!(review.text, "a\r\nb\rc\u{2028}d\u{85}old\nnew");
    assert_eq!(&review.marks[..4], b"    ");
    assert_eq!(&review.marks[4..], [b'-' | NO_EOL, b'+' | NO_EOL]);
    assert_eq!(diff("", "\n").marks, b"+");
    assert_eq!(diff("x", "").marks, [b'-' | NO_EOL]);
    assert!(diff("", "").marks.is_empty());
    let review = diff("x\n- item", "x\n- item");
    assert_eq!(review.text, "x\n- item");
    assert_eq!(review.marks, [b' ', b' ' | NO_EOL]);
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
    #[cfg(unix)]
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
    let i = p.restore(
        row.clone(),
        vec![crate::saved::Part::Reply("first export".into())],
    );
    assert_eq!(p.selected, 0);
    assert_eq!(p.chat().note, "not sent");
    p.choose_chat(i);
    assert_eq!(p.chat().agent.session.as_deref(), Some("local-01"));
    assert_eq!(
        p.chat().transcript.as_ref().unwrap(),
        &[crate::saved::Part::Reply("first export".into())]
    );
    assert_eq!(p.chat().label(), "Night shift");
    p.chat_mut().note = "follow-up".into();
    assert_eq!(
        p.restore(row, vec![crate::saved::Part::Reply("second export".into())]),
        i
    );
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

#[test]
fn recall_and_search_only_use_questions_in_this_chat() {
    use crate::saved::Part::{Question, Reply};
    let mut p = Project::default();
    p.chat_mut().title = "Original".into();
    p.chat_mut().transcript = Some(vec![
        Question("Earlier ☃".into()),
        Reply("secret answer".into()),
        Question("Earlier ☃".into()),
        Question("  ".into()),
    ]);
    let mut answer = crate::agent::Answer::default();
    answer.prompt = "Later Δ".into();
    p.chat_mut().agent.history.push(answer);
    #[cfg(feature = "voice-local")]
    p.chat_mut().dialogue.begin(2, "Local", 0);
    assert_eq!(
        p.chat().prompts(),
        if cfg!(feature = "voice-local") {
            vec!["Earlier ☃", "Local", "Later Δ"]
        } else {
            vec!["Earlier ☃", "Later Δ"]
        }
    );
    p.new_chat();
    assert!(p.chat().prompts().is_empty());
    assert_eq!(p.matching("earlier ☃", false), vec![0]);
    assert_eq!(p.matching("later δ", false), vec![0]);
    assert!(p.matching("secret answer", false).is_empty());
}

#[test]
fn chat_search_shows_the_matching_prompt_in_context_without_answers() {
    let chat = Chat {
        transcript: Some(vec![
            crate::saved::Part::Question("An early note".into()),
            crate::saved::Part::Reply("Only in a reply".into()),
            crate::saved::Part::Question(
                "A long introduction 🌊 into the details\nFind TOPAZ island".into(),
            ),
        ]),
        ..Default::default()
    };
    assert!(chat.prompt_preview("").is_none());
    assert!(chat.prompt_preview("only in a reply").is_none());
    let snippet = chat.prompt_preview("topaz").unwrap();
    assert!(snippet.contains("TOPAZ island"));
    assert!(!snippet.contains('\n'));
    assert!(snippet.starts_with('…'));
    assert_eq!(snippet, "…Find TOPAZ island");
}
#[test]
fn editor_refuses_an_outside_hard_link_on_open_and_reload() {
    let root = fixture();
    let outside = fixture();
    let mut project = Project::open(&root).unwrap();
    project.select("README.md").unwrap();
    fs::remove_file(root.join("README.md")).unwrap();
    fs::hard_link(outside.join("src/clock.rs"), root.join("README.md")).unwrap();
    assert!(project.reload().is_err());
    assert_eq!(project.current().unwrap().text, "read me");
    let mut fresh = Project::open(&root).unwrap();
    assert!(fresh.select("README.md").is_err());
    assert!(fresh.buffers.is_empty());
}
#[test]
fn project_io_rejects_ambiguous_windows_names_and_multiple_links() {
    for name in ["key:secret", "aux.txt", "COM1", "CoM3.sh", "abc.", "foo "] {
        assert!(!crate::disk::windows_name(name));
        #[cfg(windows)]
        assert!(!visible(&Path::new("src").join(name)));
    }
    assert!(crate::disk::windows_name("花.txt"));
    let dir = fixture();
    let file = dir.join("README.md");
    assert!(crate::disk::single(&file, &file.metadata().unwrap()));
    fs::hard_link(&file, dir.join("other")).unwrap();
    assert!(!crate::disk::single(&file, &file.metadata().unwrap()));
}
pub(super) fn relative_name(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[test]
fn new_file_opens_in_the_editor_without_writing_existing_drafts() {
    let root = fixture();
    let mut p = Project::open(&root).unwrap();
    p.select("README.md").unwrap();
    p.edit("unsaved".into());
    p.create_file("src/の Notes.rs").unwrap();
    assert_eq!(p.tabs, ["README.md", "src/の Notes.rs"]);
    assert!(p.editing() && p.current().unwrap().text.is_empty() && !p.current().unwrap().dirty());
    assert_eq!(p.buffers["README.md"].text, "unsaved");
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "read me"
    );
    assert!(p.entries.iter().any(|(name, _)| name == "src/の Notes.rs"));
    p.edit("first".into());
    p.save().unwrap();
    assert_eq!(
        fs::read_to_string(root.join("src/の Notes.rs")).unwrap(),
        "first"
    );
    fs::remove_file(root.join("src/の Notes.rs")).unwrap();
    assert!(p.create_file("src/の Notes.rs").is_err());
    assert!(!root.join("src/の Notes.rs").exists());
}

#[test]
fn new_file_rejects_existing_hidden_linked_missing_or_ambiguous_destinations() {
    let root = fixture();
    let outside = fixture();
    let mut p = Project::open(&root).unwrap();
    for name in [
        "",
        "   ",
        "README.md",
        "src//double",
        "nested/missing",
        "src/.hidden",
        "src/../escape",
        ".git/config",
        "/abs",
        "src/bad\nname",
        "C:/outside",
        "src/stream:target",
    ] {
        assert!(p.create_file(name).is_err(), "{name:?}");
        assert!(p.tabs.is_empty());
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&*outside, root.join("alias")).unwrap();
        assert!(p.create_file("alias/escaped").is_err());
    }
    assert!(!outside.join("escaped").exists());
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "read me"
    );
    assert!(!root.join("nested").exists());
    assert!(Project::default().create_file("without-a-project").is_err());
}

#[test]
fn older_saved_prompts_can_be_revealed_without_turning_replies_into_prompts() {
    use crate::saved::Part::*;
    let mut chat = Chat {
        transcript: Some(
            (0..205)
                .flat_map(|i| {
                    [
                        Question(format!("Question {i} ☃")),
                        Reply(format!("Reply {i}")),
                    ]
                })
                .collect(),
        ),
        ..Default::default()
    };
    assert_eq!(chat.saved_start(), 210);
    assert!(chat.prompt_preview("question 3 ☃").is_some());
    assert!(chat.prompt_preview("reply 3").is_none());
    assert!(!chat.earlier(1));
    assert!(chat.earlier(210));
    assert_eq!(chat.saved_start(), 10);
    assert!(!chat.earlier(210));
    chat.reveal_prompt("question 3 ☃");
    assert_eq!(chat.saved_start(), 0);
    assert!(!chat.earlier(0));
    assert_eq!(chat.prompts().last().copied(), Some("Question 204 ☃"));
}
