//! Where Axio keeps the user's files, and which folder is the project.
//!
//! One environment variable, [`DIR_VARIABLE`], moves the user's
//! configuration and data into a single directory. Otherwise
//! configuration lives in `$XDG_CONFIG_HOME/axio`, or `~/.config/axio`,
//! and data in `$XDG_DATA_HOME/axio`, or `~/.local/share/axio`, on Linux
//! and macOS, and in `%APPDATA%\axio` and `%LOCALAPPDATA%\axio` on
//! Windows. An earlier release's variable and folder are never consulted.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

/// The environment variable that moves all of Axio's user data into one
/// directory. A working name.
pub const DIR_VARIABLE: &str = "AXIO_DIR";

/// The folders Axio reads and writes besides the working directory.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Places {
    pub home: Option<PathBuf>,
    /// The user's configuration: the personal instruction file and user
    /// settings.
    pub config: Option<PathBuf>,
    /// The user's data: sessions and trust decisions.
    pub data: Option<PathBuf>,
}

impl Places {
    /// From the environment. A relative [`DIR_VARIABLE`] is an error, so
    /// nothing is read from or written to a place the user did not mean.
    pub fn from_env() -> io::Result<Places> {
        Self::from_lookup(&|name| std::env::var_os(name))
    }

    pub(crate) fn from_lookup(var: &dyn Fn(&str) -> Option<OsString>) -> io::Result<Places> {
        let absolute = |name: &str| {
            var(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let home = absolute(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
        if let Some(dir) = var(DIR_VARIABLE).filter(|value| !value.is_empty()) {
            let dir = PathBuf::from(dir);
            if !dir.is_absolute() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{DIR_VARIABLE} must be an absolute path"),
                ));
            }
            return Ok(Places {
                home,
                config: Some(dir.clone()),
                data: Some(dir),
            });
        }
        let (config, data) = if cfg!(windows) {
            (absolute("APPDATA"), absolute("LOCALAPPDATA"))
        } else {
            let under = |path: &str| home.as_ref().map(|home| home.join(path));
            (
                absolute("XDG_CONFIG_HOME").or_else(|| under(".config")),
                absolute("XDG_DATA_HOME").or_else(|| under(".local/share")),
            )
        };
        Ok(Places {
            config: config.map(|dir| dir.join("axio")),
            data: data.map(|dir| dir.join("axio")),
            home,
        })
    }

    /// The project folder of `workspace`, a canonical path: the root of
    /// the repository it is in, or the workspace itself outside one. The
    /// home folder is never a project, so it gives `None`.
    pub fn project(&self, workspace: &Path) -> Option<PathBuf> {
        let folder = repository(workspace).unwrap_or(workspace);
        let home = self
            .home
            .as_deref()
            .and_then(|home| fs::canonicalize(home).ok());
        (home.as_deref() != Some(folder)).then(|| folder.to_path_buf())
    }
}

/// The nearest folder from `workspace` up that holds a `.git`, `.hg` or
/// `.jj` entry.
pub(crate) fn repository(workspace: &Path) -> Option<&Path> {
    workspace.ancestors().find(|folder| {
        [".git", ".hg", ".jj"]
            .iter()
            .any(|marker| fs::symlink_metadata(folder.join(marker)).is_ok())
    })
}
