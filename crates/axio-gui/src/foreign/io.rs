//! Open a log without following a link, and stop at a byte or record cap.

use super::{Limits, Skipped};
use std::fs::File;
use std::io::Read;
use std::path::Path;

pub(crate) struct Loaded {
    pub lines: Vec<String>,
    pub skipped: Skipped,
    pub capped: bool,
}

pub(crate) fn load(path: &Path, limits: Limits) -> Result<Loaded, String> {
    let mut file = open_regular(path)?;
    let cap = usize::try_from(limits.max_bytes).unwrap_or(usize::MAX);
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    while buf.len() < cap {
        let room = (cap - buf.len()).min(chunk.len());
        let read = match file.read(&mut chunk[..room]) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        buf.extend_from_slice(&chunk[..read]);
    }
    let extra = if buf.len() >= cap {
        probe(&mut file)
    } else {
        false
    };
    Ok(split_lines(&buf, limits.max_records, extra))
}

fn probe(file: &mut File) -> bool {
    let mut byte = [0u8; 1];
    match file.read(&mut byte) {
        Ok(0) => false,
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
            matches!(file.read(&mut byte), Ok(n) if n > 0)
        }
        Err(_) => false,
    }
}

fn split_lines(buf: &[u8], max_records: usize, extra: bool) -> Loaded {
    let mut lines = Vec::new();
    let mut skipped = Skipped::default();
    let mut capped = extra;
    let mut taken = 0usize;
    let mut start = 0usize;
    for (i, byte) in buf.iter().enumerate() {
        if *byte != b'\n' {
            continue;
        }
        if taken == max_records {
            capped = true;
            return Loaded {
                lines,
                skipped,
                capped,
            };
        }
        if take_line(&buf[start..i], &mut lines, &mut skipped) {
            taken += 1;
        }
        start = i + 1;
    }
    if start < buf.len() {
        if taken == max_records {
            capped = true;
        } else if extra {
            skipped.truncated += 1;
            capped = true;
        } else if take_line(&buf[start..], &mut lines, &mut skipped) {
            // A last line with no newline is still a whole record.
        }
    } else if extra {
        capped = true;
    }
    Loaded {
        lines,
        skipped,
        capped,
    }
}

/// `true` when the slice was a record (including one that was not valid text).
fn take_line(raw: &[u8], lines: &mut Vec<String>, skipped: &mut Skipped) -> bool {
    let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
    let Ok(text) = std::str::from_utf8(raw) else {
        skipped.malformed += 1;
        return true;
    };
    if text.trim().is_empty() {
        return false;
    }
    lines.push(text.trim().to_string());
    true
}

pub(crate) fn open_regular(path: &Path) -> Result<File, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if linked(&meta) {
        return Err(format!("{}: not following a link", path.display()));
    }
    if !meta.is_file() {
        return Err(format!("{}: not a regular file", path.display()));
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NOFOLLOW | O_NONBLOCK. A swapped link fails; a swapped fifo does not block.
        #[cfg(target_os = "macos")]
        const FLAGS: i32 = 0x100 | 0x4;
        #[cfg(all(target_os = "linux", any(target_arch = "arm", target_arch = "aarch64")))]
        const FLAGS: i32 = 0x8000 | 0x800;
        #[cfg(all(
            target_os = "linux",
            not(any(target_arch = "arm", target_arch = "aarch64"))
        ))]
        const FLAGS: i32 = 0x20000 | 0x800;
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        const FLAGS: i32 = 0;
        options.custom_flags(FLAGS);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let opened = file
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if linked(&opened) {
        return Err(format!("{}: not following a link", path.display()));
    }
    if !opened.is_file() {
        return Err(format!("{}: not a regular file", path.display()));
    }
    Ok(file)
}

pub(crate) fn linked(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink() || reparse(meta)
}

#[cfg(windows)]
fn reparse(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn reparse(_: &std::fs::Metadata) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::foreign::{Temp, link_file};

    #[test]
    fn refuses_a_link_and_a_directory() {
        let tmp = Temp::new();
        let real = tmp.file("real.jsonl", "{}\n");
        let link = tmp.path.join("link.jsonl");
        link_file(&real, &link);
        let err = open_regular(&link).unwrap_err();
        assert!(err.contains("not following a link"), "{err}");
        let dangling = tmp.path.join("dangling.jsonl");
        link_file(&tmp.path.join("missing.jsonl"), &dangling);
        let err = open_regular(&dangling).unwrap_err();
        assert!(err.contains("not following a link"), "{err}");
        let err = open_regular(&tmp.path).unwrap_err();
        assert!(err.contains("not a regular file"), "{err}");
    }

    #[test]
    fn a_hard_link_is_the_file() {
        let tmp = Temp::new();
        let real = tmp.file("real.jsonl", "{\"a\":1}\n");
        let hard = tmp.path.join("hard.jsonl");
        std::fs::hard_link(&real, &hard).unwrap();
        let loaded = load(&hard, Limits::default()).unwrap();
        assert_eq!(loaded.lines, vec!["{\"a\":1}".to_string()]);
        assert!(!loaded.capped);
    }

    #[test]
    fn caps_cut_a_partial_line_and_later_records() {
        let tmp = Temp::new();
        let body = "aaaa\nbbbbbbbb\ncccc\n";
        let path = tmp.file("cap.jsonl", body);
        let loaded = load(
            &path,
            Limits {
                max_bytes: 7,
                max_records: 10,
            },
        )
        .unwrap();
        assert_eq!(loaded.lines, vec!["aaaa".to_string()]);
        assert_eq!(loaded.skipped.truncated, 1);
        assert!(loaded.capped);

        let loaded = load(
            &path,
            Limits {
                max_bytes: 100,
                max_records: 1,
            },
        )
        .unwrap();
        assert_eq!(loaded.lines, vec!["aaaa".to_string()]);
        assert_eq!(loaded.skipped.truncated, 0);
        assert!(loaded.capped);
    }

    #[test]
    fn invalid_text_is_malformed_and_blank_lines_are_not_records() {
        let tmp = Temp::new();
        let mut body = b"\n\n".to_vec();
        body.extend_from_slice(&[0xff, 0xfe]);
        body.push(b'\n');
        body.extend_from_slice(b"{\"ok\":true}\n");
        let path = tmp.path.join("bad.jsonl");
        std::fs::write(&path, body).unwrap();
        let loaded = load(&path, Limits::default()).unwrap();
        assert_eq!(loaded.lines, vec!["{\"ok\":true}".to_string()]);
        assert_eq!(loaded.skipped.malformed, 1);
        assert!(!loaded.capped);
    }
}
