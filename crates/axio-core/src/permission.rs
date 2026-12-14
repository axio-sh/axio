//! Approval rules: a pure evaluator that says whether a tool call may run,
//! needs approval or is refused.
//!
//! A rule allows, asks for or denies calls to one tool, optionally only
//! those whose argument matches a pattern. Deny wins over ask and ask over
//! allow, whatever the order or specificity of the rules. A call that no
//! rule matches gets the default: reads inside the workspace run, and
//! everything else needs approval.
//!
//! The host resolves what a call would touch, a path or a command line,
//! and passes it in as an [`Action`]. Nothing here reads the file system.

use std::fmt;

/// What the rules say about a call. A later variant wins over an earlier
/// one.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Decision {
    Allow,
    /// The call needs the user's approval. A host that cannot ask refuses it.
    Ask,
    Deny,
}

impl Decision {
    pub fn as_str(self) -> &'static str {
        match self {
            Decision::Allow => "allow",
            Decision::Ask => "ask",
            Decision::Deny => "deny",
        }
    }
}

/// Allows, asks for or denies calls to one tool.
///
/// For file tools the pattern matches the resolved path: a relative
/// pattern matches paths inside the workspace, relative to it, and an
/// absolute pattern matches the absolute path. Paths use `/`. `*` and `?`
/// stay within one folder and `**` crosses folders, so `src/**` is every
/// file under `src`. Without a pattern, an allow rule covers the
/// workspace, while ask and deny rules cover every path.
///
/// For commands the pattern matches each simple command of the line, its
/// words joined by single spaces. `*` matches any characters, and a
/// pattern ending in ` *` also matches the command without arguments, so
/// `cargo test *` matches `cargo test` and `cargo test --all`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Rule {
    decision: Decision,
    tool: String,
    pattern: Option<String>,
}

impl Rule {
    /// Parses `TOOL` or `TOOL:PATTERN`.
    pub fn parse(decision: Decision, text: &str) -> Result<Rule, String> {
        let (tool, pattern) = match text.split_once(':') {
            Some((tool, pattern)) => (tool, Some(pattern)),
            None => (text, None),
        };
        if tool.is_empty() || tool.contains(|c: char| c.is_whitespace() || c.is_control()) {
            return Err("a rule starts with a tool name, such as shell or edit_file".into());
        }
        if pattern == Some("") {
            return Err("the pattern after the colon is empty".into());
        }
        Ok(Rule {
            decision,
            tool: tool.into(),
            pattern: pattern.map(str::to_owned),
        })
    }

    pub fn decision(&self) -> Decision {
        self.decision
    }

    pub fn tool(&self) -> &str {
        &self.tool
    }

    fn verdict(&self) -> Verdict {
        let effect = match self.decision {
            Decision::Allow => "allows it",
            Decision::Ask => "asks for approval",
            Decision::Deny => "forbids it",
        };
        Verdict {
            decision: self.decision,
            reason: format!("the rule {self} {effect}"),
        }
    }

    fn matches_path(&self, target: Target<'_>) -> bool {
        match &self.pattern {
            None => self.decision != Decision::Allow || target.relative.is_some(),
            Some(pattern) if absolute(pattern) => glob(pattern, target.absolute, Some('/')),
            Some(pattern) => target
                .relative
                .is_some_and(|relative| glob(pattern, relative, Some('/'))),
        }
    }

    /// Whether the rule matches every path below the folder `folder`: it
    /// has no pattern, or its pattern ends in `**` after a part that
    /// matches the start of the folder's path and a `/`. Other patterns
    /// that cover a whole folder, such as `secret/**/*`, are not found.
    fn covers_below(&self, folder: Target<'_>) -> bool {
        let Some(pattern) = &self.pattern else {
            return true;
        };
        let Some(head) = pattern.strip_suffix("**") else {
            return false;
        };
        if head.ends_with('*') {
            return false;
        }
        let path = if absolute(pattern) {
            Some(folder.absolute)
        } else {
            folder.relative
        };
        let Some(path) = path else {
            return false;
        };
        let below = if path.is_empty() {
            String::new()
        } else {
            format!("{}/", path.trim_end_matches('/'))
        };
        // The final `**` matches the rest of the path, whatever it is.
        reach(head, &below, Some('/'))
            .into_iter()
            .any(|matched| matched)
    }

    fn matches_command(&self, command: &str) -> bool {
        match &self.pattern {
            None => true,
            Some(pattern) => {
                glob(pattern, command, None)
                    || pattern
                        .strip_suffix(" *")
                        .is_some_and(|head| glob(head, command, None))
            }
        }
    }
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.decision.as_str(), self.tool)?;
        match &self.pattern {
            Some(pattern) => write!(f, ":{pattern}"),
            None => Ok(()),
        }
    }
}

