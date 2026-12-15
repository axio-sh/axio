//! What Axio tells the model about where it works: the operating system,
//! the local date and the Git repository around the working directory.
//!
//! Gathering never runs a program that a repository could name. The
//! repository is the nearest folder from the working directory up that
//! holds a `.git` entry, and its branch comes from its `HEAD` file, read
//! directly, through a `gitdir:` file for a linked worktree or a
//! submodule. The working tree is read with `git status` only when the
//! caller says the project is trusted, and then with every program that
//! Git's configuration could start switched off: the file system monitor,
//! each filter driver the configuration names and network transports.
//! Submodules are not entered and the index is not written, so no hook
//! runs. Git is found on `PATH` outside the repository, receives only the
//! variables it needs to find the user's own configuration, and runs
//! through the [process door](crate::process) with a timeout, so a slow
//! repository costs at most that long. Whatever cannot be read safely or
//! in time is left out, with the reason.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::process::{End, Limits, Outcome, Spec};
use crate::{Cancel, Runtime};

#[cfg(test)]
mod tests;

/// The most bytes read from a `.git` file or a `HEAD` file.
const SMALL_FILE: u64 = 4 * 1024;
/// The longest branch name kept. Longer ones are not shown.
pub const BRANCH_LIMIT: usize = 255;
/// The most bytes of Git's output kept, half from its start. Changes
/// beyond the start are counted only when everything was kept.
const OUTPUT_LIMIT: usize = 4 * 1024 * 1024;
/// How many changes are kept to list, in Git's order.
pub const LISTED: usize = 10;
/// How long Git may take to exit once asked to stop.
const GRACE: Duration = Duration::from_millis(100);

/// The variables Git receives, when set: where to find programs and the
/// user's own configuration. Nothing else of Axio's environment reaches
/// it, so no `GIT_` variable can point it elsewhere.
const PASSED: [&str; 7] = [
    "PATH",
    "HOME",
    "XDG_CONFIG_HOME",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "SystemRoot",
];

/// Options before every Git command: no optional locks, so the index is
/// never written and no hook runs; no file system monitor; and no network
/// transport, so nothing is fetched. An empty `core.fsmonitor` is false
/// to every Git version that reads it.
const OVERRIDES: [&str; 5] = [
    "--no-optional-locks",
    "-c",
    "core.fsmonitor=",
    "-c",
    "protocol.allow=never",
];

/// What a session's environment section is made from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    /// The operating system, as Rust names it: `linux`, `macos`, `windows`.
    pub os: &'static str,
    /// The processor architecture, as Rust names it: `x86_64`, `aarch64`.
    pub arch: &'static str,
    /// Today in the local time zone, when the system can say.
    pub date: Option<Date>,
    /// The Git repository the working directory is in, if any.
    pub repository: Option<Repository>,
}

/// A calendar date.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Date {
    pub year: i64,
    pub month: u32,
    pub day: u32,
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Repository {
    /// The folder that holds `.git`: the working directory or one above
    /// it.
    pub root: PathBuf,
    pub head: Head,
    pub status: Status,
}

/// What the repository's `HEAD` names.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Head {
    Branch(String),
    /// A detached `HEAD`: the first 12 hexadecimal digits of its commit.
    Detached(String),
    /// `HEAD` could not be read, or names something Axio does not show.
    Unknown,
}

/// The working tree, as `git status` reported it, or why it was not read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Status {
    Read(Changes),
    Unread(Unread),
}

/// The changes in the working tree and the index.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Changes {
    /// Paths with changes in the index.
    pub staged: usize,
    /// Paths with changes in the working tree that are not staged.
    pub modified: usize,
    /// Untracked paths. An untracked folder counts once.
    pub untracked: usize,
    /// Paths with unresolved conflicts.
    pub conflicted: usize,
    /// Every changed path counted.
    pub total: usize,
    /// The first [`LISTED`] changes as Git's short status shows them: two
    /// status letters, a space and the path, with control characters
    /// escaped.
    pub listed: Vec<String>,
    /// Git wrote more than Axio keeps, so the counts are lower bounds.
    pub partial: bool,
}

