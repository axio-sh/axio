use crate::job::Job;
use crate::run::{Run, State};
use axio_core::private;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};

pub const LEASE_MS: i64 = 120_000;
const VERSION: u32 = 1;
const CONFIG_MAX: u64 = 16 * 1024;
const JOBS_MAX: u64 = 1024 * 1024;
const RUNS_MAX: u64 = 16 * 1024 * 1024;
const LINE_MAX: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Timer {
    #[default]
    None,
    Launchd,
    SystemdUser,
    TaskScheduler,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuietHours {
    pub start_minute: u16,
    pub end_minute: u16,
}

impl QuietHours {
    pub fn contains(self, minute: u16) -> bool {
        if self.start_minute <= self.end_minute {
            (self.start_minute..self.end_minute).contains(&minute)
        } else {
            minute >= self.start_minute || minute < self.end_minute
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Config {
    version: u32,
    #[serde(default)]
    pub enabled: bool,
    #[serde(
        default,
        rename = "quietHours",
        skip_serializing_if = "Option::is_none"
    )]
    pub quiet_hours: Option<QuietHours>,
    #[serde(default)]
    pub timer: Timer,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: VERSION,
            enabled: false,
            quiet_hours: None,
            timer: Timer::None,
        }
    }
}

#[derive(Deserialize)]
struct Jobs {
    version: u32,
    jobs: Vec<Job>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Owner {
    pid: u32,
    refreshed_ms: i64,
}

pub struct Store {
    pub(crate) root: PathBuf,
}

pub struct Locked<'a> {
    store: &'a Store,
    pub recovered: bool,
    // The kernel guard only covers transactions. It prevents a stale contender
    // from removing another contender's new lease directory.
    _guard: File,
}

impl Store {
    pub fn new(home: &Path) -> Self {
        Self {
            root: home.join("dispatch"),
        }
    }

    fn healthy(&self) -> io::Result<()> {
        for path in [&self.root, &self.root.join("quarantine")] {
            match fs::symlink_metadata(path) {
                Ok(meta) if path == &self.root && meta.is_dir() => (),
                Ok(_) => return Err(invalid("dispatch directory is invalid or quarantined")),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    pub fn config(&self) -> io::Result<Config> {
        self.healthy()?;
        self.read_config()
    }

    fn read_config(&self) -> io::Result<Config> {
        let config =
            read_json::<Config>(&self.root.join("config.json"), CONFIG_MAX)?.unwrap_or_default();
        check_version(config.version)?;
        if config
            .quiet_hours
            .is_some_and(|q| q.start_minute >= 1440 || q.end_minute >= 1440)
        {
            return Err(invalid("invalid dispatch quiet hours"));
        }
        Ok(config)
    }

    pub fn jobs(&self) -> io::Result<Vec<Job>> {
        self.healthy()?;
        self.read_jobs()
    }

    pub fn runs(&self) -> io::Result<Vec<Run>> {
        self.healthy()?;
        self.read_runs()
    }

    fn read_jobs(&self) -> io::Result<Vec<Job>> {
        read_json::<Jobs>(&self.root.join("jobs.json"), JOBS_MAX).and_then(|doc| {
            let Some(doc) = doc else {
                return Ok(Vec::new());
            };
            check_version(doc.version)?;
            let mut ids = std::collections::HashSet::new();
            for job in &doc.jobs {
                job.validate()
                    .map_err(|_| invalid("invalid dispatch job"))?;
                if !ids.insert(job.id.as_str()) {
                    return Err(invalid("duplicate dispatch job id"));
                }
            }
            Ok(doc.jobs)
        })
    }

    fn read_runs(&self) -> io::Result<Vec<Run>> {
        read_bounded(&self.root.join("runs.jsonl"), RUNS_MAX).and_then(|bytes| {
            let bytes = bytes.unwrap_or_default();
            complete_lines(&bytes)
                .split_inclusive(|&byte| byte == b'\n')
                .map(|line| {
                    if line.len() > LINE_MAX + 1 {
                        return Err(invalid("dispatch run line exceeds size limit"));
                    }
                    serde_json::from_slice(line).map_err(|_| invalid("invalid dispatch run line"))
                })
                .collect()
        })
    }

    pub fn lock(&self, now: i64) -> io::Result<Option<Locked<'_>>> {
        self.healthy()?;
        private::dir(&self.root)?;
        let guard = options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join(".lock-guard"))?;
        match guard.try_lock() {
            Ok(()) => (),
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(e)) => return Err(e),
        }
        self.healthy()?;
        let dir = self.root.join("lock");
        let mut recovered = false;
        match create_dir(&dir) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let meta = fs::symlink_metadata(&dir)?;
                if !meta.is_dir() {
                    return Err(invalid("dispatch lock is not a directory"));
                }
                let refreshed = match read_json::<Owner>(&dir.join("owner.json"), CONFIG_MAX)? {
                    Some(owner) => owner.refreshed_ms,
                    // The previous process could have died between mkdir and rename.
                    None => crate::epoch_ms(meta.modified()?),
                };
                if now.saturating_sub(refreshed) <= LEASE_MS {
                    return Ok(None);
                }
                fs::remove_dir_all(&dir)?;
                create_dir(&dir)?;
                recovered = true;
            }
            Err(e) => return Err(e),
        }
        let lock = Locked {
            store: self,
            recovered,
            _guard: guard,
        };
        atomic_write(
            &dir.join("owner.json"),
            &serde_json::to_vec(&Owner {
                pid: std::process::id(),
                refreshed_ms: now,
            })?,
        )?;
        if recovered {
            lock.validate()?;
            let mut record = Run::new("", "", "", now, false)?;
            record.transition(
                State::LockRecovered,
                now,
                Some("expired dispatch lock recovered"),
            );
            lock.append(&record)?;
        }
        Ok(Some(lock))
    }

    pub fn home(&self) -> &Path {
        self.root
            .parent()
            .expect("dispatch is a subdirectory of home")
    }

    pub fn lock_held(&self) -> bool {
        self.root.join("lock").is_dir()
    }
}

