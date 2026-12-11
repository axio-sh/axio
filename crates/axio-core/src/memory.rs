//! Reviewed local memory. Opening an Axio workspace never opens this store.

mod secrets;
#[cfg(test)]
mod tests;

use crate::{crypto, private::StoreDir};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::HashSet;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const VERSION: u32 = 1;
const MAX_ENTRIES: usize = 100;
const MAX_SCOPE_CHARS: usize = 8_000;
const MAX_ENTRY_CHARS: usize = 1_000;
const SCOPE_BYTES: u64 = 128 * 1024;
const TOMBSTONE_BYTES: u64 = 4 * 1024 * 1024;

pub struct Scope(Option<PathBuf>);

impl Scope {
    pub fn global() -> Self {
        Self(None)
    }

    pub fn project(root: &Path) -> Result<Self, String> {
        let root = root
            .canonicalize()
            .map_err(|e| format!("could not resolve project root: {e}"))?;
        if !root.is_dir() || root.to_str().is_none() {
            return Err("project root must be a directory with a UTF-8 path".into());
        }
        Ok(Self(Some(root)))
    }

    fn key(&self) -> String {
        match &self.0 {
            Some(root) => digest(root.as_os_str().as_encoded_bytes()),
            None => "global".into(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Provenance {
    Person,
    InteractiveSession {
        #[serde(skip_serializing_if = "Option::is_none")]
        session: Option<String>,
    },
    CompanionRun {
        #[serde(skip_serializing_if = "Option::is_none")]
        run: Option<String>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub id: String,
    pub text: String,
    pub created_ms: u64,
    pub updated_ms: u64,
    pub provenance: Provenance,
}

#[derive(Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub version: u32,
    pub revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_root: Option<PathBuf>,
    pub entries: Vec<Entry>,
}

impl Snapshot {
    fn empty(scope: &Scope) -> Self {
        Self {
            version: VERSION,
            revision: 0,
            project_root: scope.0.clone(),
            entries: Vec::new(),
        }
    }

    fn matches(&self, scope: &Scope) -> bool {
        let mut ids = HashSet::new();
        self.version == VERSION
            && self.revision > 0
            && self.project_root == scope.0
            && check_limits(&self.entries).is_ok()
            && self.entries.iter().all(|entry| {
                is_hex(&entry.id, 32)
                    && ids.insert(&entry.id)
                    && entry.created_ms <= entry.updated_ms
            })
    }
}

/// The planned shape for pending text. Only a future review flow may write or
/// apply a proposal, and approval must check the target revision.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub id: String,
    pub project_root: Option<PathBuf>,
    pub target_revision: u64,
    pub entry_id: Option<String>,
    pub text: String,
    pub created_ms: u64,
    pub provenance: Provenance,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Tombstones {
    version: u32,
    deleted: Vec<Tombstone>,
}

#[derive(Deserialize, Serialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Tombstone {
    scope: String,
    id: String,
    content_hash: String,
    provenance: Provenance,
}

pub struct Store<'a> {
    home: &'a Path,
}

impl<'a> Store<'a> {
    pub fn new(home: &'a Path) -> Self {
        Self { home }
    }

    pub fn read(&self, scope: &Scope) -> Result<Snapshot, String> {
        let Some(dir) = self.directory(false)? else {
            return Ok(Snapshot::empty(scope));
        };
        let files = ScopeFile::new(&dir, scope, false)?;
        files.read(scope)
    }

    pub fn add(&self, scope: &Scope, revision: u64, text: &str) -> Result<Entry, String> {
        check_text(text)?;
        self.change(scope, revision, |entries, _| {
            let id = random_id()?;
            let now = now_ms();
            let entry = Entry {
                id,
                text: text.into(),
                created_ms: now,
                updated_ms: now,
                provenance: Provenance::Person,
            };
            entries.push(entry.clone());
            Ok(entry)
        })
    }

    pub fn edit(&self, scope: &Scope, revision: u64, id: &str, text: &str) -> Result<(), String> {
        check_text(text)?;
        self.change(scope, revision, |entries, _| {
            let index = entry_index(entries, id)?;
            let entry = &mut entries[index];
            entry.text = text.into();
            entry.updated_ms = now_ms().max(entry.updated_ms);
            entry.provenance = Provenance::Person;
            Ok(())
        })
    }

    pub fn remove(&self, scope: &Scope, revision: u64, id: &str) -> Result<(), String> {
        self.change(scope, revision, |entries, deleted| {
            let index = entry_index(entries, id)?;
            deleted.push(entries.remove(index));
            Ok(())
        })
    }

    pub fn delete_all(&self, scope: &Scope, revision: u64) -> Result<usize, String> {
        self.change(scope, revision, |entries, deleted| {
            *deleted = std::mem::take(entries);
            Ok(deleted.len())
        })
    }

    /// The future proposal writer must check this hash under the store lock.
    /// A person can still choose to add the same text again themselves.
    pub fn was_deleted(&self, scope: &Scope, text: &str) -> Result<bool, String> {
        let Some(dir) = self.directory(false)? else {
            return Ok(false);
        };
        let scope = scope.key();
        let content_hash = digest(text.as_bytes());
        Ok(Tombstones::read(&dir)?
            .deleted
            .iter()
            .any(|t| t.scope == scope && t.content_hash == content_hash))
    }

    fn directory(&self, create: bool) -> Result<Option<StoreDir>, String> {
        missing(StoreDir::home(self.home, create).and_then(|home| home.child("memory", create)))
            .map_err(|e| format!("memory directory: {e}"))
    }

    fn change<T>(
        &self,
        scope: &Scope,
        revision: u64,
        update: impl FnOnce(&mut Vec<Entry>, &mut Vec<Entry>) -> Result<T, String>,
    ) -> Result<T, String> {
        let dir = self
            .directory(true)?
            .ok_or("memory directory disappeared")?;
        let _lock = dir.lock().map_err(|e| format!("memory lock: {e}"))?;
        let files = ScopeFile::new(&dir, scope, true)?;
        let mut snapshot = files.read(scope)?;
        if revision != snapshot.revision {
            return Err("memory revision changed; list the scope and try again".into());
        }
        let mut deleted = Vec::new();
        let result = update(&mut snapshot.entries, &mut deleted)?;
        if snapshot.entries.is_empty() && deleted.is_empty() {
            return Ok(result);
        }
        check_limits(&snapshot.entries)?;
        snapshot.revision = revision.checked_add(1).ok_or("memory revision exhausted")?;
        let bytes = json_bytes(&snapshot, SCOPE_BYTES, &files.name)?;
        if !deleted.is_empty() {
            // Record deletions first. If replacement of the scope fails, a
            // retry can reuse these markers without losing the live entries.
            let mut tombstones = Tombstones::read(&dir)?;
            tombstones.record(scope, deleted);
            let bytes = json_bytes(&tombstones, TOMBSTONE_BYTES, "tombstones.json")?;
            replace(&dir, "tombstones.json", &bytes)?;
        }
        replace(
            files
                .directory()
                .ok_or("memory scope directory disappeared")?,
            &files.name,
            &bytes,
        )?;
        Ok(result)
    }
}

struct ScopeFile<'a> {
    store: &'a StoreDir,
    project: Option<StoreDir>,
    name: String,
}

impl<'a> ScopeFile<'a> {
    fn new(store: &'a StoreDir, scope: &Scope, create: bool) -> Result<Self, String> {
        let project = if scope.0.is_some() {
            missing(store.child("projects", create)).map_err(|e| format!("memory projects: {e}"))?
        } else {
            None
        };
        Ok(Self {
            store,
            project,
            name: format!("{}.json", scope.key()),
        })
    }