/// How the shell that runs commands reads a command line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Syntax {
    /// A POSIX shell such as bash.
    Posix,
    /// The Windows command interpreter. Rules can check only a plain
    /// command line without any of its special characters.
    Cmd,
}

/// A file a call would reach, resolved by the host.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Target<'a> {
    /// The absolute path, with `/` between folders.
    pub absolute: &'a str,
    /// The path relative to the workspace, with `/` between folders, when
    /// it is inside the workspace.
    pub relative: Option<&'a str>,
}

/// What a call would do, as the host resolved it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action<'a> {
    Read(Target<'a>),
    /// Create, edit or replace a file.
    Change(Target<'a>),
    Command {
        line: &'a str,
        syntax: Syntax,
    },
    /// A call whose arguments the rules do not inspect. Only rules without
    /// a pattern match it.
    Other,
}

/// The decision for one call and why, worded for the user and the model.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Verdict {
    pub decision: Decision,
    pub reason: String,
}

/// A set of rules. Their order does not matter.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Rules(Vec<Rule>);

impl Rules {
    pub fn new(rules: Vec<Rule>) -> Rules {
        Rules(rules)
    }

    pub fn rules(&self) -> &[Rule] {
        &self.0
    }

    /// Whether a deny rule for `tool` matches the path `target`, so the
    /// host keeps it from the model even in a listing.
    pub fn denies(&self, tool: &str, target: Target<'_>) -> bool {
        self.denying(tool).any(|rule| rule.matches_path(target))
    }

    /// Whether a deny rule for `tool` matches every path below the folder
    /// `folder`, so a listing can skip the folder without reading it. It
    /// may miss a rule that covers a folder in an unusual way; a listing
    /// still checks each path it reads with [`Rules::denies`].
    pub fn denies_below(&self, tool: &str, folder: Target<'_>) -> bool {
        self.denying(tool).any(|rule| rule.covers_below(folder))
    }

    fn denying<'r>(&'r self, tool: &'r str) -> impl Iterator<Item = &'r Rule> {
        self.0
            .iter()
            .filter(move |rule| rule.tool == tool && rule.decision == Decision::Deny)
    }

    /// Decides one call to `tool`.
    pub fn check(&self, tool: &str, action: Action<'_>) -> Verdict {
        let rules = || self.0.iter().filter(move |rule| rule.tool == tool);
        let default = |decision, reason: &str| Verdict {
            decision,
            reason: reason.into(),
        };
        match action {
            Action::Read(target) => strongest(rules().filter(|rule| rule.matches_path(target)))
                .unwrap_or_else(|| match target.relative {
                    Some(_) => default(
                        Decision::Allow,
                        "reading inside the workspace is allowed by default",
                    ),
                    None => default(
                        Decision::Ask,
                        "reading outside the workspace needs approval by default",
                    ),
                }),
            Action::Change(target) => strongest(rules().filter(|rule| rule.matches_path(target)))
                .unwrap_or_else(|| {
                    default(Decision::Ask, "changing files needs approval by default")
                }),
            Action::Command { line, syntax } => {
                let rules: Vec<&Rule> = rules().collect();
                command(&rules, line, syntax)
            }
            Action::Other => strongest(rules().filter(|rule| rule.pattern.is_none()))
                .unwrap_or_else(|| Verdict {
                    decision: Decision::Ask,
                    reason: format!("calls to {tool} need approval by default"),
                }),
        }
    }
}

/// The verdict of the winning rule: the first with the strongest decision.
fn strongest<'r>(matching: impl Iterator<Item = &'r Rule>) -> Option<Verdict> {
    let mut best: Option<&Rule> = None;
    for rule in matching {
        if best.is_none_or(|best| rule.decision > best.decision) {
            best = Some(rule);
        }
    }
    best.map(Rule::verdict)
}

