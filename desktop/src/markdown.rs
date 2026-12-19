//! Turns a reply's Markdown into styled blocks for the conversation view.
//!
//! A reply is untrusted text. Nothing in it runs, loads or is interpreted
//! as markup beyond the styles below, and a link only ever becomes a
//! destination that [`target`] has classified.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::path::{Path, PathBuf};

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const CODE: u8 = 4;
pub const STRIKE: u8 = 8;
pub const MUTED: u8 = 16;
pub const SUCCESS: u8 = 32;
pub const WARNING: u8 = 64;

// Deeper nesting is drawn at this depth, so hostile input cannot push
// text off the page.
const DEPTH: u8 = 6;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Kind {
    Paragraph,
    Heading,
    Item,
    Code,
    Table,
    Rule,
    Prompt,
    Head,
    Label,
}

#[derive(Debug, PartialEq, Clone, Default)]
pub struct Run {
    pub text: String,
    pub style: u8,
    pub href: Option<String>,
}
impl Run {
    pub fn new(text: impl Into<String>, style: u8) -> Self {
        Self {
            text: text.into(),
            style,
            href: None,
        }
    }
    pub fn link(text: impl Into<String>, href: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: 0,
            href: Some(href.into()),
        }
    }
}

#[derive(Debug, PartialEq, Clone)]
pub struct Block {
    pub kind: Kind,
    // A heading's level, or how far a list item or quote is indented.
    pub level: u8,
    pub quoted: bool,
    pub runs: Vec<Run>,
    // A code block's language, shown beside its copy action.
    pub label: String,
    // The action that copies a code block.
    pub href: Option<String>,
}
impl Block {
    pub fn new(kind: Kind, runs: Vec<Run>) -> Self {
        Self {
            kind,
            level: 0,
            quoted: false,
            runs,
            label: String::new(),
            href: None,
        }
    }
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
    // One line of JSON, which the native view reads a block at a time.
    #[cfg(any(test, axio_appkit))]
    pub fn line(&self) -> String {
        let kind = match self.kind {
            Kind::Paragraph => "p",
            Kind::Heading => "h",
            Kind::Item => "item",
            Kind::Code => "code",
            Kind::Table => "table",
            Kind::Rule => "rule",
            Kind::Prompt => "prompt",
            Kind::Head => "head",
            Kind::Label => "label",
        };
        let runs: Vec<_> = self
            .runs
            .iter()
            .map(|r| serde_json::json!([r.text, r.style, r.href]))
            .collect();
        serde_json::json!({
            "k": kind,
            "n": self.level,
            "q": self.quoted,
            "r": runs,
            "l": self.label,
            "a": self.href,
        })
        .to_string()
    }
}

// Control characters can hide or reorder what a reply appears to say.
pub(crate) fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| {
            !(c.is_control() && !matches!(c, '\n' | '\t'))
                && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}')
        })
        .collect()
}

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    open: Option<Block>,
    style: [u16; 3],
    links: Vec<String>,
    quotes: u8,
    // The next number of each open list, or none for bullets.
    lists: Vec<Option<u64>>,
    marker: Option<String>,
    code: bool,
}
impl Builder {
    fn style(&self) -> u8 {
        (if self.style[0] > 0 { BOLD } else { 0 })
            | (if self.style[1] > 0 { ITALIC } else { 0 })
            | (if self.style[2] > 0 { STRIKE } else { 0 })
    }
    fn depth(&self) -> u8 {
        (self.lists.len() as u8).saturating_sub(1).min(DEPTH)
    }
    fn block(&mut self) -> &mut Block {
        let (quoted, depth) = (self.quotes > 0, self.depth());
        let item = !self.lists.is_empty();
        let marker = self.marker.take();
        self.open.get_or_insert_with(|| {
            let mut block = Block::new(if item { Kind::Item } else { Kind::Paragraph }, Vec::new());
            block.level = if item { depth } else { 0 };
            block.quoted = quoted;
            block.label = marker.unwrap_or_default();
            block
        })
    }
    fn start(&mut self, kind: Kind, level: u8) {
        self.close();
        let mut block = Block::new(kind, Vec::new());
        block.level = level;
        block.quoted = self.quotes > 0;
        self.open = Some(block);
    }
    fn push(&mut self, text: &str, style: u8) {
        let text = clean(text);
        if text.is_empty() {
            return;
        }
        let href = self.links.last().filter(|h| !h.is_empty()).cloned();
        let runs = &mut self.block().runs;
        match runs.last_mut() {
            Some(last) if last.style == style && last.href == href => last.text.push_str(&text),
            _ => runs.push(Run { text, style, href }),
        }
    }
    fn close(&mut self) {
        if let Some(mut block) = self.open.take() {
            if matches!(block.kind, Kind::Code | Kind::Table) {
                let text = block.text();
                block.runs = vec![Run::new(text.trim_end_matches('\n'), 0)];
            }
            if !block.runs.is_empty() || block.kind == Kind::Code {
                self.blocks.push(block);
            }
        }
    }
}

