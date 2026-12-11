use super::{Attention, Category, InvalidFile, MAX_ENTRIES, Recovery, Store, ThreadState};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const VERSION: u64 = 1;
pub(super) const MAX_BYTES: usize = 4 * 1024 * 1024;

impl Store {
    /// Reads a snapshot, returning a warning and an empty store after moving
    /// an invalid file aside. I/O failures, including a failed move, are
    /// returned to the caller.
    pub fn load(path: &Path) -> io::Result<(Self, Option<Recovery>)> {
        match fs::symlink_metadata(path) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok((Self::default(), None));
            }
            Err(error) => return Err(error),
        }
        let _lock = lock(path)?;
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() => {}
            Ok(_) => return Err(io::Error::other("organization path is not a regular file")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok((Self::default(), None));
            }
            Err(error) => return Err(error),
        }
        match read(File::open(path)?)? {
            Ok(store) => Ok((store, None)),
            Err(reason) => {
                let (preserved_at, reserved) = unique_file(path, "invalid")?;
                drop(reserved);
                fs::rename(path, &preserved_at).inspect_err(|_| {
                    let _ = fs::remove_file(&preserved_at);
                })?;
                sync_parent(&preserved_at)?;
                Ok((
                    Self::default(),
                    Some(Recovery {
                        reason,
                        preserved_at,
                    }),
                ))
            }
        }
    }

    /// Saves a whole snapshot into an existing directory. Writers to the
    /// same path are last-writer-wins by rename order. The lock serializes
    /// publication and recovery, so recovery cannot move a writer's new file.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let (temp_path, temp) = unique_file(path, "tmp")?;
        let result = (|| {
            let mut output = BufWriter::new(Capped {
                file: temp,
                remaining: MAX_BYTES,
            });
            serde_json::to_writer(&mut output, &encode(self))?;
            output.flush()?;
            let file = &output.get_ref().file;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(0o600))?;
            }
            file.sync_all()?;
            drop(output);
            let _lock = lock(path)?;
            fs::rename(&temp_path, path)?;
            sync_parent(path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp_path);
        }
        result
    }
}

fn read(file: File) -> io::Result<Result<Store, InvalidFile>> {
    if file.metadata()?.len() > MAX_BYTES as u64 {
        return Ok(Err(InvalidFile::TooLarge));
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES {
        return Ok(Err(InvalidFile::TooLarge));
    }
    Ok(decode(&bytes))
}

fn lock(path: &Path) -> io::Result<File> {
    let file = private_options()
        .create(true)
        .truncate(false)
        .open(suffixed(path, ".lock"))?;
    file.lock()?;
    Ok(file)
}

fn private_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    name.into()
}