impl Locked<'_> {
    pub fn validate(&self) -> io::Result<()> {
        self.config()?;
        self.jobs()?;
        self.runs()?;
        Ok(())
    }

    pub fn config(&self) -> io::Result<Config> {
        self.checked("config.json", self.store.read_config())
    }

    pub fn jobs(&self) -> io::Result<Vec<Job>> {
        self.checked("jobs.json", self.store.read_jobs())
    }

    pub fn runs(&self) -> io::Result<Vec<Run>> {
        self.checked("runs.jsonl", self.store.read_runs())
    }

    fn checked<T>(&self, name: &str, result: io::Result<T>) -> io::Result<T> {
        self.store.healthy()?;
        if matches!(&result, Err(e) if e.kind() == io::ErrorKind::InvalidData) {
            let dir = self.store.root.join("quarantine");
            create_dir(&dir)?;
            let entry = dir.join(name);
            create_dir(&entry)?;
            sync_dir(&self.store.root)?;
            sync_dir(&dir)?;
            fs::rename(self.store.root.join(name), entry.join("original"))?;
            sync_dir(&entry)?;
            sync_dir(&self.store.root)?;
            return Err(invalid(format!(
                "{name} moved to dispatch/quarantine/{name}/original"
            )));
        }
        result
    }

    pub fn write_config(&self, config: &Config) -> io::Result<()> {
        self.config()?;
        self.write("config.json", config, CONFIG_MAX)
    }

    pub fn write_jobs(&self, jobs: &[Job]) -> io::Result<()> {
        self.jobs()?;
        #[derive(Serialize)]
        struct Document<'a> {
            version: u32,
            jobs: &'a [Job],
        }
        self.write(
            "jobs.json",
            &Document {
                version: VERSION,
                jobs,
            },
            JOBS_MAX,
        )
    }

    fn write(&self, name: &str, doc: &impl Serialize, cap: u64) -> io::Result<()> {
        self.store.healthy()?;
        let data = serde_json::to_vec(doc)?;
        if data.len() as u64 > cap {
            return Err(invalid("dispatch document exceeds size limit"));
        }
        atomic_write(&self.store.root.join(name), &data)
    }

    pub(crate) fn append(&self, run: &Run) -> io::Result<()> {
        self.store.healthy()?;
        let mut line = serde_json::to_vec(run)?;
        if line.len() > LINE_MAX + 1 {
            return Err(invalid("dispatch run line exceeds size limit"));
        }
        line.push(b'\n');
        let path = self.store.root.join("runs.jsonl");
        let bytes = read_bounded(&path, RUNS_MAX)?.unwrap_or_default();
        let end = complete_lines(&bytes).len();
        if (end + line.len()) as u64 > RUNS_MAX {
            return Err(invalid("dispatch run journal is full"));
        }
        let mut file = options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        if end != bytes.len() {
            file.set_len(end as u64)?;
        }
        file.seek(io::SeekFrom::End(0))?;
        file.write_all(&line)?;
        file.sync_all()?;
        drop(file);
        sync_dir(&self.store.root)
    }
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.store.root.join("lock"));
    }
}

