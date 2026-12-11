//! Where ax-dev keeps its clone, builds and the dev home.
//!
//! The cache is `~/.local/share/axio-dev` on Unix and `%LOCALAPPDATA%\axio-dev`
//! on Windows. `AXIO_DEV_CACHE` points at another directory; tests and a
//! manual run use it so nothing is written under the real home.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

/// `AXIO_DEV_CACHE`, resolved to an absolute path. A relative value is anchored
/// at the current directory when ax-dev starts, so a later working-directory
/// change does not point the cache somewhere else.
pub fn cache_dir() -> PathBuf {
    absolute_dir(cache_dir_raw())
}

fn cache_dir_raw() -> PathBuf {
    if let Some(dir) = std::env::var_os("AXIO_DEV_CACHE") {
        return PathBuf::from(dir);
    }
    if cfg!(windows) {
        let base = std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| ".".into());
        return Path::new(&base).join("axio-dev");
    }
    let home = std::env::var_os("HOME").unwrap_or_else(|| ".".into());
    Path::new(&home)
        .join(".local")
        .join("share")
        .join("axio-dev")
}

pub fn absolute_dir(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

/// One cache path component: `[0-9a-z.+#-]`, never empty, `.`, or `..`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && !id.contains("..")
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'z' | b'.' | b'+' | b'#' | b'-'))
}

fn is_reparse(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    reparse_point(meta)
}

#[cfg(windows)]
fn reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn reparse_point(_: &std::fs::Metadata) -> bool {
    false
}

/// `cache/<kind>/<id>` after rejecting a bad id, a `..` component, and any
/// symlink or reparse point on the managed directory or an ancestor inside
/// the cache. `kind` is `trees` or `bin`.
pub fn managed(cache: &Path, kind: &str, id: &str) -> Result<PathBuf, String> {
    if kind != "trees" && kind != "bin" {
        return Err(format!("refusing to use cache directory {kind}"));
    }
    if !valid_id(id) {
        return Err(format!("refusing build id {id}"));
    }
    let cache = absolute_dir(cache.to_path_buf());
    let target = cache.join(kind).join(id);
    if target
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(format!(
            "refusing to touch {} outside the cache",
            target.display()
        ));
    }
    let resolved = absolute_dir(target.clone());
    if !resolved.starts_with(&cache) {
        return Err(format!(
            "refusing to touch {} outside the cache",
            target.display()
        ));
    }
    refuse_reparse(&cache, &target)?;
    Ok(target)
}

/// Walks from the cache down to `target`. An intermediate symlink would make
/// a later check follow it, so each existing component is examined first.
fn refuse_reparse(cache: &Path, target: &Path) -> Result<(), String> {
    let rest = target
        .strip_prefix(cache)
        .map_err(|_| format!("refusing to touch {} outside the cache", target.display()))?;
    let mut prefix = cache.to_path_buf();
    for component in rest.components() {
        prefix.push(component);
        match std::fs::symlink_metadata(&prefix) {
            Ok(meta) if is_reparse(&meta) => {
                return Err(format!(
                    "refusing to use {}: it is a symlink",
                    prefix.display()
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(format!("{}: {e}", prefix.display())),
        }
    }
    Ok(())
}

/// The agent directory the dev build gets as `AXIO_HOME`.
pub fn dev_home(cache: &Path) -> PathBuf {
    cache.join("home")
}

/// The release's agent directory: `AXIO_HOME` when the user set it, otherwise
/// `<user home>/.axio/agent`. Same rule as `axio_core::context::agent_dir`.
pub fn release_agent(axio_home: Option<&Path>, user_home: &Path) -> PathBuf {
    match axio_home {
        Some(dir) => dir.to_path_buf(),
        None => user_home.join(".axio").join("agent"),
    }
}

pub fn release_agent_dir() -> PathBuf {
    let user = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .unwrap_or_else(|| ".".into());
    release_agent(
        std::env::var_os("AXIO_HOME").map(PathBuf::from).as_deref(),
        Path::new(&user),
    )
}

pub fn repo_dir(cache: &Path) -> PathBuf {
    cache.join("src")
}

pub fn tree_dir(cache: &Path, id: &str) -> PathBuf {
    cache.join("trees").join(id)
}

pub fn bin_dir(cache: &Path, id: &str) -> PathBuf {
    cache.join("bin").join(id)
}

/// `axio`, never `ax-dev` or `axio-<profile>`: the file name is what axio
/// reads as a profile command (`axio-full`, `ax-min`).
pub fn axio_bin_name() -> &'static str {
    if cfg!(windows) { "axio.exe" } else { "axio" }
}

pub fn binary(cache: &Path, id: &str) -> PathBuf {
    bin_dir(cache, id).join(axio_bin_name())
}

/// `axio` on `PATH`, then `ax`. Skips a copy inside the cache.
pub fn find_release(path: impl AsRef<OsStr>, cache: &Path) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["axio.exe", "ax.exe"]
    } else {
        &["axio", "ax"]
    };
    for dir in std::env::split_paths(path.as_ref()) {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() && !candidate.starts_with(cache) {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_home_is_not_the_release_home() {
        let user = Path::new("/Users/ada");
        let cache = Path::new("/tmp/axio-dev-cache");
        assert_eq!(dev_home(cache), cache.join("home"));
        assert_eq!(release_agent(None, user), user.join(".axio").join("agent"));
        assert_ne!(dev_home(cache), release_agent(None, user));
        assert_eq!(
            release_agent(Some(Path::new("/custom/agent")), user),
            PathBuf::from("/custom/agent")
        );
    }

    #[test]
    fn finds_axio_on_path_and_skips_the_cache() {
        let root = std::env::temp_dir().join(format!("ax-dev-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bin = root.join("bin");
        let cache = root.join("cache");
        std::fs::create_dir_all(cache.join("bin")).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let name = if cfg!(windows) { "axio.exe" } else { "axio" };
        std::fs::write(bin.join(name), b"#!/bin/sh\n").unwrap();
        std::fs::write(cache.join("bin").join(name), b"#!/bin/sh\n").unwrap();
        let path = std::env::join_paths([cache.join("bin"), bin.clone()]).unwrap();
        let found = find_release(&path, &cache).unwrap();
        assert_eq!(found, bin.join(name));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_relative_cache_path_is_absolute() {
        let abs = absolute_dir(PathBuf::from("rel-axio-dev"));
        assert!(abs.is_absolute());
        assert!(abs.ends_with("rel-axio-dev"));
    }

    #[test]
    fn build_ids_are_a_single_safe_path_component() {
        assert!(valid_id("0123456789abcdef0123456789abcdef01234567"));
        assert!(valid_id("0.13.2-dev.4"));
        assert!(valid_id("0.13.2-dev.4+ff5c632"));
        assert!(valid_id("#173"));
        assert!(!valid_id(""));
        assert!(!valid_id("."));
        assert!(!valid_id(".."));
        assert!(!valid_id("../../victim"));
        assert!(!valid_id(r"..\victim"));
        assert!(!valid_id("ABC1234"));
        assert!(!valid_id("nested/id"));
    }

    #[test]
    fn managed_paths_reject_a_traversal_id() {
        let root = std::env::temp_dir().join(format!("ax-dev-managed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cache = root.join("cache");
        std::fs::create_dir_all(cache.join("bin")).unwrap();
        let err = managed(&cache, "bin", "../../victim").unwrap_err();
        assert!(err.contains("refusing"), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
