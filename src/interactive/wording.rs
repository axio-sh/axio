//! What the session says about tool calls: approval titles, activity
//! rows in the present tense while a call runs and the past tense when it
//! is done, and diffs as numbered rows. One place words them all.

use std::time::Duration;

use axio_runtime::files::walk::Stopped;
use axio_runtime::files::{self, Found, Preview};
use axio_runtime::{background, outputs, shell};
use serde_json::Value;

use crate::context::grouped;

#[cfg(test)]
mod tests;

/// One tool call, with the arguments the wording needs.
#[derive(Clone, Debug)]
pub(crate) struct Call {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) arguments: String,
    /// The `path` of a file call, as the model wrote it.
    path: Option<String>,
    /// The `command` of a shell call.
    command: Option<String>,
    /// The `pattern` of a search.
    pattern: Option<String>,
    /// Whether a search asked only for the number of matches.
    count_only: bool,
    /// The `handle` of a read of saved output or of a background command.
    handle: Option<String>,
    /// What a call to a background command does: poll, write or stop.
    process: Option<String>,
    /// The `input` written to a background command.
    input: Option<String>,
    /// Whether a shell call starts its command in the background.
    background: bool,
}

impl Call {
    pub(crate) fn new(id: &str, name: &str, arguments: &str) -> Call {
        let parsed: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
        let text = |key: &str| parsed.get(key).and_then(Value::as_str).map(str::to_owned);
        Call {
            id: id.to_owned(),
            name: name.to_owned(),
            arguments: arguments.to_owned(),
            path: text("path"),
            command: text("command"),
            pattern: text("pattern"),
            count_only: parsed.get("count_only").and_then(Value::as_bool) == Some(true),
            handle: text("handle"),
            process: text("action"),
            input: text("input"),
            background: parsed.get("background").and_then(Value::as_bool) == Some(true),
        }
    }

    pub(crate) fn is_shell(&self) -> bool {
        self.name == shell::NAME
    }

    pub(super) fn is_saved_output(&self) -> bool {
        self.name == outputs::NAME
    }

    pub(super) fn is_process(&self) -> bool {
        self.name == background::NAME
    }

    /// The saved output or background command a call names.
    fn handle(&self) -> &str {
        let unnamed = if self.is_process() {
            "a command"
        } else {
            "output"
        };
        self.handle.as_deref().unwrap_or(unnamed)
    }

    /// The lines of input written to a background command, as an approval
    /// shows them.
    pub(super) fn input_lines(&self) -> Vec<&str> {
        self.input.as_deref().unwrap_or_default().lines().collect()
    }

    /// A call to a background command, as verbs for each tense: the
    /// action, the running row and the done row.
    fn process(&self) -> (&str, &str, &str) {
        match self.process.as_deref() {
            Some("write") => ("send input to", "Sending input to", "Sent input to"),
            Some("stop") => ("stop", "Stopping", "Stopped"),
            _ => ("poll", "Polling", "Polled"),
        }
    }

    /// " in the background" for a shell call that starts its command there.
    fn where_run(&self) -> &str {
        if self.background {
            " in the background"
        } else {
            ""
        }
    }

    /// The file a file call names, or the tool when it names none.
    pub(crate) fn path(&self) -> &str {
        self.path.as_deref().unwrap_or(&self.name)
    }

    /// The command's first line, which stands for it in rows.
    fn command(&self) -> &str {
        let command = self.command.as_deref().unwrap_or("a command").trim();
        command.lines().next().unwrap_or(command)
    }

    /// What a search looks for and, unless it is the working directory,
    /// where: `**/*.rs in src`.
    fn search(&self) -> String {
        let pattern = self.pattern.as_deref().unwrap_or("files");
        let pattern = pattern.lines().next().unwrap_or(pattern);
        match self.path.as_deref() {
            None | Some("" | "." | "./") => pattern.to_owned(),
            Some(path) => format!("{pattern} in {path}"),
        }
    }