fn complete_lines(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(0, |i| i + 1);
    &bytes[..end]
}

fn check_version(found: u32) -> io::Result<()> {
    if found == VERSION {
        Ok(())
    } else {
        Err(invalid("unsupported dispatch document version"))
    }
}

fn read_json<T: DeserializeOwned>(path: &Path, cap: u64) -> io::Result<Option<T>> {
    read_bounded(path, cap)?
        .map(|bytes| {
            serde_json::from_slice(&bytes).map_err(|_| invalid("invalid dispatch document"))
        })
        .transpose()
}

fn read_bounded(path: &Path, cap: u64) -> io::Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() || meta.len() > cap => {
            return Err(invalid("dispatch file is irregular or exceeds size limit"));
        }
        Ok(_) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    }
    let file = options().read(true).open(path)?;
    let mut bytes = Vec::new();
    file.take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        return Err(invalid("dispatch file exceeds size limit"));
    }
    Ok(Some(bytes))
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn options() -> OpenOptions {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut opts = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    opts
}

fn create_dir(path: &Path) -> io::Result<()> {
    let mut options = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        options.mode(0o700);
    }
    options.create(path)
}

pub(crate) fn atomic_write(path: &Path, contents: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("dispatch file has no parent"))?;
    let nonce =
        axio_core::crypto::base64url(&axio_core::crypto::random(12).map_err(io::Error::other)?);
    let temp = parent.join(format!(".dispatch-{nonce}.tmp"));
    let mut file = options().create_new(true).write(true).open(&temp)?;
    let prepared = file.write_all(contents).and_then(|()| file.sync_all());
    drop(file);
    let renamed = prepared.and_then(|()| fs::rename(&temp, path));
    if renamed.is_err() {
        let _ = fs::remove_file(&temp);
    }
    renamed?;
    sync_dir(parent)
}

