//! Derived from visible committed prose only. Never forward supplied OSC bytes.
use std::path::{Component, Path, PathBuf};

#[derive(Debug)]
pub(super) struct Links {
    pub root: Option<PathBuf>,
}

pub(super) struct Link {
    pub start: usize,
    pub end: usize,
    pub target: String,
}

impl Links {
    pub fn scan(&self, text: &str, first: bool, last: bool) -> Vec<Link> {
        let mut links = Vec::new();
        let mut offset = 0;
        // Limit file lookups, including on generated lines.
        for word in text.split_inclusive(char::is_whitespace).take(128) {
            let start = offset;
            offset += word.len();
            let token = word.trim_end();
            if token.is_empty()
                || token.len() > 2048
                || (!first && start == 0)
                || (!last && offset == text.len() && word == token)
            {
                continue;
            }
            let visible = token.trim_start_matches(['(', '[', '<', '"', '\'']);
            let start = start + token.len() - visible.len();
            let mut visible = visible.trim_end_matches(['.', ',', ';', '!', ']', '>', '"', '\'']);
            let extra = visible
                .matches(')')
                .count()
                .saturating_sub(visible.matches('(').count());
            for _ in 0..extra {
                visible = visible.strip_suffix(')').unwrap_or(visible);
            }
            if !visible.is_ascii() || visible.bytes().any(|b| b.is_ascii_control() || b == b'\\') {
                continue;
            }
            let target = if let Some(rest) = visible
                .strip_prefix("https://")
                .or_else(|| visible.strip_prefix("http://"))
            {
                let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
                let host = match authority.split_once(':') {
                    None => authority,
                    Some((host, port)) if port.parse::<std::num::NonZeroU16>().is_ok() => host,
                    _ => continue,
                };
                if host.split('.').any(|part| {
                    part.is_empty()
                        || part.starts_with('-')
                        || part.ends_with('-')
                        || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }) {
                    continue;
                }
                visible.to_owned()
            } else if let Some(target) = self
                .root
                .as_deref()
                .and_then(|root| file_target(root, visible))
            {
                target
            } else {
                continue;
            };
            links.push(Link {
                start,
                end: start + visible.len(),
                target,
            });
        }
        links
    }
}

fn file_target(root: &Path, token: &str) -> Option<String> {
    let (name, line) = match token.rsplit_once(':') {
        Some((name, line)) => (name, Some(line.parse::<std::num::NonZeroU32>().ok()?)),
        None => (token, None),
    };
    if name.contains(':') || name.starts_with('/') || !name.contains('.') || name.len() > 512 {
        return None;
    }
    let mut path = root.to_owned();
    let mut file = None;
    for component in Path::new(name).components() {
        match component {
            Component::CurDir => continue,
            Component::Normal(part) => path.push(part),
            _ => return None,
        }
        let meta = path.symlink_metadata().ok()?;
        if meta.is_symlink() {
            return None;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return None;
            }
        }
        file = Some(meta);
    }
    let meta = file?;
    if !meta.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 != 0 {
            return None;
        }
    }
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    #[cfg(windows)]
    if !matches!(
        extension.as_str(),
        "rs" | "txt"
            | "md"
            | "toml"
            | "json"
            | "yaml"
            | "yml"
            | "css"
            | "ts"
            | "tsx"
            | "c"
            | "h"
            | "cpp"
            | "go"
            | "java"
            | "swift"
            | "log"
            | "lock"
            | "diff"
            | "patch"
    ) {
        return None;
    }
    #[cfg(unix)]
    if matches!(
        extension.as_str(),
        "exe"
            | "com"
            | "bat"
            | "cmd"
            | "msi"
            | "ps1"
            | "vbs"
            | "lnk"
            | "url"
            | "desktop"
            | "command"
            | "scr"
            | "app"
            | "hta"
            | "jar"
            | "wsf"
    ) {
        return None;
    }
    let canonical = path.canonicalize().ok()?;
    if !canonical.starts_with(root) {
        return None;
    }
    uri(&canonical, line)
}

fn uri(path: &Path, line: Option<std::num::NonZeroU32>) -> Option<String> {
    use std::fmt::Write;
    let raw = path.to_str()?;
    #[cfg(windows)]
    let raw = {
        let drive = raw.strip_prefix(r"\\?\").unwrap_or(raw);
        if drive.as_bytes().get(1) != Some(&b':') {
            return None;
        }
        format!("/{}", drive.replace('\\', "/"))
    };
    let mut target = String::from("file://");
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~:".contains(&byte) {
            target.push(char::from(byte));
        } else {
            write!(target, "%{byte:02X}").ok()?;
        }
    }
    if let Some(line) = line {
        write!(target, "#L{line}").ok()?;
    }
    Some(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_preserve_balanced_parentheses_and_ignore_invalid_authorities() {
        let links = Links { root: None }.scan(
            "(https://example.org/wiki/Function_(math)). http://:80 https://x:bad file:///tmp/x",
            true,
            true,
        );
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].target, "https://example.org/wiki/Function_(math)");
    }

    #[cfg(unix)]
    #[test]
    fn file_uris_encode_paths_without_injecting_another_fragment() {
        assert_eq!(
            uri(Path::new("/a b/雪#1%.rs"), None).unwrap(),
            "file:///a%20b/%E9%9B%AA%231%25.rs"
        );
    }
}
