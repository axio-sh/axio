//! Git state for the system prompt. The branch and commit subjects are read
//! from `.git` (HEAD, refs, packed-refs, a worktree `gitdir:` file, loose and
//! packed objects). Dirty state is the one subprocess: `git status`, and only
//! when the project is trusted.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MAX_SECTION: usize = 300;
const STATUS_TIMEOUT: Duration = Duration::from_millis(300);
const MAX_OBJECT: usize = 1024 * 1024;

/// The summary placed after the working directory, or nothing outside a
/// repository. At most about 300 bytes. `trusted` is the only case that runs
/// git, and only for the dirty count.
pub(crate) fn summary(cwd: &Path, trusted: bool) -> Option<String> {
    let (gitdir, common) = find_git(cwd)?;
    let head = read_head(&gitdir)?;
    let (label, sha) = match head {
        Head::Symbolic(name) => {
            let label = one_line(&crate::text::clean(branch_name(&name)));
            if label.is_empty() {
                return None;
            }
            let sha = resolve_ref(&gitdir, &common, &name, 0);
            (label, sha)
        }
        Head::Detached(sha) => (hex_encode(&sha)[..7].to_string(), Some(sha)),
    };
    let subjects = sha.map(|sha| subjects(&common, sha)).unwrap_or_default();
    let dirty = if trusted { git_status(cwd) } else { None };
    Some(format_section(&label, dirty, &subjects))
}

enum Head {
    Symbolic(String),
    Detached([u8; 20]),
}

fn branch_name(name: &str) -> &str {
    name.strip_prefix("refs/heads/")
        .unwrap_or_else(|| name.rsplit('/').next().unwrap_or(name))
}

fn one_line(text: &str) -> String {
    text.lines().next().unwrap_or("").trim().to_string()
}

fn format_section(label: &str, dirty: Option<(usize, usize)>, subjects: &[String]) -> String {
    let mut body = format!("Git: {label}");
    if let Some((modified, untracked)) = dirty {
        if modified == 0 && untracked == 0 {
            body.push_str(", clean");
        } else {
            body.push_str(&format!(
                ", dirty, {modified} modified, {untracked} untracked"
            ));
        }
    }
    for subject in subjects {
        body.push('\n');
        body.push_str(subject);
    }
    let mut section = format!("\n\n{body}");
    if section.len() > MAX_SECTION {
        let mut end = MAX_SECTION;
        while end > 0 && !section.is_char_boundary(end) {
            end -= 1;
        }
        section.truncate(end);
    }
    section
}

fn find_git(start: &Path) -> Option<(PathBuf, PathBuf)> {
    let mut dir = start.to_path_buf();
    loop {
        let git = dir.join(".git");
        if git.is_dir() {
            return Some((git.clone(), common_dir(&git)));
        }
        if git.is_file() {
            let text = read_text(&git, 1024)?;
            let rest = text.trim().strip_prefix("gitdir:")?.trim();
            let rel = Path::new(rest);
            let gitdir = if rel.is_absolute() {
                rel.to_path_buf()
            } else {
                git.parent()?.join(rel)
            };
            if !gitdir.is_dir() {
                return None;
            }
            return Some((gitdir.clone(), common_dir(&gitdir)));
        }
        if !dir.pop() {
            return None;
        }
    }
}

fn common_dir(gitdir: &Path) -> PathBuf {
    let Some(text) = read_text(&gitdir.join("commondir"), 512) else {
        return gitdir.to_path_buf();
    };
    let rel = Path::new(text.trim());
    let path = if rel.is_absolute() {
        rel.to_path_buf()
    } else {
        gitdir.join(rel)
    };
    if path.is_dir() {
        path
    } else {
        gitdir.to_path_buf()
    }
}

fn read_head(gitdir: &Path) -> Option<Head> {
    let text = read_text(&gitdir.join("HEAD"), 512)?;
    let text = text.trim();
    if let Some(name) = text.strip_prefix("ref: ") {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        return Some(Head::Symbolic(name.to_string()));
    }
    parse_sha(text).map(Head::Detached)
}

fn resolve_ref(gitdir: &Path, common: &Path, name: &str, depth: u32) -> Option<[u8; 20]> {
    if depth > 5 {
        return None;
    }
    if let Some(text) =
        read_text(&gitdir.join(name), 512).or_else(|| read_text(&common.join(name), 512))
    {
        let text = text.trim();
        if let Some(next) = text.strip_prefix("ref: ") {
            return resolve_ref(gitdir, common, next.trim(), depth + 1);
        }
        if let Some(sha) = parse_sha(text) {
            return Some(sha);
        }
    }
    packed_sha(common, name).or_else(|| packed_sha(gitdir, name))
}

