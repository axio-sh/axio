//! Paths that deny rules keep from the model. A listing, such as a
//! search, leaves them out, names included, and skips unread a folder
//! whose every path they cover. A search honours the deny rules that
//! name it and those for `read_file`, since it shows what a read would;
//! a rule for one search does not reach the other. Only deny rules
//! withhold a path: an ask rule guards reading a file, and listing its
//! name is not reading it.
//! A content search does read each file, so it also leaves unread the
//! files whose read a `read_file` ask rule [guards](Withheld::guarded).
//! A `search_files` ask rule judges the call before it runs, by the path
//! it searches, so it guards no file within the search.

use std::fs;
use std::path::Path;

use axio_core::permission::{Action, Decision, Rules, Target};

use super::READ;
use super::walk::File;

/// What the deny rules withhold from one search below one working
/// directory. Use it in a [walk](super::walk::Walk::run): decline a
/// folder for which [`Withheld::folder`] holds and skip a file for which
/// [`Withheld::file`] does.
pub struct Withheld<'r> {
    rules: &'r Rules,
    root: &'r Path,
    /// The tools whose deny rules withhold a path: a read of it, or this
    /// search listing it, would be refused.
    tools: [&'static str; 2],
    /// The working directory as rules see it.
    shown: String,
    /// Whether any rule could withhold a path, so that without one a
    /// listing checks nothing.
    active: bool,
    /// Whether any `read_file` ask rule could guard a file's content.
    asking: bool,
}

impl<'r> Withheld<'r> {
    /// `root` is the resolved working directory, as
    /// [`Walk::root`](super::walk::Walk::root) gives it, and `tool` the
    /// search: [`FIND`](super::FIND) or [`SEARCH`](super::SEARCH).
    pub fn new(rules: &'r Rules, root: &'r Path, tool: &'static str) -> Withheld<'r> {
        let tools = [READ, tool];
        let active = rules
            .rules()
            .iter()
            .any(|rule| rule.decision() == Decision::Deny && tools.contains(&rule.tool()));
        let asking = rules
            .rules()
            .iter()
            .any(|rule| rule.decision() == Decision::Ask && rule.tool() == READ);
        Withheld {
            rules,
            root,
            tools,
            shown: rule_path(root),
            active,
            asking,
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

    /// Whether reading a file's content needs approval: a `read_file` ask
    /// rule matches its path or, for a link, the file a read would reach
    /// through it. Check [`Withheld::file`] first, since this does not
    /// look at deny rules.
    pub fn guarded(&self, file: &File<'_>) -> bool {
        if !self.asking {
            return false;
        }
        let asks = |absolute: &str, relative: Option<&str>| {
            let target = Target { absolute, relative };
            self.rules.check(READ, Action::Read(target)).decision == Decision::Ask
        };
        asks(&self.absolute(file.path()), Some(file.path()))
            || file.is_link()
                && fs::canonicalize(file.full()).is_ok_and(|target| {
                    let relative = target.strip_prefix(self.root).ok().map(rule_path);
                    asks(&rule_path(&target), relative.as_deref())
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
        self.tools
            .iter()
            .any(|tool| self.rules.denies_below(tool, target))
    }

    fn denies(&self, absolute: &str, relative: Option<&str>) -> bool {
        let target = Target { absolute, relative };
        self.tools
            .iter()
            .any(|tool| self.rules.denies(tool, target))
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
