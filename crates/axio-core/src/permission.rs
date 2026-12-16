//! Approval rules: a pure evaluator that says whether a tool call may run,
//! needs approval or is refused.
//!
//! A rule allows, asks for or denies calls to one tool, optionally only
//! those whose argument matches a pattern. Deny wins over ask and ask over
//! allow, whatever the order or specificity of the rules. A call that no
//! rule matches gets the default: reads inside the workspace and of the
//! session's saved output run, as do polling and stopping the session's
//! own background commands, and everything else needs approval.
//!
//! The host resolves what a call would touch, a path or a command line,
//! and passes it in as an [`Action`]. Nothing here reads the file system:
//! where a command line starts by changing folder, the host says whether
//! that folder is inside the workspace ([`Rules::check_with`]).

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
///
/// An exact rule ([`Rule::exact`]) has no pattern characters: it matches
/// only its own text, as the approvals of a session do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Rule {
    decision: Decision,
    tool: String,
    pattern: Option<String>,
    exact: bool,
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
            exact: false,
        })
    }

    /// A rule for `tool` that matches only `text`, each character as
    /// written. For commands `text` is one simple command, its words
    /// joined by single spaces; for files it is a path as a pattern
    /// would name it.
    pub fn exact(decision: Decision, tool: &str, text: &str) -> Rule {
        Rule {
            decision,
            tool: tool.into(),
            pattern: Some(text.into()),
            exact: true,
        }
    }

    pub fn decision(&self) -> Decision {
        self.decision
    }

    pub fn tool(&self) -> &str {
        &self.tool
    }

    /// The pattern, or an exact rule's text.
    pub fn pattern(&self) -> Option<&str> {
        self.pattern.as_deref()
    }

    pub fn is_exact(&self) -> bool {
        self.exact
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
            Some(pattern) if self.exact && absolute(pattern) => *pattern == target.absolute,
            Some(pattern) if self.exact => target.relative == Some(pattern.as_str()),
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
            Some(pattern) if self.exact => pattern == command,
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
        if let Some(pattern) = &self.pattern {
            write!(f, ":{pattern}")?;
        }
        if self.exact {
            write!(f, " (exactly)")?;
        }
        Ok(())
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
    /// Reading output that an earlier call of the session saved. Only
    /// rules without a pattern match it. It runs by default, since the
    /// call that saved it was allowed and the model saw its start and end.
    SavedOutput,
    /// Replace this session's displayed task list.
    Tasks,
    /// Polling or stopping a background command that an earlier call of
    /// the session started. Only rules without a pattern match it. It runs
    /// by default, since the call that started the command was allowed.
    /// Writing to its input is [`Action::Other`], so it needs approval.
    OwnProcess,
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

    /// Decides one call to `tool`, as [`Rules::check_with`] does for a
    /// host that resolves no folder.
    pub fn check(&self, tool: &str, action: Action<'_>) -> Verdict {
        self.check_with(tool, action, &|_| false)
    }

    /// Decides one call to `tool`. A POSIX command line that starts with
    /// `cd` and one folder, then `&&`, needs no approval for the `cd` when
    /// `inside` says the folder resolves inside the workspace, where the
    /// line starts. `inside` gets the folder unquoted, and only a folder
    /// without expansions or `..` that does not start with `-` or `~`.
    /// The commands after it are judged as usual, and rules still judge
    /// the `cd`.
    pub fn check_with(
        &self,
        tool: &str,
        action: Action<'_>,
        inside: &dyn Fn(&str) -> bool,
    ) -> Verdict {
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
                command(&rules, line, syntax, inside)
            }
            Action::Tasks => strongest(rules().filter(|rule| rule.pattern.is_none()))
                .unwrap_or_else(|| {
                    default(
                        Decision::Allow,
                        "updating this session's tasks is allowed by default",
                    )
                }),
            Action::SavedOutput => strongest(rules().filter(|rule| rule.pattern.is_none()))
                .unwrap_or_else(|| {
                    default(
                        Decision::Allow,
                        "reading output this session saved is allowed by default",
                    )
                }),
            Action::OwnProcess => strongest(rules().filter(|rule| rule.pattern.is_none()))
                .unwrap_or_else(|| {
                    default(
                        Decision::Allow,
                        "polling or stopping a command this session started is allowed by \
                         default",
                    )
                }),
            Action::Other => strongest(rules().filter(|rule| rule.pattern.is_none()))
                .unwrap_or_else(|| Verdict {
                    decision: Decision::Ask,
                    reason: format!("calls to {tool} need approval by default"),
                }),
        }
    }

    /// The exact allow rules that would let a command line run without
    /// asking: one for each of its commands that no rule decides, as
    /// [`Rules::check_with`] judges them, in order and without repeats.
    /// `None` when there is nothing to add, or when no exact rule could
    /// let it run: the call is not a command, its line cannot be checked,
    /// or a rule asks for or denies one of its commands.
    pub fn exact_rules(
        &self,
        tool: &str,
        action: Action<'_>,
        inside: &dyn Fn(&str) -> bool,
    ) -> Option<Vec<Rule>> {
        let Action::Command { line, syntax } = action else {
            return None;
        };
        let parts = split(line, syntax).ok()?;
        let mut found: Vec<Rule> = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            let matching = self
                .0
                .iter()
                .filter(|rule| rule.tool == tool && rule.matches_command(&part.text));
            match strongest(matching) {
                Some(verdict) if verdict.decision == Decision::Allow => {}
                Some(_) => return None,
                None if leading_cd(&parts, index, inside) => {}
                None if found.iter().any(|rule| rule.pattern() == Some(&part.text)) => {}
                None => found.push(Rule::exact(Decision::Allow, tool, &part.text)),
            }
        }
        (!found.is_empty()).then_some(found)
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