fn packed_sha(dir: &Path, name: &str) -> Option<[u8; 20]> {
    let text = read_text(&dir.join("packed-refs"), 8 * 1024 * 1024)?;
    for line in text.lines() {
        if line.starts_with('#') || line.starts_with('^') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let sha = parts.next()?;
        if parts.next()? == name {
            return parse_sha(sha);
        }
    }
    None
}

struct Commit {
    subject: String,
    parent: Option<[u8; 20]>,
}

fn subjects(common: &Path, mut sha: [u8; 20]) -> Vec<String> {
    let mut out = Vec::new();
    for _ in 0..3 {
        let Some(body) = load_commit(common, &sha, 0) else {
            break;
        };
        let Some(commit) = parse_commit(&body) else {
            break;
        };
        if !commit.subject.is_empty() {
            out.push(commit.subject);
        }
        let Some(parent) = commit.parent else {
            break;
        };
        sha = parent;
    }
    out
}

fn parse_commit(body: &str) -> Option<Commit> {
    let (headers, message) = body.split_once("\n\n")?;
    let mut parent = None;
    for line in headers.lines() {
        if parent.is_none()
            && let Some(sha) = line.strip_prefix("parent ")
        {
            parent = parse_sha(sha.trim());
        }
    }
    let subject = one_line(&crate::text::clean(message));
    Some(Commit { subject, parent })
}

fn load_commit(common: &Path, sha: &[u8; 20], depth: u32) -> Option<String> {
    if depth > 50 {
        return None;
    }
    let bytes = if let Some(raw) = loose_object(common, sha) {
        loose_commit(&raw)?
    } else {
        pack_commit(common, sha, depth)?
    };
    String::from_utf8(bytes).ok()
}

fn loose_commit(raw: &[u8]) -> Option<Vec<u8>> {
    let nul = raw.iter().position(|&b| b == 0)?;
    let header = std::str::from_utf8(&raw[..nul]).ok()?;
    if !header.starts_with("commit ") {
        return None;
    }
    Some(raw[nul + 1..].to_vec())
}

fn loose_object(common: &Path, sha: &[u8; 20]) -> Option<Vec<u8>> {
    let hex = hex_encode(sha);
    let path = common.join("objects").join(&hex[..2]).join(&hex[2..]);
    let bytes = read_file(&path, 2 * 1024 * 1024)?;
    inflate_zlib(&bytes, MAX_OBJECT)
}

fn pack_commit(common: &Path, sha: &[u8; 20], depth: u32) -> Option<Vec<u8>> {
    let entries = std::fs::read_dir(common.join("objects/pack")).ok()?;
    for entry in entries.flatten() {
        let idx_path = entry.path();
        if idx_path.extension().and_then(|e| e.to_str()) != Some("idx") {
            continue;
        }
        let Some(idx) = read_file(&idx_path, 32 * 1024 * 1024) else {
            continue;
        };
        let Some(offset) = find_in_idx(&idx, sha) else {
            continue;
        };
        let pack_path = idx_path.with_extension("pack");
        if let Some(body) = object_in_pack(common, &pack_path, offset, depth) {
            return Some(body);
        }
    }
    None
}

fn object_in_pack(common: &Path, pack_path: &Path, offset: u64, depth: u32) -> Option<Vec<u8>> {
    if depth > 50 {
        return None;
    }
    let mut file = File::open(pack_path).ok()?;
    let prefix = read_at(&mut file, offset, 64)?;
    let entry = parse_entry(&prefix)?;
    let data = inflate_at(&mut file, offset + entry.header as u64)?;
    match entry.kind {
        1 => Some(data),
        6 => {
            let base_at = offset.checked_sub(entry.base_ofs?)?;
            let base = object_in_pack(common, pack_path, base_at, depth + 1)?;
            apply_delta(&base, &data)
        }
        7 => {
            let base = load_commit_bytes(common, &entry.base_sha?, depth + 1)?;
            apply_delta(&base, &data)
        }
        _ => None,
    }
}