fn sync_dir(#[cfg_attr(not(unix), allow(unused_variables))] path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::Home;
    use std::fs;

    #[test]
    fn fresh_store_reads_off_without_creating_files() {
        let home = Home::new();
        let store = Store::new(&home.0);
        assert!(!store.config().unwrap().enabled);
        assert_eq!(store.config().unwrap().timer, Timer::None);
        assert!(!home.0.join("dispatch").exists());
    }

    #[test]
    fn lock_is_exclusive_and_recovers_an_expired_directory() {
        let home = Home::new();
        let store = Store::new(&home.0);
        let lock = store.lock(1).unwrap().unwrap();
        assert!(store.lock(2).unwrap().is_none());
        assert!(store.lock(LEASE_MS + 2).unwrap().is_none());
        drop(lock);
        // A dead process releases the kernel guard. Leave its directory as a fixture.
        let other = Home::new();
        let store = Store::new(&other.0);
        fs::create_dir_all(store.root.join("lock")).unwrap();
        fs::write(
            store.root.join("lock/owner.json"),
            br#"{"pid":1,"refreshedMs":1}"#,
        )
        .unwrap();
        assert!(store.lock(LEASE_MS).unwrap().is_none());
        assert!(store.lock(LEASE_MS + 2).unwrap().unwrap().recovered);
    }

    #[test]
    fn corrupt_files_are_quarantined_and_subsequent_writes_fail() {
        for (name, bad) in [
            ("config.json", b"{".to_vec()),
            ("jobs.json", br#"{"version":9,"jobs":[]}"#.to_vec()),
            ("runs.jsonl", b"bad\n".to_vec()),
            ("jobs.json", vec![b' '; JOBS_MAX as usize + 1]),
        ] {
            let home = Home::new();
            let store = Store::new(&home.0);
            let lock = store.lock(0).unwrap().unwrap();
            fs::write(store.root.join(name), &bad).unwrap();
            assert!(lock.validate().is_err(), "{name}");
            assert!(!store.root.join(name).exists());
            assert_eq!(
                fs::read(store.root.join("quarantine").join(name).join("original")).unwrap(),
                bad
            );
            assert!(lock.write_config(&Config::default()).is_err());
        }
    }

    #[test]
    fn direct_writes_quarantine_corrupt_input_before_replacing_it() {
        for name in ["config.json", "jobs.json"] {
            let home = Home::new();
            let store = Store::new(&home.0);
            let lock = store.lock(0).unwrap().unwrap();
            fs::write(store.root.join(name), b"corrupt").unwrap();
            let result = match name {
                "config.json" => lock.write_config(&Config::default()),
                _ => lock.write_jobs(&[]),
            };
            assert!(result.is_err(), "{name} was replaced");
            assert_eq!(
                fs::read(store.root.join("quarantine").join(name).join("original")).unwrap(),
                b"corrupt"
            );
        }
    }

    #[test]
    fn append_preserves_complete_lines_and_repairs_a_torn_tail() {
        let home = Home::new();
        let store = Store::new(&home.0);
        let lock = store.lock(0).unwrap().unwrap();
        let run = Run::new("job", "job:once", "hash", 0, false).unwrap();
        lock.append(&run).unwrap();
        let mut bytes = fs::read(store.root.join("runs.jsonl")).unwrap();
        let prefix = bytes.clone();
        bytes.extend(b"{broken");
        fs::write(store.root.join("runs.jsonl"), bytes).unwrap();
        assert_eq!(lock.runs().unwrap(), vec![run.clone()]);
        lock.append(&run).unwrap();
        assert_eq!(
            fs::read(store.root.join("runs.jsonl")).unwrap(),
            prefix.repeat(2)
        );
    }

    #[test]
    fn readers_see_only_complete_replacements() {
        let home = Home::new();
        let store = Store::new(&home.0);
        let jobs = store.root.join("jobs.json");
        let lock = store.lock(0).unwrap().unwrap();
        use crate::{
            job::Definition,
            time::{HostClock, Schedule},
        };
        let a = vec![
            Job::new(
                Definition::prompt("a".repeat(8192), Schedule::Once { at_ms: 0 }),
                &HostClock,
            )
            .unwrap(),
        ];
        let b = vec![
            Job::new(
                Definition::prompt("b".repeat(8192), Schedule::Once { at_ms: 0 }),
                &HostClock,
            )
            .unwrap(),
        ];
        lock.write_jobs(&a).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..128 {
                    let doc: Jobs = serde_json::from_slice(&fs::read(&jobs).unwrap()).unwrap();
                    assert!(doc.jobs[0].id == a[0].id || doc.jobs[0].id == b[0].id);
                }
            });
            for _ in 0..64 {
                lock.write_jobs(&b).unwrap();
                lock.write_jobs(&a).unwrap();
            }
        });
    }

    #[cfg(unix)]
    #[test]
    fn store_modes_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let home = Home::new();
        let store = Store::new(&home.0);
        let lock = store.lock(0).unwrap().unwrap();
        lock.write_config(&Config::default()).unwrap();
        lock.write_jobs(&[]).unwrap();
        lock.append(&Run::new("job", "job:once", "hash", 0, false).unwrap())
            .unwrap();
        for (name, mode) in [
            ("", 0o700),
            ("lock", 0o700),
            ("config.json", 0o600),
            ("jobs.json", 0o600),
            ("runs.jsonl", 0o600),
        ] {
            assert_eq!(
                fs::metadata(store.root.join(name))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                mode
            );
        }
    }
}
