//! Which session a command records into: a new one, or one to continue.
//! `axio` and `axio ask` share the flags and the rules for finding and
//! opening a session.

use std::path::{Path, PathBuf};

use axio_core::Item;
use axio_runtime::files::{Applied, ResumeSummary};
use axio_runtime::session::{Branch, Error, FileChange, Store, Writer};
use axio_runtime::usage::Totals;

/// The session flags given, at most one.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum Choice {
    /// A new session with a fresh id.
    #[default]
    New,
    /// `--new-session ID`: a new session with this id.
    Named(String),
    /// `--continue`: the latest session in this folder.
    Latest,
    /// `--session ID`: a session by id, unique id prefix or log path.
    Open(String),
}

/// Takes `flag` if it is a session flag, reading its value with `value`.
/// Returns whether it was one.
pub(crate) fn flag(
    choice: &mut Choice,
    flag: &str,
    value: impl FnOnce() -> Result<String, String>,
) -> Result<bool, String> {
    let chosen = match flag {
        "--continue" => Choice::Latest,
        "--session" => Choice::Open(value()?),
        "--new-session" => Choice::Named(value()?),
        _ => return Ok(false),
    };
    if *choice != Choice::New {
        return Err("Choose one of --continue, --session and --new-session.".into());
    }
    *choice = chosen;
    Ok(true)
}

/// Reads the arguments of `axio` itself, which may choose a session and,
/// with `--model`, the model.
pub(crate) fn parse(
    args: impl Iterator<Item = std::ffi::OsString>,
) -> Result<(Choice, Option<String>), String> {
    let unsupported =
        || crate::launcher::hint("Unsupported arguments. Run axio --help for usage.").into_owned();
    let mut choice = Choice::New;
    let mut model = None;
    let mut args = args;
    while let Some(arg) = args.next() {
        let arg = arg.into_string().map_err(|_| "Expected UTF-8 arguments.")?;
        let (name, mut inline) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (arg.as_str(), None),
        };
        if name == "--continue" && inline.is_some() {
            return Err(unsupported());
        }
        let mut value = |what: &str| match inline.take() {
            Some(value) => Ok(value),
            None => match args.next().map(std::ffi::OsString::into_string) {
                Some(Ok(value)) => Ok(value),
                Some(Err(_)) => Err("Expected UTF-8 arguments.".to_string()),
                None => Err(format!("{name} needs a {what}.")),
            },
        };
        if name == "--model" {
            if model.is_some() {
                return Err("Give --model once.".into());
            }
            model = Some(value("model id")?);
            continue;
        }
        if !flag(&mut choice, name, || value("session id"))? {
            return Err(unsupported());
        }
    }
    Ok((choice, model))
}

/// A session found, before anything is opened or created.
pub(crate) enum Found {
    New(Option<String>),
    Existing {
        store: Store,
        id: String,
    },
    /// `--session` named a session recorded in another folder. Nothing
    /// may open it without the user's consent.
    Elsewhere(Elsewhere),
    /// `--continue` found no session in this folder.
    NoLatest,
}

/// A session recorded in another folder than this one.
pub(crate) struct Elsewhere {
    pub(crate) store: Store,
    pub(crate) id: String,
    /// The folder its header records.
    pub(crate) recorded: String,
    /// This folder.
    pub(crate) here: String,
}

impl Elsewhere {
    /// Whether the recorded folder no longer exists, as after a move.
    pub(crate) fn gone(&self) -> bool {
        !Path::new(&self.recorded).is_dir()
    }

    /// The one line a run that cannot ask reports, with exit code 2.
    pub(crate) fn refusal(&self) -> String {
        let Self {
            id, recorded, here, ..
        } = self;
        let launcher = crate::launcher::name();
        if self.gone() {
            format!(
                "Session {id} was recorded in {recorded}, which no longer exists; this folder is \
                 {here}. Run {launcher} --session {id} in a terminal to continue it here."
            )
        } else {
            format!(
                "Session {id} was recorded in {recorded}, not in {here}. Continue it from that \
                 folder, or run {launcher} --session {id} in a terminal to choose."
            )
        }
    }
}