/// Commit bytes for a delta base, which may itself be packed.
fn load_commit_bytes(common: &Path, sha: &[u8; 20], depth: u32) -> Option<Vec<u8>> {
    if let Some(raw) = loose_object(common, sha) {
        return loose_commit(&raw);
    }
    pack_commit(common, sha, depth)
}

struct Entry {
    kind: u8,
    header: usize,
    base_ofs: Option<u64>,
    base_sha: Option<[u8; 20]>,
}

fn parse_entry(prefix: &[u8]) -> Option<Entry> {
    let (kind, _, mut n) = pack_type_size(prefix)?;
    let mut base_ofs = None;
    let mut base_sha = None;
    if kind == 6 {
        let (ofs, used) = read_ofs(&prefix[n..])?;
        base_ofs = Some(ofs);
        n += used;
    } else if kind == 7 {
        if prefix.len() < n + 20 {
            return None;
        }
        let mut sha = [0u8; 20];
        sha.copy_from_slice(&prefix[n..n + 20]);
        base_sha = Some(sha);
        n += 20;
    }
    Some(Entry {
        kind,
        header: n,
        base_ofs,
        base_sha,
    })
}

fn pack_type_size(data: &[u8]) -> Option<(u8, usize, usize)> {
    let mut i = 0;
    let mut c = *data.get(i)?;
    i += 1;
    let kind = (c >> 4) & 7;
    let mut size = (c & 0xf) as usize;
    let mut shift = 4;
    while c & 0x80 != 0 {
        c = *data.get(i)?;
        i += 1;
        size |= ((c & 0x7f) as usize) << shift;
        shift += 7;
        if shift > 60 {
            return None;
        }
    }
    Some((kind, size, i))
}

fn read_ofs(data: &[u8]) -> Option<(u64, usize)> {
    let mut i = 0;
    let mut c = *data.get(i)? as u64;
    i += 1;
    let mut n = c & 0x7f;
    while c & 0x80 != 0 {
        c = *data.get(i)? as u64;
        i += 1;
        n = ((n + 1) << 7) | (c & 0x7f);
    }
    Some((n, i))
}

fn find_in_idx(idx: &[u8], sha: &[u8; 20]) -> Option<u64> {
    if idx.len() < 8 + 256 * 4 || &idx[..4] != b"\xfftOc" {
        return None;
    }
    if u32_at(idx, 4)? != 2 {
        return None;
    }
    let fan = |b: usize| u32_at(idx, 8 + b * 4).map(|n| n as usize);
    let n: usize = fan(255)?;
    let names: usize = 8 + 256 * 4;
    let crc = names.checked_add(n.checked_mul(20)?)?;
    let offs = crc.checked_add(n.checked_mul(4)?)?;
    let large = offs.checked_add(n.checked_mul(4)?)?;
    if idx.len() < large {
        return None;
    }
    let b = sha[0] as usize;
    let start = if b == 0 { 0 } else { fan(b - 1)? };
    let end = fan(b)?;
    let mut lo = start;
    let mut hi = end;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let at = names + mid * 20;
        let name = idx.get(at..at + 20)?;
        match name.cmp(sha.as_slice()) {
            std::cmp::Ordering::Equal => {
                let off = u32_at(idx, offs + mid * 4)?;
                if off & 0x8000_0000 != 0 {
                    let i = (off & 0x7fff_ffff) as usize;
                    let at = large + i * 8;
                    return u64_at(idx, at);
                }
                return Some(u64::from(off));
            }
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
        }
    }
    None
}

fn apply_delta(base: &[u8], delta: &[u8]) -> Option<Vec<u8>> {
    let (base_size, mut i) = read_size(delta, 0)?;
    let (result_size, next) = read_size(delta, i)?;
    i = next;
    if base.len() != base_size || result_size > MAX_OBJECT {
        return None;
    }
    let mut out = Vec::with_capacity(result_size);
    while i < delta.len() {
        let cmd = *delta.get(i)?;
        i += 1;
        if cmd == 0 {
            return None;
        }
        if cmd & 0x80 != 0 {
            let mut offset = 0usize;
            let mut size = 0usize;
            for bit in 0..4 {
                if cmd & (1 << bit) != 0 {
                    offset |= (*delta.get(i)? as usize) << (8 * bit);
                    i += 1;
                }
            }
            for bit in 0..3 {
                if cmd & (1 << (4 + bit)) != 0 {
                    size |= (*delta.get(i)? as usize) << (8 * bit);
                    i += 1;
                }
            }
            if size == 0 {
                size = 0x10000;
            }
            let end = offset.checked_add(size)?;
            if end > base.len() || out.len() + size > MAX_OBJECT {
                return None;
            }
            out.extend_from_slice(&base[offset..end]);
        } else {
            let n = cmd as usize;
            let end = i.checked_add(n)?;
            if end > delta.len() || out.len() + n > MAX_OBJECT {
                return None;
            }
            out.extend_from_slice(&delta[i..end]);
            i = end;
        }
    }
    if out.len() != result_size {
        None
    } else {
        Some(out)
    }
}

