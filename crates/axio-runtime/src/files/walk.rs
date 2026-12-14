//! A bounded walk of the files in a folder that skips what Git ignores.
//! File search runs on it, and so can anything else that lists or reads
//! the workspace's files, with the same rules and bounds.
//!
//! - **Confinement.** The walk covers one folder inside the working
//!   directory and never leaves it. It does not follow a link to a folder,
//!   so it cannot loop or escape. A link to a file is returned under its
//!   own path only when its target is a file inside the working directory
//!   and outside version-control internals, so every path it returns can
//!   be read without leaving the workspace; other links are skipped.
//!   Folders and other special files are not returned.
//! - **Ignore rules.** A `.gitignore` in any folder and the repository's
//!   `info/exclude` apply as Git applies them (see [`ignore`]), including
//!   the `.gitignore` files of the folders above the walked one, up to the
//!   repository's top. Outside a repository the `.gitignore` files from
//!   the working directory down still apply. A folder that holds `.git` is
//!   a repository's top, so the rules above it stop there. The user's
//!   global Git excludes are not read. `.git`, `.hg`, `.jj` and `.svn` are
//!   always skipped. Hidden files are returned unless a rule ignores them.
//!   The walked folder itself is searched even when a rule ignores it.
//! - **Bounds.** The walk looks at no more than [`Limits::entries`]
//!   directory entries, ignored ones included, and stops at
//!   [`Limits::time`] or when its [`Cancel`] is cancelled, checking before
//!   each entry. [`Ended`] says which bound stopped it.
//! - **Order.** Each folder's names are sorted by their bytes and a folder
//!   is walked where its name falls, so `a/b.rs` comes before `a.rs` and
//!   the order is the same on every platform.
//! - **Names.** Paths use `/` on every platform. A name that is not valid
//!   UTF-8 is shown with U+FFFD in its place, and [`File::is_exact`] says
//!   so; rules match its bytes.
//!
//! [`ignore`]: super::ignore

use std::ffi::OsString;
use std::fs;
use std::io;
use std::ops::ControlFlow;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use super::ignore::{self, Frame, Stack};
use super::ledger::{fail, is_protected};
use super::{Class, Failure};
use crate::Cancel;

/// Bounds on one walk.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    /// The most directory entries to look at, ignored ones included.
    pub entries: usize,
    /// The longest the walk may take.
    pub time: Duration,
}

impl Limits {
    /// The bounds of one file search.
    pub const SEARCH: Limits = Limits {
        entries: 200_000,
        time: Duration::from_secs(10),
    };
}

/// Why a walk stopped before it covered the whole folder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stopped {
    /// It looked at [`Limits::entries`] entries and more remained.
    Entries,
    /// It ran for [`Limits::time`].
    Time,
    /// Its [`Cancel`] was cancelled.
    Cancelled,
    /// The visitor asked it to stop.
    Visitor,
}

/// How a walk ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ended {
    /// `None` when the walk covered the whole folder.
    pub stopped: Option<Stopped>,
    /// Directory entries looked at.
    pub entries: usize,
    /// Folders that could not be read, which were skipped.
    pub unreadable: usize,
    pub elapsed: Duration,
}

/// A file the walk found.
pub struct File<'w> {
    path: &'w str,
    within: usize,
    full: &'w Path,
    link: bool,
    exact: bool,
}

impl<'w> File<'w> {
    /// A file named directly rather than found by a walk, such as the
    /// file a search's `path` names, already checked as a walk checks the
    /// files it finds. Its path within is its name.
    pub(crate) fn named(path: &'w str, full: &'w Path, link: bool, exact: bool) -> File<'w> {
        let within = path.rfind('/').map_or(0, |slash| slash + 1);
        File {
            path,
            within,
            full,
            link,
            exact,
        }
    }

    /// The path from the working directory, with `/` between names.
    pub fn path(&self) -> &str {
        self.path
    }

    /// The path from the walked folder, with `/` between names.
    pub fn within(&self) -> &str {
        &self.path[self.within..]
    }

    /// Where the file is, to open it.
    pub fn full(&self) -> &Path {
        self.full
    }

    /// Whether the path is a symbolic link to a file in the working
    /// directory.
    pub fn is_link(&self) -> bool {
        self.link
    }

    /// Whether every name on the path is valid UTF-8, so [`File::path`]
    /// names the file exactly.
    pub fn is_exact(&self) -> bool {
        self.exact
    }
}