    /// The whole command line, when it has more than one line.
    pub(crate) fn command_lines(&self) -> Vec<&str> {
        match self.command.as_deref().map(str::trim) {
            Some(command) if command.lines().nth(1).is_some() => command.lines().collect(),
            _ => Vec::new(),
        }
    }
}

/// What the call does, lower case, as in `Declined: edit notes.txt`.
pub(crate) fn action(call: &Call) -> String {
    match call.name.as_str() {
        files::READ => format!("read {}", call.path()),
        files::EDIT => format!("edit {}", call.path()),
        files::WRITE => format!("write {}", call.path()),
        files::FIND => format!("search for {}", call.search()),
        files::SEARCH => format!("search files for {}", call.search()),
        shell::NAME => format!("run {}{}", call.command(), call.where_run()),
        outputs::NAME => format!("read saved output {}", call.handle()),
        background::NAME => format!("{} {}", call.process().0, call.handle()),
        axio_runtime::tasks::NAME => "update the task list".into(),
        name => format!("use {name}"),
    }
}

/// The title of an approval: the action and, for a change, its counts.
pub(crate) fn proposal(call: &Call, preview: Option<&Preview>) -> String {
    let path = call.path();
    match (call.name.as_str(), preview) {
        (files::EDIT, Some(preview)) => format!("Edit {path} · {}", counts(preview)),
        (files::WRITE, Some(preview)) if preview.before.is_none() => {
            format!("Create {path} · +{}", preview.added)
        }
        (files::WRITE, Some(preview)) => format!("Write {path} · {}", counts(preview)),
        (files::READ, _) => format!("Read {path}"),
        (files::FIND, _) => format!("Search for {}", call.search()),
        (files::SEARCH, _) => format!("Search files for {}", call.search()),
        (shell::NAME, _) => format!("Run {}{}", call.command(), call.where_run()),
        (outputs::NAME, _) => format!("Read saved output {}", call.handle()),
        (background::NAME | axio_runtime::tasks::NAME, _) => capitalized(&action(call)),
        _ => format!("Use {}", call.name),
    }
}

/// The row while a call runs.
pub(crate) fn running(call: &Call) -> String {
    match call.name.as_str() {
        files::READ => format!("Reading {}", call.path()),
        files::EDIT => format!("Editing {}", call.path()),
        files::WRITE => format!("Writing {}", call.path()),
        files::FIND => format!("Searching for {}", call.search()),
        files::SEARCH => format!("Searching files for {}", call.search()),
        shell::NAME if call.background => {
            format!("Starting {} in the background", call.command())
        }
        shell::NAME => format!("Running {}", call.command()),
        outputs::NAME => format!("Reading saved output {}", call.handle()),
        background::NAME => format!("{} {}", call.process().1, call.handle()),
        name => format!("Using {name}"),
    }
}

/// A running row and, once a second has passed, how long it has run:
/// `Running cargo test · 3 s`, `Running cargo test · 1 min 15 s`.
pub(crate) fn running_for(row: &str, elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    let (minutes, secs) = (secs / 60, secs % 60);
    match (minutes, secs) {
        (0, 0) => row.to_owned(),
        (0, secs) => format!("{row} · {secs} s"),
        (minutes, 0) => format!("{row} · {minutes} min"),
        (minutes, secs) => format!("{row} · {minutes} min {secs} s"),
    }
}

/// What a call's row opens to: the call, the rows of the diff it applied,
/// if any, and the result the model received.
pub(crate) fn details(call: &Call, result: &str, diff: Option<&str>) -> String {
    let mut text = match (call.name.as_str(), call.command.as_deref()) {
        (shell::NAME, Some(command)) => {
            let mut lines = command.trim().lines();
            let mut text = format!("$ {}", lines.next().unwrap_or(""));
            for line in lines {
                text.push_str("\n  ");
                text.push_str(line);
            }
            text
        }
        (files::FIND | files::SEARCH, _) => format!("{} {}", call.name, call.search()),
        (_, _) => match &call.path {
            Some(path) => format!("{} {path}", call.name),
            None => call.name.clone(),
        },
    };
    if let Some(diff) = diff {
        let rows: Vec<String> = diff_rows(diff).into_iter().map(|(row, _)| row).collect();
        text.push_str("\n\n");
        text.push_str(&rows.join("\n"));
    }
    text.push_str("\n\n");
    text.push_str(result);
    text
}

