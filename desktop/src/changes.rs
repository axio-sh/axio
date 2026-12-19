// Read-only view of saved Git changes. Git lists paths and objects
// and prints stored blobs, so no filter, diff driver, monitor or hook in
// the project can run. Axio compares raw bytes on disk itself.
mod navigation;
pub use navigation::{Location, PREVIEW_LINES, PREVIEW_WIDTH, PatchTarget, numbered};
use std::collections::BTreeMap;
#[cfg(unix)]
use std::fs;
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const LIMIT: usize = 1024 * 1024;
const BUDGET: usize = 32 * 1024 * 1024;
const PATCHES: usize = 8 * 1024 * 1024;
const LISTING: usize = 16 * 1024 * 1024;
const FILES: usize = 500;
const CELLS: usize = 2_000_000;
const CONTEXT: usize = 3;
const TIME: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Tracked,
    Staged,
    Unstaged,
    Untracked,
}
pub struct Snapshot {
    pub branch: String,
    pub base: String,
    pub files: Vec<Change>,
    pub truncated: bool,
}
pub struct Change {
    stamp: Option<String>,
    pub path: String,
    pub added: usize,
    pub removed: usize,
    pub patch: String,
}

#[derive(Clone, PartialEq)]
struct Entry {
    mode: String,
    oid: String,
    size: Option<usize>,
    // ctime, mtime, inode and size as the index last saw the file.
    stat: Option<[i64; 6]>,
}
enum Side {
    Blob(String, Option<usize>),
    Missing,
    Bytes(Vec<u8>),
    Large(usize),
    Other,
}

#[cfg(test)]
fn inspect(root: &Path) -> Result<Snapshot, &'static str> {
    inspect_scope(root, Scope::Tracked)
}

