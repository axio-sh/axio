//! A short unified diff of the one region where two texts differ.
//!
//! The common leading and trailing lines are trimmed and what remains is
//! shown as a single hunk with context. For one replacement that is
//! exactly the replaced lines; for a whole-file write it can include
//! unchanged lines between two separate changes.

use super::text::strip_ending;

const CONTEXT: usize = 3;
/// The most changed lines shown before the rest are counted instead.
pub(super) const SHOWN: usize = 80;

/// Full unified hunk with the original ending of each body row.
#[derive(Debug, Clone)]
pub struct ReviewDiff {
    pub text: String,
    pub endings: Vec<LineEnding>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    Crlf,
    Cr,
    Missing,
}

pub struct Diff {
    pub endings: Vec<LineEnding>,
    pub added: usize,
    pub removed: usize,
    /// The first changed line in the new text, counting from 1.
    pub first: usize,
    pub text: String,
}

/// Lines keep their endings, so a changed ending counts as a change.
pub fn diff(path: &str, before: &str, after: &str) -> Diff {
    render(path, before, after, SHOWN)
}

pub(super) fn render(path: &str, before: &str, after: &str, limit: usize) -> Diff {
    let old: Vec<&str> = before.split_inclusive('\n').collect();
    let new: Vec<&str> = after.split_inclusive('\n').collect();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (old_end, new_end) = (old.len() - suffix, new.len() - suffix);
    let removed = old_end - prefix;
    let added = new_end - prefix;
    let mut text = String::new();
    let mut endings = Vec::new();
    if added + removed == 0 {
        return Diff {
            added,
            removed,
            first: 0,
            endings,
            text,
        };
    }
    let start = prefix.saturating_sub(CONTEXT);
    let after_context = suffix.min(CONTEXT);
    let range = |end: usize| {
        let count = end + after_context - start;
        // An empty range names the line before it, as unified diffs do.
        let first = if count == 0 { start } else { start + 1 };
        if count == 1 {
            format!("{first}")
        } else {
            format!("{first},{count}")
        }
    };
    text.push_str(&format!(
        "--- a/{path}\n+++ b/{path}\n@@ -{} +{} @@\n",
        range(old_end),
        range(new_end)
    ));
    let mut line = |text: &mut String, mark: char, line: &str| {
        endings.push(if line.ends_with("\r\n") {
            LineEnding::Crlf
        } else if line.ends_with('\n') {
            LineEnding::Lf
        } else if line.ends_with('\r') {
            LineEnding::Cr
        } else {
            LineEnding::Missing
        });
        text.push(mark);
        text.push_str(strip_ending(line));
        text.push('\n');
    };
    for context in &old[start..prefix] {
        line(&mut text, ' ', context);
    }
    let changed = old[prefix..old_end]
        .iter()
        .map(|old| ('-', *old))
        .chain(new[prefix..new_end].iter().map(|new| ('+', *new)));
    let mut hidden = 0;
    for (shown, (mark, changed)) in changed.enumerate() {
        if shown < limit {
            line(&mut text, mark, changed);
        } else {
            hidden += 1;
        }
    }
    if hidden > 0 {
        text.push_str(&format!("… {hidden} more changed lines not shown\n"));
    }
    for context in &old[old_end..old_end + after_context] {
        line(&mut text, ' ', context);
    }
    Diff {
        added,
        removed,
        first: prefix + 1,
        endings,
        text,
    }
}