/// The row once a file call succeeded.
pub(crate) fn done(call: &Call, preview: Option<&Preview>) -> String {
    let path = call.path();
    match (call.name.as_str(), preview) {
        (files::EDIT, Some(preview)) => format!("Edited {path} {}", counts(preview)),
        (files::WRITE, Some(preview)) if preview.before.is_none() => {
            format!("Created {path} +{}", preview.added)
        }
        (files::WRITE, Some(preview)) => format!("Wrote {path} {}", counts(preview)),
        (files::EDIT, None) => format!("Edited {path}"),
        (files::WRITE, None) => format!("Wrote {path}"),
        (files::READ, _) => format!("Read {path}"),
        (outputs::NAME, _) => format!("Read saved output {}", call.handle()),
        (background::NAME, _) => format!("{} {}", call.process().2, call.handle()),
        _ => format!("Used {}", call.name),
    }
}

/// The row once a search ended: how many files, or for a content search
/// lines, matched, how many the model was shown when that is fewer, and
/// why it stopped early. `by_user` when the user stopped it.
pub(crate) fn searched(call: &Call, found: &Found, by_user: bool) -> String {
    let files = counted(found.matched, "file", "files");
    let search = call.search();
    let (mut row, items) = match (call.name == files::SEARCH, found.lines) {
        (false, _) => {
            let row = match (call.count_only, found.matched) {
                (true, _) => format!("Counted {files} matching {search}"),
                (false, 0) => format!("Found no files matching {search}"),
                (false, _) => format!("Found {files} matching {search}"),
            };
            (row, (!call.count_only).then_some(found.matched))
        }
        (true, None) => {
            let row = match found.matched {
                0 => format!("Found no files with lines matching {search}"),
                _ => format!("Found {files} with lines matching {search}"),
            };
            (row, Some(found.matched))
        }
        (true, Some(count)) => {
            let lines = counted(count, "line", "lines");
            match (call.count_only, count) {
                (true, _) => (
                    format!("Counted {lines} in {files} matching {search}"),
                    Some(found.matched),
                ),
                (false, 0) => (format!("Found no lines matching {search}"), Some(0)),
                (false, _) => (
                    format!("Found {lines} in {files} matching {search}"),
                    Some(count),
                ),
            }
        }
    };
    if items.is_some_and(|items| found.listed < items) {
        row.push_str(&format!(" · listed {}", grouped(found.listed as u64)));
    }
    match found.stopped {
        Some(Stopped::Cancelled) if by_user => row.push_str(" · stopped by you"),
        Some(Stopped::Cancelled) => row.push_str(" · stopped"),
        Some(Stopped::Entries) => row.push_str(" · stopped at the entry limit"),
        Some(Stopped::Time) => row.push_str(" · stopped at the time limit"),
        Some(Stopped::Visitor) | None => {}
    }
    row
}

/// "1 file" or "1,250 files".
fn counted(count: usize, one: &str, many: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{} {many}", grouped(count as u64)),
    }
}

/// The row once a command ended. `stopped` when the user stopped it.
pub(crate) fn ran(call: &Call, elapsed: Duration, ok: bool, stopped: bool) -> String {
    if call.background && ok {
        return format!("Started {} in the background", call.command());
    }
    let elapsed = seconds(elapsed);
    let how = if stopped {
        format!("stopped by you after {elapsed}")
    } else if ok {
        format!("done in {elapsed}")
    } else {
        format!("failed after {elapsed}")
    };
    format!("Ran {} · {how}", call.command())
}

/// The row when a call could not run. The failure goes below it.
pub(crate) fn failed(call: &Call) -> String {
    format!("Could not {}", action(call))
}

