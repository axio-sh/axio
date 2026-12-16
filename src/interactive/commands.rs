//! The session's slash commands: one registry for the `/` menu, `/help`,
//! completion and what a sent draft means. A draft whose first word is
//! `/` and a name is a command and never reaches the model; an unknown
//! one stays in the editor with the closest known command named. A first
//! word with another `/`, such as a path, is an ordinary prompt.

#[cfg(test)]
mod tests;

/// A command the session runs itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Name {
    Inspect,
    Keybindings,
    Theme,
    Layout,
    Settings,
    Appearance,
    Palette,
    Activity,
    Copy,
    Help,
    Model,
    Provider,
    New,
    Compact,
    Reasoning,
    Resume,
    Branch,
    Undo,
    Permissions,
    Status,
    Usage,
    Exit,
    Config,
    Jobs,
    Tasks,
    Queue,
    Stop,
    Composer,
}

/// One command as the menu, `/help` and the dispatcher know it.
#[derive(Debug)]
pub(super) struct Spec {
    pub(super) name: Name,
    /// What is typed, with its `/`.
    pub(super) word: &'static str,
    /// What may follow it, as `/help` shows it, or empty for nothing.
    pub(super) args: &'static str,
    pub(super) summary: &'static str,
    /// Why it waits for a running turn to end, or `None` when it runs at
    /// any time.
    pub(super) busy: Option<&'static str>,
}

/// Every command, in the order the menu and `/help` list them.
pub(super) const COMMANDS: [Spec; 28] = [
    Spec {
        name: Name::Help,
        word: "/help",
        args: "",
        summary: "List the commands",
        busy: None,
    },
    Spec {
        name: Name::Model,
        word: "/model",
        args: "[ID]",
        summary: "Choose the model for the next requests",
        busy: Some("The model changes once the turn ends. Send /model again when it has."),
    },
    Spec {
        name: Name::Provider,
        word: "/provider",
        args: "[NAME]",
        summary: "Browse providers and their models",
        busy: Some("Wait for the turn to end, then use /provider."),
    },
    Spec {
        name: Name::New,
        word: "/new",
        args: "",
        summary: "Start a new session; the current one stays resumable",
        busy: Some("A new session waits for the turn to end. Send /new again when it has."),
    },
    Spec {
        name: Name::Compact,
        word: "/compact",
        args: "[NOTE]",
        summary: "Summarise older work, keeping what the note asks",
        busy: Some("Compaction waits for the turn to end. Send /compact again when it has."),
    },
    Spec {
        name: Name::Reasoning,
        word: "/reasoning",
        args: "[LEVEL]",
        summary: "Show or change the reasoning level",
        busy: Some(
            "The reasoning level changes once the turn ends. Send /reasoning again when it has.",
        ),
    },
    Spec {
        name: Name::Resume,
        word: "/resume",
        args: "[QUERY]",
        summary: "Continue another session from this folder",
        busy: Some("Resuming waits for the turn to end. Send /resume again when it has."),
    },
    Spec {
        name: Name::Branch,
        word: "/branch",
        args: "",
        summary: "Go back to before an earlier prompt",
        busy: Some("Branching waits for the turn to end. Send /branch again when it has."),
    },
    Spec {
        name: Name::Undo,
        word: "/undo",
        args: "[list|N]",
        summary: "Undo the latest changes, browse with list or review set N",
        busy: Some("Undo waits for the turn to end. Send /undo again when it has."),
    },
    Spec {
        name: Name::Permissions,
        word: "/permissions",
        args: "",
        summary: "List the approval rules that apply",
        busy: None,
    },
    Spec {
        name: Name::Status,
        word: "/status",
        args: "[FIELDS]",
        summary: "Show session or choose footer fields",
        busy: None,
    },
    Spec {
        name: Name::Usage,
        word: "/usage",
        args: "",
        summary: "Show the latest turn and session totals",
        busy: None,
    },
    Spec {
        name: Name::Exit,
        word: "/exit",
        args: "",
        summary: "Close this session and return to the shell",
        busy: Some("Wait for the turn to end or press Ctrl+C to stop it before /exit."),
    },
    Spec {
        name: Name::Config,
        word: "/config",
        args: "",
        summary: "Inspect settings and their sources",
        busy: None,
    },
    Spec {
        name: Name::Jobs,
        word: "/jobs",
        args: "",
        summary: "Inspect or stop background commands",
        busy: None,
    },
    Spec {
        name: Name::Tasks,
        word: "/tasks",
        args: "",
        summary: "Show all tasks on this session branch",
        busy: None,
    },
    Spec {
        name: Name::Queue,
        word: "/queue",
        args: "[ACTION]",
        summary: "List queued prompts, edit [N] or drop N",
        busy: None,
    },
    Spec {
        name: Name::Stop,
        word: "/stop",
        args: "",
        summary: "Stop the turn and recover queued prompts",
        busy: None,
    },
    Spec {
        name: Name::Composer,
        word: "/composer",
        args: "[STYLE]",
        summary: "Choose bare, rules, box or band for this session",
        busy: None,
    },
    Spec {
        name: Name::Copy,
        word: "/copy",
        args: "[code|N]",
        summary: "Copy the last reply, choose code or copy block N",
        busy: Some("Wait for the reply to finish before copying."),
    },
    Spec {
        name: Name::Activity,
        word: "/activity",
        args: "[MODE]",
        summary: "Group reads and searches or show each call",
        busy: Some("Wait for the turn to end before changing activity."),
    },
    Spec {
        name: Name::Palette,
        word: "/palette",
        args: "",
        summary: "Find a command by name or description",
        busy: Some("Wait for the turn to end before opening the palette."),
    },
    Spec {
        name: Name::Settings,
        word: "/settings",
        args: "[SCOPE]",
        summary: "Edit and save terminal preferences",
        busy: Some("Wait for the turn to end before changing settings."),
    },
    Spec {
        name: Name::Appearance,
        word: "/appearance",
        args: "[SAVE]",
        summary: "Preview or save a design",
        busy: Some("Wait for the turn to end before changing appearance."),
    },
    Spec {
        name: Name::Layout,
        word: "/layout",
        args: "[NAME]",
        summary: "List or apply a layout",
        busy: Some("Wait for the turn to end before changing appearance."),
    },
    Spec {
        name: Name::Theme,
        word: "/theme",
        args: "[NAME]",
        summary: "List, import or preview colours",
        busy: Some("Wait for the turn to end before changing appearance."),
    },
    Spec {
        name: Name::Keybindings,
        word: "/keybindings",
        args: "[KEY]",
        summary: "Set appearance shortcut",
        busy: Some("Wait for the turn to end before changing appearance."),
    },
    Spec {
        name: Name::Inspect,
        word: "/inspect",
        args: "",
        summary: "Inspect the session in a full-screen view",
        busy: None,
    },
];

