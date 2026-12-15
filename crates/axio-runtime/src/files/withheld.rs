//! Paths that deny rules keep from the model. A listing, such as a
//! search, leaves them out, names included, and skips unread a folder
//! whose every path they cover. Only deny rules withhold a path: an ask
//! rule guards reading a file, and listing its name is not reading it.

use std::fs;
use std::path::Path;

use axio_core::permission::{Decision, Rules, Target};

use super::walk::File;
use super::{FIND, READ};

/// The tools whose deny rules withhold a path: a read of it, or a search
/// that lists it, would be refused.
const TOOLS: [&str; 2] = [READ, FIND];

/// What the deny rules withhold below one working directory. Use it in a
/// [walk](super::walk::Walk::run): decline a folder for which
/// [`Withheld::folder`] holds and skip a file for which
/// [`Withheld::file`] does.
pub struct Withheld<'r> {
    rules: &'r Rules,
    root: &'r Path,
    /// The working directory as rules see it.
    shown: String,
    /// Whether any rule could withhold a path, so that without one a
    /// listing checks nothing.
    active: bool,
}

impl<'r> Withheld<'r> {
    /// `root` is the resolved working directory, as
    /// [`Walk::root`](super::walk::Walk::root) gives it.
    pub fn new(rules: &'r Rules, root: &'r Path) -> Withheld<'r> {
        let active = rules
            .rules()
            .iter()
            .any(|rule| rule.decision() == Decision::Deny && TOOLS.contains(&rule.tool()));
        Withheld {
            rules,
            root,
            shown: rule_path(root),
            active,
        }
    }

    /// Whether to leave out a file: a deny rule matches its path or, for a
    /// link, the file a read would reach through it.
    pub fn file(&self, file: &File<'_>) -> bool {
        if !self.active {
            return false;
        }
        self.denies(&self.absolute(file.path()), Some(file.path()))
            || file.is_link()
                && fs::canonicalize(file.full()).is_ok_and(|target| {
                    let relative = target.strip_prefix(self.root).ok().map(rule_path);
                    self.denies(&rule_path(&target), relative.as_deref())
                })
    }

    /// Whether deny rules withhold every path below a folder, named by its
    /// path from the working directory, so a listing can skip it unread.
    /// Empty names the working directory.
    pub fn folder(&self, path: &str) -> bool {
        if !self.active {
            return false;
        }
        let absolute = self.absolute(path);
        let target = Target {
            absolute: &absolute,
            relative: Some(path),
        };
        TOOLS
            .iter()
            .any(|tool| self.rules.denies_below(tool, target))
    }

    fn denies(&self, absolute: &str, relative: Option<&str>) -> bool {
        let target = Target { absolute, relative };
        TOOLS.iter().any(|tool| self.rules.denies(tool, target))
    }

    fn absolute(&self, path: &str) -> String {
        if path.is_empty() {
            self.shown.clone()
        } else if self.shown.ends_with('/') {
            format!("{}{path}", self.shown)
        } else {
            format!("{}/{path}", self.shown)
        }
    }
}

/// A path as rules see it: `/` between folders and no Windows verbatim
/// prefix.
pub fn rule_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    match text.strip_prefix("//?/") {
        Some(rest) => rest.to_owned(),
        None => text,
    }
}