pub fn inspect_scope(root: &Path, scope: Scope) -> Result<Snapshot, &'static str> {
    let deadline = Instant::now() + TIME;
    let root = root
        .canonicalize()
        .ok()
        .filter(|r| r.is_dir())
        .ok_or("The project folder is not available.")?;
    let inside = git(
        &root,
        &["rev-parse", "--is-inside-work-tree", "--git-path", "index"],
        None,
        8192,
        deadline,
    )?;
    let listing = String::from_utf8_lossy(&inside.out);
    let mut lines = listing.lines();
    let (Some("true"), Some(index_path)) = (lines.next(), lines.next()) else {
        return Err("This project is not a Git working tree.");
    };
    #[cfg(windows)]
    let saved = {
        let _ = index_path;
        None
    };
    #[cfg(unix)]
    let saved = fs::metadata(root.join(index_path))
        .map(|m| (m.mtime(), m.mtime_nsec()))
        .ok();
    let branch = git(
        &root,
        &["symbolic-ref", "-q", "--short", "HEAD"],
        None,
        4096,
        deadline,
    )?;
    let branch = if branch.ok {
        line(&branch.out)
    } else {
        String::new()
    };
    let base = git(
        &root,
        &["rev-parse", "-q", "--verify", "--short", "HEAD^{commit}"],
        None,
        256,
        deadline,
    )?;
    let base = if base.ok {
        line(&base.out)
    } else {
        String::new()
    };
    if scope == Scope::Untracked {
        return untracked(&root, branch, base, deadline);
    }
    let mut truncated = false;

    let mut head = BTreeMap::new();
    if !base.is_empty() && scope != Scope::Unstaged {
        let tree = git(
            &root,
            &["ls-tree", "-r", "-l", "-z", "HEAD", "--", "."],
            None,
            LISTING,
            deadline,
        )?;
        if !tree.ok {
            return Err("Git could not list the saved files.");
        }
        truncated |= tree.capped;
        for record in records(&tree.out, tree.capped) {
            // <mode> SP <type> SP <oid> SP+ <size> TAB <path>
            let Some((meta, path)) = record.split_once('\t') else {
                continue;
            };
            let mut parts = meta.split_whitespace();
            let (Some(mode), Some(_), Some(oid), Some(size)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let size = size.parse().ok();
            let entry = Entry {
                mode: mode.into(),
                oid: oid.into(),
                size,
                stat: None,
            };
            head.insert(path.to_owned(), entry);
        }
    }
    let staged = git(
        &root,
        &["ls-files", "-s", "-z", "--debug", "--", "."],
        None,
        LISTING,
        deadline,
    )?;
    if !staged.ok {
        return Err("Git could not read the index.");
    }
    truncated |= staged.capped;
    let mut index = BTreeMap::new();
    let mut last: Option<String> = None;
    for record in records(&staged.out, staged.capped) {
        // Each entry is "<mode> <oid> <stage>\t<path>", and the next record
        // opens with its stat lines up to "flags: N\n".
        let mut record = record;
        if record.starts_with("  ctime:") {
            let Some(end) = record
                .find("flags:")
                .and_then(|f| record[f..].find('\n').map(|n| f + n + 1))
            else {
                break;
            };
            if let Some(entry) = last.take().and_then(|p| index.get_mut(&p)) {
                let entry: &mut Entry = entry;
                entry.stat = stat(&record[..end]);
            }
            record = &record[end..];
        }
        let Some((meta, path)) = record.split_once('\t') else {
            continue;
        };
        let mut parts = meta.split_whitespace();
        let (Some(mode), Some(oid)) = (parts.next(), parts.next()) else {
            continue;
        };
        if scope != Scope::Tracked && parts.next() != Some("0") {
            return Err("Resolve the merge conflicts before comparing the index.");
        }
        if !index.contains_key(path) {
            // Conflicts repeat a path; the first stage is kept.
            let entry = Entry {
                mode: mode.into(),
                oid: oid.into(),
                size: None,
                stat: None,
            };
            index.insert(path.to_owned(), entry);
            last = Some(path.to_owned());
        }
    }

    let mut paths: Vec<&String> = head.keys().chain(index.keys()).collect();
    paths.sort();
    paths.dedup();
    paths.retain(|p| crate::project::visible(Path::new(p)));

    // Use object IDs from this listing throughout, even if the index changes.
    let mut spent = 0;
    let mut pending = Vec::new();
    for path in paths {
        let new = index.get(path);
        let old = if scope == Scope::Unstaged {
            new
        } else {
            head.get(path)
        };
        if scope == Scope::Staged {
            if !old.is_some_and(|a| new.is_some_and(|b| a.mode == b.mode && a.oid == b.oid)) {
                pending.push((path.clone(), object(old), object(new)));
            }
            continue;
        }
        if old.is_some_and(|o| new.is_some_and(|n| o.mode == n.mode && o.oid == n.oid))
            && !matches!(old, Some(e) if regular(&e.mode))
        {
            continue;
        }
        let disk = match new {
            None => Side::Missing,
            Some(e) if !regular(&e.mode) => Side::Other,
            Some(e) if old.is_some_and(|o| o.oid == e.oid) && clean(&root, path, e, saved) => {
                continue;
            }
            Some(_) => {
                if spent > BUDGET {
                    truncated = true;
                    break;
                }
                let side = read(&root, path);
                if let Side::Bytes(b) = &side {
                    spent += b.len();
                }
                side
            }
        };
        if let (Some(o), Side::Large(n)) = (old, &disk)
            && o.size == Some(*n)
            && new.is_some_and(|e| e.oid == o.oid)
        {
            // Same size and staged blob: assume unchanged rather than hash it.
            continue;
        }
        if let (Some(o), Side::Other) = (old, &disk)
            && new.is_some_and(|n| !regular(&n.mode) && n.mode == o.mode && n.oid == o.oid)
        {
            continue;
        }
        pending.push((path.clone(), object(old), disk));
    }

    let mut wanted = Vec::new();
    let sizes = index_sizes(&root, &pending, deadline)?;
    let mut planned = 0;
    'plan: for (_, left, right) in &mut pending {
        for side in [left, right] {
            if let Side::Blob(oid, size) = side {
                let size = size
                    .or_else(|| sizes.get(oid).copied())
                    .ok_or("Git could not read a staged file.")?;
                if size > LIMIT {
                    *side = Side::Large(size);
                } else if spent + size > BUDGET {
                    truncated = true;
                    break 'plan;
                } else {
                    spent += size;
                    wanted.push((oid.clone(), size));
                }
            }
        }
        planned += 1;
    }
    let blobs = blobs(&root, &wanted, deadline)?;
    let resolve = |side: Side| -> Result<Side, &'static str> {
        match side {
            Side::Blob(id, _) => blobs
                .get(&id)
                .cloned()
                .map(Side::Bytes)
                .ok_or("Git could not read a saved file."),
            value => Ok(value),
        }
    };
    let mut files = Vec::new();
    let mut written = 0;
    for (path, left, right) in pending.into_iter().take(planned) {
        let before = resolve(left)?;
        let disk = resolve(right)?;
        let change = match (text(&before), text(&disk)) {
            _ if matches!((&before, &disk), (Side::Bytes(a), Side::Bytes(b)) if a == b) => continue,
            (Some(a), Some(b)) => {
                let (added, removed, patch) = diff(a, b);
                Change {
                    stamp: matches!(disk, Side::Bytes(_))
                        .then(|| crate::drafts::fingerprint(b.as_bytes())),
                    path,
                    added,
                    removed,
                    patch,
                }
            }
            _ => Change {
                stamp: None,
                path,
                added: 0,
                removed: 0,
                patch: note(&before, &disk).into(),
            },
        };
        if files.len() == FILES || written + change.patch.len() > PATCHES {
            truncated = true;
            break;
        }
        written += change.patch.len();
        files.push(change);
    }
    Ok(Snapshot {
        branch,
        base,
        files,
        truncated,
    })
}

fn object(entry: Option<&Entry>) -> Side {
    match entry {
        None => Side::Missing,
        Some(e) if regular(&e.mode) => Side::Blob(e.oid.clone(), e.size),
        Some(_) => Side::Other,
    }
}

// ls-files has no reliable staged size. Ask for sizes before reading any bytes.
fn index_sizes(
    root: &Path,
    pending: &[(String, Side, Side)],
    deadline: Instant,
) -> Result<BTreeMap<String, usize>, &'static str> {
    let mut input = String::new();
    for (_, a, b) in pending {
        for side in [a, b] {
            if let Side::Blob(oid, None) = side {
                input.push_str(oid);
                input.push('\n');
            }
        }
    }
    let mut sizes = BTreeMap::new();
    if input.is_empty() {
        return Ok(sizes);
    }
    let check = git(
        root,
        &["cat-file", "--batch-check"],
        Some(input.into_bytes()),
        LISTING,
        deadline,
    )?;
    if !check.ok || check.capped {
        return Err("Git could not size the staged files.");
    }
    for line in String::from_utf8_lossy(&check.out).lines() {
        if let Some((id, len)) = line.split_once(" blob ")
            && let Ok(size) = len.parse()
        {
            sizes.insert(id.to_owned(), size);
        }
    }
    Ok(sizes)
}

