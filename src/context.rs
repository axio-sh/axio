//! What every request starts with: Axio's built-in prompt, then the
//! instruction files of the user and the workspace.

use std::path::Path;

use axio_runtime::instructions::{self, Instructions, Limits, Places, Skip, Source};
use axio_runtime::session::Listed;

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

/// The standing instructions of every request: the built-in prompt, then
/// each instruction file under its name, closer files later.
pub(crate) fn instructions(found: &Instructions) -> String {
    let mut text = String::from(BUILT_IN);
    if found.files.is_empty() {
        return text;
    }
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
    text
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
        assert_eq!(instructions(&Instructions::default()), BUILT_IN);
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
        let text = instructions(&found);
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
}