fn read_size(data: &[u8], mut i: usize) -> Option<(usize, usize)> {
    let mut size = 0usize;
    let mut shift = 0;
    loop {
        if shift > 60 {
            return None;
        }
        let b = *data.get(i)?;
        i += 1;
        size |= ((b & 0x7f) as usize) << shift;
        if b & 0x80 == 0 {
            return Some((size, i));
        }
        shift += 7;
    }
}

fn git_status(cwd: &Path) -> Option<(usize, usize)> {
    #[cfg(test)]
    crate::context::note_git_spawn();
    let mut child = spawn_status(cwd).ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        while out.len() < 256 * 1024 {
            let Ok(n) = stdout.read(&mut buf) else { break };
            if n == 0 {
                break;
            }
            let room = 256 * 1024 - out.len();
            out.extend_from_slice(&buf[..n.min(room)]);
            if n > room {
                break;
            }
        }
        let _ = tx.send(out);
    });
    let deadline = Instant::now() + STATUS_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() >= deadline => {
                kill_now(&mut child);
                drop(rx);
                let _ = reader.join();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => {
                kill_now(&mut child);
                drop(rx);
                let _ = reader.join();
                return None;
            }
        }
    };
    let buf = rx.recv_timeout(Duration::from_millis(100)).ok();
    let _ = reader.join();
    if buf.as_ref().is_some_and(|b| b.len() >= 256 * 1024) {
        return None;
    }
    if status.is_some_and(|s| s.success()) {
        buf.map(|b| parse_porcelain(&b))
    } else {
        None
    }
}

fn spawn_status(cwd: &Path) -> std::io::Result<std::process::Child> {
    #[cfg(test)]
    if let Some(child) = crate::context::take_status_child() {
        return Ok(child);
    }
    let mut cmd = Command::new("git");
    cmd.args(["status", "--porcelain=v1", "-z"])
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.spawn()
}

fn kill_now(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let group = format!("-{}", child.id());
        let _ = Command::new("kill")
            .args(["-KILL", "--", &group])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(windows)]
    crate::process::kill_tree(child.id());
    let _ = child.kill();
    let _ = child.wait();
}

fn parse_porcelain(buf: &[u8]) -> (usize, usize) {
    let mut i = 0;
    let mut modified = 0;
    let mut untracked = 0;
    while i + 3 <= buf.len() {
        let x = buf[i];
        let y = buf[i + 1];
        if buf[i + 2] != b' ' {
            break;
        }
        i += 3;
        i = skip_cstr(buf, i);
        if x == b'R' || x == b'C' || y == b'R' || y == b'C' {
            i = skip_cstr(buf, i);
        }
        if x == b'?' && y == b'?' {
            untracked += 1;
        } else if x != b'!' || y != b'!' {
            modified += 1;
        }
    }
    (modified, untracked)
}

fn skip_cstr(buf: &[u8], i: usize) -> usize {
    match buf[i..].iter().position(|&b| b == 0) {
        Some(p) => i + p + 1,
        None => buf.len(),
    }
}

fn read_text(path: &Path, max: usize) -> Option<String> {
    Some(String::from_utf8_lossy(&read_file(path, max)?).into_owned())
}

fn read_file(path: &Path, max: usize) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > max as u64 {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(max as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn read_at(file: &mut File, offset: u64, n: usize) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = vec![0u8; n];
    let mut got = 0;
    while got < n {
        match file.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(k) => got += k,
            Err(_) => return None,
        }
    }
    buf.truncate(got);
    Some(buf)
}

fn inflate_at(file: &mut File, offset: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    loop {
        if let Some(out) = inflate_zlib(&buf, MAX_OBJECT) {
            return Some(out);
        }
        if buf.len() >= 2 * 1024 * 1024 {
            return None;
        }
        match file.read(&mut tmp) {
            Ok(0) => return None,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(_) => return None,
        }
    }
}

