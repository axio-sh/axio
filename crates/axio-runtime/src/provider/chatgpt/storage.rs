//! Serialize rotations and seal each snapshot with a data-directory key.
//! An existing snapshot determines where its key lives, across releases.
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::time::Instant;

use super::*;
use crate::session::storage::{self, Access};
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};

const FILE: &str = "chatgpt.bin";
const PRIVATE_KEY: &str = "chatgpt.key";
// Existing snapshots begin with a random nonce. Bind the new format to
// a different authenticated label as well as a different encryption key.
const LOCAL: &[u8] = b"axio-chatgpt-file-v1\0";
const LIMIT: usize = 2 * 1024 * 1024;
const DAMAGED: &str = "Could not open the protected ChatGPT account file. Check the data folder and credential store.";
const WRITE: &str = "Could not save ChatGPT accounts in the data folder and credential store.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Storage {
    System,
    File,
}

impl Storage {
    // System uses a private file on Linux and Credential Manager on Windows.
    const INITIAL: Self = if cfg!(target_os = "macos") {
        Self::File
    } else {
        Self::System
    };

    fn detect(bytes: &[u8]) -> Self {
        if bytes.starts_with(LOCAL) {
            Self::File
        } else {
            Self::System
        }
    }

    fn aad(self) -> Aad<&'static [u8]> {
        Aad::from(match self {
            Self::System => FILE.as_bytes(),
            Self::File => LOCAL,
        })
    }
}

pub(super) struct Locked {
    storage: Storage,
    _lock: File,
    folder: PathBuf,
    key: LessSafeKey,
    pub data: Accounts,
}

impl Store {
    /// Report only the format, without unlocking an account.
    #[cfg(any(target_os = "macos", test))]
    pub fn storage(&self) -> Result<Storage> {
        Ok(self.saved_storage()?.unwrap_or(Storage::INITIAL))
    }