    fn directory(&self) -> Option<&StoreDir> {
        if self.name == "global.json" {
            Some(self.store)
        } else {
            self.project.as_ref()
        }
    }

    fn read(&self, scope: &Scope) -> Result<Snapshot, String> {
        let Some(dir) = self.directory() else {
            return Ok(Snapshot::empty(scope));
        };
        match read_json::<Snapshot>(dir, &self.name, SCOPE_BYTES)? {
            Some(snapshot) if snapshot.matches(scope) => Ok(snapshot),
            Some(_) => Err(invalid(&self.name)),
            None => Ok(Snapshot::empty(scope)),
        }
    }
}

impl Tombstones {
    fn read(dir: &StoreDir) -> Result<Self, String> {
        let name = "tombstones.json";
        let Some(tombstones) = read_json::<Self>(dir, name, TOMBSTONE_BYTES)? else {
            return Ok(Self {
                version: VERSION,
                deleted: Vec::new(),
            });
        };
        if tombstones.version != VERSION
            || tombstones.deleted.iter().any(|t| {
                !is_hex(&t.id, 32)
                    || !is_hex(&t.content_hash, 64)
                    || (t.scope != "global" && !is_hex(&t.scope, 64))
            })
        {
            return Err(invalid(name));
        }
        Ok(tombstones)
    }