/// The row when a call the user approved changed before it ran.
pub(crate) fn withdrawn(call: &Call) -> String {
    format!(
        "{} changed since this edit was proposed. Nothing was written.",
        call.path()
    )
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn counts(preview: &Preview) -> String {
    format!("+{} −{}", preview.added, preview.removed)
}

fn seconds(elapsed: Duration) -> String {
    format!("{:.1} s", elapsed.as_secs_f64())
}

/// How a diff row is shown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Shade {
    Context,
    Added,
    Removed,
    Note,
    /// A path, shortened from the start when it does not fit.
    Path,
}

/// The rows of a unified diff from [`Preview::diff`]: a line number, the
/// sign and the text, as `   1 - a draft`. The file names and hunk
/// header become line numbers.
pub(crate) fn diff_rows(diff: &str) -> Vec<(String, Shade)> {
    numbered_diff(diff)
        .map(|(prefix, body, shade)| (prefix + body, shade))
        .collect()
}

pub(super) fn numbered_diff(diff: &str) -> impl Iterator<Item = (String, &str, Shade)> + '_ {
    let (mut old, mut new) = (0usize, 0usize);
    diff.lines().filter_map(move |line| {
        if old == 0 && (line.starts_with("--- ") || line.starts_with("+++ ")) {
            return None;
        }
        if let Some(header) = line.strip_prefix("@@ ") {
            let mut numbers = header
                .split(' ')
                .filter_map(|range| range.get(1..)?.split(',').next()?.parse::<usize>().ok());
            old = numbers.next().unwrap_or(1).max(1);
            new = numbers.next().unwrap_or(1).max(1);
            return None;
        }
        let (number, sign, shade) = match line.chars().next() {
            Some('-') => {
                old += 1;
                (old - 1, '-', Shade::Removed)
            }
            Some('+') => {
                new += 1;
                (new - 1, '+', Shade::Added)
            }
            Some(' ') => {
                old += 1;
                new += 1;
                (new - 1, ' ', Shade::Context)
            }
            _ => {
                return Some((String::new(), line, Shade::Note));
            }
        };
        Some((format!("{number:>4} {sign} "), &line[1..], shade))
    })
}

/// Rows of an applied diff shown whole; a longer one folds.
const APPLIED_ROWS: usize = 20;

/// An applied diff as transcript text. One over [`APPLIED_ROWS`] rows
/// shows its first hunk, at most that many rows of it, and says that
/// Ctrl+O shows the rest.
pub(crate) fn applied(diff: &str) -> String {
    let rows = diff_rows(diff);
    if rows.len() <= APPLIED_ROWS {
        let rows: Vec<&str> = rows.iter().map(|(row, _)| row.as_str()).collect();
        return rows.join("\n");
    }
    // The second hunk header ends the first hunk.
    let first: String = diff
        .split_inclusive('\n')
        .scan(0, |hunks, line| {
            *hunks += usize::from(line.starts_with("@@ "));
            (*hunks <= 1).then_some(line)
        })
        .collect();
    let shown = diff_rows(&first).len().min(APPLIED_ROWS);
    let mut text: Vec<&str> = rows[..shown].iter().map(|(row, _)| row.as_str()).collect();
    let more = rows.len() - shown;
    let note = format!(
        "… {} · Ctrl+O shows the whole diff",
        counted(more, "more line", "more lines")
    );
    text.push(&note);
    text.join("\n")
}

/// At most the last `count` lines of `text`.
pub(crate) fn tail(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let start = lines.len().saturating_sub(count);
    lines[start..].join("\n")
}

/// A row that fits `cols`, keeping its end: `in …/project/work`.
pub(crate) fn shorten(row: &str, cols: usize) -> String {
    if axio_term::width(row) <= cols {
        return row.to_owned();
    }
    let (head, path) = row.split_once(' ').unwrap_or(("", row));
    let room = cols.saturating_sub(axio_term::width(head) + 2);
    let mut kept = 0;
    let mut start = path.len();
    for (index, c) in path.char_indices().rev() {
        let width = axio_term::cluster_width(c.encode_utf8(&mut [0; 4]));
        if kept + width > room {
            break;
        }
        kept += width;
        start = index;
    }
    format!("{head} …{}", &path[start..])
}
