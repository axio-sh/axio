use super::*;

const LIMIT: usize = 80;
const BUDGET: usize = 32 * 1024 * 1024;

#[cfg(axio_appkit)]
unsafe extern "C" {
    fn axio_matching_lines(
        text: *const u8,
        len: usize,
        query: *const u8,
        size: usize,
        offsets: *mut usize,
        capacity: usize,
    ) -> usize;
}

#[derive(Clone)]
pub struct Hit {
    root: PathBuf,
    pub path: String,
    pub line: usize,
    pub preview: String,
    stamp: String,
}
impl Hit {
    fn valid(&self, root: &Path, text: &str) -> bool {
        self.root == root && self.stamp == drafts::fingerprint(text.as_bytes())
    }
}

struct Scan {
    root: PathBuf,
    edits: BTreeMap<String, Option<String>>,
    left: usize,
}

impl Scan {
    fn new(p: &Project) -> Self {
        let mut left = BUDGET;
        let edits = p
            .buffers
            .iter()
            .filter(|(_, b)| b.dirty())
            .map(|(name, b)| {
                let text = if b.text.len() <= left && b.text.len() <= 1024 * 1024 {
                    left -= b.text.len();
                    Some(b.text.clone())
                } else {
                    None
                };
                (name.clone(), text)
            })
            .collect();
        Self {
            root: p.root.clone(),
            edits,
            left,
        }
    }
    fn run(mut self, query: &str, cancelled: impl Fn() -> bool) -> (Vec<Hit>, bool) {
        let mut hits = Vec::new();
        if query.is_empty() || cancelled() {
            return (hits, false);
        }
        let (paths, mut partial) = files(&self.root, &cancelled);
        let data = drafts::data_dir().ok().and_then(|p| p.canonicalize().ok());
        let names = self
            .edits
            .keys()
            .chain(paths.iter().filter(|name| !self.edits.contains_key(*name)));
        for name in names {
            if cancelled() {
                return (vec![], true);
            }
            if drafts::sensitive_path(name)
                || data
                    .as_ref()
                    .is_some_and(|dir| self.root.join(name).starts_with(dir))
            {
                continue;
            }
            let content;
            let text = match self.edits.get(name) {
                Some(Some(text)) => text,
                Some(None) => {
                    partial = true;
                    continue;
                }
                None => {
                    let Ok(file) = project::regular(&self.root, name) else {
                        partial = true;
                        continue;
                    };
                    let Ok(meta) = file.symlink_metadata() else {
                        partial = true;
                        continue;
                    };
                    if !crate::disk::single(&file, &meta) || meta.len() > 1024 * 1024 {
                        partial = true;
                        continue;
                    }
                    if meta.len() > self.left as u64 {
                        partial = true;
                        break;
                    }
                    self.left -= meta.len() as usize;
                    let Ok(text) = project::read_text(&file) else {
                        partial = true;
                        continue;
                    };
                    content = text;
                    &content
                }
            };
            let mut offsets = [0; LIMIT + 1];
            // The native matcher borrows both UTF-8 slices synchronously.
            #[cfg(not(axio_appkit))]
            let count = crate::portable::matching_lines(
                text,
                query,
                &mut offsets[..LIMIT + 1 - hits.len()],
            );
            #[cfg(axio_appkit)]
            let count = unsafe {
                axio_matching_lines(
                    text.as_ptr(),
                    text.len(),
                    query.as_ptr(),
                    query.len(),
                    offsets.as_mut_ptr(),
                    LIMIT + 1 - hits.len(),
                )
            };
            if count == 0 {
                continue;
            }
            let stamp = drafts::fingerprint(text.as_bytes());
            let mut chars = text.char_indices().peekable();
            let (mut start, mut line, mut pos) = (0, 1, 0);
            for offset in &offsets[..count] {
                if hits.len() == LIMIT {
                    return (hits, true);
                }
                let mut cr = false;
                while pos < *offset
                    && let Some((i, c)) = chars.next()
                {
                    pos += c.len_utf16();
                    if newline(c) {
                        if !(c == '\n' && cr) {
                            line += 1;
                        }
                        start = i + c.len_utf8();
                    }
                    cr = c == '\r';
                }
                let at = chars.peek().map_or(text.len(), |(i, _)| *i);
                let first = text[start..at]
                    .char_indices()
                    .rev()
                    .nth(26)
                    .map_or(start, |(i, _)| start + i);
                let snippet: String = text[first..]
                    .chars()
                    .take_while(|c| !newline(*c))
                    .take(100)
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect();
                let preview = format!("{}{}", if first > start { "…" } else { "" }, snippet.trim());
                hits.push(Hit {
                    root: self.root.clone(),
                    path: name.clone(),
                    line,
                    preview,
                    stamp: stamp.clone(),
                });
            }
        }
        (hits, partial)
    }
}