pub fn parse(source: &str) -> Vec<Block> {
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let mut b = Builder::default();
    for event in Parser::new_ext(source, options) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {}
                Tag::Heading { level, .. } => b.start(Kind::Heading, level as u8),
                Tag::BlockQuote(_) => {
                    b.close();
                    b.quotes = b.quotes.saturating_add(1);
                }
                Tag::CodeBlock(kind) => {
                    b.start(Kind::Code, 0);
                    b.code = true;
                    if let CodeBlockKind::Fenced(info) = kind {
                        let language = info.split_whitespace().next().unwrap_or_default();
                        b.block().label = clean(language).chars().take(24).collect();
                    }
                }
                Tag::List(first) => {
                    b.close();
                    b.lists.push(first);
                }
                Tag::Item => {
                    b.close();
                    b.marker = Some(match b.lists.last_mut() {
                        Some(Some(n)) => {
                            *n += 1;
                            format!("{}.", *n - 1)
                        }
                        _ => "•".into(),
                    });
                }
                Tag::Emphasis => b.style[1] += 1,
                Tag::Strong => b.style[0] += 1,
                Tag::Strikethrough => b.style[2] += 1,
                Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                    let dest = clean(&dest_url);
                    // Only the app itself may offer its own actions.
                    let action = dest
                        .trim_start()
                        .get(..5)
                        .is_some_and(|s| s.eq_ignore_ascii_case("axio:"));
                    b.links.push(if action { String::new() } else { dest })
                }
                Tag::Table(_) => b.start(Kind::Table, 0),
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::Table => b.close(),
                TagEnd::CodeBlock => {
                    b.close();
                    b.code = false;
                }
                TagEnd::BlockQuote(_) => {
                    b.close();
                    b.quotes = b.quotes.saturating_sub(1);
                }
                TagEnd::List(_) => {
                    b.close();
                    b.lists.pop();
                }
                TagEnd::Emphasis => b.style[1] = b.style[1].saturating_sub(1),
                TagEnd::Strong => b.style[0] = b.style[0].saturating_sub(1),
                TagEnd::Strikethrough => b.style[2] = b.style[2].saturating_sub(1),
                TagEnd::Link | TagEnd::Image => {
                    b.links.pop();
                }
                TagEnd::TableCell => b.push("   ", 0),
                TagEnd::TableHead | TagEnd::TableRow => b.push("\n", 0),
                _ => {}
            },
            Event::Text(text) if b.code => b.push(&text, 0),
            Event::Text(text) => b.push(&text, b.style()),
            Event::Code(text) => b.push(&text, b.style() | CODE),
            // Markup in a reply is shown as the text it is.
            Event::Html(text) | Event::InlineHtml(text) => b.push(&text, b.style()),
            Event::SoftBreak => b.push(" ", b.style()),
            Event::HardBreak => b.push("\n", b.style()),
            Event::Rule => {
                b.close();
                b.blocks.push(Block::new(Kind::Rule, Vec::new()));
            }
            Event::TaskListMarker(done) => b.push(if done { "☑ " } else { "☐ " }, 0),
            Event::FootnoteReference(name) => b.push(&format!("[{name}]"), b.style()),
            _ => {}
        }
    }
    b.close();
    b.blocks
}

/// Where a link in a reply may lead.
#[derive(Debug, PartialEq)]
pub enum Target {
    /// A file inside the project, as a path relative to its root.
    File(String),
    /// A web page, opened only after the user confirms the address.
    Web(String),
    Refused,
}

/// Resolve locations only after target() has identified the local file.
/// A real file name ending in :digits wins over a line suffix.
pub fn link_position(href: &str, file: &str) -> Option<(usize, usize)> {
    let href = href.trim();
    let number = |s: &str| s.parse::<usize>().ok().filter(|n| *n != 0);
    if let Some((_, lines)) = href.split_once("#L") {
        return Some((number(lines.split('-').next()?)?, 1));
    }
    let path = href.split(['#', '?']).next()?;
    if Path::new(path).ends_with(file) {
        return None;
    }
    let (_, line, column) = crate::project::position_suffix(path)?;
    Some((line, column))
}