/// Why the working tree was not read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unread {
    /// The project is not trusted, so Git did not run.
    Untrusted,
    /// No Git outside the repository was found on `PATH`.
    NoGit,
    /// Git ran past its timeout and was stopped.
    TimedOut,
    /// The configuration names a filter driver whose name Git cannot be
    /// given safely, so it could not be switched off.
    Filter,
    /// Git failed, or wrote something Axio could not read.
    Failed,
}

/// Whether Git may run to read the working tree.
#[derive(Clone, Copy)]
pub enum Git<'a> {
    /// The project is not trusted: Git does not run.
    Untrusted,
    /// Run Git through `runtime`, for at most `timeout` in all.
    Run {
        runtime: &'a Runtime,
        timeout: Duration,
    },
}

/// Gathers the snapshot for `workspace`, a canonical path.
pub fn gather(workspace: &Path, git: Git<'_>) -> Snapshot {
    gather_with(workspace, git, &|name| std::env::var_os(name))
}

/// The same, reading variables through `var`.
pub(crate) fn gather_with(
    workspace: &Path,
    git: Git<'_>,
    var: &dyn Fn(&str) -> Option<OsString>,
) -> Snapshot {
    Snapshot {
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        date: today(),
        repository: repository(workspace, git, var),
    }
}

fn repository(
    workspace: &Path,
    git: Git<'_>,
    var: &dyn Fn(&str) -> Option<OsString>,
) -> Option<Repository> {
    let root = workspace
        .ancestors()
        .find(|folder| fs::symlink_metadata(folder.join(".git")).is_ok())?;
    let head = git_dir(root)
        .and_then(|dir| head(&dir))
        .unwrap_or(Head::Unknown);
    let status = match git {
        Git::Untrusted => Status::Unread(Unread::Untrusted),
        Git::Run { runtime, timeout } => status(root, runtime, timeout, var),
    };
    Some(Repository {
        root: root.to_path_buf(),
        head,
        status,
    })
}

/// The repository's Git folder: `.git` itself, or the folder a `.git`
/// file names, as a linked worktree or a submodule has.
fn git_dir(root: &Path) -> Option<PathBuf> {
    let marker = root.join(".git");
    if fs::metadata(&marker).ok()?.is_dir() {
        return Some(marker);
    }
    let text = read_small(&marker)?;
    let target = text.strip_prefix("gitdir:")?.trim();
    if target.is_empty() {
        return None;
    }
    Some(root.join(target))
}

/// What `HEAD` in the Git folder `dir` names.
fn head(dir: &Path) -> Option<Head> {
    let text = read_small(&dir.join("HEAD"))?;
    let text = text.trim_end();
    if let Some(reference) = text.strip_prefix("ref:") {
        let name = reference.trim_start().strip_prefix("refs/heads/")?;
        return branch_name(name).then(|| Head::Branch(name.to_owned()));
    }
    let hex = |text: &str| text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    ((text.len() == 40 || text.len() == 64) && hex(text))
        .then(|| Head::Detached(text[..12].to_owned()))
}

/// Whether `name` is a branch name Git could have made, so nothing else
/// reaches the model as one: no control characters, spaces or characters
/// Git refuses, no part that starts with a dot, as the placeholder of a
/// repository that keeps its references elsewhere does, and a bounded
/// length.
fn branch_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= BRANCH_LIMIT
        && !name.ends_with(['.', '/'])
        && !name.contains("..")
        && !name.contains("@{")
        && !name
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || "~^:?*[\\".contains(c))
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

/// At most [`SMALL_FILE`] bytes of a regular file, as UTF-8. On Unix the
/// file opens without blocking, so a FIFO in its place cannot hold up the
/// start.
fn read_small(path: &Path) -> Option<String> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(SMALL_FILE).read_to_end(&mut bytes).ok()?;
    String::from_utf8(bytes).ok()
}