fn untracked(
    root: &Path,
    branch: String,
    base: String,
    deadline: Instant,
) -> Result<Snapshot, &'static str> {
    let run = git(
        root,
        &[
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
        ],
        None,
        LISTING,
        deadline,
    )?;
    if !run.ok {
        return Err("Git could not list new files.");
    }
    let mut snapshot = Snapshot {
        branch,
        base,
        files: Vec::new(),
        truncated: run.capped,
    };
    let data_root = crate::drafts::data_root();
    let (mut bytes, mut written) = (0, 0);
    for name in records(&run.out, run.capped) {
        if snapshot.files.len() == FILES || bytes >= BUDGET || Instant::now() >= deadline {
            snapshot.truncated = true;
            break;
        }
        if !crate::project::visible(Path::new(name))
            || crate::drafts::sensitive_path(name)
            || data_root
                .as_ref()
                .is_some_and(|data| root.join(name).starts_with(data))
        {
            continue;
        }
        let Side::Bytes(data) = read(root, name) else {
            continue;
        };
        bytes += data.len();
        if bytes > BUDGET {
            snapshot.truncated = true;
            break;
        }
        let Ok(content) = std::str::from_utf8(&data) else {
            continue;
        };
        if crate::drafts::sensitive("", content) {
            continue;
        }
        let (added, removed, patch) = diff("", content);
        written += patch.len();
        if written > PATCHES {
            snapshot.truncated = true;
            break;
        }
        snapshot.files.push(Change {
            stamp: Some(crate::drafts::fingerprint(content.as_bytes())),
            path: name.into(),
            added,
            removed,
            patch,
        });
    }
    Ok(snapshot)
}

fn regular(mode: &str) -> bool {
    mode == "100644" || mode == "100755"
}
fn stat(lines: &str) -> Option<[i64; 6]> {
    let mut found = [None; 6];
    for (key, value) in lines
        .split(['\n', '\t'])
        .filter_map(|f| f.trim().split_once(": "))
    {
        let slot = match key {
            "ctime" => 0,
            "mtime" => 2,
            "ino" => 4,
            "size" => 5,
            _ => continue,
        };
        let mut numbers = value.split(':');
        found[slot] = Some(numbers.next()?.parse().ok()?);
        if slot < 4 {
            found[slot + 1] = Some(numbers.next()?.parse().ok()?);
        }
    }
    let mut out = [0; 6];
    for (slot, value) in out.iter_mut().zip(found) {
        *slot = value?;
    }
    Some(out)
}
// Git's own rule: a file whose stat matches the index, written before the
// index was saved, still holds the staged blob.
#[cfg(windows)]
fn clean(_root: &Path, _path: &str, _entry: &Entry, _saved: Option<(i64, i64)>) -> bool {
    // Windows file IDs and timestamps cannot be compared to POSIX index stats.
    false
}
#[cfg(unix)]
fn clean(root: &Path, path: &str, entry: &Entry, saved: Option<(i64, i64)>) -> bool {
    let (Some(s), Some(saved), Ok(m)) = (entry.stat, saved, root.join(path).symlink_metadata())
    else {
        return false;
    };
    // The index keeps 32 bits of times, inode and size.
    let low = |v: i64| v & 0xffff_ffff;
    m.is_file()
        && [
            low(m.ctime()),
            m.ctime_nsec(),
            low(m.mtime()),
            m.mtime_nsec(),
        ] == s[..4]
        && low(m.ino() as i64) == low(s[4])
        && low(m.size() as i64) == low(s[5])
        && (s[2], s[3]) < saved
}
fn line(out: &[u8]) -> String {
    String::from_utf8_lossy(out).trim_end().to_owned()
}
fn records(out: &[u8], capped: bool) -> impl Iterator<Item = &str> {
    let mut parts: Vec<&[u8]> = out.split(|b| *b == 0).collect();
    // The last record is partial when the listing was cut short.
    if capped || parts.last().is_some_and(|p| p.is_empty()) {
        parts.pop();
    }
    parts
        .into_iter()
        .filter_map(|p| std::str::from_utf8(p).ok())
}
fn text(side: &Side) -> Option<&str> {
    match side {
        Side::Missing => Some(""),
        Side::Bytes(b) if !b.contains(&0) => std::str::from_utf8(b).ok(),
        _ => None,
    }
}
fn note(before: &Side, after: &Side) -> &'static str {
    match (before, after) {
        (Side::Large(_), _) | (_, Side::Large(_)) => "Not shown: the file is larger than 1 MiB.",
        (Side::Other, _) | (_, Side::Other) => {
            "Not shown: this is not a regular file in the project."
        }
        _ => "Not shown: binary or non-UTF-8 file.",
    }
}

fn read(root: &Path, name: &str) -> Side {
    let file = root.join(name);
    let Ok(meta) = file.symlink_metadata() else {
        return Side::Missing;
    };
    // A linked folder on the way could lead outside the project.
    if !meta.is_file()
        || !crate::disk::plain(&meta)
        || file.canonicalize().ok().as_deref() != Some(&file)
    {
        return Side::Other;
    }
    if meta.len() > LIMIT as u64 {
        return Side::Large(meta.len() as usize);
    }
    let mut data = Vec::new();
    match crate::disk::read(&file).and_then(|f| f.take(LIMIT as u64 + 1).read_to_end(&mut data)) {
        Ok(n) if n > LIMIT => Side::Large(n),
        Ok(_) => Side::Bytes(data),
        Err(_) => Side::Other,
    }
}