pub fn target(root: &Path, href: &str) -> Target {
    let href = href.trim();
    let lower = href.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        let host = &href[href.find("//").unwrap() + 2..];
        return if host.is_empty() || href.chars().any(char::is_whitespace) {
            Target::Refused
        } else {
            Target::Web(href.into())
        };
    }
    let path = href.split(['#', '?']).next().unwrap_or_default();
    // A line suffix such as `tide.rs:12` or `tide.rs:12:3` names the file
    // before it.
    let mut bare = path;
    for _ in 0..2 {
        if let Some((head, line)) = bare.rsplit_once(':')
            && !line.is_empty()
            && line.bytes().all(|b| b.is_ascii_digit())
        {
            bare = head;
        }
    }
    // Anything else with a scheme could start another program.
    let scheme = bare.split('/').next().unwrap_or_default();
    if bare.is_empty() || scheme.contains(':') && !scheme.starts_with('.') {
        return Target::Refused;
    }
    let Ok(root) = root.canonicalize() else {
        return Target::Refused;
    };
    for candidate in [path, bare] {
        let joined: PathBuf = root.join(candidate);
        if let Ok(file) = joined.canonicalize()
            && file.is_file()
            && let Ok(relative) = file.strip_prefix(&root)
        {
            return Target::File(crate::project::relative_name(relative));
        }
    }
    Target::Refused
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(source: &str) -> Vec<(Kind, u8, String)> {
        parse(source)
            .iter()
            .map(|b| (b.kind, b.level, b.text()))
            .collect()
    }

    #[test]
    fn compiler_links_keep_the_column_but_never_split_a_literal_filename() {
        assert_eq!(
            link_position("./src/tide.rs:12:4", "src/tide.rs"),
            Some((12, 4))
        );
        assert_eq!(
            link_position("src/tide.rs#L12-L16", "src/tide.rs"),
            Some((12, 1))
        );
        assert_eq!(link_position("src/note:2:4", "src/note:2:4"), None);
        assert_eq!(link_position("src/tide.rs:0:4", "src/tide.rs"), None);
    }

    #[test]
    fn line_references_respect_real_colons_and_fragments() {
        for (href, path, line) in [
            ("src/tide.rs#L7", "src/tide.rs", Some(7)),
            ("./src/tide.rs:12:2", "src/tide.rs", Some(12)),
            ("src/雪.rs:5", "src/雪.rs", Some(5)),
            ("notes:4", "notes:4", None),
            ("notes:0", "notes", None),
            ("notes#other", "notes", None),
            ("notes#L3-L5", "notes", Some(3)),
        ] {
            assert_eq!(link_position(href, path).map(|(line, _)| line), line);
        }
    }

    #[test]
    fn common_markdown_becomes_styled_blocks() {
        let blocks = parse(
            "# Title\n\nSome **bold**, *soft* and `code` with a [link](https://example.com).\n\n- one\n- two\n  1. inner\n\n> quoted\n\n---\n",
        );
        let kinds: Vec<_> = blocks.iter().map(|b| (b.kind, b.level)).collect();
        assert_eq!(
            kinds,
            [
                (Kind::Heading, 1),
                (Kind::Paragraph, 0),
                (Kind::Item, 0),
                (Kind::Item, 0),
                (Kind::Item, 1),
                (Kind::Paragraph, 0),
                (Kind::Rule, 0),
            ]
        );
        let styled: Vec<_> = blocks[1]
            .runs
            .iter()
            .filter(|r| r.style != 0 || r.href.is_some())
            .map(|r| (r.text.as_str(), r.style, r.href.as_deref()))
            .collect();
        assert_eq!(
            styled,
            [
                ("bold", BOLD, None),
                ("soft", ITALIC, None),
                ("code", CODE, None),
                ("link", 0, Some("https://example.com")),
            ]
        );
        assert_eq!(blocks[2].label, "•");
        assert_eq!(blocks[4].label, "1.");
        assert!(blocks[5].quoted && !blocks[4].quoted);
    }

    #[test]
    fn code_keeps_its_text_exactly_and_names_its_language() {
        let blocks = parse("```rust\nfn main() {\n    let *x* = 1;\n}\n```\n");
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].kind, Kind::Code);
        assert_eq!(blocks[0].label, "rust");
        assert_eq!(blocks[0].text(), "fn main() {\n    let *x* = 1;\n}");
        assert_eq!(blocks[0].runs.len(), 1);
    }

    #[test]
    fn a_fence_still_being_written_is_already_code() {
        assert_eq!(
            shape("Before\n\n```sh\ncargo test\n"),
            [
                (Kind::Paragraph, 0, "Before".into()),
                (Kind::Code, 0, "cargo test".into()),
            ]
        );
        // Every prefix of a reply must render, since replies arrive in pieces.
        let reply = "## Plan\n\n1. **Read** `a.rs`\n2. Run\n\n```sh\nmake *all*\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n[x](y) ~~z~~";
        for end in 0..=reply.len() {
            if reply.is_char_boundary(end) {
                parse(&reply[..end]);
            }
        }
    }

    #[test]
    fn markup_and_control_characters_are_shown_or_dropped_never_obeyed() {
        let blocks =
            parse("<script>alert(1)</script>\n\nsafe <b>text</b> \u{202e}dlrow\u{0007}\u{1b}[31m");
        let text: String = blocks.iter().map(Block::text).collect();
        assert!(text.contains("<script>alert(1)</script>"));
        assert!(text.contains("<b>text</b>"));
        assert!(!text.contains('\u{202e}') && !text.contains('\u{7}') && !text.contains('\u{1b}'));
        assert!(text.contains("dlrow"));
    }

    #[test]
    fn hostile_nesting_and_repetition_stay_bounded() {
        let started = std::time::Instant::now();
        let quotes = format!("{}deep", "> ".repeat(400));
        assert!(parse(&quotes).iter().all(|b| b.level <= DEPTH));
        let mut lists = String::new();
        for depth in 0..60 {
            lists.push_str(&format!("{}- item\n", "  ".repeat(depth)));
        }
        let items = parse(&lists);
        assert!(!items.is_empty() && items.iter().all(|b| b.level <= DEPTH));
        for noise in ["*", "[", "`", "![", "<", "_a", "|"] {
            parse(&noise.repeat(40_000));
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    #[test]
    fn a_reply_cannot_link_to_an_action_of_the_app() {
        let blocks = parse("[Copy](axio:copy/0) <axio:reuse/0> [x](AXIO:copy/0) [y]( axio:copy/0)");
        let runs: Vec<_> = blocks.iter().flat_map(|b| &b.runs).collect();
        assert!(runs.iter().any(|r| r.text.contains("Copy")));
        assert!(runs.iter().all(|r| r.href.is_none()), "{runs:?}");
    }

    #[test]
    fn each_block_is_one_line_of_json() {
        let mut block = Block::new(Kind::Code, vec![Run::new("a\n\"b\"\u{2028}", 0)]);
        block.href = Some("axio:code/0/0".into());
        let line = block.line();
        assert!(!line.contains('\n'));
        let value: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["k"], "code");
        assert_eq!(value["r"][0][0], "a\n\"b\"\u{2028}");
        assert_eq!(value["a"], "axio:code/0/0");
    }

    #[test]
    fn links_lead_only_to_project_files_or_confirmed_web_pages() {
        let scratch = std::env::temp_dir().join(format!("axio-links-{}", std::process::id()));
        let root = scratch.join("project");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/tide.rs"), "").unwrap();
        std::fs::write(root.join("top.rs"), "").unwrap();
        std::fs::write(scratch.join("secret.txt"), "").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(scratch.join("secret.txt"), root.join("escape")).unwrap();
        let file = |s: &str| Target::File(s.into());
        let results = [
            (target(&root, "src/tide.rs"), file("src/tide.rs")),
            (target(&root, "./src/tide.rs:12"), file("src/tide.rs")),
            (target(&root, "src/tide.rs#L3"), file("src/tide.rs")),
            (target(&root, "top.rs:7"), file("top.rs")),
            (target(&root, "top.rs:7:3"), file("top.rs")),
            (target(&root, "src"), Target::Refused),
            (target(&root, "missing.rs"), Target::Refused),
            (target(&root, "../secret.txt"), Target::Refused),
            (target(&root, "escape"), Target::Refused),
            (
                target(&root, scratch.join("secret.txt").to_str().unwrap()),
                Target::Refused,
            ),
            (
                target(&root, "https://example.com/a?b#c"),
                Target::Web("https://example.com/a?b#c".into()),
            ),
            (target(&root, "https://"), Target::Refused),
            (target(&root, "javascript:alert(1)"), Target::Refused),
            (target(&root, "file:///etc/passwd"), Target::Refused),
            (target(&root, "axio:copy/0"), Target::Refused),
            (target(&root, "x-apple.systempreferences:"), Target::Refused),
            (target(&root, ""), Target::Refused),
        ];
        std::fs::remove_dir_all(&scratch).unwrap();
        for (found, expected) in results {
            assert_eq!(found, expected);
        }
    }
}