/// Reads the working tree of the repository at `root` with Git.
fn status(
    root: &Path,
    runtime: &Runtime,
    timeout: Duration,
    var: &dyn Fn(&str) -> Option<OsString>,
) -> Status {
    let Some(program) = find_git(root, var) else {
        return Status::Unread(Unread::NoGit);
    };
    let vars: Vec<(&str, OsString)> = PASSED
        .iter()
        .filter_map(|name| var(name).map(|value| (*name, value)))
        // Git 2.44 and later never fetch a missing object for a partial
        // clone with this set; transports are refused anyway.
        .chain([("GIT_NO_LAZY_FETCH", OsString::from("1"))])
        .collect();
    let deadline = Instant::now() + timeout;
    let run = |args: &[&str]| -> Result<Outcome, Unread> {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Unread::TimedOut);
        }
        let spec = OVERRIDES
            .iter()
            .chain(args)
            .fold(Spec::new(&program, root), |spec, arg| spec.arg(*arg))
            .envs(vars.iter().cloned())
            .limits(Limits {
                bytes: OUTPUT_LIMIT,
                lines: usize::MAX,
            })
            .timeout(left)
            .grace(GRACE);
        let outcome = runtime
            .run_process(spec, &Cancel::new())
            .map_err(|_| Unread::Failed)?;
        match outcome.end {
            End::TimedOut => Err(Unread::TimedOut),
            End::Exited(_) => Ok(outcome),
            End::Signal(_) | End::Cancelled => Err(Unread::Failed),
        }
    };
    let read = || -> Result<Changes, Unread> {
        // Every filter driver the configuration defines, so each can be
        // switched off by name. Reading configuration runs nothing.
        let listed = run(&[
            "config",
            "--null",
            "--name-only",
            "--get-regexp",
            r"^filter\.",
        ])?;
        let drivers = match listed.end {
            End::Exited(0) => drivers(listed.output.head())?,
            // Git exits with 1 when no key matches.
            End::Exited(1) if listed.output.is_empty() => Vec::new(),
            _ => return Err(Unread::Failed),
        };
        let mut args: Vec<String> = Vec::new();
        for driver in &drivers {
            for (key, value) in [
                ("clean", ""),
                ("smudge", ""),
                ("process", ""),
                ("required", "false"),
            ] {
                args.push("-c".into());
                args.push(format!("filter.{driver}.{key}={value}"));
            }
        }
        args.extend(
            [
                "status",
                "--porcelain",
                "-z",
                "--no-renames",
                "--untracked-files=normal",
                "--ignore-submodules=all",
            ]
            .map(String::from),
        );
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let outcome = run(&args)?;
        if outcome.end != End::Exited(0) {
            return Err(Unread::Failed);
        }
        let output = &outcome.output;
        changes(output.head(), output.is_cut()).ok_or(Unread::Failed)
    };
    match read() {
        Ok(changes) => Status::Read(changes),
        Err(unread) => Status::Unread(unread),
    }
}

/// The first Git executable on `PATH` that is not inside the repository.
/// A relative entry is skipped, since it would resolve inside it.
fn find_git(root: &Path, var: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let path = var("PATH")?;
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .filter_map(|dir| fs::canonicalize(dir.join(name)).ok())
        .find(|program| !program.starts_with(&root) && executable(program))
}

#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable(path: &Path) -> bool {
    path.is_file()
}

/// The filter drivers among configuration names separated by NUL, such
/// as `filter.lfs.clean`. A name Git would split differently when given
/// back as `-c filter.NAME.clean=`, because it holds `=`, refuses them
/// all, as does anything that is not such a name.
fn drivers(output: &[u8]) -> Result<Vec<String>, Unread> {
    let mut drivers: Vec<String> = Vec::new();
    for name in output
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
    {
        let name = std::str::from_utf8(name).map_err(|_| Unread::Filter)?;
        let driver = name
            .strip_prefix("filter.")
            .and_then(|rest| rest.rsplit_once('.'))
            .map(|(driver, _)| driver)
            .filter(|driver| {
                !driver.is_empty() && !driver.contains('=') && !driver.chars().any(char::is_control)
            })
            .ok_or(Unread::Filter)?;
        if !drivers.iter().any(|known| known == driver) {
            drivers.push(driver.to_owned());
        }
    }
    Ok(drivers)
}