fn command(rules: &[&Rule], line: &str, syntax: Syntax, inside: &dyn Fn(&str) -> bool) -> Verdict {
    let parts = match split(line, syntax) {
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
    for (index, part) in parts.iter().enumerate() {
        let text = &part.text;
        let matching = rules
            .iter()
            .copied()
            .filter(|rule| rule.matches_command(text));
        let verdict = strongest(matching).unwrap_or_else(|| {
            if leading_cd(&parts, index, inside) {
                Verdict {
                    decision: Decision::Allow,
                    reason: "changing to a folder inside the workspace needs no approval".into(),
                }
            } else {
                Verdict {
                    decision: Decision::Ask,
                    reason: if any_allow {
                        format!("\"{text}\" matches no allow rule, so it needs approval")
                    } else {
                        "running commands needs approval by default".into()
                    },
                }
            }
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

/// Whether the part at `index` is a leading `cd` into the workspace: the
/// first simple command, a `cd` with one plain folder, followed by `&&`
/// and another command, where `inside` says the folder resolves inside.
fn leading_cd(parts: &[Part], index: usize, inside: &dyn Fn(&str) -> bool) -> bool {
    index == 0 && parts.len() > 1 && parts[0].and_then && parts[0].cd.as_deref().is_some_and(inside)
}

/// One simple command of a line.
struct Part {
    /// Its words joined by single spaces, as rules match it.
    text: String,
    /// The folder, unquoted, when the command is `cd` with one folder that
    /// has no expansions or `..` and does not start with `-` or `~`.
    cd: Option<String>,
    /// Whether `&&` follows it.
    and_then: bool,
}

fn split(line: &str, syntax: Syntax) -> Result<Vec<Part>, &'static str> {
    match syntax {
        Syntax::Posix => split_posix(line),
        Syntax::Cmd => split_cmd(line),
    }
}

/// Words that start a compound command or negate one. A quoted one is
/// treated the same, which only ever asks more often.
const RESERVED: [&str; 21] = [
    "!", "{", "}", "[[", "]]", "case", "coproc", "do", "done", "elif", "else", "esac", "fi", "for",
    "function", "if", "select", "then", "time", "until", "while",
];

/// Splits a POSIX command line into its simple commands, each with its
/// words joined by single spaces. Anything that could run a command the
/// split does not show, or write a file, is refused with a description:
/// substitutions, subshells, groups, compound commands, expansions in a
/// command name and redirections other than to `/dev/null` or between
/// descriptors. The split may see more commands than a shell would, never
/// fewer.
fn split_posix(line: &str) -> Result<Vec<Part>, &'static str> {
    let mut split = Splitter::default();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => split.end_word()?,
            '\n' | ';' => split.end_part(false)?,
            '&' if chars.peek() == Some(&'>') => {
                chars.next();
                split.end_word()?;
                redirect(&mut chars, ">")?;
            }
            '&' | '|' => {
                let and_then = c == '&' && chars.peek() == Some(&'&');
                if matches!(chars.peek(), Some('&' | '|')) {
                    chars.next();
                }
                split.end_part(and_then)?;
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
    split.end_part(false)?;
    Ok(split.parts)
}

#[derive(Default)]
struct Splitter {
    parts: Vec<Part>,
    /// The words of the current command, each with whether it holds an
    /// unquoted expansion or pattern character.
    words: Vec<(String, bool)>,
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
            self.words.push((word, self.expands));
        }
        self.quoted = false;
        self.expands = false;
        Ok(())
    }

    /// Ends the current command, if it has words; `and_then` says that
    /// `&&` ended it.
    fn end_part(&mut self, and_then: bool) -> Result<(), &'static str> {
        self.end_word()?;
        if !self.words.is_empty() {
            let words = std::mem::take(&mut self.words);
            // The shell resolves `..` before links and the host after them,
            // so a folder with `..` is never offered.
            let plain = |folder: &String| {
                !folder.is_empty()
                    && !folder.starts_with(['-', '~'])
                    && !folder.split('/').any(|step| step == "..")
            };
            let cd = match &words[..] {
                [(name, _), (folder, false)] if name == "cd" && plain(folder) => {
                    Some(folder.clone())
                }
                _ => None,
            };
            let text: Vec<String> = words.into_iter().map(|(word, _)| word).collect();
            self.parts.push(Part {
                text: text.join(" "),
                cd,
                and_then,
            });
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

fn split_cmd(line: &str) -> Result<Vec<Part>, &'static str> {
    if line.contains(|c| CMD_SPECIAL.contains(c)) {
        return Err("characters the command interpreter treats specially");
    }
    let words: Vec<&str> = line.split_whitespace().collect();
    if words.is_empty() {
        return Ok(Vec::new());
    }
    Ok(vec![Part {
        text: words.join(" "),
        cd: None,
        and_then: false,
    }])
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