fn blobs(
    root: &Path,
    wanted: &[(String, usize)],
    deadline: Instant,
) -> Result<BTreeMap<String, Vec<u8>>, &'static str> {
    let mut found = BTreeMap::new();
    if wanted.is_empty() {
        return Ok(found);
    }
    let input: String = wanted.iter().map(|(oid, _)| format!("{oid}\n")).collect();
    let cap = wanted.iter().map(|(_, n)| n + 128).sum();
    let run = git(
        root,
        &["cat-file", "--batch"],
        Some(input.into_bytes()),
        cap,
        deadline,
    )?;
    let mut rest = &run.out[..];
    while let Some(end) = rest.iter().position(|b| *b == b'\n') {
        let header = String::from_utf8_lossy(&rest[..end]).into_owned();
        rest = &rest[end + 1..];
        let mut parts = header.split(' ');
        let (Some(oid), Some("blob"), Some(size)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Some(size) = size.parse::<usize>().ok().filter(|n| *n < rest.len()) else {
            break;
        };
        found.insert(oid.to_owned(), rest[..size].to_vec());
        rest = &rest[size + 1..];
    }
    Ok(found)
}

struct Run {
    ok: bool,
    out: Vec<u8>,
    capped: bool,
}
fn git_command() -> Command {
    #[cfg(unix)]
    let mut cmd = Command::new("/usr/bin/git");
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let base = std::env::var_os("ProgramFiles")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| r"C:\Program Files".into());
        let mut c = Command::new(base.join("Git/cmd/git.exe"));
        c.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        c
    };
    cmd.env_clear();
    #[cfg(unix)]
    cmd.env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    #[cfg(windows)]
    {
        cmd.env("GIT_CONFIG_GLOBAL", "NUL");
        if let Some(root) = std::env::var_os("SystemRoot") {
            cmd.env("SystemRoot", &root)
                .env("PATH", Path::new(&root).join("System32"));
        }
    }
    cmd
}
fn git(
    root: &Path,
    args: &[&str],
    input: Option<Vec<u8>>,
    cap: usize,
    deadline: Instant,
) -> Result<Run, &'static str> {
    let mut cmd = git_command();
    cmd.current_dir(root)
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["--no-optional-locks", "--no-replace-objects", "--no-pager"])
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
        ])
        .args(["-c", "protocol.allow=never", "-c", "core.quotePath=false"])
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|_| "Git is not available.")?;
    if let (Some(mut stdin), Some(input)) = (child.stdin.take(), input) {
        thread::spawn(move || stdin.write_all(&input));
    }
    let stdout = child.stdout.take().ok_or("Git is not available.")?;
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut out = Vec::new();
        let read = stdout.take(cap as u64 + 1).read_to_end(&mut out);
        let _ = send.send(read.map(|_| out));
    });
    let left = deadline.saturating_duration_since(Instant::now());
    let out = match receive.recv_timeout(left) {
        Ok(Ok(out)) => out,
        Ok(Err(_)) | Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Git took too long to list the changes.");
        }
    };
    let capped = out.len() > cap;
    if capped {
        let _ = child.kill();
    }
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = out;
                out.truncate(cap);
                return Ok(Run {
                    ok: status.success() || capped,
                    out,
                    capped,
                });
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(2)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Git took too long to list the changes.");
            }
        }
    }
}

