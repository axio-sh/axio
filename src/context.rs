//! What every request starts with: Axio's built-in prompt, the
//! instruction files of the user and the workspace, then the environment
//! the session started in.

use std::path::Path;
use std::time::Duration;

use axio_runtime::Runtime;
use axio_runtime::environment::{self, Git, Head, Snapshot, Status, Unread};
use axio_runtime::files::Seen;
use axio_runtime::instructions::{self, Instructions, Limits, Places, Skip, Source};
use axio_runtime::session::{self, Branch, Listed, Writer};

use crate::provider::Provider;

/// A fresh session already tells the model its identity in the environment.
/// An older log without model metadata needs an explicit note instead.
pub(crate) fn initial_branch(provider: &Provider) -> Branch {
    let mut branch = Branch::default();
    branch.model = provider.spec();
    branch
}

/// Record a model change with the first prompt that actually uses it.
/// The note belongs to the model-facing suffix, never the editable draft.
pub(crate) fn record_prompt(
    provider: &Provider,
    session: &mut Writer,
    branch: &mut Branch,
    prompt: &mut String,
    draft_bytes: usize,
    reads: &[Seen],
) -> Result<u64, session::Error> {
    let choice = provider
        .spec()
        .filter(|spec| branch.prompts.is_empty() || Some(spec) != branch.model.as_ref());
    if let Some(spec) = &choice
        && Some(spec) != branch.model.as_ref()
    {
        let name = escaped(spec);
        prompt.insert_str(
            draft_bytes,
            &format!("\n\n[Axio context update] Current model: {name}"),
        );
    }
    let (draft, suffix) = prompt.split_at(draft_bytes);
    let seq = session.prompt_with_model(draft, suffix, reads, choice.as_deref())?;
    if choice.is_some() {
        branch.model = choice;
    }
    Ok(seq)
}

/// The built-in system prompt. Every request pays for it, so it says only
/// what changes behaviour. Its size is held to [`BUILT_IN_BUDGET`].
const BUILT_IN: &str = "You are Axio, a coding agent working in the user's workspace.

# Workspace
Work in the current directory. Read files before changing them, change only what the task \
needs and keep the user's other work as it is.

# Tools
Use read_file, edit_file and write_file for files, find_files to find files by name, \
search_files to search their contents and shell for commands. Prefer edit_file for small changes. A call can be refused by the user's rules or declined by the user: do not \
repeat it, continue without it or say what you need.

# Safety
Do not run destructive or irreversible commands, or send data off the machine, unless the \
user asks. Never show secrets.

# Verification
Check your work with the project's tests or by reading the result. Say what you checked and \
what you could not.
";

/// The most bytes the built-in prompt may grow to. Raise it only with a
/// reason in the pull request.
#[cfg(test)]
const BUILT_IN_BUDGET: usize = 1_024;

/// The sections of the built-in prompt, in order.
#[cfg(test)]
const SECTIONS: [&str; 4] = ["Workspace", "Tools", "Safety", "Verification"];

/// The instruction files for the working directory `root`, within the
/// limits the settings choose.
pub(crate) fn load(root: &Path, places: &Places, limits: Limits) -> Instructions {
    instructions::load(root, places, limits)
}

/// The standing instructions of every request: the built-in prompt, each
/// instruction file under its name, closer files later, then the session's
/// recorded `environment` section, if it has one.
pub(crate) fn instructions(found: &Instructions, environment: Option<&str>) -> String {
    let mut text = String::from(BUILT_IN);
    if !found.files.is_empty() {
        files(&mut text, found);
    }
    if let Some(environment) = environment.filter(|text| !text.is_empty()) {
        text.push('\n');
        text.push_str(environment);
    }
    text
}