/// A folder the walk is about to enter.
pub struct Folder<'w> {
    path: &'w str,
    within: usize,
    full: &'w Path,
}

impl Folder<'_> {
    /// The path from the working directory, with `/` between names.
    pub fn path(&self) -> &str {
        self.path
    }

    /// The path from the walked folder, with `/` between names.
    pub fn within(&self) -> &str {
        &self.path[self.within..]
    }

    /// Where the folder is.
    pub fn full(&self) -> &Path {
        self.full
    }
}

/// One walk's folder, rules and bounds, ready to run.
pub struct Walk {
    root: PathBuf,
    folder: PathBuf,
    /// The folder from the root, with `/` between names; empty for the
    /// root.
    shown: String,
    /// The names from the rules' top folder down to the walked folder.
    above: Vec<Vec<u8>>,
    /// The rules of the folders above the walked one.
    stack: Stack,
    exact: bool,
    limits: Limits,
}

impl Walk {
    /// A walk of `folder` inside the working directory `root`. `folder` is
    /// resolved like a file tool's path: from the root, or absolute, and
    /// empty for the root. It must be a folder inside the root, after
    /// links are resolved, and outside version-control internals.
    pub fn new(root: &Path, folder: &str, limits: Limits) -> Result<Walk, Failure> {
        let root = fs::canonicalize(root).map_err(|error| {
            fail(
                Class::Io,
                format!("could not resolve the working directory: {error}"),
            )
        })?;
        let folder = resolve(&root, folder)?;
        let names: Vec<OsString> = folder
            .strip_prefix(&root)
            .expect("a folder inside the root")
            .iter()
            .map(OsString::from)
            .collect();
        let shown = names
            .iter()
            .map(|name| name.to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let exact = names.iter().all(|name| name.to_str().is_some());
        // The nearest folder holding `.git`, up to the file system's root,
        // is the repository's top. Without one the rules start at the root.
        let top = folder
            .ancestors()
            .find(|dir| fs::symlink_metadata(dir.join(".git")).is_ok());
        let (top, repository) = match top {
            Some(top) => (top.to_path_buf(), true),
            None => (root.clone(), false),
        };
        let between = folder.strip_prefix(&top).expect("the top holds the folder");
        let above: Vec<Vec<u8>> = between
            .iter()
            .map(|name| ignore::bytes(name).into_owned())
            .collect();
        let mut stack = Stack::default();
        let mut dir = top.clone();
        for (depth, name) in between.iter().enumerate() {
            let mut frame = Frame {
                depth,
                rules: ignore::load(&dir.join(".gitignore")),
                ..Frame::default()
            };
            if depth == 0 && repository {
                frame.top = true;
                frame.exclude = ignore::exclude_file(&dir.join(".git"))
                    .map(|path| ignore::load(&path))
                    .unwrap_or_default();
            }
            if !frame.is_empty() {
                stack.push(frame);
            }
            dir.push(name);
        }
        Ok(Walk {
            root,
            folder,
            shown,
            above,
            stack,
            exact,
            limits,
        })
    }

    /// The working directory, resolved.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The walked folder from the working directory, with `/` between
    /// names; empty for the working directory itself.
    pub fn folder(&self) -> &str {
        &self.shown
    }

    /// Visits each file in order. `enter` is asked about each folder that
    /// is not ignored before the walk looks inside it; a folder it declines
    /// is skipped unread. A caller filters what it is shown, such as by
    /// approval rules, through `enter` and `visit`. The walk stops
    /// when `visit` breaks or a bound is reached.
    pub fn run(
        &self,
        cancel: &Cancel,
        mut enter: impl FnMut(&Folder<'_>) -> bool,
        mut visit: impl FnMut(&File<'_>) -> ControlFlow<()>,
    ) -> Ended {
        let mut walker = Walker {
            walk: self,
            cancel,
            started: Instant::now(),
            entries: 0,
            unreadable: 0,
            stack: self.stack.clone(),
            above: self.above.clone(),
            path: self.shown.clone(),
            full: self.folder.clone(),
            levels: Vec::new(),
        };
        let stopped = walker.walk(&mut enter, &mut visit).err();
        Ended {
            stopped,
            entries: walker.entries,
            unreadable: walker.unreadable,
            elapsed: walker.started.elapsed(),
        }
    }

    /// Every file's path from the working directory, in order, for a
    /// caller that matches against them all, such as a picker.
    pub fn paths(&self, cancel: &Cancel) -> (Vec<String>, Ended) {
        let mut paths = Vec::new();
        let ended = self.run(
            cancel,
            |_| true,
            |file| {
                paths.push(file.path().to_owned());
                ControlFlow::Continue(())
            },
        );
        (paths, ended)
    }
}

/// Resolves a folder argument against the root: it must exist, be a
/// folder inside the root after links are resolved, and lie outside
/// version-control internals.
pub(crate) fn resolve(root: &Path, argument: &str) -> Result<PathBuf, Failure> {
    let shown = if argument.is_empty() { "." } else { argument };
    let folder = match fs::canonicalize(root.join(shown)) {
        Ok(folder) => folder,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(fail(Class::Missing, format!("{shown} does not exist")));
        }
        Err(error) => {
            return Err(fail(
                Class::Io,
                format!("could not resolve {shown}: {error}"),
            ));
        }
    };
    let Ok(inside) = folder.strip_prefix(root) else {
        return Err(fail(
            Class::Invalid,
            format!("{shown} is outside the working directory, and searches stay inside it"),
        ));
    };
    if protected(inside) {
        return Err(fail(
            Class::Protected,
            format!("{shown} is inside version-control internals, which searches skip"),
        ));
    }
    if !fs::metadata(&folder).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(fail(
            Class::Invalid,
            format!("{shown} is a file, not a folder"),
        ));
    }
    Ok(folder)
}

/// Whether a path from the working directory passes through
/// version-control internals.
pub(crate) fn protected(inside: &Path) -> bool {
    inside.components().any(|component| match component {
        Component::Normal(name) => is_protected(name),
        _ => false,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Folder,
    File,
    Link,
    Other,
}

struct Item {
    name: OsString,
    kind: Kind,
}

/// A folder being walked: its sorted entries and how far the walk is.
struct Level {
    items: Vec<Item>,
    next: usize,
    /// Whether the folder pushed a frame of rules.
    framed: bool,
    /// The length of the path before the folder's name was added, or
    /// `None` for the walked folder.
    restore: Option<usize>,
    /// Whether the path was exact before the folder's name was added.
    exact: bool,
}

struct Walker<'w> {
    walk: &'w Walk,
    cancel: &'w Cancel,
    started: Instant,
    entries: usize,
    unreadable: usize,
    stack: Stack,
    above: Vec<Vec<u8>>,
    path: String,
    full: PathBuf,
    levels: Vec<Level>,
}

impl Walker<'_> {
    fn walk(
        &mut self,
        enter: &mut impl FnMut(&Folder<'_>) -> bool,
        visit: &mut impl FnMut(&File<'_>) -> ControlFlow<()>,
    ) -> Result<(), Stopped> {
        let within = if self.path.is_empty() {
            0
        } else {
            self.path.len() + 1
        };
        let mut exact = self.walk.exact;
        self.check()?;
        if !self.open(None, exact)? {
            return Ok(());
        }
        while let Some(level) = self.levels.last_mut() {
            let Some(item) = level.items.get_mut(level.next) else {
                let level = self.levels.pop().expect("a level");
                if level.framed {
                    self.stack.pop();
                }
                if let Some(length) = level.restore {
                    self.leave(length);
                    exact = level.exact;
                }
                continue;
            };
            level.next += 1;
            let name = std::mem::take(&mut item.name);
            let kind = item.kind;
            self.check()?;
            if kind == Kind::Other || is_protected(&name) {
                continue;
            }
            let bytes = ignore::bytes(&name);
            if self
                .stack
                .ignored(&self.above, &bytes, kind == Kind::Folder)
            {
                continue;
            }
            let length = self.path.len();
            let was_exact = exact;
            exact &= name.to_str().is_some();
            self.full.push(&name);
            if !self.path.is_empty() {
                self.path.push('/');
            }
            self.path.push_str(&name.to_string_lossy());
            if kind == Kind::Folder {
                self.above.push(bytes.into_owned());
                let entered = enter(&Folder {
                    path: &self.path,
                    within,
                    full: &self.full,
                });
                if !entered || !self.open(Some(length), was_exact)? {
                    self.leave(length);
                    exact = was_exact;
                }
                continue;
            }
            let link = kind == Kind::Link;
            let flow = if !link || self.linked_file() {
                visit(&File {
                    path: &self.path,
                    within,
                    full: &self.full,
                    link,
                    exact,
                })
            } else {
                ControlFlow::Continue(())
            };
            self.full.pop();
            self.path.truncate(length);
            exact = was_exact;
            if flow.is_break() {
                return Err(Stopped::Visitor);
            }
        }
        Ok(())
    }

    /// Undoes entering a folder.
    fn leave(&mut self, length: usize) {
        self.above.pop();
        self.full.pop();
        self.path.truncate(length);
    }

    fn check(&self) -> Result<(), Stopped> {
        if self.cancel.is_cancelled() {
            return Err(Stopped::Cancelled);
        }
        if self.started.elapsed() >= self.walk.limits.time {
            return Err(Stopped::Time);
        }
        Ok(())
    }

    /// Reads the folder at `self.full` and makes it the current level.
    /// Returns false, counting it, when it cannot be read.
    fn open(&mut self, restore: Option<usize>, exact: bool) -> Result<bool, Stopped> {
        let Ok(reader) = fs::read_dir(&self.full) else {
            self.unreadable += 1;
            return Ok(false);
        };
        let mut items = Vec::new();
        for entry in reader {
            if self.entries == self.walk.limits.entries {
                return Err(Stopped::Entries);
            }
            self.entries += 1;
            if self.entries.is_multiple_of(256) {
                self.check()?;
            }
            let Ok(entry) = entry else {
                continue;
            };
            let kind = match entry.file_type() {
                Ok(kind) if kind.is_symlink() => Kind::Link,
                Ok(kind) if kind.is_dir() => Kind::Folder,
                Ok(kind) if kind.is_file() => Kind::File,
                _ => Kind::Other,
            };
            items.push(Item {
                name: entry.file_name(),
                kind,
            });
        }
        items.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        let mut frame = Frame {
            depth: self.above.len(),
            ..Frame::default()
        };
        for item in &items {
            if item.name == ".gitignore" && item.kind == Kind::File {
                frame.rules = ignore::load(&self.full.join(".gitignore"));
            } else if item.name == ".git" {
                frame.top = true;
                frame.exclude = ignore::exclude_file(&self.full.join(".git"))
                    .map(|path| ignore::load(&path))
                    .unwrap_or_default();
            }
        }
        let framed = !frame.is_empty();
        if framed {
            self.stack.push(frame);
        }
        self.levels.push(Level {
            items,
            next: 0,
            framed,
            restore,
            exact,
        });
        Ok(true)
    }

    /// Whether the link at `self.full` leads to a file inside the root and
    /// outside version-control internals.
    fn linked_file(&self) -> bool {
        reaches_file(&self.walk.root, &self.full)
    }
}

/// Whether the link `link` leads to a file inside the resolved working
/// directory `root` and outside version-control internals.
pub(crate) fn reaches_file(root: &Path, link: &Path) -> bool {
    let Ok(target) = fs::canonicalize(link) else {
        return false;
    };
    let Ok(inside) = target.strip_prefix(root) else {
        return false;
    };
    !protected(inside) && fs::metadata(&target).is_ok_and(|metadata| metadata.is_file())
}

#[cfg(test)]
mod tests;