fn newline(c: char) -> bool {
    matches!(c, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

impl Axio {
    pub(super) fn search_files(&mut self, cx: &mut Context<Self>) {
        let query = self.field.text();
        let picker = self.picker.as_mut().unwrap();
        if picker.query.as_ref() == Some(&query) {
            return;
        }
        picker.entries.clear();
        picker.matches.clear();
        picker.selected = 0;
        picker.total = 0;
        picker.partial = false;
        picker.scroll.scroll_to_item(0);
        picker.loading = None;
        picker.query = Some(query.clone());
        if !valid_query(&query) {
            return;
        }
        let lease = Arc::new(());
        let owner = Arc::downgrade(&lease);
        picker.loading = Some(lease);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(180))
                .await;
            if owner.strong_count() == 0 {
                return;
            }
            let Ok(scan) = this.update(cx, |app, _| Scan::new(app.project())) else {
                return;
            };
            let worker = owner.clone();
            let (hits, partial) = cx
                .background_executor()
                .spawn(async move { scan.run(&query, || worker.strong_count() == 0) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if owner.strong_count() == 0 {
                    return;
                }
                let Some(picker) = &mut app.picker else {
                    return;
                };
                picker.entries = hits
                    .into_iter()
                    .map(|hit| {
                        Entry::new(
                            format!("{}:{} · {}", hit.path, hit.line, hit.preview),
                            "",
                            Command::OpenHit(hit),
                        )
                    })
                    .collect();
                picker.total = picker.entries.len();
                picker.matches = (0..picker.total).collect();
                picker.partial = partial;
                picker.loading = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_hit(&mut self, hit: Hit, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.project().root != hit.root {
            return;
        }
        if let Err(error) = self.project_mut().select(&hit.path) {
            self.fail(error.to_string());
            return;
        }
        self.work_mut().expanded = false;
        self.project_mut().dock = Some(Dock::Editor);
        self.project_mut().review = false;
        self.display(window, cx);
        let buffer = self.project().current().unwrap();
        if !hit.valid(&self.project().root, &buffer.text) || !self.document.jump(hit.line) {
            self.tell("The file changed. Search again to update matches.");
            return;
        }
        self.find = Some(find::Surface::Document);
        self.find_box.set(query, 6, 0, "", cx);
        self.update_find(1);
    }
}

pub(super) fn valid_query(q: &str) -> bool {
    !q.trim().is_empty() && q.len() <= 1024 && !q.contains(newline)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::fixture;
    use std::fs;

    #[test]
    fn matches_edited_buffers_before_disk_and_uses_native_line_numbers() {
        let root = fixture();
        let mut p = Project::open(&root).unwrap();
        fs::write(root.join("README.md"), "Café\nold").unwrap();
        fs::write(root.join("other"), "🍃\r\nNo\rCafe\u{301}\u{2028}CAFÉ café").unwrap();
        p.select("README.md").unwrap();
        p.edit("edited Café".into());
        let (rows, partial) = Scan::new(&p).run("café", || false);
        assert!(!partial);
        assert_eq!(rows.len(), 3);
        assert_eq!((&*rows[0].path, rows[0].line), ("README.md", 1));
        assert!(rows[0].preview.contains("edited"));
        assert_eq!((rows[1].line, rows[2].line), (3, 4));
        assert!(rows[1].valid(&p.root, "🍃\r\nNo\rCafe\u{301}\u{2028}CAFÉ café"));
        assert!(!rows[1].valid(&p.root, "changed"));
        p.edit("unsaved".into());
        assert_eq!(Scan::new(&p).run("café", || false).0.len(), 2);
        assert!(Scan::new(&p).run("🍃", || true).0.is_empty());
    }

    #[test]
    fn never_follows_links_or_searches_binary_sensitive_or_hidden_files() {
        let root = fixture();
        let other = fixture();
        let p = Project::open(&root).unwrap();
        for name in [".hidden", "credentials.txt", "sample.pem", "id_ed25519"] {
            fs::write(root.join(name), "needle").unwrap();
        }
        fs::write(root.join("binary"), "needle\0").unwrap();
        fs::write(other.join("text"), "needle").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(other.join("text"), root.join("link")).unwrap();
        fs::hard_link(other.join("text"), root.join("hard-link")).unwrap();
        fs::create_dir(root.join("target")).unwrap();
        fs::write(root.join("target/ignored"), "needle").unwrap();
        assert!(Scan::new(&p).run("needle", || false).0.is_empty());
        fs::write(root.join("long"), "needle\n".repeat(110)).unwrap();
        let (rows, partial) = Scan::new(&p).run("needle", || false);
        assert_eq!(rows.len(), 80);
        assert!(partial);
        assert_eq!(rows.last().unwrap().line, 80);
    }
}