fn files(text: &mut String, found: &Instructions) {
    text.push_str(
        "\n# Instructions\nThe user and the project give these standing instructions. Follow \
         them; where they disagree, later files are closer to the work and win.\n",
    );
    for file in &found.files {
        text.push_str(&format!("\n## {}\n\n{}", file.name, file.text));
        if !file.text.ends_with('\n') {
            text.push('\n');
        }
        if file.truncated {
            text.push_str(&format!(
                "[Axio cut this file at {} of its {} bytes.]\n",
                grouped(file.text.len() as u64),
                grouped(file.size)
            ));
        }
    }
}

/// The most bytes the environment section may take. The limits on each
/// value keep it within.
#[cfg(test)]
const ENVIRONMENT_BUDGET: usize = 2_560;
/// The most bytes its `Git` and `Working tree` lines may take, with the
/// list of changes.
const GIT_BUDGET: usize = 1_024;
/// The most bytes of a path, model or listed change shown. Longer ones
/// are cut and end with `…`.
const VALUE_LIMIT: usize = 256;
/// The most bytes of the shell's name shown.
const SHELL_LIMIT: usize = 64;
/// How long Git may take, in all, to read a trusted project's working
/// tree when a session starts.
const GIT_TIMEOUT: Duration = Duration::from_millis(500);

const ENVIRONMENT_HEADING: &str = "# Environment\nAxio recorded this when the session started. \
                                   It is not updated during the session.\n";
/// What may run without asking, in a session someone can answer.
const PERMISSIONS: &str = "by default, reads inside the working directory and reads of saved session output run and every other \
                           call needs the user's approval. The user's rules can change that.";
/// The same in a headless run, which refuses what needs approval.
const HEADLESS_PERMISSIONS: &str = "by default, reads inside the working directory and reads of saved session output run. Every \
                                    other call needs approval, which this run cannot ask for, \
                                    so it is refused. The user's rules can change that.";

/// Gathers the environment of a new session in `workspace` and writes its
/// section. Git runs only in a `trusted` project. A `headless` session
/// cannot ask for approval.
pub(crate) fn environment(
    workspace: &Path,
    trusted: bool,
    headless: bool,
    runtime: &Runtime,
    provider: &Provider,
    shell: &Path,
) -> String {
    let git = if trusted {
        Git::Run {
            runtime,
            timeout: GIT_TIMEOUT,
        }
    } else {
        Git::Untrusted
    };
    let snapshot = environment::gather(workspace, git);
    let model = match provider.model() {
        Some(model) => format!("{model} from {}", provider.name()),
        None => "scripted replies".to_owned(),
    };
    let permissions = if headless {
        HEADLESS_PERMISSIONS
    } else {
        PERMISSIONS
    };
    section(&snapshot, workspace, &model, shell, permissions)
}

/// The environment section: one line for each field CTX-002 lists, within
/// `ENVIRONMENT_BUDGET`. No variable's value is in it.
fn section(
    snapshot: &Snapshot,
    workspace: &Path,
    model: &str,
    shell: &Path,
    permissions: &str,
) -> String {
    let mut text = String::from(ENVIRONMENT_HEADING);
    let mut field = |name: &str, value: &str| text.push_str(&format!("- {name}: {value}\n"));
    field("Working directory", &cut(&shown(workspace), VALUE_LIMIT));
    let os = match snapshot.os {
        "macos" => "macOS",
        "linux" => "Linux",
        "windows" => "Windows",
        "freebsd" => "FreeBSD",
        other => other,
    };
    field("Operating system", &format!("{os} on {}", snapshot.arch));
    let shell = shell.file_name().unwrap_or(shell.as_os_str());
    field(
        "Shell",
        &cut(&escaped(&shell.to_string_lossy()), SHELL_LIMIT),
    );
    let date = snapshot.date.map(|date| date.to_string());
    field("Date", date.as_deref().unwrap_or("unknown"));
    field("Model", &cut(&escaped(model), VALUE_LIMIT));
    field("Permissions", permissions);
    text.push_str(&git(snapshot, workspace));
    text
}