fn command(rules: &[&Rule], line: &str, syntax: Syntax) -> Verdict {
    let split = match syntax {
        Syntax::Posix => split_posix(line),
        Syntax::Cmd => split_cmd(line),
    };
    let parts = match split {
        Ok(parts) if !parts.is_empty() => parts,
        unchecked => {
            // Deny rules still judge the whole line as written.
            let deny = rules
                .iter()
                .find(|rule| rule.decision == Decision::Deny && rule.matches_command(line));
            if let Some(rule) = deny {
                return rule.verdict();
            }
            let reason = match unchecked {
                Err(construct) => format!(
                    "the command uses {construct}, which rules cannot check, so it needs approval"
                ),
                Ok(_) => "the command is empty, so it needs approval".into(),
            };
            return Verdict {
                decision: Decision::Ask,
                reason,
            };
        }
    };
    let any_allow = rules.iter().any(|rule| rule.decision == Decision::Allow);
    let mut worst: Option<Verdict> = None;
    for part in &parts {
        let verdict = strongest(
            rules
                .iter()
                .copied()
                .filter(|rule| rule.matches_command(part)),
        )
        .unwrap_or_else(|| Verdict {
            decision: Decision::Ask,
            reason: if any_allow {
                format!("\"{part}\" matches no allow rule, so it needs approval")
            } else {
                "running commands needs approval by default".into()
            },
        });
        if worst
            .as_ref()
            .is_none_or(|worst| verdict.decision > worst.decision)
        {
            worst = Some(verdict);
        }
    }
    worst.expect("at least one command")
}

/// Words that start a compound command or negate one. A quoted one is
/// treated the same, which only ever asks more often.
const RESERVED: [&str; 21] = [
    "!", "{", "}", "[[", "]]", "case", "coproc", "do", "done", "elif", "else", "esac", "fi", "for",
    "function", "if", "select", "then", "time", "until", "while",
];

/// Splits a POSIX command line into its simple commands, each as its
/// words joined by single spaces. Anything that could run a command the
/// split does not show, or write a file, is refused with a description:
/// substitutions, subshells, groups, compound commands, expansions in a
/// command name and redirections other than to `/dev/null` or between
/// descriptors. The split may see more commands than a shell would, never
/// fewer.
fn split_posix(line: &str) -> Result<Vec<String>, &'static str> {
    let mut split = Splitter::default();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => split.end_word()?,
            '\n' | ';' => split.end_part()?,
            '&' if chars.peek() == Some(&'>') => {
                chars.next();
                split.end_word()?;
                redirect(&mut chars, ">")?;
            }
            '&' | '|' => {
                if matches!(chars.peek(), Some('&' | '|')) {
                    chars.next();
                }
                split.end_part()?;
            }
            '<' | '>' => {
                // Digits written right before the operator name a descriptor.
                if split.word.as_ref().is_some_and(|word| {
                    !split.quoted && word.bytes().all(|byte| byte.is_ascii_digit())
                }) {
                    split.word = None;
                } else {
                    split.end_word()?;
                }
                let mut operator = c.to_string();
                match (c, chars.peek()) {
                    (_, Some('(')) => return Err("a process substitution"),
                    ('<', Some('<')) => return Err("a here-document"),
                    ('>', Some('>' | '|')) | (_, Some('&')) | ('<', Some('>')) => {
                        operator.push(chars.next().expect("peeked"));
                    }
                    _ => {}
                }
                redirect(&mut chars, &operator)?;
            }
            '(' | ')' => return Err("a subshell or group"),
            '`' => return Err("a command substitution"),
            '$' => match chars.peek() {
                Some('(') => return Err("a command substitution"),
                Some('{') => return Err("a parameter expansion"),
                Some('\'' | '"') => return Err("special quoting"),
                _ => split.push_expanding(c),
            },
            '\'' => {
                split.quoted = true;
                let word = split.word.get_or_insert_default();
                loop {
                    match chars.next() {
                        None => return Err("unterminated quoting"),
                        Some('\'') => break,
                        Some(c) => word.push(c),
                    }
                }
            }
            '"' => {
                split.quoted = true;
                split.word.get_or_insert_default();
                loop {
                    match chars.next() {
                        None => return Err("unterminated quoting"),
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            None => return Err("unterminated quoting"),
                            Some('\n') => {}
                            Some(c @ ('$' | '`' | '"' | '\\')) => split.push(c),
                            Some(c) => {
                                split.push('\\');
                                split.push(c);
                            }
                        },
                        Some('`') => return Err("a command substitution"),
                        Some('$') => match chars.peek() {
                            Some('(') => return Err("a command substitution"),
                            Some('{') => return Err("a parameter expansion"),
                            _ => split.push_expanding('$'),
                        },
                        Some(c) => split.push(c),
                    }
                }
            }
            '\\' => match chars.next() {
                None => return Err("a trailing escape"),
                Some('\n') => {}
                Some(c) => {
                    split.quoted = true;
                    split.push(c);
                }
            },
            '*' | '?' | '[' | '{' | '}' => split.push_expanding(c),
            c => split.push(c),
        }
    }
    split.end_part()?;
    Ok(split.parts)
}

#[derive(Default)]
struct Splitter {
    parts: Vec<String>,
    words: Vec<String>,
    word: Option<String>,
    /// The current word has quoted or escaped characters.
    quoted: bool,
    /// The current word holds an unquoted expansion or pattern character.
    expands: bool,
    /// A word other than an assignment has started the current command.
    named: bool,
}

