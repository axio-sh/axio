//! Ignore files as Git reads them: a `.gitignore` in any folder and the
//! repository's `info/exclude`.
//!
//! Within one file the last matching pattern decides, and `!` re-includes
//! what an earlier pattern ignored. A deeper `.gitignore` decides before
//! a shallower one, and every `.gitignore` before `info/exclude`. A
//! pattern without a `/` before its end matches a name at any depth below
//! its file's folder; any other is anchored to that folder. A trailing
//! `/` matches only folders. Nothing is read from the user's global Git
//! configuration, so the same tree gives the same answer on every machine.

use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{self, Read};
use std::iter;
use std::path::{Path, PathBuf};

use super::glob::{Glob, PATTERN_BYTES};

/// The most of one ignore file that is read. Patterns past it are left
/// out.
const FILE_BYTES: u64 = 1 << 20;

/// One pattern line.
#[derive(Clone, Debug)]
pub(crate) struct Rule {
    glob: Glob,
    negated: bool,
    folders_only: bool,
    /// The pattern has no `/` before its end, so it matches the last name.
    name_only: bool,
}

impl Rule {
    /// Reads one line as Git does. Blank lines, comments and patterns Git
    /// would never match, such as one with an unclosed `[`, give `None`.
    pub(crate) fn parse(line: &str) -> Option<Rule> {
        if line.starts_with('#') {
            return None;
        }
        let line = trim_spaces(line);
        let (negated, line) = match line.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, line),
        };
        let (folders_only, line) = match line.strip_suffix('/') {
            Some(rest) => (true, rest),
            None => (false, line),
        };
        if line.is_empty() || line.len() > PATTERN_BYTES {
            return None;
        }
        let name_only = !line.contains('/');
        let glob = Glob::ignore(line.strip_prefix('/').unwrap_or(line)).ok()?;
        Some(Rule {
            glob,
            negated,
            folders_only,
            name_only,
        })
    }

    /// Whether this rule ignores (`Some(true)`) or re-includes
    /// (`Some(false)`) the entry `name` in the folder `above`, given by its
    /// names below the rule's own folder, or `None` if it does not match.
    fn decide(&self, above: &[Vec<u8>], name: &[u8], folder: bool) -> Option<bool> {
        if self.folders_only && !folder {
            return None;
        }
        let hit = if self.name_only {
            self.glob.matches(iter::once(name))
        } else {
            self.glob
                .matches(above.iter().map(Vec::as_slice).chain(iter::once(name)))
        };
        hit.then_some(!self.negated)
    }
}

/// Removes trailing spaces that no backslash escapes, as Git does. A line
/// that ends in a lone backslash is kept whole.
fn trim_spaces(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut end = bytes.len();
    let mut spaces_from = None;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b' ' => {
                spaces_from.get_or_insert(at);
            }
            b'\\' => {
                at += 1;
                if at == bytes.len() {
                    return line;
                }
                spaces_from = None;
            }
            _ => spaces_from = None,
        }
        at += 1;
    }
    if let Some(from) = spaces_from {
        end = from;
    }
    &line[..end]
}

/// The rules of one file's text. A byte-order mark and the carriage return
/// of a CRLF line end are skipped. A line that is not valid UTF-8 is read
/// with replacement characters, so it matches no real name.
pub(crate) fn parse(bytes: &[u8]) -> Vec<Rule> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    bytes
        .split(|&byte| byte == b'\n')
        .filter_map(|line| {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            Rule::parse(&String::from_utf8_lossy(line))
        })
        .collect()
}

/// The rules of an ignore file, or none when it cannot be read.
pub(crate) fn load(path: &Path) -> Vec<Rule> {
    let mut bytes = Vec::new();
    let read = File::open(path).and_then(|file| file.take(FILE_BYTES).read_to_end(&mut bytes));
    match read {
        Ok(_) => parse(&bytes),
        Err(_) => Vec::new(),
    }
}

/// The `info/exclude` file of the repository whose `.git` entry is `git`:
/// a folder, or a file naming one with `gitdir:`, as a linked worktree or
/// a submodule has. A linked worktree shares its main repository's file.
pub(crate) fn exclude_file(git: &Path) -> Option<PathBuf> {
    let metadata = fs::metadata(git).ok()?;
    let dir = if metadata.is_dir() {
        git.to_path_buf()
    } else {
        let text = read_small(git).ok()?;
        let named = text.lines().next()?.strip_prefix("gitdir:")?.trim();
        git.parent()?.join(named)
    };
    let common = match read_small(&dir.join("commondir")) {
        Ok(text) => dir.join(text.trim()),
        Err(_) => dir,
    };
    Some(common.join("info").join("exclude"))
}

fn read_small(path: &Path) -> io::Result<String> {
    let mut bytes = Vec::new();
    File::open(path)?.take(4096).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The rules that apply in one folder.
#[derive(Clone, Debug, Default)]
pub(crate) struct Frame {
    /// How many names lead from the rules' top folder to this one.
    pub(crate) depth: usize,
    /// From the folder's `.gitignore`.
    pub(crate) rules: Vec<Rule>,
    /// The folder is a repository's top, holding `.git`: rules of folders
    /// above it do not apply below it.
    pub(crate) top: bool,
    /// The repository's `info/exclude`, when this is its top.
    pub(crate) exclude: Vec<Rule>,
}

impl Frame {
    /// Whether the frame changes anything, so a walk need not keep it.
    pub(crate) fn is_empty(&self) -> bool {
        self.rules.is_empty() && !self.top
    }
}

/// The frames from the rules' top folder down to the folder being read.
#[derive(Clone, Debug, Default)]
pub(crate) struct Stack(Vec<Frame>);

impl Stack {
    pub(crate) fn push(&mut self, frame: Frame) {
        self.0.push(frame);
    }

    pub(crate) fn pop(&mut self) {
        self.0.pop();
    }

    /// Whether the entry `name` in the folder reached by the names `above`,
    /// counted from the rules' top folder, is ignored.
    pub(crate) fn ignored(&self, above: &[Vec<u8>], name: &[u8], folder: bool) -> bool {
        for frame in self.0.iter().rev() {
            let above = &above[frame.depth.min(above.len())..];
            let decided = frame
                .rules
                .iter()
                .rev()
                .find_map(|rule| rule.decide(above, name, folder));
            if let Some(ignored) = decided {
                return ignored;
            }
            if frame.top {
                return frame
                    .exclude
                    .iter()
                    .rev()
                    .find_map(|rule| rule.decide(above, name, folder))
                    .unwrap_or(false);
            }
        }
        false
    }
}

/// A name as the rules match it: its bytes on Unix, and elsewhere its
/// UTF-8 text, with replacement characters for what is not valid.
pub(crate) fn bytes(name: &std::ffi::OsStr) -> Cow<'_, [u8]> {
    #[cfg(unix)]
    {
        Cow::Borrowed(std::os::unix::ffi::OsStrExt::as_bytes(name))
    }
    #[cfg(not(unix))]
    {
        match name.to_string_lossy() {
            Cow::Borrowed(text) => Cow::Borrowed(text.as_bytes()),
            Cow::Owned(text) => Cow::Owned(text.into_bytes()),
        }
    }
}
