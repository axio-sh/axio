//! `find_files`: the paths below a folder that match a glob, found by a
//! [walk](super::walk) in this process.

use std::ops::ControlFlow;
use std::path::Path;
use std::time::Duration;

use axio_core::permission::Rules;

use super::glob::Glob;
use super::ledger::fail;
use super::walk::{Ended, Limits, Stopped, Walk};
use super::{Arguments, Class, Done, FIND_PATHS, Failure, Found, READ_BYTES, Withheld};
use crate::Cancel;

pub(super) fn find(
    root: &Path,
    arguments: &Arguments,
    cancel: &Cancel,
    rules: &Rules,
) -> Result<Done, Failure> {
    let pattern = arguments.text("pattern")?;
    let folder = arguments.optional("path")?.unwrap_or("");
    let limit = arguments
        .count("limit")?
        .unwrap_or(FIND_PATHS)
        .min(FIND_PATHS);
    if limit == 0 {
        return Err(fail(Class::Invalid, "limit counts from 1"));
    }
    let count_only = arguments.flag("count_only")?.unwrap_or(false);
    let glob = compile(pattern, "pattern", "find_files lists files")?;
    let walk = Walk::new(root, folder, Limits::SEARCH)?;
    let withheld = Withheld::new(rules, walk.root(), super::FIND);
    let mut listed = String::new();
    let mut shown = 0;
    let mut matched = 0;
    let mut full = count_only;
    let mut inexact = false;
    // Withheld files that match, and folders that could hold a match.
    let mut withheld_files = 0;
    let mut withheld_folders = 0;
    let ended = if withheld.folder(walk.folder()) {
        withheld_folders = 1;
        Ended {
            stopped: None,
            entries: 0,
            unreadable: 0,
            elapsed: Duration::ZERO,
        }
    } else {
        walk.run(
            cancel,
            |folder| {
                if !glob.may_hold(folder.within().split('/').map(str::as_bytes)) {
                    return false;
                }
                if withheld.folder(folder.path()) {
                    withheld_folders += 1;
                    return false;
                }
                true
            },
            |file| {
                if !glob.matches(file.within().split('/').map(str::as_bytes)) {
                    return ControlFlow::Continue(());
                }
                if withheld.file(file) {
                    withheld_files += 1;
                    return ControlFlow::Continue(());
                }
                matched += 1;
                if !full {
                    if shown == limit || listed.len() + file.path().len() + 1 > READ_BYTES {
                        full = true;
                    } else {
                        listed.push_str(file.path());
                        listed.push('\n');
                        shown += 1;
                        inexact |= !file.is_exact();
                    }
                }
                ControlFlow::Continue(())
            },
        )
    };
    let scope = match walk.folder() {
        "" => String::new(),
        folder => format!(" in {folder}"),
    };
    let stopped = ended.stopped;
    let finished = if stopped.is_some() {
        " before the search stopped"
    } else {
        ""
    };
    let mut notes = Vec::new();
    if count_only {
        notes.push(format!(
            "{} {pattern}{scope}{finished}.",
            files(matched, stopped)
        ));
    } else if matched == 0 {
        notes.push(format!("No files match {pattern}{scope}{finished}."));
    } else if shown == matched {
        notes.push(format!(
            "{} {pattern}{scope}{finished}.",
            files(matched, stopped)
        ));
    } else {
        let wider = if shown == limit && limit < FIND_PATHS {
            format!("raise limit (at most {FIND_PATHS}) or narrow")
        } else {
            "narrow".into()
        };
        notes.push(format!(
            "Listed {shown} of the {matched} files that match {pattern}{scope}{finished}; {} \
             more are not listed. To see them, {wider} the pattern or path.",
            matched - shown
        ));
    }
    if withheld_files + withheld_folders > 0 {
        let mut parts = Vec::new();
        if withheld_files > 0 {
            parts.push(plural(withheld_files, "matching file", "matching files"));
        }
        if withheld_folders > 0 {
            parts.push(plural(withheld_folders, "folder", "folders"));
        }
        notes.push(format!("{} withheld by deny rules.", parts.join(" and ")));
    }
    match stopped {
        Some(Stopped::Entries) => notes.push(format!(
            "The search stopped at its limit of {} entries, so more files may match; search \
             a narrower path.",
            Limits::SEARCH.entries
        )),
        Some(Stopped::Time) => notes.push(format!(
            "The search stopped at its limit of {} s, so more files may match; search a \
             narrower path.",
            Limits::SEARCH.time.as_secs()
        )),
        Some(Stopped::Cancelled | Stopped::Visitor) => {
            notes.push("The search was stopped, so more files may match.".into());
        }
        None => {}
    }
    if matched == 0 && stopped.is_none() {
        if glob.is_name() {
            notes.push(format!(
                "* and ? stay within one name, so this searched only the folder itself; \
                 use **/{pattern} to search its subfolders too."
            ));
        }
        notes
            .push("Ignored paths are skipped; name an ignored folder in path to search it.".into());
    }
    if ended.unreadable > 0 {
        let folders = plural(ended.unreadable, "folder", "folders");
        notes.push(format!("{folders} could not be read."));
    }
    if inexact {
        notes.push(
            "Paths with \u{fffd} have names that are not valid UTF-8, so file tools cannot \
             open them by these paths."
                .into(),
        );
    }
    let output = if count_only {
        notes.join(" ")
    } else {
        format!("{listed}[{}]", notes.join(" "))
    };
    Ok(Done {
        output,
        seen: None,
        found: Some(Found {
            matched,
            listed: shown,
            lines: None,
            stopped,
        }),
        change: None,
    })
}

/// "3 files match", or "3 files matched" when the search stopped first.
fn files(count: usize, stopped: Option<Stopped>) -> String {
    let (noun, verb) = match (count, stopped) {
        (1, None) => ("file", "matches"),
        (_, None) => ("files", "match"),
        (1, Some(_)) => ("file", "matched"),
        (_, Some(_)) => ("files", "matched"),
    };
    format!("{count} {noun} {verb}")
}

/// "1 folder" or "3 folders".
fn plural(count: usize, one: &str, many: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {many}"),
    }
}

/// Checks a search pattern and compiles it. A pattern is matched below the
/// searched folder, so it is relative and stays inside it. `field` names
/// the argument and `lists` says what the tool does with what it matches.
pub(super) fn compile(pattern: &str, field: &str, lists: &str) -> Result<Glob, Failure> {
    let invalid = |reason: String| Err(fail(Class::Invalid, reason));
    let mut relative = pattern;
    while let Some(rest) = relative.strip_prefix("./") {
        relative = rest;
    }
    if relative.is_empty() {
        return invalid(format!("the {field} is empty"));
    }
    if relative.starts_with('/') || Path::new(relative).is_absolute() {
        return invalid(format!(
            "{pattern} is absolute, but {field}s match paths below path; put the folder in \
             path and a relative {field}, such as **/*.rs, in {field}"
        ));
    }
    if relative.split('/').any(|segment| segment == "..") {
        return invalid(format!(
            "{pattern} leaves the searched folder; put the folder to search in path"
        ));
    }
    if relative.ends_with('/') {
        return invalid(format!(
            "{pattern} ends with /, so it could match only folders, and {lists}; use \
             {relative}** for the files below it"
        ));
    }
    Glob::search(relative).map_err(|reason| {
        fail(
            Class::Invalid,
            format!("{pattern} is not a usable {field}: {reason}"),
        )
    })
}