fn u32_at(data: &[u8], i: usize) -> Option<u32> {
    let b = data.get(i..i + 4)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn u64_at(data: &[u8], i: usize) -> Option<u64> {
    let b = data.get(i..i + 8)?;
    Some(u64::from_be_bytes([
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
    ]))
}

fn parse_sha(text: &str) -> Option<[u8; 20]> {
    let text = text.trim();
    if text.len() != 40 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 20];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn hex_encode(sha: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(sha.len() * 2);
    for byte in sha {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0xf) as usize] as char);
    }
    out
}

struct Bits<'a> {
    data: &'a [u8],
    i: usize,
    bit: u8,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, i: 0, bit: 0 }
    }

    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.i)?;
        let b = u32::from((byte >> self.bit) & 1);
        self.bit += 1;
        if self.bit == 8 {
            self.bit = 0;
            self.i += 1;
        }
        Some(b)
    }

    fn bits(&mut self, n: u32) -> Option<u32> {
        let mut v = 0;
        for i in 0..n {
            v |= self.bit()? << i;
        }
        Some(v)
    }

    fn align(&mut self) {
        if self.bit != 0 {
            self.bit = 0;
            self.i += 1;
        }
    }

    fn u16(&mut self) -> Option<u16> {
        self.align();
        let b = self.data.get(self.i..self.i + 2)?;
        self.i += 2;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }

    fn copy_bytes(&mut self, n: usize) -> Option<Vec<u8>> {
        self.align();
        let b = self.data.get(self.i..self.i + n)?.to_vec();
        self.i += n;
        Some(b)
    }
}

struct Huff {
    counts: [u16; 16],
    first: [u16; 16],
    offset: [usize; 16],
    symbols: Vec<u16>,
}

fn build_huff(lengths: &[u8]) -> Option<Huff> {
    let mut counts = [0u16; 16];
    for &len in lengths {
        if len > 15 {
            return None;
        }
        if len > 0 {
            counts[len as usize] = counts[len as usize].checked_add(1)?;
        }
    }
    let mut left = 1i32;
    for count in counts.iter().skip(1) {
        left = left.checked_mul(2)?.checked_sub(i32::from(*count))?;
        if left < 0 {
            return None;
        }
    }
    let mut code = 0u32;
    let mut first = [0u16; 16];
    let mut offset = [0usize; 16];
    let mut pos = 0usize;
    for len in 1..16 {
        offset[len] = pos;
        code = (code + u32::from(counts[len - 1])) << 1;
        first[len] = u16::try_from(code).ok()?;
        pos += counts[len] as usize;
    }
    let mut symbols = vec![0u16; pos];
    let mut next = offset;
    for (sym, &len) in lengths.iter().enumerate() {
        if len == 0 {
            continue;
        }
        let at = next[len as usize];
        symbols[at] = sym as u16;
        next[len as usize] = at + 1;
    }
    Some(Huff {
        counts,
        first,
        offset,
        symbols,
    })
}

impl Huff {
    fn decode(&self, bits: &mut Bits) -> Option<u16> {
        let mut code = 0u16;
        for len in 1..16 {
            code = (code << 1) | bits.bit()? as u16;
            let count = self.counts[len];
            if count == 0 {
                continue;
            }
            let first = self.first[len];
            if code >= first && u32::from(code) < u32::from(first) + u32::from(count) {
                let idx = self.offset[len] + (code - first) as usize;
                return self.symbols.get(idx).copied();
            }
        }
        None
    }
}

fn inflate_zlib(data: &[u8], max_out: usize) -> Option<Vec<u8>> {
    if data.len() < 2 {
        return None;
    }
    let cmf = data[0];
    let flg = data[1];
    if cmf & 0x0f != 8 || (u16::from(cmf) * 256 + u16::from(flg)) % 31 != 0 {
        return None;
    }
    let mut start = 2;
    if flg & 0x20 != 0 {
        start = 6;
        if data.len() < start {
            return None;
        }
    }
    inflate(&data[start..], max_out)
}

