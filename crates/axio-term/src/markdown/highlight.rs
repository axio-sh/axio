//! Bounded, line-local styling. Unknown grammars keep a single code span.
use super::{Piece, piece, push, theme};
use crate::{Colour, Style};

#[derive(Clone, Copy, Debug)]
pub(super) enum Language {
    Slash,
    Hash,
    Diff,
    Plain,
}

impl Language {
    pub(super) fn parse(info: &str) -> Self {
        match info.split_whitespace().next().unwrap_or("") {
            "rs" | "rust" | "js" | "javascript" | "typescript" | "ts" | "go" | "c" | "cpp"
            | "java" | "json" => Self::Slash,
            "python" | "py" | "sh" | "bash" | "zsh" | "ruby" => Self::Hash,
            "diff" | "patch" => Self::Diff,
            _ => Self::Plain,
        }
    }

    pub(super) fn line(self, line: &str) -> Vec<Piece> {
        if line.len() > 4096 {
            return piece(line, theme::CODE);
        }
        let comment = match self {
            Self::Slash => "//",
            Self::Hash => "#",
            Self::Plain => return piece(line, theme::CODE),
            Self::Diff => {
                return piece(
                    line,
                    match line.as_bytes().first() {
                        Some(b'+') => Style::PLAIN.fg(Colour::Green),
                        Some(b'-') => Style::PLAIN.fg(Colour::Red),
                        _ => theme::CODE,
                    },
                );
            }
        };
        let mut out = Vec::new();
        let mut rest = line;
        while let Some(first) = rest.chars().next() {
            if rest.starts_with(comment) {
                push(&mut out, rest, theme::MARK);
                break;
            }
            let (len, style) = if matches!(first, '\'' | '"' | '`') {
                let mut escaped = false;
                let mut len = rest.len();
                for (i, c) in rest.char_indices().skip(1) {
                    if !escaped && c == first {
                        len = i + c.len_utf8();
                        break;
                    }
                    escaped = !escaped && c == '\\';
                }
                (len, Style::PLAIN.fg(Colour::Green))
            } else if first.is_alphanumeric() || first == '_' {
                let len = rest
                    .find(|c: char| !c.is_alphanumeric() && c != '_')
                    .unwrap_or(rest.len());
                let word = &rest[..len];
                let style = match word {
                    "fn" | "def" | "let" | "var" | "pub" | "if" | "else" | "for" | "in"
                    | "while" | "return" | "async" | "await" | "use" | "import" | "from"
                    | "match" | "const" | "mut" | "struct" | "enum" | "class" | "function"
                    | "export" | "impl" | "true" | "false" | "null" => {
                        Style::PLAIN.fg(Colour::Magenta).bold()
                    }
                    _ if first.is_ascii_digit() => Style::PLAIN.fg(Colour::Yellow),
                    _ => theme::CODE,
                };
                (len, style)
            } else {
                (first.len_utf8(), theme::CODE)
            };
            push(&mut out, &rest[..len], style);
            rest = &rest[len..];
        }
        out
    }
}