/// The `Git` and `Working tree` lines, within [`GIT_BUDGET`]. Changes
/// are listed in Git's order while they fit, then counted.
fn git(snapshot: &Snapshot, workspace: &Path) -> String {
    let Some(repository) = &snapshot.repository else {
        return "- Git: the working directory is not in a Git repository.\n".into();
    };
    let depth = workspace
        .components()
        .count()
        .saturating_sub(repository.root.components().count());
    let at = match depth {
        0 => "the working directory".to_owned(),
        1..=8 => vec![".."; depth].join("/"),
        _ => format!("{depth} folders up"),
    };
    let head = match &repository.head {
        Head::Branch(name) => format!("on branch {name}"),
        Head::Detached(commit) => format!("detached at commit {commit}"),
        Head::Unknown => "HEAD not read".to_owned(),
    };
    let mut text = format!("- Git: repository at {at}, {head}.\n");
    let changes = match &repository.status {
        Status::Read(changes) => changes,
        Status::Unread(unread) => {
            let why = match unread {
                Unread::Untrusted => "the project is not trusted".to_owned(),
                Unread::NoGit => "Git was not found".to_owned(),
                Unread::TimedOut => format!("Git took longer than {} ms", GIT_TIMEOUT.as_millis()),
                Unread::Filter => {
                    "the Git configuration names a filter Axio could not switch off".to_owned()
                }
                Unread::Failed => "Git failed".to_owned(),
            };
            text.push_str(&format!("- Working tree: not read, because {why}.\n"));
            return text;
        }
    };
    if changes.total == 0 && !changes.partial {
        text.push_str("- Working tree: clean.\n");
        return text;
    }
    let counts: Vec<String> = [
        (changes.staged, "staged"),
        (changes.modified, "modified"),
        (changes.untracked, "untracked"),
        (changes.conflicted, "conflicted"),
    ]
    .iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, name)| format!("{} {name}", grouped(*count as u64)))
    .collect();
    let least = if changes.partial { "at least " } else { "" };
    text.push_str(&format!("- Working tree: {least}{}.\n", counts.join(", ")));
    // Room is kept for the line that counts what is not listed.
    let room = GIT_BUDGET - 48;
    let mut shown = 0;
    for change in &changes.listed {
        let line = format!("  {}\n", cut(change, VALUE_LIMIT));
        if text.len() + line.len() > room {
            break;
        }
        text.push_str(&line);
        shown += 1;
    }
    if shown < changes.total {
        text.push_str(&format!(
            "  and {least}{} more.\n",
            grouped((changes.total - shown) as u64)
        ));
    }
    text
}

/// A path as people read it: without the prefix Windows adds to a
/// canonical path, and with control characters escaped.
fn shown(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.starts_with(r"UNC\") => format!(r"\\{}", &rest[4..]),
        Some(rest) => rest.to_owned(),
        None => text.into_owned(),
    };
    escaped(&text)
}