/// Counts the changes in `git status --porcelain -z` output. `cut` says
/// the output was longer than what is here, so its last record may be
/// incomplete and is dropped. `None` when a record is not in the format,
/// such as a warning Git wrote to its error stream.
fn changes(output: &[u8], cut: bool) -> Option<Changes> {
    let mut records: Vec<&[u8]> = output.split(|byte| *byte == 0).collect();
    // A complete output ends with NUL, which leaves an empty last piece.
    let last = records.pop()?;
    if !last.is_empty() && !cut {
        return None;
    }
    let mut changes = Changes {
        partial: cut,
        ..Changes::default()
    };
    let mut records = records.into_iter();
    while let Some(record) = records.next() {
        let [x, y, b' ', path @ ..] = record else {
            return None;
        };
        let known = |code: &u8| b" MTADRCU?!".contains(code);
        if !known(x) || !known(y) || path.is_empty() {
            return None;
        }
        // A rename or copy is followed by the path it came from.
        if matches!(x, b'R' | b'C') {
            records.next()?;
        }
        match (x, y) {
            (b'!', b'!') => continue,
            (b'?', b'?') => changes.untracked += 1,
            (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => changes.conflicted += 1,
            _ => {
                changes.staged += usize::from(*x != b' ');
                changes.modified += usize::from(*y != b' ');
            }
        }
        changes.total += 1;
        if changes.listed.len() < LISTED {
            let path = escaped(&String::from_utf8_lossy(path));
            changes
                .listed
                .push(format!("{}{} {path}", *x as char, *y as char));
        }
    }
    Some(changes)
}

/// `text` with control characters written as escapes, so a path cannot
/// break the section's lines.
fn escaped(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() {
                c.escape_default().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// Today in the local time zone.
pub fn today() -> Option<Date> {
    local_date()
}

#[cfg(unix)]
fn local_date() -> Option<Date> {
    // SAFETY: `time` accepts a null pointer, and `localtime_r` writes only
    // to the zeroed `tm` it is given, which a zeroed value initialises.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        if now == -1 {
            return None;
        }
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return None;
        }
        Some(Date {
            year: i64::from(tm.tm_year) + 1900,
            month: u32::try_from(tm.tm_mon + 1).ok()?,
            day: u32::try_from(tm.tm_mday).ok()?,
        })
    }
}

#[cfg(windows)]
fn local_date() -> Option<Date> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
    // Windows file times count 100 ns intervals from 1601-01-01 UTC.
    const UNIX_EPOCH_TICKS: u128 = 116_444_736_000_000_000;
    const TICKS_PER_DAY: u64 = 864_000_000_000;
    const DAYS_TO_UNIX_EPOCH: i64 = 134_774;
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    let ticks = u64::try_from(since.as_nanos() / 100 + UNIX_EPOCH_TICKS).ok()?;
    let utc = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    // SAFETY: both pointers are valid for the call.
    if unsafe { FileTimeToLocalFileTime(&utc, &mut local) } == 0 {
        return None;
    }
    let ticks = (u64::from(local.dwHighDateTime) << 32) | u64::from(local.dwLowDateTime);
    Some(civil((ticks / TICKS_PER_DAY) as i64 - DAYS_TO_UNIX_EPOCH))
}

#[cfg(not(any(unix, windows)))]
fn local_date() -> Option<Date> {
    None
}

/// The date `days` after 1970-01-01 in the proleptic Gregorian calendar.
#[cfg(any(windows, test))]
fn civil(days: i64) -> Date {
    // Counted in 400-year eras from 0000-03-01, so leap days end each year.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * of_year + 2) / 153;
    let day = (of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    Date { year, month, day }
}