impl Splitter {
    fn push(&mut self, c: char) {
        self.word.get_or_insert_default().push(c);
    }

    fn push_expanding(&mut self, c: char) {
        self.expands = true;
        self.push(c);
    }

    fn end_word(&mut self) -> Result<(), &'static str> {
        if let Some(word) = self.word.take() {
            if !self.named && !assignment(&word) {
                if self.expands {
                    return Err("an expansion in the command name");
                }
                if RESERVED.contains(&word.as_str()) {
                    return Err("a compound command");
                }
                self.named = true;
            }
            self.words.push(word);
        }
        self.quoted = false;
        self.expands = false;
        Ok(())
    }

    fn end_part(&mut self) -> Result<(), &'static str> {
        self.end_word()?;
        if !self.words.is_empty() {
            self.parts.push(self.words.join(" "));
            self.words.clear();
        }
        self.named = false;
        Ok(())
    }
}

fn assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// Reads a redirection's target and accepts only those that cannot write
/// a file: to or from `/dev/null`, and duplicating or closing descriptors.
fn redirect(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    operator: &str,
) -> Result<(), &'static str> {
    while chars.peek().is_some_and(|c| *c == ' ' || *c == '\t') {
        chars.next();
    }
    let mut target = String::new();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() || ";&|<>()".contains(c) {
            break;
        }
        if "'\"\\$`*?[{}".contains(c) {
            return Err("a redirection to a file");
        }
        target.push(c);
        chars.next();
    }
    let duplicate = operator.ends_with('&')
        && !target.is_empty()
        && (target == "-" || target.bytes().all(|byte| byte.is_ascii_digit()));
    match operator {
        ">&" | "<&" if duplicate => Ok(()),
        ">" | ">>" | ">|" | "<" | "&>" if target == "/dev/null" => Ok(()),
        _ => Err("a redirection to a file"),
    }
}

/// Characters the Windows command interpreter treats specially.
const CMD_SPECIAL: &str = "&|<>^%()\"!\r\n";

fn split_cmd(line: &str) -> Result<Vec<String>, &'static str> {
    if line.contains(|c| CMD_SPECIAL.contains(c)) {
        return Err("characters the command interpreter treats specially");
    }
    let words: Vec<&str> = line.split_whitespace().collect();
    if words.is_empty() {
        return Ok(Vec::new());
    }
    Ok(vec![words.join(" ")])
}

fn absolute(pattern: &str) -> bool {
    let bytes = pattern.as_bytes();
    pattern.starts_with('/')
        || pattern.starts_with('\\')
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
}

/// Matches `text` against a pattern in which `*` matches any run of
/// characters and `?` one character. With a separator, neither crosses it,
/// `**` matches any run including it and `**/` also matches nothing.
/// Runs in time proportional to the product of the two lengths.
fn glob(pattern: &str, text: &str, separator: Option<char>) -> bool {
    *reach(pattern, text, separator)
        .last()
        .expect("one entry per prefix")
}

/// For each prefix of `text`, shortest first, whether `pattern` matches it.
fn reach(pattern: &str, text: &str, separator: Option<char>) -> Vec<bool> {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let n = text.len();
    let at_separator = |j: usize| separator.is_some_and(|separator| text[j] == separator);
    // reach[j]: the pattern so far matches text[..j].
    let mut reach = vec![false; n + 1];
    reach[0] = true;
    let mut i = 0;
    while i < pattern.len() {
        let mut next = vec![false; n + 1];
        let deep = separator.is_some() && pattern[i] == '*' && pattern.get(i + 1) == Some(&'*');
        if deep {
            let folders = pattern.get(i + 2).copied() == separator;
            let mut seen = false;
            for j in 0..=n {
                if folders {
                    // Nothing, or any run that ends with a separator.
                    next[j] = reach[j] || (j > 0 && seen && at_separator(j - 1));
                    seen |= reach[j];
                } else {
                    seen |= reach[j];
                    next[j] = seen;
                }
            }
            i += if folders { 3 } else { 2 };
        } else {
            match pattern[i] {
                '*' => {
                    let mut open = false;
                    for j in 0..=n {
                        open |= reach[j];
                        next[j] = open;
                        if j < n && at_separator(j) {
                            open = false;
                        }
                    }
                }
                '?' => {
                    for j in 0..n {
                        next[j + 1] = reach[j] && !at_separator(j);
                    }
                }
                c => {
                    for j in 0..n {
                        next[j + 1] = reach[j] && text[j] == c;
                    }
                }
            }
            i += 1;
        }
        reach = next;
    }
    reach
}