    fn record(&mut self, scope: &Scope, deleted: Vec<Entry>) {
        let scope = scope.key();
        for entry in deleted {
            let tombstone = Tombstone {
                scope: scope.clone(),
                id: entry.id,
                content_hash: digest(entry.text.as_bytes()),
                provenance: entry.provenance,
            };
            if !self.deleted.contains(&tombstone) {
                self.deleted.push(tombstone);
            }
        }
    }
}

fn entry_index(entries: &[Entry], id: &str) -> Result<usize, String> {
    entries
        .iter()
        .position(|entry| entry.id == id)
        .ok_or_else(|| "memory entry not found in this scope".into())
}

fn check_text(text: &str) -> Result<(), String> {
    entry_chars(text)?;
    if let Some(rule) = secrets::rule(text) {
        return Err(format!(
            "memory refused text matching a {rule} rule; use Axio's auth or secret store"
        ));
    }
    Ok(())
}

fn entry_chars(text: &str) -> Result<usize, String> {
    if text.trim().is_empty() {
        return Err("memory text is empty".into());
    }
    let chars = text.chars().take(MAX_ENTRY_CHARS + 1).count();
    if chars > MAX_ENTRY_CHARS {
        return Err(format!(
            "memory entries may contain at most {MAX_ENTRY_CHARS} characters"
        ));
    }
    Ok(chars)
}

fn check_limits(entries: &[Entry]) -> Result<(), String> {
    if entries.len() > MAX_ENTRIES {
        return Err(format!(
            "a memory scope may contain at most {MAX_ENTRIES} entries"
        ));
    }
    let mut chars = 0;
    for entry in entries {
        chars += entry_chars(&entry.text)?;
    }
    if chars > MAX_SCOPE_CHARS {
        return Err(format!(
            "a memory scope may contain at most {MAX_SCOPE_CHARS} characters"
        ));
    }
    Ok(())
}

fn read_json<T: DeserializeOwned>(
    dir: &StoreDir,
    name: &str,
    cap: u64,
) -> Result<Option<T>, String> {
    let io_error = |e| format!("memory {name}: {e}");
    let Some(file) = missing(dir.read(name)).map_err(io_error)? else {
        return Ok(None);
    };
    let len = file.metadata().map_err(io_error)?.len();
    if len > cap {
        return Err(oversize(name));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > cap {
        return Err(oversize(name));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| invalid(name))
}

fn json_bytes(value: &impl Serialize, cap: u64, name: &str) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec(value).map_err(|_| invalid(name))?;
    bytes.push(b'\n');
    if bytes.len() as u64 > cap {
        return Err(oversize(name));
    }
    Ok(bytes)
}

fn replace(dir: &StoreDir, name: &str, bytes: &[u8]) -> Result<(), String> {
    dir.replace(name, bytes)
        .map_err(|e| format!("memory {name}: {e}"))
}

fn oversize(name: &str) -> String {
    format!("memory {name} is too large")
}

fn invalid(name: &str) -> String {
    format!("invalid memory file {name}; its contents were left as found")
}

fn missing<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        result => result.map(Some),
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn random_id() -> Result<String, String> {
    Ok(hex(&crypto::random(16)?))
}

fn digest(bytes: &[u8]) -> String {
    hex(&crypto::sha256(bytes))
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 15) as usize] as char);
    }
    out
}

fn is_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}
