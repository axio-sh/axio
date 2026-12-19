// Recovery is a lease for one project and window. Chat organization uses
// a separate opt-in and lease. Nothing here can run an agent or save a project file.
use crate::project::{self, Buffer, Project};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
#[cfg(windows)]
mod windows;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

mod chats;
pub use chats::Organization;
mod controls;
mod layout;
use layout::Layout;
pub use layout::Panes;
#[cfg(test)]
mod tests;

const TTL: u64 = 7 * 24 * 3600;
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_DISK: u64 = 26 * 1024 * 1024;
const MAX_COUNT: usize = 128;

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn fingerprint(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let mut out = String::with_capacity(64);
    for b in Sha256::digest(bytes) {
        write!(out, "{b:02x}").unwrap();
    }
    out
}

fn reject() -> io::Error {
    io::Error::other("Cannot use this recovery folder or its contents.")
}

pub(super) fn data_dir() -> io::Result<PathBuf> {
    let from_env = |s: &str| {
        std::env::var_os(s)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(path) = from_env("AXIO_DIR") {
        return path.is_absolute().then_some(path).ok_or_else(reject);
    }
    #[cfg(windows)]
    {
        Ok(from_env("LOCALAPPDATA")
            .filter(|v| v.is_absolute())
            .ok_or_else(reject)?
            .join("axio"))
    }
    #[cfg(unix)]
    {
        Ok(from_env("XDG_DATA_HOME")
            .filter(|p| p.is_absolute())
            .or_else(|| {
                from_env("HOME")
                    .filter(|p| p.is_absolute())
                    .map(|p| p.join(".local/share"))
            })
            .ok_or_else(reject)?
            .join("axio"))
    }
}

#[cfg(windows)]
fn private(meta: &fs::Metadata, _mask: u32) -> bool {
    crate::disk::plain(meta)
}
#[cfg(unix)]
fn private(meta: &fs::Metadata, mask: u32) -> bool {
    meta.uid() == unsafe { libc::geteuid() } && meta.mode() & mask == 0
}

fn safe_file(path: &Path, meta: &fs::Metadata) -> bool {
    crate::disk::single(path, meta) && private(meta, 0o077)
}

#[derive(Clone, Copy)]
struct Location(&'static str, &'static str);
const DRAFT_FILE: Location = Location("desktop/drafts", "drafts.json");
const CHAT_FILE: Location = Location("desktop/chats", "chats.json");

impl Location {
    fn path(self, data: &Path, root: &Path) -> PathBuf {
        data.join(self.0)
            .join(fingerprint(root.as_os_str().as_encoded_bytes()))
            .join(self.1)
    }
    fn available(self, data: &Path, root: &Path) -> bool {
        let path = self.path(data, root);
        path.symlink_metadata().is_ok() || path.with_file_name("pending").symlink_metadata().is_ok()
    }
}

pub(super) fn data_root() -> Option<PathBuf> {
    data_dir()
        .ok()
        .map(|path| path.canonicalize().unwrap_or(path))
}

pub fn sensitive_path(path: &str) -> bool {
    for part in path.to_ascii_lowercase().split('/') {
        // A source file such as token.rs is often ordinary project code.
        let (stem, extension) = part.split_once('.').unwrap_or((part, ""));
        if matches!(
            stem,
            "password"
                | "passwords"
                | "passwd"
                | "secret"
                | "secrets"
                | "token"
                | "tokens"
                | "private_key"
                | "private-key"
                | "api_key"
                | "api-key"
                | "apikey"
                | "kubeconfig"
        ) && matches!(
            extension,
            "" | "txt"
                | "json"
                | "yaml"
                | "yml"
                | "toml"
                | "csv"
                | "ini"
                | "conf"
                | "xml"
                | "dat"
                | "bak"
        ) {
            return true;
        }
        if [
            "id_rsa",
            "id_dsa",
            "id_ecdsa",
            "id_ed25519",
            "credentials",
            "secrets.",
            "passwords.",
            "auth.json",
            "env.",
        ]
        .iter()
        .any(|s| part.starts_with(s))
            || [".key", ".pem", ".pfx", ".p12", ".jks", ".keystore", ".env"]
                .iter()
                .any(|s| part.ends_with(s))
        {
            return true;
        }
    }
    false
}

pub(super) fn sensitive(key: &str, text: &str) -> bool {
    if key.strip_prefix("f:").is_some_and(sensitive_path) || text.contains('\0') {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    [
        "-----begin ",
        "bearer ",
        "github_pat_",
        "ghp_",
        "akia",
        "xoxb-",
        "xoxp-",
    ]
    .iter()
    .any(|s| lower.contains(s))
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .any(|s| s.starts_with("sk-"))
        || lower.split_inclusive(['=', ':']).any(|part| {
            if !part.ends_with(['=', ':']) {
                return false;
            }
            let name = part[..part.len() - 1]
                .trim_end_matches([' ', '\t', '"', '\''])
                .rsplit(|c: char| !c.is_ascii_alphanumeric() && !"_-. ".contains(c))
                .next()
                .unwrap_or_default();
            [
                "password",
                "passwd",
                "passphrase",
                "token",
                "secret",
                "api_key",
                "api key",
                "apikey",
                "api-key",
                "authorization",
                "private_key",
                "access_key",
                "cookie",
                "pwd",
            ]
            .iter()
            .any(|s| name.contains(s))
        })
        || text
            .split(|c: char| !c.is_ascii_alphanumeric() && !"_-+/=".contains(c))
            .any(|s| {
                s.len() >= 32
                    || (s.len() >= 20
                        && s.contains(|c: char| c.is_ascii_digit())
                        && s.contains(|c: char| c.is_ascii_alphabetic()))
            })
}

#[derive(Clone, PartialEq)]
struct Draft {
    text: String,
    base: Option<String>,
}
impl Draft {
    fn valid(&self, key: &str) -> bool {
        match &self.base {
            None => {
                key.strip_prefix("p:")
                    .and_then(|n| n.parse::<usize>().ok())
                    .is_some()
                    && !self.text.is_empty()
                    && self.text.len() <= 65536
            }
            Some(base) => {
                key.strip_prefix("f:").is_some_and(|name| {
                    name.len() <= 4096
                        && project::visible(Path::new(name))
                        && Path::new(name).components().collect::<PathBuf>().to_str() == Some(name)
                }) && self.text.len() <= 1024 * 1024
                    && base.len() == 64
                    && base.bytes().all(|b| b.is_ascii_hexdigit())
            }
        }
    }
}

#[derive(Default, PartialEq)]
struct Batch {
    edits: BTreeMap<String, Draft>,
    skipped: usize,
    layout: Option<Layout>,
}
impl Batch {
    fn collect(project: &Project) -> Self {
        let mut batch = Self {
            layout: Layout::collect(project),
            ..Self::default()
        };
        let mut budget = MAX_BYTES;
        let mut add = |key: String, text: &str, base: Option<String>| {
            if text.len() > budget || batch.edits.len() >= MAX_COUNT {
                batch.skipped += 1;
                return;
            }
            let draft = Draft {
                text: text.to_owned(),
                base,
            };
            if !draft.valid(&key) {
                batch.skipped += 1;
                return;
            }
            budget -= text.len();
            batch.edits.insert(key, draft);
        };
        for (i, chat) in project.work.chats.iter().enumerate() {
            if !chat.note.is_empty() {
                add(format!("p:{i}"), &chat.note, None);
            } else if let Some(text) = chat.agent.pending_prompt() {
                add(format!("p:{i}"), text, None);
            }
        }
        for (name, b) in &project.buffers {
            if b.dirty() {
                add(
                    format!("f:{name}"),
                    &b.text,
                    Some(
                        b.recovered_base
                            .clone()
                            .unwrap_or_else(|| fingerprint(b.original.as_bytes())),
                    ),
                );
            }
        }
        batch
    }
}

pub struct Recovery {
    store: Arc<Mutex<Store>>,
    pub label: &'static str,
}

#[derive(PartialEq)]
struct Version {
    dev: u64,
    inode: u64,
    modified: SystemTime,
    size: u64,
}
impl Version {
    fn read(path: &Path, meta: &fs::Metadata) -> io::Result<Self> {
        if !safe_file(path, meta) {
            return Err(reject());
        }
        #[cfg(unix)]
        let (dev, inode) = (meta.dev(), meta.ino());
        #[cfg(windows)]
        let (dev, inode, _) = crate::disk::info(&crate::disk::read(path)?)?;
        Ok(Self {
            dev,
            inode,
            modified: meta.modified()?,
            size: meta.len(),
        })
    }
}

struct Store {
    version: Option<Version>,
    layout: Option<(Layout, u64)>,
    expired_layout: Option<Layout>,
    layout_enabled: bool,
    path: PathBuf,
    directory: File,
    #[cfg(windows)]
    _lease: File,
    entries: BTreeMap<String, (Draft, u64)>,
    // A still-open draft must not come back to life on the tick after expiry.
    expired: BTreeMap<String, String>,
    closed: bool,
}

#[cfg(unix)]
impl Drop for Store {
    fn drop(&mut self) {
        // A concurrently starting child can keep a duplicate until exec.
        // Release our flock now so an immediate reopen can take the lease.
        let _ = self.directory.unlock();
    }
}

impl Store {
    fn available(data: &Path, root: &Path) -> bool {
        DRAFT_FILE.available(data, root)
    }

    fn lock(data: &Path, root: &Path) -> io::Result<Self> {
        Self::lock_at(data, root, DRAFT_FILE)
    }

    fn lock_at(data: &Path, root: &Path, location: Location) -> io::Result<Self> {
        if !data.is_absolute()
            || !root.is_absolute()
            || data
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(reject());
        }
        let nearest = data
            .ancestors()
            .find(|p| p.symlink_metadata().is_ok())
            .ok_or_else(reject)?;
        let resolved = nearest
            .canonicalize()?
            .join(data.strip_prefix(nearest).map_err(|_| reject())?);
        if resolved.starts_with(root) || root.starts_with(resolved.join("desktop")) {
            return Err(reject());
        }
        let mut dir = location.path(data, root);
        dir.pop();
        for p in [data, &data.join("desktop"), &data.join(location.0), &dir] {
            if !p.try_exists()? {
                let mut b = fs::DirBuilder::new();
                #[cfg(unix)]
                b.mode(0o700);
                b.recursive(p == data).create(p)?;
            }
            let meta = p.symlink_metadata()?;
            if !meta.is_dir()
                || !private(&meta, if p == data { 0o022 } else { 0o077 })
                || p.canonicalize()?.starts_with(root)
            {
                return Err(reject());
            }
        }
        #[cfg(windows)]
        let (lock, lease) = windows::lock(&dir)?;
        #[cfg(unix)]
        let lock = File::open(&dir)?;
        #[cfg(unix)]
        lock.try_lock()
            .map_err(|_| io::Error::other("Another window is using these drafts."))?;
        let path = dir.canonicalize()?.join(location.1);
        let store = Self {
            path,
            directory: lock,
            #[cfg(windows)]
            _lease: lease,
            version: None,
            layout: None,
            expired_layout: None,
            layout_enabled: false,
            entries: BTreeMap::new(),
            expired: BTreeMap::new(),
            closed: false,
        };
        store.remove("pending")?;
        Ok(store)
    }

    fn document(&mut self, cap: u64) -> io::Result<Option<Value>> {
        let file = match crate::disk::read(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        let meta = file.metadata()?;
        if !safe_file(&self.path, &meta) || meta.len() > cap {
            return Err(reject());
        }
        self.version = Some(Version::read(&self.path, &meta)?);
        let mut raw = Vec::with_capacity(meta.len() as usize);
        file.take(cap + 1).read_to_end(&mut raw)?;
        if raw.len() as u64 != meta.len() {
            return Err(reject());
        }
        #[cfg(windows)]
        let raw = windows::protect(raw, false)?;
        let doc: Value = serde_json::from_slice(&raw)?;
        if doc["version"] != 1 || doc["project"] != self.id() {
            return Err(reject());
        }
        Ok(Some(doc))
    }

    fn open(data: &Path, root: &Path, now: u64) -> io::Result<Self> {
        let mut s = Self::lock(data, root)?;
        let Some(doc) = s.document(MAX_DISK)? else {
            return Ok(s);
        };
        let rows = doc["edits"].as_object().ok_or_else(reject)?;
        if rows.len() > MAX_COUNT {
            return Err(reject());
        }
        let mut total = 0;
        for (key, row) in rows {
            let text = row["text"].as_str().ok_or_else(reject)?.to_owned();
            total += text.len();
            let time = row["changed"].as_u64().ok_or_else(reject)?;
            let base = if row["base"].is_null() {
                None
            } else {
                Some(row["base"].as_str().ok_or_else(reject)?.to_owned())
            };
            let edit = Draft { text, base };
            if !edit.valid(key) || total > MAX_BYTES || time > now {
                return Err(reject());
            }
            if now - time < TTL && !sensitive(key, &edit.text) {
                s.entries.insert(key.clone(), (edit, time));
            }
        }
        s.layout = Layout::read(&doc["layout"], now);
        if rows.len() != s.entries.len()
            || (s.layout.is_none() && (rows.is_empty() || !doc["layout"].is_null()))
        {
            s.version = s.write(&s.entries, s.layout.as_ref())?;
        }
        Ok(s)
    }
    fn id(&self) -> &str {
        self.path
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
    }

    fn sync_directory(&self) -> io::Result<()> {
        #[cfg(unix)]
        {
            self.directory.sync_all()
        }
        #[cfg(windows)]
        {
            self.validate()
        }
    }
    fn validate(&self) -> io::Result<()> {
        let dir = self.path.parent().unwrap();
        let meta = dir.symlink_metadata()?;
        #[cfg(unix)]
        let same = {
            let lock = self.directory.metadata()?;
            meta.ino() == lock.ino() && meta.dev() == lock.dev()
        };
        #[cfg(windows)]
        let same =
            crate::disk::info(&self.directory)? == crate::disk::info(&crate::disk::read(dir)?)?;
        if self.closed
            || !meta.is_dir()
            || !private(&meta, 0o077)
            || !same
            || dir.canonicalize()? != dir
        {
            return Err(reject());
        }
        Ok(())
    }
    fn remove(&self, name: &str) -> io::Result<()> {
        self.validate()?;
        let path = self.path.with_file_name(name);
        match path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Ok(meta) if safe_file(&path, &meta) => {
                fs::remove_file(path)?;
                self.sync_directory()
            }
            _ => Err(reject()),
        }
    }
    fn preflight_erase(&self) -> io::Result<()> {
        self.validate()?;
        match self.path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Ok(m) if safe_file(&self.path, &m) => Ok(()),
            _ => Err(reject()),
        }
    }
    fn erase(&mut self) -> io::Result<()> {
        self.remove(
            self.path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(reject)?,
        )?;
        self.closed = true;
        self.entries.clear();
        Ok(())
    }
    fn unchanged(&self) -> io::Result<()> {
        self.validate()?;
        let disk = match self.path.symlink_metadata() {
            Ok(m) => Some(Version::read(&self.path, &m)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            _ => return Err(reject()),
        };
        if self.version != disk {
            return Err(reject());
        }
        Ok(())
    }
    fn write(
        &self,
        entries: &BTreeMap<String, (Draft, u64)>,
        layout: Option<&(Layout, u64)>,
    ) -> io::Result<Option<Version>> {
        self.unchanged()?;
        if entries.is_empty() && layout.is_none() {
            if self.version.is_some() {
                fs::remove_file(&self.path)?;
                self.sync_directory()?;
            }
            return Ok(None);
        }
        let edits: serde_json::Map<_, _> = entries
            .iter()
            .map(|(k, (d, t))| (k.clone(), json!({"changed":t,"text":d.text,"base":d.base})))
            .collect();
        let mut doc = json!({"version":1,"project":self.id(),"edits":edits});
        if let Some((state, time)) = layout {
            doc["layout"] = json!({"state":state.json(),"changed":time});
        }
        self.replace(&doc, MAX_DISK)
    }
    fn replace(&self, doc: &Value, cap: u64) -> io::Result<Option<Version>> {
        self.unchanged()?;
        let bytes = serde_json::to_vec(doc)?;
        #[cfg(windows)]
        let bytes = windows::protect(bytes, true)?;
        if bytes.len() as u64 > cap {
            return Err(reject());
        }
        let temp = self.path.with_file_name("pending");
        let mut out = crate::disk::create(&temp)?;
        let result = (|| {
            out.write_all(&bytes)?;
            out.sync_all()?;
            self.unchanged()?;
            fs::rename(&temp, &self.path)?;
            self.sync_directory()?;
            Ok(Some(Version::read(&self.path, &out.metadata()?)?))
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }
    #[cfg(test)]
    fn save(&mut self, p: &Project, now: u64) -> io::Result<usize> {
        self.update(Batch::collect(p), now)
    }
    // A worker may hold a snapshot from before a change to the user's consent.
    fn accepts(&self, batch: &Batch) -> bool {
        self.layout_enabled == batch.layout.is_some()
    }
    fn update(&mut self, batch: Batch, now: u64) -> io::Result<usize> {
        self.unchanged()?;
        let mut skipped = batch.skipped;
        let mut entries = BTreeMap::new();
        self.expired.retain(|k, _| batch.edits.contains_key(k));
        for (key, edit) in batch.edits {
            let prior = self.entries.get(&key).filter(|(old, _)| *old == edit);
            let time = prior.map_or(now, |(_, t)| *t);
            if now.saturating_sub(time) >= TTL
                || self
                    .expired
                    .get(&key)
                    .is_some_and(|f| *f == fingerprint(edit.text.as_bytes()))
            {
                self.expired.insert(key, fingerprint(edit.text.as_bytes()));
                skipped += 1;
            } else if prior.is_none() && sensitive(&key, &edit.text) {
                skipped += 1;
            } else {
                self.expired.remove(&key);
                entries.insert(key, (edit, time));
            }
        }
        let layout = batch.layout.and_then(|state| {
            let time = self
                .layout
                .as_ref()
                .filter(|(old, _)| *old == state)
                .map_or(now, |(_, t)| *t);
            if now.saturating_sub(time) >= TTL || self.expired_layout.as_ref() == Some(&state) {
                self.expired_layout = Some(state);
                None
            } else {
                self.expired_layout = None;
                Some((state, time))
            }
        });
        if entries != self.entries || layout != self.layout {
            self.version = self.write(&entries, layout.as_ref())?;
            self.layout = layout;
            self.entries = entries;
        }
        Ok(skipped)
    }
    fn restore(&mut self, p: &mut Project) -> io::Result<usize> {
        if fingerprint(p.root.as_os_str().as_encoded_bytes()) != self.id()
            || self
                .entries
                .keys()
                .filter_map(|k| k.strip_prefix("f:"))
                .any(|name| p.buffers.get(name).is_some_and(Buffer::dirty))
        {
            return Err(io::Error::other(
                "Save conflicting edits before recovering this project.",
            ));
        }
        let mut chats = Vec::new();
        for (key, (edit, _)) in &self.entries {
            if let Some(name) = key.strip_prefix("f:") {
                if !p.tabs.iter().any(|n| n == name) {
                    p.tabs.push(name.into());
                }
                p.closed.retain(|n| n != name);
                p.buffers.insert(
                    name.into(),
                    Buffer {
                        original: String::new(),
                        recovered_base: edit.base.clone(),
                        text: edit.text.clone(),
                        conflict: None,
                    },
                );
                p.active = Some(name.into());
                p.check_disk();
                p.dock = Some(project::Dock::Editor);
                p.review = false;
            } else {
                chats.push(key.clone());
            }
        }
        chats.sort_by_key(|k| k[2..].parse::<usize>().unwrap());
        let records: Vec<_> = chats
            .iter()
            .map(|k| self.entries.remove(k).unwrap())
            .collect();
        for (edit, time) in records {
            p.new_chat();
            let chat = p.chat_mut();
            chat.note = edit.text.clone();
            chat.cursor = chat.note.encode_utf16().count();
            chat.title = format!("Recovered · {}", chat.label());
            self.entries
                .insert(format!("p:{}", p.selected), (edit, time));
        }
        Ok(self.entries.len())
    }
}