pub(super) fn line_edits<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<(u8, &'a str)> {
    let start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let end = a[start..]
        .iter()
        .rev()
        .zip(b[start..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (x, y) = (&a[start..a.len() - end], &b[start..b.len() - end]);
    let mut ops: Vec<(u8, &str)> = a[..start].iter().map(|l| (b' ', *l)).collect();
    if !x.is_empty() && !y.is_empty() && x.len().saturating_mul(y.len()) <= CELLS {
        // Longest common subsequence over the changed middle.
        let w = y.len() + 1;
        let mut table = vec![0u32; (x.len() + 1) * w];
        for i in (0..x.len()).rev() {
            for j in (0..y.len()).rev() {
                table[i * w + j] = if x[i] == y[j] {
                    table[(i + 1) * w + j + 1] + 1
                } else {
                    table[(i + 1) * w + j].max(table[i * w + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < x.len() || j < y.len() {
            if i < x.len() && j < y.len() && x[i] == y[j] {
                ops.push((b' ', x[i]));
                (i, j) = (i + 1, j + 1);
            } else if j == y.len()
                || (i < x.len() && table[(i + 1) * w + j] >= table[i * w + j + 1])
            {
                ops.push((b'-', x[i]));
                i += 1;
            } else {
                ops.push((b'+', y[j]));
                j += 1;
            }
        }
    } else {
        // Stay linear for large files. Distant edits often leave most lines
        // aligned from one end, even with a block inserted at the other.
        let overlap = x.len().min(y.len());
        let offsets = (x.len() - overlap, y.len() - overlap);
        let matches =
            |(dx, dy): (usize, usize)| x[dx..].iter().zip(&y[dy..]).filter(|(a, b)| a == b).count();
        let (dx, dy) = if offsets != (0, 0) && matches(offsets) > matches((0, 0)) {
            offsets
        } else {
            (0, 0)
        };
        let (mut from, mut to) = (0, 0);
        for n in 0..overlap {
            let (i, j) = (dx + n, dy + n);
            if x[i] == y[j] {
                ops.extend(x[from..i].iter().map(|l| (b'-', *l)));
                ops.extend(y[to..j].iter().map(|l| (b'+', *l)));
                ops.push((b' ', x[i]));
                (from, to) = (i + 1, j + 1);
            }
        }
        ops.extend(x[from..].iter().map(|l| (b'-', *l)));
        ops.extend(y[to..].iter().map(|l| (b'+', *l)));
    }
    ops.extend(a[a.len() - end..].iter().map(|l| (b' ', *l)));

    ops
}

fn diff(old: &str, new: &str) -> (usize, usize, String) {
    let a: Vec<&str> = old.split_inclusive('\n').collect();
    let b: Vec<&str> = new.split_inclusive('\n').collect();
    let ops = line_edits(&a, &b);
    let added = ops.iter().filter(|(t, _)| *t == b'+').count();
    let removed = ops.iter().filter(|(t, _)| *t == b'-').count();
    let changed: Vec<usize> = (0..ops.len()).filter(|&i| ops[i].0 != b' ').collect();
    let mut patch = String::new();
    let mut k = 0;
    let (mut inserted, mut deleted) = (0, 0);
    while k < changed.len() {
        let first = changed[k];
        let mut last = first;
        while k + 1 < changed.len() && changed[k + 1] - last <= 2 * CONTEXT + 1 {
            k += 1;
            last = changed[k];
        }
        k += 1;
        let lo = first.saturating_sub(CONTEXT);
        let hi = (last + CONTEXT + 1).min(ops.len());
        let count =
            |range: &[(u8, &str)], skip: u8| range.iter().filter(|(t, _)| *t != skip).count();
        // Hunk ranges never overlap. Count each edit only once.
        let (old_at, new_at) = (lo - inserted, lo - deleted);
        let (old_n, new_n) = (count(&ops[lo..hi], b'+'), count(&ops[lo..hi], b'-'));
        inserted += hi - lo - old_n;
        deleted += hi - lo - new_n;
        let from = |at: usize, n: usize| if n == 0 { at } else { at + 1 };
        patch += &format!(
            "@@ -{},{old_n} +{},{new_n} @@\n",
            from(old_at, old_n),
            from(new_at, new_n)
        );
        for (tag, text) in &ops[lo..hi] {
            patch.push(*tag as char);
            match text.strip_suffix('\n') {
                Some(body) => {
                    patch += body;
                    patch.push('\n');
                }
                None => {
                    patch += text;
                    patch += "\n\\ No newline at end of file\n";
                }
            }
        }
    }
    (added, removed, patch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    #[cfg(unix)]
    use std::process::Command;

    struct Repo(PathBuf);
    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    impl Repo {
        fn new() -> Repo {
            static ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "axio-changes-{}-{}",
                std::process::id(),
                ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            let repo = Repo(path.canonicalize().unwrap());
            repo.git(&["init", "-q", "-b", "main"]);
            repo
        }
        fn git(&self, args: &[&str]) -> String {
            let out = git_command()
                .current_dir(&self.0)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.invalid",
                ])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        }
        fn write(&self, name: &str, text: &str) {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        fn commit(&self) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", "fixture"]);
        }
    }
    fn find<'a>(snap: &'a Snapshot, path: &str) -> &'a Change {
        snap.files.iter().find(|c| c.path == path).unwrap()
    }
    fn paths(snap: &Snapshot) -> Vec<&str> {
        snap.files.iter().map(|c| c.path.as_str()).collect()
    }

    #[test]
    fn separates_index_from_worktree_even_when_the_combined_patch_is_empty() {
        let repo = Repo::new();
        repo.write("plan", "original\n");
        repo.write("delete", "gone\n");
        repo.commit();
        repo.write("plan", "staged\n");
        repo.write("new", "one\n");
        repo.git(&["add", "plan", "new"]);
        repo.git(&["rm", "-q", "delete"]);
        repo.write("plan", "original\n");
        repo.write("new", "two\n");
        let staged = inspect_scope(&repo.0, Scope::Staged).unwrap();
        let local = inspect_scope(&repo.0, Scope::Unstaged).unwrap();
        assert_eq!(paths(&staged), ["delete", "new", "plan"]);
        assert_eq!(paths(&local), ["new", "plan"]);
        assert!(find(&staged, "plan").patch.contains("-original\n+staged"));
        assert!(find(&local, "plan").patch.contains("-staged\n+original"));
        assert!(find(&local, "new").patch.contains("-one\n+two"));
        assert_eq!(paths(&inspect(&repo.0).unwrap()), ["delete", "new"]);
        assert!(!local.truncated && !staged.truncated);
        let mut project = crate::Project::open(&repo.0).unwrap();
        let index = fs::read(repo.0.join(".git/index")).unwrap();
        assert!(find(&staged, "delete").location(1).is_none());
        let at = find(&staged, "plan").location(1).unwrap();
        assert!(project.open_change(&at).is_err());
        assert!(project.active.is_none());
        let current = find(&local, "plan").location(1).unwrap();
        assert_eq!(project.open_change(&current).unwrap(), 1);
        assert_eq!(project.current().unwrap().text, "original\n");
        repo.write("plan", "staged\n");
        assert_eq!(project.open_change(&at).unwrap(), 1);
        assert_eq!(project.current().unwrap().text, "staged\n");
        assert_eq!(fs::read(repo.0.join(".git/index")).unwrap(), index);
    }

    #[test]
    fn staged_handles_unborn_branch_and_large_blobs_without_opening_worktree_files() {
        let repo = Repo::new();
        repo.write("first", "ready\n");
        repo.write("huge", &"x".repeat(LIMIT + 1));
        repo.git(&["add", "first", "huge"]);
        fs::remove_file(repo.0.join("first")).unwrap();
        let staged = inspect_scope(&repo.0, Scope::Staged).unwrap();
        assert_eq!(paths(&staged), ["first", "huge"]);
        assert!(find(&staged, "first").patch.contains("+ready"));
        assert!(find(&staged, "huge").patch.contains("1 MiB"));
        let local = inspect_scope(&repo.0, Scope::Unstaged).unwrap();
        assert!(find(&local, "first").patch.contains("-ready"));
    }

    #[test]
    fn untracked_keeps_the_axio_data_folder_out_of_previews() {
        const FIXTURE: &str = "AXIO_TEST_UNTRACKED_ROOT";
        if let Some(root) = std::env::var_os(FIXTURE) {
            let snapshot = inspect_scope(Path::new(&root), Scope::Untracked).unwrap();
            assert_eq!(paths(&snapshot), ["notes.txt"]);
            return;
        }
        let repo = Repo::new();
        repo.write("notes.txt", "show");
        repo.write("state/history.txt", "private");
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "changes::tests::untracked_keeps_the_axio_data_folder_out_of_previews",
            ])
            .env(FIXTURE, &repo.0)
            .env("AXIO_DIR", repo.0.join("state"))
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn untracked_is_explicit_scoped_and_skips_ignored_hidden_linked_and_sensitive_text() {
        let repo = Repo::new();
        repo.write(".gitignore", "*.tmp\n");
        repo.write("folder/old", "kept");
        repo.commit();
        for name in [
            "folder/new file",
            "folder/ignored.tmp",
            "folder/.secret",
            "folder/id_rsa",
            "outside",
        ] {
            repo.write(name, "text\n");
        }
        repo.write("folder/password.txt", "example");
        repo.write("folder/Token.json", "example");
        repo.write("folder/Private_Key", "example");
        repo.write("folder/token.rs", "pub struct Token;");
        repo.write("folder/private", "password=example");
        repo.write("folder/binary", "a\0b");
        fs::hard_link(repo.0.join("outside"), repo.0.join("folder/link")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("../outside", repo.0.join("folder/symlink")).unwrap();
        let root = repo.0.join("folder");
        assert!(inspect(&root).unwrap().files.is_empty());
        let extra = inspect_scope(&root, Scope::Untracked).unwrap();
        assert_eq!(paths(&extra), ["new file", "token.rs"]);
        assert_eq!(find(&extra, "new file").added, 1);
    }

    #[test]
    fn repeated_content_still_has_a_patch_for_each_path() {
        let repo = Repo::new();
        for name in ["left.txt", "right.txt"] {
            repo.write(name, "same\n");
        }
        repo.commit();
        for name in ["left.txt", "right.txt"] {
            repo.write(name, "changed\n");
        }
        let snap = inspect(&repo.0).unwrap();
        assert_eq!(snap.files.len(), 2);
        for f in snap.files {
            assert_eq!((f.added, f.removed), (1, 1));
        }
    }

    #[test]
    fn reports_staged_unstaged_added_and_deleted_files_against_head() {
        let repo = Repo::new();
        repo.write("a.txt", "one\ntwo\nthree\n");
        repo.write("gone.txt", "bye\n");
        repo.write("same.txt", "same\n");
        repo.write("staged.txt", "s1\n");
        repo.commit();
        repo.write("a.txt", "one\n2\n2b\nthree\n");
        fs::remove_file(repo.0.join("gone.txt")).unwrap();
        repo.write("new.txt", "fresh\n");
        repo.write("untracked.txt", "ignored\n");
        repo.write("staged.txt", "s2\n");
        repo.git(&["add", "new.txt", "staged.txt"]);
        // Touched but identical content is not a change.
        repo.write("same.txt", "same\n");

        let snap = inspect(&repo.0).unwrap();
        assert_eq!(snap.branch, "main");
        assert_eq!(snap.base, repo.git(&["rev-parse", "--short", "HEAD"]));
        assert!(!snap.truncated);
        assert_eq!(paths(&snap), ["a.txt", "gone.txt", "new.txt", "staged.txt"]);
        let a = find(&snap, "a.txt");
        assert_eq!((a.added, a.removed), (2, 1));
        assert_eq!(a.patch, "@@ -1,3 +1,4 @@\n one\n-two\n+2\n+2b\n three\n");
        let gone = find(&snap, "gone.txt");
        assert_eq!((gone.added, gone.removed), (0, 1));
        assert_eq!(gone.patch, "@@ -1,1 +0,0 @@\n-bye\n");
        let new = find(&snap, "new.txt");
        assert_eq!((new.added, new.removed), (1, 0));
        // A staged deletion wins even when the file is back on disk.
        repo.git(&["rm", "-q", "--cached", "staged.txt"]);
        let snap = inspect(&repo.0).unwrap();
        let staged = find(&snap, "staged.txt");
        assert_eq!((staged.added, staged.removed), (0, 1));
    }

    #[test]
    fn explains_missing_git_repositories_and_handles_unborn_branches() {
        let repo = Repo::new();
        assert!(inspect(&repo.0.join("missing")).is_err());
        let plain = repo.0.join("plain");
        fs::create_dir(&plain).unwrap();
        fs::remove_dir_all(repo.0.join(".git")).unwrap();
        assert!(inspect(&plain).is_err());

        let repo = Repo::new();
        repo.write("first.txt", "hello\n");
        let empty = inspect(&repo.0).unwrap();
        assert!(empty.files.is_empty());
        repo.git(&["add", "first.txt"]);
        let snap = inspect(&repo.0).unwrap();
        assert_eq!((snap.branch.as_str(), snap.base.as_str()), ("main", ""));
        assert_eq!(paths(&snap), ["first.txt"]);
        assert_eq!(find(&snap, "first.txt").patch, "@@ -0,0 +1,1 @@\n+hello\n");
    }

    #[test]
    #[cfg(unix)]
    fn never_runs_repository_programs_or_writes_the_index() {
        let repo = Repo::new();
        let marker = repo.0.join("ran");
        let hook = repo.0.join("hook.sh");
        fs::write(
            &hook,
            format!("#!/bin/sh\ntouch '{}'\ncat\n", marker.display()),
        )
        .unwrap();
        repo.git(&["update-index", "--chmod=+x", "--add", "hook.sh"]);
        Command::new("chmod").arg("+x").arg(&hook).status().unwrap();
        repo.write(".gitattributes", "*.txt filter=probe diff=probe\n");
        repo.write("a.txt", "one\n");
        repo.commit();
        let h = hook.display();
        for (key, value) in [
            ("core.fsmonitor", h.to_string()),
            ("filter.probe.clean", h.to_string()),
            ("filter.probe.smudge", h.to_string()),
            ("filter.probe.process", h.to_string()),
            ("diff.probe.textconv", h.to_string()),
            ("diff.external", h.to_string()),
            ("core.pager", h.to_string()),
        ] {
            repo.git(&["config", key, &value]);
        }
        repo.write("a.txt", "two\n");
        repo.write(".gitattributes", "*.txt diff=probe\n");
        let index = repo.0.join(".git/index");
        let before = (
            fs::read(&index).unwrap(),
            index.metadata().unwrap().modified().unwrap(),
        );

        let snap = inspect(&repo.0).unwrap();
        for scope in [Scope::Untracked, Scope::Staged, Scope::Unstaged] {
            inspect_scope(&repo.0, scope).unwrap();
        }
        assert!(!marker.exists());
        assert_eq!(
            (
                fs::read(&index).unwrap(),
                index.metadata().unwrap().modified().unwrap()
            ),
            before
        );
        assert!(!repo.0.join(".git/index.lock").exists());
        // Hidden paths stay out of the list.
        assert_eq!(paths(&snap), ["a.txt"]);
        assert_eq!(find(&snap, "a.txt").patch, "@@ -1,1 +1,1 @@\n-one\n+two\n");
    }

    #[test]
    fn notes_binary_large_and_linked_files_without_reading_outside() {
        let repo = Repo::new();
        repo.write("bin.dat", "a\0b");
        repo.write("big.txt", &"x".repeat(LIMIT + 10));
        repo.write("link.txt", "inside\n");
        repo.write("keep.txt", "keep\n");
        repo.commit();
        repo.write("bin.dat", "a\0c");
        repo.write("big.txt", &"y".repeat(LIMIT + 11));
        let outside = Repo::new();
        outside.write("secret.txt", "secret\n");
        fs::remove_file(repo.0.join("link.txt")).unwrap();
        #[cfg(windows)]
        fs::create_dir(repo.0.join("link.txt")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.0.join("secret.txt"), repo.0.join("link.txt")).unwrap();

        let snap = inspect(&repo.0).unwrap();
        assert_eq!(paths(&snap), ["big.txt", "bin.dat", "link.txt"]);
        for change in &snap.files {
            assert_eq!((change.added, change.removed), (0, 0), "{}", change.path);
            assert!(!change.patch.contains("secret"));
            assert!(!change.patch.starts_with("@@"), "{}", change.patch);
        }
    }

    #[test]
    #[cfg(unix)]
    fn trusts_index_stat_only_for_untouched_files() {
        let repo = Repo::new();
        repo.write("a.txt", "one\n");
        repo.commit();
        let debug = repo.git(&["ls-files", "-s", "--debug"]);
        let entry = Entry {
            mode: "100644".into(),
            oid: String::new(),
            size: None,
            stat: stat(&debug),
        };
        assert!(entry.stat.is_some());
        let index = fs::metadata(repo.0.join(".git/index")).unwrap();
        let saved = Some((index.mtime(), index.mtime_nsec()));
        assert!(clean(&repo.0, "a.txt", &entry, saved));
        repo.write("a.txt", "two\n");
        assert!(!clean(&repo.0, "a.txt", &entry, saved));
    }

    #[test]
    fn limits_paths_to_the_selected_folder() {
        let repo = Repo::new();
        repo.write("app/main.txt", "a\n");
        repo.write("other.txt", "b\n");
        repo.commit();
        repo.write("app/main.txt", "a2\n");
        repo.write("other.txt", "b2\n");
        let snap = inspect(&repo.0.join("app")).unwrap();
        assert_eq!(paths(&snap), ["main.txt"]);
    }

    #[test]
    fn large_sparse_edits_preserve_both_versions_and_skip_unchanged_lines() {
        let middle = (1..=2500)
            .map(|i| format!("line {i}\n"))
            .collect::<String>();
        let old = format!("one\n{middle}end\n");
        for (head, tail, added) in [
            ("two\n", "last\n", 2),
            ("two\nmore\n", "last\n", 3),
            ("two\n", "more\nlast\n", 3),
            ("", "last\n", 1),
        ] {
            let new = format!("{head}{middle}{tail}");
            let (a, r, patch) = diff(&old, &new);
            assert_eq!((a, r), (added, 2));
            assert!(patch.contains("@@ -2499,4 +"));
            assert!(!patch.contains("line 1000"));
            let review = crate::project::diff(&old, &new);
            for (skip, expect) in [(b'-', &new), (b'+', &old)] {
                let copy: String = review
                    .text
                    .split_inclusive('\n')
                    .zip(&review.marks)
                    .filter(|(_, tag)| **tag != skip)
                    .map(|(s, _)| s)
                    .collect();
                assert_eq!(&copy, expect);
            }
        }
    }

    #[test]
    fn diff_keeps_context_splits_hunks_and_marks_missing_newlines() {
        let old: String = (1..=20).map(|n| format!("{n}\n")).collect();
        let new: String = (1..=20)
            .map(|n| match n {
                2 => "two\n".to_owned(),
                18 => "eighteen\n".to_owned(),
                _ => format!("{n}\n"),
            })
            .collect();
        let (added, removed, patch) = diff(&old, &new);
        assert_eq!((added, removed), (2, 2));
        assert_eq!(
            patch,
            "@@ -1,5 +1,5 @@\n 1\n-2\n+two\n 3\n 4\n 5\n\
             @@ -15,6 +15,6 @@\n 15\n 16\n 17\n-18\n+eighteen\n 19\n 20\n"
        );
        assert_eq!(
            diff("a\nb", "a\nc").2,
            "@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+c\n\\ No newline at end of file\n"
        );
        assert_eq!(diff("same\n", "same\n"), (0, 0, String::new()));
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::*;
    #[test]
    fn only_complete_visible_patches_can_be_added_to_the_selected_draft() {
        let root = crate::project::fixture();
        let mut p = crate::Project::open(&root).unwrap();
        p.dock = Some(crate::project::Dock::Changes);
        p.change_scope = Scope::Staged;
        p.patch = Some(0);
        let patch = diff("first\n", "```\n").2;
        p.snapshot = Some(Ok(Snapshot {
            files: vec![Change {
                path: "story.md".into(),
                patch: patch.clone(),
                stamp: None,
                added: 1,
                removed: 1,
            }],
            branch: String::new(),
            base: String::new(),
            truncated: false,
        }));
        p.chat_mut().note = "Explain".into();
        let target = p.patch_target(1).unwrap();
        assert_eq!(
            p.patch_context(1, &target).unwrap(),
            format!("\n\nstory.md · Staged patch (snapshot)\n````diff\n{patch}````\n")
        );
        assert!(p.patch_context(2, &target).is_err());
        p.new_chat();
        assert!(p.patch_context(1, &target).is_err());
        p.choose_chat(0);
        p.stale = true;
        assert!(p.patch_context(1, &target).is_err());
        p.stale = false;
        p.chat_mut().note = "x".repeat(65530);
        assert!(p.patch_context(1, &target).is_err());
        p.chat_mut().note.clear();
        for rejected in [
            "Binary file".to_string(),
            diff("a", "password=private").2,
            diff("a", &"x".repeat(1001)).2,
            diff("", &"a\n".repeat(400)).2,
            diff("a", "b\u{202e}").2,
        ] {
            p.snapshot.as_mut().unwrap().as_mut().unwrap().files[0].patch = rejected;
            assert!(p.patch_context(1, &target).is_err());
            if let Some(new) = p.patch_target(1) {
                assert!(p.patch_context(1, &new).is_err());
            }
        }
    }

    #[test]
    fn patch_rows_count_insertions_deletions_and_hunk_boundaries() {
        let original = (1..=22).map(|line| format!("{line}\n")).collect::<String>();
        let edited = original
            .replacen("2\n", "new\n@@ +not a header\n", 1)
            .replace("21\n22\n", "last");
        let (_, _, patch) = diff(&original, &edited);
        let rows = numbered(&patch)
            .map(|r| (r.old, r.new, r.text))
            .collect::<Vec<_>>();
        assert_eq!(rows.iter().filter(|r| r.2.starts_with("@@")).count(), 2);
        assert!(rows.contains(&(Some(2), None, "-2")));
        assert!(rows.contains(&(None, Some(2), "+new")));
        assert!(rows.contains(&(None, Some(3), "+@@ +not a header")));
        assert!(rows.contains(&(Some(3), Some(4), " 3")));
        assert!(rows.contains(&(Some(20), Some(21), " 20")));
        assert!(rows.contains(&(None, Some(22), "+last")));
        assert_eq!(
            rows.last(),
            Some(&(None, None, "\\ No newline at end of file"))
        );
        let (_, _, removed) = diff("first\nsecond\n", "");
        assert!(numbered(&removed).all(|r| r.new.is_none()));
    }

    #[test]
    fn line_navigation_verifies_the_working_copy_and_keeps_unrelated_edits() {
        let root = crate::project::fixture();
        let mut p = crate::Project::open(&root).unwrap();
        p.select("README.md").unwrap();
        p.edit("my notes".into());
        let target = "src/clock.rs";
        let body = "first\r\nsecond\u{2028}extra\n👩‍💻\n";
        let at = Location {
            path: target.into(),
            stamp: crate::drafts::fingerprint(body.as_bytes()),
            line: 3,
        };
        assert!(p.open_change(&at).is_err());
        assert_eq!(p.active.as_deref(), Some("README.md"));
        assert!(!p.buffers.contains_key(target));
        std::fs::write(root.join(target), body).unwrap();
        assert_eq!(p.open_change(&at).unwrap(), 4);
        assert!(p.editing());
        p.edit("do not disturb".into());
        p.select("README.md").unwrap();
        assert!(p.open_change(&at).is_err());
        assert_eq!(p.current().unwrap().text, "my notes");
        assert_eq!(p.buffers[target].text, "do not disturb");
    }
}