/// `Existing` when the session `id` in `store` was recorded in
/// `workspace`, or `Elsewhere`. Only the header is read. A header that
/// cannot be read is left for opening to report.
fn bound(store: Store, id: String, workspace: &str) -> Found {
    match store.workspace(&id) {
        Some(recorded) if recorded != workspace => Found::Elsewhere(Elsewhere {
            store,
            id,
            recorded,
            here: workspace.to_owned(),
        }),
        _ => Found::Existing { store, id },
    }
}

/// Finds the session a choice names without changing anything. An error
/// is one line for stderr and means exit code 2.
pub(crate) fn find(store: &Store, choice: Choice, workspace: &str) -> Result<Found, String> {
    let failed = |error: Error| format!("Could not look for sessions: {error}.");
    match choice {
        Choice::New => Ok(Found::New(None)),
        Choice::Named(id) => match store.find(&id) {
            Err(Error::InvalidId) => Err(
                "Invalid --new-session: an id is 1 to 64 ASCII letters, digits, - and _.".into(),
            ),
            Err(error) => Err(failed(error)),
            Ok(ids) if ids.contains(&id) => Err(format!("A session with id {id} already exists.")),
            Ok(_) => Ok(Found::New(Some(id))),
        },
        Choice::Latest => Ok(match store.latest(workspace).map_err(failed)? {
            Some(id) => Found::Existing {
                store: store.clone(),
                id,
            },
            None => Found::NoLatest,
        }),
        Choice::Open(name) if name.contains(['/', '\\', '.']) => {
            let path = Path::new(&name);
            let id = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_suffix(".jsonl"))
                .filter(|_| path.is_file())
                .ok_or_else(|| format!("No session log at {name}."))?;
            let dir = std::path::absolute(path)
                .ok()
                .and_then(|path| path.parent().map(Path::to_path_buf))
                .ok_or_else(|| format!("No session log at {name}."))?;
            Ok(bound(Store::new(dir), id.to_owned(), workspace))
        }
        Choice::Open(prefix) => match store.find(&prefix) {
            Err(Error::InvalidId) => Err(
                "Invalid --session: name a session by its id, a unique start of it, or the path \
                 of its log."
                    .into(),
            ),
            Err(error) => Err(failed(error)),
            Ok(ids) => match &ids[..] {
                [] => Err(format!("No session id starts with {prefix}.")),
                [id] => Ok(bound(store.clone(), id.clone(), workspace)),
                [first @ .., _] => {
                    let shown = first.len().min(4);
                    let mut list = ids[..=shown].join(", ");
                    if ids.len() > shown + 1 {
                        list.push_str(&format!(" and {} more", ids.len() - shown - 1));
                    }
                    Err(format!(
                        "{} session ids start with {prefix}: {list}. Give more of the id.",
                        ids.len()
                    ))
                }
            },
        },
    }
}

/// A session opened to continue.
pub(crate) struct Opened {
    pub(crate) id: String,
    /// The active branch, with its compactions applied.
    pub(crate) branch: Branch,
    /// The writer, or why the session opens read-only.
    pub(crate) writer: Result<Writer, String>,
    /// Usage and cost over every reply the session has recorded.
    pub(crate) spent: Totals,
    /// The environment section its header recorded, which every request
    /// of the session sends. `None` for a session recorded without one,
    /// which goes on without it.
    pub(crate) environment: Option<String>,
}

/// Opens a found session to continue it. With `here`, a session recorded
/// in another folder is refused before anything changes; `None` means
/// the user chose to continue it in this folder. Opening repairs a torn
/// final record and answers calls the log has no result for, which are
/// never run again. A log in a newer format or with damage opens
/// read-only, up to the damage. An error is one line for stderr.
pub(crate) fn open(store: &Store, id: &str, here: Option<&str>) -> Result<Opened, String> {
    let failed = |error: Error| format!("Could not open the session: {error}.");
    if let Some(here) = here
        && let Found::Elsewhere(elsewhere) = bound(store.clone(), id.to_owned(), here)
    {
        return Err(elsewhere.refusal());
    }
    let read_only = match store.open(id) {
        Ok((log, mut writer)) => {
            let mut branch = log.branch();
            writer.settle(&mut branch).map_err(failed)?;
            return Ok(Opened {
                id: id.to_owned(),
                branch,
                writer: Ok(writer),
                spent: log.spent(),
                environment: log.header.environment,
            });
        }
        Err(Error::ReadOnly { format }) => format!(
            "This session was written by a newer version of Axio (format {format}), so it \
             opens read-only."
        ),
        Err(Error::Damaged(damage)) => format!(
            "The session log is damaged at line {} (byte {}): {}. It opens read-only, up to \
             that line.",
            damage.line, damage.offset, damage.problem
        ),
        Err(error) => return Err(failed(error)),
    };
    let log = store.read(id).map_err(failed)?;
    Ok(Opened {
        id: id.to_owned(),
        branch: log.branch(),
        writer: Err(read_only),
        spent: log.spent(),
        environment: log.header.environment,
    })
}