fn inflate(data: &[u8], max_out: usize) -> Option<Vec<u8>> {
    let mut bits = Bits::new(data);
    let mut out = Vec::new();
    loop {
        let bfinal = bits.bit()?;
        match bits.bits(2)? {
            0 => stored(&mut bits, &mut out, max_out)?,
            1 => {
                let lit = fixed_lit()?;
                let dist = fixed_dist()?;
                decode_codes(&mut bits, &lit, &dist, &mut out, max_out)?;
            }
            2 => {
                let (lit, dist) = dynamic(&mut bits)?;
                decode_codes(&mut bits, &lit, &dist, &mut out, max_out)?;
            }
            _ => return None,
        }
        if bfinal == 1 {
            break;
        }
    }
    Some(out)
}

fn stored(bits: &mut Bits, out: &mut Vec<u8>, max_out: usize) -> Option<()> {
    let len = bits.u16()? as usize;
    let nlen = bits.u16()? as usize;
    if len ^ nlen != 0xffff {
        return None;
    }
    let bytes = bits.copy_bytes(len)?;
    if out.len() + bytes.len() > max_out {
        return None;
    }
    out.extend_from_slice(&bytes);
    Some(())
}

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

fn decode_codes(
    bits: &mut Bits,
    lit: &Huff,
    dist: &Huff,
    out: &mut Vec<u8>,
    max_out: usize,
) -> Option<()> {
    loop {
        match lit.decode(bits)? {
            sym @ 0..=255 => {
                if out.len() >= max_out {
                    return None;
                }
                out.push(sym as u8);
            }
            256 => return Some(()),
            sym @ 257..=285 => {
                let i = (sym - 257) as usize;
                let len = usize::from(LEN_BASE[i]) + bits.bits(u32::from(LEN_EXTRA[i]))? as usize;
                let dsym = dist.decode(bits)? as usize;
                if dsym >= DIST_BASE.len() {
                    return None;
                }
                let distance =
                    usize::from(DIST_BASE[dsym]) + bits.bits(u32::from(DIST_EXTRA[dsym]))? as usize;
                if distance == 0 || distance > out.len() || out.len() + len > max_out {
                    return None;
                }
                for _ in 0..len {
                    let b = out[out.len() - distance];
                    out.push(b);
                }
            }
            _ => return None,
        }
    }
}

fn fixed_lit() -> Option<Huff> {
    let mut lens = vec![8u8; 288];
    for len in &mut lens[144..256] {
        *len = 9;
    }
    for len in &mut lens[256..280] {
        *len = 7;
    }
    build_huff(&lens)
}

fn fixed_dist() -> Option<Huff> {
    build_huff(&[5u8; 32])
}

const CL_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

fn dynamic(bits: &mut Bits) -> Option<(Huff, Huff)> {
    let hlit = bits.bits(5)? as usize + 257;
    let hdist = bits.bits(5)? as usize + 1;
    let hclen = bits.bits(4)? as usize + 4;
    if hlit > 286 || hdist > 32 || hclen > CL_ORDER.len() {
        return None;
    }
    let mut cl_len = [0u8; 19];
    for i in 0..hclen {
        cl_len[CL_ORDER[i]] = bits.bits(3)? as u8;
    }
    let cl = build_huff(&cl_len)?;
    let mut lens = vec![0u8; hlit + hdist];
    let mut i = 0;
    while i < lens.len() {
        match cl.decode(bits)? {
            sym @ 0..=15 => {
                lens[i] = sym as u8;
                i += 1;
            }
            16 => {
                if i == 0 {
                    return None;
                }
                let n = 3 + bits.bits(2)? as usize;
                let prev = lens[i - 1];
                if i + n > lens.len() {
                    return None;
                }
                for _ in 0..n {
                    lens[i] = prev;
                    i += 1;
                }
            }
            17 => {
                let n = 3 + bits.bits(3)? as usize;
                if i + n > lens.len() {
                    return None;
                }
                i += n;
            }
            18 => {
                let n = 11 + bits.bits(7)? as usize;
                if i + n > lens.len() {
                    return None;
                }
                i += n;
            }
            _ => return None,
        }
    }
    let lit = build_huff(&lens[..hlit])?;
    let dist = build_huff(&lens[hlit..])?;
    Some((lit, dist))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inflates_a_stored_block() {
        // zlib header, one final stored block, "hello".
        let data = [
            0x78, 0x01, 0x01, 0x05, 0x00, 0xfa, 0xff, b'h', b'e', b'l', b'l', b'o',
        ];
        assert_eq!(inflate_zlib(&data, 32).as_deref(), Some(&b"hello"[..]));
    }
}