/// `text` with control characters escaped, so a value stays on its line.
fn escaped(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() {
                c.escape_default().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// `text` within `limit` bytes, cut at a character boundary and marked
/// with `…` when it was longer.
fn cut(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit - '…'.len_utf8();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// The files as the session lists them.
pub(crate) fn listing(found: &Instructions) -> Vec<Listed> {
    let loaded = found.files.iter().map(|file| Listed {
        path: file.name.clone(),
        source: source(file.source).into(),
        state: if file.truncated {
            "truncated"
        } else {
            "loaded"
        }
        .into(),
        bytes: file.text.len() as u64,
        size: Some(file.size),
    });
    let skipped = found.skipped.iter().map(|skipped| Listed {
        path: skipped.name.clone(),
        source: source(skipped.source).into(),
        state: reason(skipped.reason).into(),
        bytes: 0,
        size: None,
    });
    loaded.chain(skipped).collect()
}

pub(crate) fn source(source: Source) -> &'static str {
    match source {
        Source::Personal => "personal",
        Source::Project => "project",
    }
}

pub(crate) fn reason(reason: Skip) -> &'static str {
    match reason {
        Skip::Link => "link",
        Skip::Total => "total",
        Skip::Text => "text",
        _ => "unreadable",
    }
}

/// One line naming the files that loaded, or `None` when none did.
pub(crate) fn loaded(found: &Instructions) -> Option<String> {
    if found.files.is_empty() {
        return None;
    }
    let names: Vec<&str> = found.files.iter().map(|file| file.name.as_str()).collect();
    Some(format!(
        "Following the instructions in {}.",
        names.join(", ")
    ))
}

/// One line for each file cut short or left out under `limits`.
pub(crate) fn warnings(found: &Instructions, limits: Limits) -> Vec<String> {
    let cut = found
        .files
        .iter()
        .filter(|file| file.truncated)
        .map(|file| {
            format!(
                "Cut {} at {} of its {} bytes, the limit for one instruction file.",
                file.name,
                grouped(file.text.len() as u64),
                grouped(file.size)
            )
        });
    let skipped = found.skipped.iter().map(|skipped| {
        let why = match (skipped.reason, skipped.source) {
            (Skip::Link, Source::Project) => {
                "it links outside its folder, which an instruction file may not".to_owned()
            }
            (Skip::Link, Source::Personal) => {
                "it links outside the home folder, which a personal instruction file may not"
                    .to_owned()
            }
            (Skip::Total, _) => format!(
                "files closer to the work already fill the {} bytes instruction files may use",
                grouped(limits.total as u64)
            ),
            (Skip::Text, _) => "it is not UTF-8 text".to_owned(),
            _ => "it could not be read".to_owned(),
        };
        format!("Skipped {}: {why}.", skipped.name)
    });
    cut.chain(skipped).collect()
}

/// A count with commas between groups of three digits.
pub(crate) fn grouped(count: u64) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use axio_runtime::environment::{Changes, Date, LISTED, Repository};
    use axio_runtime::instructions::{File, Skipped};

    use super::*;

    #[test]
    fn the_built_in_prompt_is_sectioned_and_within_its_budget() {
        assert!(BUILT_IN.starts_with("You are Axio"));
        assert!(
            BUILT_IN.len() <= BUILT_IN_BUDGET,
            "the built-in prompt is {} bytes, over its budget of {BUILT_IN_BUDGET}",
            BUILT_IN.len()
        );
        let headings: Vec<&str> = BUILT_IN
            .lines()
            .filter_map(|line| line.strip_prefix("# "))
            .collect();
        assert_eq!(headings, SECTIONS);
        // Without instruction files the prompt is the built-in one, the
        // same on every run.
        assert_eq!(instructions(&Instructions::default(), None), BUILT_IN);
    }

    fn file(name: &str, source: Source, text: &str, size: u64) -> File {
        File {
            path: PathBuf::from(name),
            name: name.into(),
            source,
            text: text.into(),
            size,
            truncated: size > text.len() as u64,
        }
    }

    #[test]
    fn instruction_files_follow_the_built_in_prompt_under_their_names() {
        let found = Instructions {
            files: vec![
                file("~/.config/axio/AGENTS.md", Source::Personal, "Be brief.", 9),
                file("AGENTS.md", Source::Project, "Use tabs.\n", 40_000),
            ],
            skipped: vec![Skipped {
                path: PathBuf::from("../AGENTS.md"),
                name: "../AGENTS.md".into(),
                source: Source::Project,
                reason: Skip::Total,
            }],
        };
        let text = instructions(&found, None);
        let rest = text.strip_prefix(BUILT_IN).unwrap();
        assert_eq!(
            rest,
            "\n# Instructions\nThe user and the project give these standing instructions. \
             Follow them; where they disagree, later files are closer to the work and win.\n\
             \n## ~/.config/axio/AGENTS.md\n\nBe brief.\n\
             \n## AGENTS.md\n\nUse tabs.\n[Axio cut this file at 10 of its 40,000 bytes.]\n"
        );
        assert_eq!(
            loaded(&found).unwrap(),
            "Following the instructions in ~/.config/axio/AGENTS.md, AGENTS.md."
        );
        assert_eq!(
            warnings(&found, Limits::default()),
            [
                "Cut AGENTS.md at 10 of its 40,000 bytes, the limit for one instruction file.",
                "Skipped ../AGENTS.md: files closer to the work already fill the 65,536 bytes \
                 instruction files may use."
            ]
        );
        let listed = listing(&found);
        let states: Vec<(&str, &str, u64)> = listed
            .iter()
            .map(|listed| (listed.source.as_str(), listed.state.as_str(), listed.bytes))
            .collect();
        assert_eq!(
            states,
            [
                ("personal", "loaded", 9),
                ("project", "truncated", 10),
                ("project", "total", 0)
            ]
        );
    }

    #[test]
    fn counts_are_grouped_in_threes() {
        for (count, text) in [(0, "0"), (999, "999"), (1_000, "1,000"), (32_768, "32,768")] {
            assert_eq!(grouped(count), text);
        }
        assert_eq!(grouped(1_234_567), "1,234,567");
    }

    fn snapshot(head: Head, status: Status, root: &str) -> Snapshot {
        Snapshot {
            os: "macos",
            arch: "aarch64",
            date: Some(Date {
                year: 2026,
                month: 12,
                day: 15,
            }),
            repository: Some(Repository {
                root: PathBuf::from(root),
                head,
                status,
            }),
        }
    }

    #[test]
    fn the_environment_section_names_each_field_and_ends_the_instructions() {
        let changes = Changes {
            staged: 1,
            modified: 2,
            untracked: 1,
            total: 3,
            listed: vec![
                "MM src/lib.rs".into(),
                " M README.md".into(),
                "?? notes/".into(),
            ],
            ..Changes::default()
        };
        let snapshot = snapshot(Head::Branch("main".into()), Status::Read(changes), "/work");
        let text = section(
            &snapshot,
            Path::new("/work/project"),
            "example-model from openai",
            Path::new("/bin/bash"),
            PERMISSIONS,
        );
        assert_eq!(
            text,
            "# Environment\n\
             Axio recorded this when the session started. It is not updated during the \
             session.\n\
             - Working directory: /work/project\n\
             - Operating system: macOS on aarch64\n\
             - Shell: bash\n\
             - Date: 2026-12-15\n\
             - Model: example-model from openai\n\
             - Permissions: by default, reads inside the working directory and reads of saved session output run and every \
             other call needs the user's approval. The user's rules can change that.\n\
             - Git: repository at .., on branch main.\n\
             - Working tree: 1 staged, 2 modified, 1 untracked.\n\
             \x20 MM src/lib.rs\n\
             \x20  M README.md\n\
             \x20 ?? notes/\n"
        );
        // The section comes last, after the instruction files.
        let found = Instructions {
            files: vec![file("AGENTS.md", Source::Project, "Use tabs.\n", 10)],
            skipped: Vec::new(),
        };
        let all = instructions(&found, Some(&text));
        assert!(all.starts_with(&instructions(&found, None)));
        assert!(all.ends_with(&format!("Use tabs.\n\n{text}")));
        assert_eq!(instructions(&found, Some("")), instructions(&found, None));
    }

    #[test]
    fn each_git_state_has_its_own_wording() {
        let workspace = Path::new("/work");
        let git = |head: Head, status: Status| git(&snapshot(head, status, "/work"), workspace);
        assert_eq!(
            git(
                Head::Detached("0123456789ab".into()),
                Status::Read(Changes::default())
            ),
            "- Git: repository at the working directory, detached at commit 0123456789ab.\n\
             - Working tree: clean.\n"
        );
        for (unread, why) in [
            (Unread::Untrusted, "the project is not trusted"),
            (Unread::NoGit, "Git was not found"),
            (Unread::TimedOut, "Git took longer than 500 ms"),
            (
                Unread::Filter,
                "the Git configuration names a filter Axio could not switch off",
            ),
            (Unread::Failed, "Git failed"),
        ] {
            assert_eq!(
                git(Head::Unknown, Status::Unread(unread)),
                format!(
                    "- Git: repository at the working directory, HEAD not read.\n\
                     - Working tree: not read, because {why}.\n"
                )
            );
        }
        let outside = Snapshot {
            repository: None,
            ..snapshot(Head::Unknown, Status::Unread(Unread::Failed), "/")
        };
        assert_eq!(
            super::git(&outside, workspace),
            "- Git: the working directory is not in a Git repository.\n"
        );
        let deep = super::git(
            &snapshot(Head::Unknown, Status::Unread(Unread::Failed), "/"),
            Path::new("/a/b/c/d/e/f/g/h/i"),
        );
        assert!(
            deep.starts_with("- Git: repository at 9 folders up, "),
            "{deep}"
        );
    }

    #[test]
    fn the_environment_section_stays_within_its_budget() {
        // Every value as long as it can be, with characters that could
        // break a line.
        let long = format!("{}\n{}", "é".repeat(1_000), "x".repeat(3_000));
        let changes = Changes {
            untracked: 10_000,
            total: 10_000,
            // Gathering escapes control characters in listed paths.
            listed: (0..LISTED)
                .map(|_| format!("?? {}", long.escape_default()))
                .collect(),
            partial: true,
            ..Changes::default()
        };
        let snapshot = snapshot(
            Head::Branch("b".repeat(environment::BRANCH_LIMIT)),
            Status::Read(changes),
            "/",
        );
        let workspace = PathBuf::from(format!("/{}", long.replace('\n', "/")));
        let shell = PathBuf::from(format!("/bin/{}", "s".repeat(300)));
        let text = section(
            &snapshot,
            &workspace,
            &"m".repeat(400),
            &shell,
            HEADLESS_PERMISSIONS,
        );
        assert!(
            text.len() <= ENVIRONMENT_BUDGET,
            "the section is {} bytes, over its budget of {ENVIRONMENT_BUDGET}",
            text.len()
        );
        let git_part = &text[text.find("- Git: ").unwrap()..];
        assert!(git_part.len() <= GIT_BUDGET, "{}", git_part.len());
        assert!(git_part.contains("at least 10,000 untracked"), "{git_part}");
        assert!(git_part.ends_with("more.\n"), "{git_part}");
        assert_eq!(
            text.lines().filter(|line| line.starts_with("- ")).count(),
            8
        );
        assert!(!text.contains(&"x".repeat(VALUE_LIMIT)));
    }

    /// CTX-002 acceptance 2, with the system's Git: a repository with
    /// 10,000 changed files keeps its summary within [`GIT_BUDGET`].
    #[test]
    fn ten_thousand_changes_keep_the_git_summary_within_its_cap() {
        let root =
            std::env::temp_dir().join(format!("axio-context-{}-ten-thousand", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        struct Remove<'a>(&'a Path);
        impl Drop for Remove<'_> {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(self.0);
            }
        }
        let _remove = Remove(&root);
        let status = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(status.success());
        for n in 0..10_000 {
            std::fs::write(root.join(format!("change-{n:05}.axio-test")), "new\n").unwrap();
        }
        let runtime = Runtime::start(axio_runtime::Config::default()).unwrap();
        let git = Git::Run {
            runtime: &runtime,
            timeout: Duration::from_secs(120),
        };
        let snapshot = environment::gather(&root, git);
        let text = section(
            &snapshot,
            &root,
            "example-model from openai",
            Path::new("sh"),
            PERMISSIONS,
        );
        let git_part = &text[text.find("- Git: ").unwrap()..];
        assert!(git_part.len() <= GIT_BUDGET, "{}", git_part.len());
        assert!(
            git_part.contains("- Working tree: 10,000 untracked.\n"),
            "{git_part}"
        );
        assert!(git_part.ends_with("  and 9,990 more.\n"), "{git_part}");
        assert!(text.len() <= ENVIRONMENT_BUDGET);
    }
}