/// The calls of the latest turn that may have partly run, as
/// `(call_id, name, arguments)`.
pub(crate) fn uncertain(branch: &Branch) -> Vec<(&str, &str, &str)> {
    branch
        .uncertain()
        .filter_map(|item| match item {
            Item::ToolCall {
                call_id,
                name,
                arguments,
            } => Some((call_id.as_str(), name.as_str(), arguments.as_str())),
            _ => None,
        })
        .collect()
}

/// Persists a file-tool change's prior and written bytes in `store` and
/// appends its `file_change` record to `writer`.
pub(crate) fn record_file_change(
    store: &Store,
    writer: &mut Writer,
    call_id: &str,
    applied: &Applied,
) -> Result<(), Error> {
    if let (Some(before), Some(prior)) = (applied.before, &applied.prior) {
        store.put_blob(before, prior)?;
    }
    store.put_blob(applied.after, &applied.written)?;
    writer.file_change(&FileChange {
        call_id: call_id.to_owned(),
        path: applied.path.clone(),
        before: applied.before,
        after: applied.after,
    })?;
    Ok(())
}

/// Formats `path` relative to `root` with `/` separators when inside the
/// workspace, or as its full display path otherwise.
pub(crate) fn display_path(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(rel) if !rel.as_os_str().is_empty() => rel.to_string_lossy().replace('\\', "/"),
        _ => path.display().to_string(),
    }
}

/// Joins up to `limit` paths for user-facing notices.
pub(crate) fn join_paths(root: &Path, paths: &[PathBuf], limit: usize) -> String {
    let shown: Vec<String> = paths
        .iter()
        .take(limit)
        .map(|path| display_path(root, path))
        .collect();
    let mut text = shown.join(", ");
    if paths.len() > limit {
        text.push_str(&format!(" and {} more", paths.len() - limit));
    }
    text
}

/// Human-readable lines for the resume file summary.
pub(crate) struct ResumeLines {
    pub(crate) intact: Option<String>,
    pub(crate) outside: Option<String>,
    pub(crate) commands: Option<String>,
}

const RESUME_LIST_LIMIT: usize = 10;

pub(crate) fn resume_lines(root: &Path, summary: &ResumeSummary) -> ResumeLines {
    let intact = (!summary.intact.is_empty()).then(|| {
        format!(
            "Changed in this session: {}.",
            join_paths(root, &summary.intact, RESUME_LIST_LIMIT)
        )
    });
    let mut outside_items: Vec<String> = summary
        .changed_outside
        .iter()
        .map(|path| display_path(root, path))
        .collect();
    outside_items.extend(
        summary
            .removed_outside
            .iter()
            .map(|path| format!("{} (removed)", display_path(root, path))),
    );
    let outside = (!outside_items.is_empty()).then(|| {
        let shown: Vec<&str> = outside_items
            .iter()
            .take(RESUME_LIST_LIMIT)
            .map(String::as_str)
            .collect();
        let mut text = format!("Changed outside Axio: {}", shown.join(", "));
        if outside_items.len() > RESUME_LIST_LIMIT {
            text.push_str(&format!(
                " and {} more",
                outside_items.len() - RESUME_LIST_LIMIT
            ));
        }
        text.push('.');
        text
    });
    let commands = if !summary.command_paths.is_empty() {
        let mut line = format!(
            "Changed by commands (untracked): {}",
            join_paths(root, &summary.command_paths, RESUME_LIST_LIMIT)
        );
        if summary.command_incomplete {
            line.push_str(" (workspace scan hit its limit)");
        }
        line.push('.');
        Some(line)
    } else if summary.command_incomplete {
        Some(
            "Commands ran while the workspace scan hit its limit; some command changes may be \
             unlisted."
                .into(),
        )
    } else {
        None
    };
    ResumeLines {
        intact,
        outside,
        commands,
    }
}