/// What a sent draft is.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum Parsed<'a> {
    /// Text for the model.
    Prompt,
    /// A known command and the text after it, trimmed.
    Command(&'static Spec, &'a str),
    /// An unknown command: its first word and the closest known command.
    Unknown {
        word: &'a str,
        closest: Option<&'static str>,
    },
}

impl PartialEq for Spec {
    fn eq(&self, other: &Spec) -> bool {
        self.name == other.name
    }
}

impl Eq for Spec {}

/// What `text` is, as a draft sent with Enter.
pub(super) fn parse(text: &str) -> Parsed<'_> {
    let text = text.trim();
    let (word, rest) = text
        .split_once(char::is_whitespace)
        .map_or((text, ""), |(word, rest)| (word, rest.trim()));
    if !is_command(word) {
        return Parsed::Prompt;
    }
    match COMMANDS.iter().find(|spec| spec.word == word) {
        Some(spec) => Parsed::Command(spec, rest),
        None => Parsed::Unknown {
            word,
            closest: closest(word),
        },
    }
}

/// Whether `word` is `/` and a name, or `/` alone: no other `/`, as a
/// path has.
fn is_command(word: &str) -> bool {
    word.strip_prefix('/').is_some_and(|name| {
        name.chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    })
}

/// The commands the menu lists for `draft`, or `None` when the draft is
/// not a command being typed: `/` and the start of a name, alone. Names
/// that start with what was typed come first, then those that hold it.
pub(super) fn menu(draft: &str) -> Option<Vec<&'static Spec>> {
    if !is_command(draft) {
        return None;
    }
    let typed = draft[1..].to_lowercase();
    let name = |spec: &Spec| &spec.word[1..];
    let starting = COMMANDS
        .iter()
        .filter(|spec| name(spec).starts_with(&typed));
    let holding = COMMANDS
        .iter()
        .filter(|spec| !name(spec).starts_with(&typed) && name(spec).contains(&typed));
    Some(starting.chain(holding).collect())
}

/// The known command closest to `word`: the first that starts with it,
/// or else the nearest by edit distance, when it is near.
fn closest(word: &str) -> Option<&'static str> {
    let typed = word.to_lowercase();
    if typed.len() > 1
        && let Some(spec) = COMMANDS.iter().find(|spec| spec.word.starts_with(&typed))
    {
        return Some(spec.word);
    }
    COMMANDS
        .iter()
        .map(|spec| (distance(&typed, spec.word), spec.word))
        .min_by_key(|(apart, _)| *apart)
        .filter(|(apart, _)| *apart <= 2 && typed.len() > 2)
        .map(|(_, word)| word)
}

/// The Levenshtein distance between two words.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, &y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(x != y))
                .min(row[j] + 1)
                .min(above + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}

/// A command as the menu and `/help` show it, with what may follow it.
pub(super) fn usage(spec: &Spec) -> String {
    if spec.args.is_empty() {
        spec.word.to_owned()
    } else {
        format!("{} {}", spec.word, spec.args)
    }
}

/// The commands for `/help`, one per line, their summaries aligned.
pub(super) fn help() -> String {
    let width = COMMANDS
        .iter()
        .map(|spec| usage(spec).len())
        .max()
        .unwrap_or(0);
    COMMANDS
        .iter()
        .map(|spec| format!("{:width$}  {}", usage(spec), spec.summary))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What the session says about an unknown command.
pub(super) fn unknown(word: &str, closest: Option<&str>) -> String {
    let guess = closest.map_or(String::new(), |closest| format!(" Did you mean {closest}?"));
    format!("Unknown command {word}, so nothing was sent.{guess} /help lists the commands.")
}

/// Keep the aligned list when it fits. At smaller widths use a hanging
/// indent and wrap the description independently of the command.
pub(super) fn help_within(cols: usize) -> String {
    let full = help();
    if full.lines().all(|line| axio_term::width(line) <= cols) {
        return full;
    }
    let mut lines = Vec::new();
    for spec in &COMMANDS {
        let mut line = usage(spec);
        line.push(' ');
        for word in spec.summary.split_whitespace() {
            if axio_term::width(&line) + 1 + axio_term::width(word) > cols {
                lines.push(line.trim_end().to_owned());
                line = " ".to_owned();
            }
            line.push(' ');
            line.push_str(word);
        }
        lines.push(line);
    }
    lines.join("\n")
}
