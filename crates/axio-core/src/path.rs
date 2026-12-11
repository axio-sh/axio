//! Paths shared by the tools and the modules.

use std::path::{Path, PathBuf};

/// Resolves `path` against `cwd`, expanding a leading `~/`.
pub fn resolve(cwd: &Path, path: &str) -> PathBuf {
    let expanded = match path.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .map(|h| Path::new(&h).join(rest))
            .unwrap_or_else(|| PathBuf::from(path)),
        None => PathBuf::from(path),
    };
    cwd.join(expanded)
}