fn unique_file(path: &Path, purpose: &str) -> io::Result<(PathBuf, File)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let suffix = format!(
            ".{purpose}.{}.{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let candidate = suffixed(path, &suffix);
        match private_options().create_new(true).open(&candidate) {
            Ok(file) => return Ok((candidate, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}

#[cfg(unix)]
fn sync_parent(path: &Path) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    File::open(parent)?.sync_all()
}

#[cfg(not(unix))]
fn sync_parent(_: &Path) -> io::Result<()> {
    Ok(())
}

struct Capped {
    file: File,
    remaining: usize,
}

impl Write for Capped {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.remaining {
            return Err(io::Error::other("organization file exceeds 4 MiB"));
        }
        let written = self.file.write(bytes)?;
        self.remaining -= written;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

fn encode(store: &Store) -> Value {
    let categories: Vec<_> = store
        .categories
        .values()
        .map(|category| {
            json!({
                "id": category.id,
                "name": category.name,
                "parent": category.parent,
                "order": category.order,
            })
        })
        .collect();
    let threads: Vec<_> = store
        .threads
        .iter()
        .map(|(path, state)| {
            json!({
                "path": encode_path(path),
                "pinned": state.pinned,
                "archived": state.archived,
                "category": state.category,
                "order": state.order,
                "attention": match state.attention {
                    Attention::Quiet => "quiet",
                    Attention::UnreadResult => "unread_result",
                    Attention::NeedsYou => "needs_you",
                    Attention::Failed => "failed",
                },
                "settled": state.settled,
                "snoozed_until": state.snoozed_until,
            })
        })
        .collect();
    json!({
        "version": VERSION,
        "next_category_id": store.next_category_id,
        "categories": categories,
        "threads": threads,
    })
}

fn decode(bytes: &[u8]) -> Result<Store, InvalidFile> {
    use InvalidFile::Malformed;
    let value: Value = serde_json::from_slice(bytes).map_err(|_| Malformed)?;
    let version = value["version"].as_u64().ok_or(Malformed)?;
    if version != VERSION {
        return Err(InvalidFile::UnsupportedVersion(version));
    }

    let categories = value["categories"].as_array().ok_or(Malformed)?;
    let threads = value["threads"].as_array().ok_or(Malformed)?;
    if categories.len() + threads.len() > MAX_ENTRIES {
        return Err(InvalidFile::TooManyEntries);
    }

    let next_category_id = value["next_category_id"]
        .as_u64()
        .filter(|&id| id > 0)
        .ok_or(Malformed)?;
    let mut store = Store {
        next_category_id,
        ..Store::default()
    };
    for value in categories {
        let category = Category {
            id: value["id"]
                .as_u64()
                .filter(|&id| id > 0 && id < next_category_id)
                .ok_or(Malformed)?,
            name: value["name"].as_str().ok_or(Malformed)?.to_owned(),
            parent: optional_number(value, "parent")?,
            order: number_u32(&value["order"])?,
        };
        if store.categories.insert(category.id, category).is_some() {
            return Err(Malformed);
        }
    }
    for category in store.categories.values() {
        store.check_parent(category.parent).map_err(|_| Malformed)?;
    }
    for value in threads {
        let category = optional_number(value, "category")?;
        if category.is_some_and(|id| !store.categories.contains_key(&id)) {
            return Err(Malformed);
        }
        let state = ThreadState {
            pinned: value["pinned"].as_bool().ok_or(Malformed)?,
            archived: value["archived"].as_bool().ok_or(Malformed)?,
            category,
            order: optional_number(value, "order")?
                .map(u32::try_from)
                .transpose()
                .map_err(|_| Malformed)?,
            attention: match value["attention"].as_str() {
                Some("quiet") => Attention::Quiet,
                Some("unread_result") => Attention::UnreadResult,
                Some("needs_you") => Attention::NeedsYou,
                Some("failed") => Attention::Failed,
                _ => return Err(Malformed),
            },
            settled: value["settled"].as_bool().ok_or(Malformed)?,
            snoozed_until: optional_number(value, "snoozed_until")?,
        };
        if store
            .threads
            .insert(decode_path(&value["path"])?, state)
            .is_some()
        {
            return Err(Malformed);
        }
    }
    Ok(store)
}

fn optional_number(value: &Value, key: &str) -> Result<Option<u64>, InvalidFile> {
    match value.get(key) {
        Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_u64().map(Some).ok_or(InvalidFile::Malformed),
        _ => Err(InvalidFile::Malformed),
    }
}

fn number_u32(value: &Value) -> Result<u32, InvalidFile> {
    value
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or(InvalidFile::Malformed)
}

// Paths normally serialize as strings. The platform form keeps paths that
// cannot be represented in Unicode distinct, just as the sidebar does.
fn encode_path(path: &Path) -> Value {
    if let Some(text) = path.to_str() {
        return json!(text);
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        json!({"unix": path.as_os_str().as_bytes()})
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        json!({"windows": path.as_os_str().encode_wide().collect::<Vec<_>>()})
    }
}

fn decode_path(value: &Value) -> Result<PathBuf, InvalidFile> {
    if let Some(text) = value.as_str() {
        return Ok(text.into());
    }
    #[cfg(unix)]
    let path = {
        use std::os::unix::ffi::OsStringExt;
        serde_json::from_value(value["unix"].clone()).map(OsString::from_vec)
    };
    #[cfg(windows)]
    let path = {
        use std::os::windows::ffi::OsStringExt;
        serde_json::from_value::<Vec<u16>>(value["windows"].clone())
            .map(|units| OsString::from_wide(&units))
    };
    path.map(PathBuf::from).map_err(|_| InvalidFile::Malformed)
}
