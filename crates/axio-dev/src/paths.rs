//! Where ax-dev keeps its clone, builds and the dev home.
//!
//! The cache is `~/.local/share/axio-dev` on Unix and `%LOCALAPPDATA%\axio-dev`
//! on Windows. `AXIO_DEV_CACHE` points at another directory; tests and a
//! manual run use it so nothing is written under the real home.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub fn cache_dir() -> PathBuf {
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
}
