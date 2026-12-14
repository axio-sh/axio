//! Instruction files in the open `AGENTS.md` format.
//!
//! [`load`] reads the personal file from the user's configuration
//! directory, then each `AGENTS.md` from the repository root down to the
//! working directory. Outside a repository the walk starts at the home
//! directory, or at the working directory itself when that is not inside
//! home. No file above the repository root, and none below the working
//! directory, is read.
//!
//! A project file may be a symbolic link only to a file inside its own
//! folder, and the personal file only to one inside the home directory.
//! Each file is cut at [`Limits::file`] bytes. Files are then admitted by
//! priority until [`Limits::total`] is reached: the personal file first,
//! then project files from the working directory outward, so the files
//! farthest from the work are dropped first. Every file left out is
//! listed with the reason.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use crate::session::DIR_VARIABLE;

/// The instruction file's name, in every folder.
pub const FILE: &str = "AGENTS.md";

/// Byte limits on what instruction files add to every request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    /// The most bytes kept of one file.
    pub file: usize,
    /// The most bytes kept of all files together.
    pub total: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            file: 32 * 1024,
            total: 64 * 1024,
        }
    }
}

/// Where an instruction file comes from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    /// The user's own file, for every session.
    Personal,
    /// A file of the repository or folder being worked in.
    Project,
}

/// One instruction file as loaded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct File {
    pub path: PathBuf,
    /// The path as people read it: relative to the working directory for
    /// a project file, and under `~` when it is inside home.
    pub name: String,
    pub source: Source,
    pub text: String,
    /// The file's size in bytes when it was read.
    pub size: u64,
    /// Whether the text stops at the file limit.
    pub truncated: bool,
}

/// Why an instruction file was left out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Skip {
    /// A symbolic link that leads outside the folder it may link within.
    Link,
    /// Files of higher priority already reached the total limit.
    Total,
    /// The file is not UTF-8 text.
    Text,
    /// The file could not be read, or is not a regular file.
    Unreadable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Skipped {
    pub path: PathBuf,
    pub name: String,
    pub source: Source,
    pub reason: Skip,
}

/// What [`load`] found, in prompt order: the personal file first, then
/// project files from the root down, so closer files come later and take
/// precedence.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Instructions {
    pub files: Vec<File>,
    pub skipped: Vec<Skipped>,
}

/// The folders [`load`] consults besides the working directory.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Places {
    /// The folder of the personal instruction file.
    pub personal: Option<PathBuf>,
    pub home: Option<PathBuf>,
}

impl Places {
    /// From the environment. The data-location variable moves the personal
    /// file with all other user data. Otherwise it lives in the platform's
    /// configuration directory: `$XDG_CONFIG_HOME/axio`, or
    /// `~/.config/axio`, on Linux and macOS, and `%APPDATA%\axio` on
    /// Windows. An earlier release's variable and folder are never read.
    pub fn from_env() -> Places {
        Self::from_lookup(&|name| std::env::var_os(name))
    }