    fn saved_storage(&self) -> Result<Option<Storage>> {
        let mut header = [0; LOCAL.len()];
        match storage::open(&self.folder.join(FILE), Access::Read) {
            Ok(mut file) => {
                file.read_exact(&mut header).map_err(|_| DAMAGED)?;
                Ok(Some(Storage::detect(&header)))
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(_) => Err(DAMAGED),
        }
    }

    /// Change protection only on explicit local request. The account
    /// replacement is the commit point. Until then the old key still works.
    #[cfg(any(target_os = "macos", test))]
    pub fn set_storage(&self, target: Storage, cancel: &Cancel) -> Result<()> {
        let lock = self.acquire(cancel)?;
        let Some(bytes) = self.snapshot()? else {
            return self.create_locked(lock, target).map(drop);
        };
        let mut locked = self.open_locked(lock, bytes)?;
        if locked.storage == target {
            return Ok(());
        }
        if cancel.is_cancelled() {
            return Err(CANCELLED);
        }
        locked.key = self.new_key(target)?;
        locked.storage = target;
        self.save_with_new_key(&locked)?;
        if target == Storage::System {
            fs::remove_file(self.folder.join(PRIVATE_KEY))
                .and_then(|_| storage::sync_directory(&self.folder))
                .map_err(|_| "Keychain is active, but Axio could not confirm removal of the old local key.")?;
        }
        Ok(())
    }

    fn save_with_new_key(&self, locked: &Locked) -> Result<()> {
        if let Err(error) = locked.save() {
            // A failed directory sync can follow a successful rename.
            // Only discard a new file key if no snapshot relies on it.
            if locked.storage == Storage::File
                && matches!(self.saved_storage(), Ok(None | Some(Storage::System)))
            {
                let _ = fs::remove_file(self.folder.join(PRIVATE_KEY));
            }
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn read(&self) -> Result<Option<Accounts>> {
        match fs::symlink_metadata(self.folder.join(FILE)) {
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(_) => Err(DAMAGED),
            Ok(_) => self.lock(&Cancel::new()).map(|locked| Some(locked.data)),
        }
    }

    pub(super) fn lock(&self, cancel: &Cancel) -> Result<Locked> {
        let lock = self.acquire(cancel)?;
        self.open_locked(lock, self.snapshot()?.ok_or(LOGIN)?)
    }

    pub(super) fn begin_login(&self, cancel: &Cancel, number: Option<usize>) -> Result<Locked> {
        let lock = self.acquire(cancel)?;
        match self.snapshot()? {
            Some(bytes) => self.open_locked(lock, bytes),
            None if matches!(number, Some(1..)) => Err(MISSING),
            None => self.create_locked(lock, Storage::INITIAL),
        }
    }

    fn acquire(&self, cancel: &Cancel) -> Result<File> {
        storage::directory(&self.folder, true).map_err(|_| WRITE)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = fs::symlink_metadata(&self.folder).map_err(|_| DAMAGED)?;
            // SAFETY: geteuid takes no arguments and has no preconditions.
            if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
                return Err(DAMAGED);
            }
        }
        let lock =
            storage::open(&self.folder.join("chatgpt.lock"), Access::Lock).map_err(|_| WRITE)?;
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if cancel.is_cancelled() {
                return Err(CANCELLED);
            }
            match lock.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25))
                }
                _ => return Err("ChatGPT accounts are busy. Try again shortly."),
            }
        }
        Ok(lock)
    }

    fn snapshot(&self) -> Result<Option<Vec<u8>>> {
        let file = match storage::open(&self.folder.join(FILE), Access::Read) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(DAMAGED),
        };
        let mut bytes = Vec::new();
        file.take(LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| DAMAGED)?;
        if !(28..=LIMIT).contains(&bytes.len()) {
            return Err(DAMAGED);
        }
        Ok(Some(bytes))
    }

    fn create_locked(&self, lock: File, storage: Storage) -> Result<Locked> {
        let data = Accounts {
            revision: 0,
            host: host_id()?,
            active: None,
            profiles: Vec::new(),
        };
        let locked = self.locked(lock, storage, self.new_key(storage)?, data);
        // Persist the host and storage choice before opening the browser.
        self.save_with_new_key(&locked)?;
        Ok(locked)
    }

    fn open_locked(&self, lock: File, mut bytes: Vec<u8>) -> Result<Locked> {
        let storage = Storage::detect(&bytes);
        let (key, bytes) = match storage {
            Storage::System => (self.unlock(true)?, bytes.as_mut_slice()),
            Storage::File => {
                let body = &mut bytes[LOCAL.len()..];
                if body.len() < 28 {
                    return Err(DAMAGED);
                }
                (self.file_key()?, body)
            }
        };
        let (nonce, body) = bytes.split_at_mut(12);
        let plain = key
            .open_in_place(
                Nonce::try_assume_unique_for_key(nonce).map_err(|_| DAMAGED)?,
                storage.aad(),
                body,
            )
            .map_err(|_| DAMAGED)?;
        let data = serde_json::from_slice(plain).map_err(|_| DAMAGED)?;
        Ok(self.locked(lock, storage, key, data))
    }

    fn locked(&self, lock: File, storage: Storage, key: LessSafeKey, data: Accounts) -> Locked {
        if storage == Storage::System
            && let Some(cache) = &self.unlocked
        {
            cache.get_or_init(|| key.clone());
        }
        Locked {
            storage,
            _lock: lock,
            folder: self.folder.clone(),
            key,
            data,
        }
    }

    fn file_key(&self) -> Result<LessSafeKey> {
        if !cfg!(any(target_os = "macos", test)) {
            return Err(DAMAGED);
        }
        let mut file =
            storage::open(&self.folder.join(PRIVATE_KEY), Access::Read).map_err(|_| DAMAGED)?;
        let meta = file.metadata().map_err(|_| DAMAGED)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            // SAFETY: geteuid takes no arguments and has no preconditions.
            if meta.uid() != unsafe { libc::geteuid() }
                || meta.mode() & 0o077 != 0
                || meta.nlink() != 1
            {
                return Err(DAMAGED);
            }
        }
        let mut bytes = [0; 32];
        if meta.len() != 32 {
            return Err(DAMAGED);
        }
        file.read_exact(&mut bytes).map_err(|_| DAMAGED)?;
        cipher(&bytes)
    }

    fn new_key(&self, target: Storage) -> Result<LessSafeKey> {
        match target {
            Storage::System => self.unlock(false),
            Storage::File => {
                let material = random::<32>()?;
                let key = cipher(&material)?;
                let path = self.folder.join(PRIVATE_KEY);
                let mut file =
                    storage::open(&path, Access::New).map_err(|err| match err.kind() {
                        ErrorKind::AlreadyExists => {
                            "A ChatGPT key file already exists. Axio left it unchanged."
                        }
                        _ => WRITE,
                    })?;
                let saved = file
                    .write_all(&material)
                    .and_then(|_| file.sync_all())
                    .and_then(|_| storage::sync_directory(&self.folder));
                if saved.is_err() {
                    drop(file);
                    let _ = fs::remove_file(path);
                    return Err(WRITE);
                }
                Ok(key)
            }
        }
    }

    fn unlock(&self, existing: bool) -> Result<LessSafeKey> {
        if existing && let Some(key) = self.unlocked.as_deref().and_then(OnceLock::get) {
            return Ok(key.clone());
        }
        let material = match self.keys.plan_key().map_err(|_| DAMAGED)? {
            Some(value) => B64.decode(value).map_err(|_| DAMAGED)?,
            None if existing => return Err(DAMAGED),
            None => {
                let key = random::<32>()?;
                self.keys
                    .save_plan_key(&B64.encode(key))
                    .map_err(|_| WRITE)?;
                key.to_vec()
            }
        };
        cipher(&material)
    }
}

fn cipher(material: &[u8]) -> Result<LessSafeKey> {
    Ok(LessSafeKey::new(
        UnboundKey::new(&aead::AES_256_GCM, material).map_err(|_| DAMAGED)?,
    ))
}

impl Locked {
    pub fn clear(&mut self, index: usize) -> Result<()> {
        self.data.profiles[index].grant = None;
        self.data.profiles[index].models.clear();
        if self.data.active == Some(index) {
            self.data.active = None;
        }
        self.data.revision += 1;
        self.save()
    }

    pub fn save(&self) -> Result<()> {
        let nonce = random::<12>()?;
        let mut bytes = serde_json::to_vec(&self.data).map_err(|_| WRITE)?;
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                self.storage.aad(),
                &mut bytes,
            )
            .map_err(|_| WRITE)?;
        let header = match self.storage {
            Storage::System => &[][..],
            Storage::File => LOCAL,
        };
        if header.len() + bytes.len() + nonce.len() > LIMIT {
            return Err(WRITE);
        }
        replace_snapshot(&self.folder, &[header, &nonce, &bytes])
    }
}

fn replace_snapshot(folder: &Path, parts: &[&[u8]]) -> Result<()> {
    let temp = folder.join(format!("{FILE}.{}.tmp", storage::new_id()));
    let mut file = storage::open(&temp, Access::New).map_err(|_| WRITE)?;
    let saved = (|| {
        for part in parts {
            file.write_all(part)?;
        }
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, folder.join(FILE))?;
        storage::sync_directory(folder)
    })();
    if saved.is_err() {
        let _ = fs::remove_file(temp);
    }
    saved.map_err(|_| WRITE)
}