    pub(crate) fn from_lookup(var: &dyn Fn(&str) -> Option<OsString>) -> Places {
        let absolute = |name: &str| {
            var(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let home = absolute(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
        let config = if cfg!(windows) {
            absolute("APPDATA")
        } else {
            absolute("XDG_CONFIG_HOME").or_else(|| home.as_ref().map(|home| home.join(".config")))
        };
        let personal = absolute(DIR_VARIABLE).or_else(|| config.map(|config| config.join("axio")));
        Places { personal, home }
    }
}

/// Loads the instruction files for `workspace`, a canonical path.
pub fn load(workspace: &Path, places: &Places, limits: Limits) -> Instructions {
    let home = places
        .home
        .as_deref()
        .and_then(|home| fs::canonicalize(home).ok());
    let folders = folders(workspace, home.as_deref());
    // Candidates in priority order, each with its place in the prompt.
    let mut candidates = Vec::new();
    if let Some(folder) = &places.personal {
        // Named under home however either path was spelled.
        let folder = fs::canonicalize(folder).unwrap_or_else(|_| folder.clone());
        let path = folder.join(FILE);
        let name = match home
            .as_deref()
            .and_then(|home| path.strip_prefix(home).ok())
        {
            Some(rest) => format!("~/{}", slashes(rest)),
            None => path.display().to_string(),
        };
        candidates.push((0, path, name, home.clone(), Source::Personal));
    }
    for (depth, folder) in folders.iter().rev().enumerate() {
        let name = format!("{}{FILE}", "../".repeat(depth));
        let place = folders.len() - depth;
        candidates.push((
            place,
            folder.join(FILE),
            name,
            Some(folder.clone()),
            Source::Project,
        ));
    }
    let mut room = limits.total;
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    for (place, path, name, within, source) in candidates {
        let reason = match read(&path, within.as_deref(), limits.file) {
            Ok(None) => continue,
            Ok(Some((text, size, truncated))) if text.len() <= room => {
                room -= text.len();
                files.push((
                    place,
                    File {
                        path,
                        name,
                        source,
                        text,
                        size,
                        truncated,
                    },
                ));
                continue;
            }
            Ok(Some(_)) => Skip::Total,
            Err(reason) => reason,
        };
        skipped.push((
            place,
            Skipped {
                path,
                name,
                source,
                reason,
            },
        ));
    }
    files.sort_by_key(|(place, _)| *place);
    skipped.sort_by_key(|(place, _)| *place);
    Instructions {
        files: files.into_iter().map(|(_, file)| file).collect(),
        skipped: skipped.into_iter().map(|(_, skipped)| skipped).collect(),
    }
}

/// The folders whose files apply, from the top of the walk down to the
/// working directory.
fn folders(workspace: &Path, home: Option<&Path>) -> Vec<PathBuf> {
    let root = workspace.ancestors().find(|folder| {
        [".git", ".hg", ".jj"]
            .iter()
            .any(|marker| fs::symlink_metadata(folder.join(marker)).is_ok())
    });
    let top = root
        .or_else(|| home.filter(|home| workspace.starts_with(home)))
        .unwrap_or(workspace);
    let mut folders: Vec<PathBuf> = workspace
        .ancestors()
        .take_while(|folder| folder.starts_with(top))
        .map(Path::to_path_buf)
        .collect();
    folders.reverse();
    folders
}

/// The file's text, size and whether it was cut, or `None` when there is
/// no file or nothing in it. A link must lead inside `within`.
fn read(
    path: &Path,
    within: Option<&Path>,
    limit: usize,
) -> Result<Option<(String, u64, bool)>, Skip> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Skip::Unreadable),
    };
    if metadata.file_type().is_symlink() {
        let target = fs::canonicalize(path).map_err(|_| Skip::Link)?;
        if !within.is_some_and(|within| target.starts_with(within)) {
            return Err(Skip::Link);
        }
    }
    let file = fs::File::open(path).map_err(|_| Skip::Unreadable)?;
    let metadata = file.metadata().map_err(|_| Skip::Unreadable)?;
    if !metadata.is_file() {
        return Err(Skip::Unreadable);
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Skip::Unreadable)?;
    let truncated = bytes.len() > limit;
    bytes.truncate(limit);
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        // The limit may split the last character.
        Err(error) if truncated && error.utf8_error().error_len().is_none() => {
            let valid = error.utf8_error().valid_up_to();
            let mut bytes = error.into_bytes();
            bytes.truncate(valid);
            String::from_utf8(bytes).map_err(|_| Skip::Text)?
        }
        Err(_) => return Err(Skip::Text),
    };
    if text.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some((text, metadata.len(), truncated)))
}

/// A relative path with `/` between folders, as people write it.
fn slashes(path: &Path) -> String {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests;
