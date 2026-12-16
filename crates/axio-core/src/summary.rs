//! Compaction summaries: the request that asks the model for one, and the
//! structured text Axio keeps from its reply.
//!
//! A summary has the [`SECTIONS`] in order, each a level-two heading. The
//! last, the ledger, lists rules, facts and decisions one per line. Axio
//! carries every entry of the previous summary's ledger forward itself,
//! so no entry is lost when the model leaves one out.
//!
//! A model's findings and plan are mostly in its reasoning, which some
//! providers never send back, so a summary may be the only place they
//! survive. The request therefore carries the newest reasoning whole, that
//! of the entries kept after the cut included.

use crate::{Entry, Item};

/// The sections of every summary, in order.
pub const SECTIONS: [&str; 5] = ["Goal", "Constraints", "Progress", "Next steps", "Ledger"];

/// The standing instructions of a summary request.
pub const INSTRUCTIONS: &str = "You summarise a coding session so the model can carry \
on from where it stopped without its older items. The user's prompts and the final \
answers stay in the conversation word for word, and so do the newest items after the \
transcript, but the model's own reasoning may not, so summarise everything else and \
the reasoning: what was read, run and changed, what was found, what was decided and \
what is left to do. Be specific: name files, functions, types, line numbers, \
commands, errors and decisions. Do not call tools.

Answer with exactly these sections, each a level-two heading:

## Goal
## Constraints
## Progress
## Next steps
## Ledger

Under Progress, list each file already read with what it holds that matters to the \
task, such as the functions and lines to change, so it need not be read again to \
recall them, and say what was run or changed and what it showed. Under Next steps, \
give the plan as it stands: each edit still to make, by file and function, then the \
one step to take next. Under Ledger, list rules, facts and decisions that must not be \
lost, one per line starting with \"- \". Entries from an earlier summary are kept for \
you, so list only new ones.";

/// The first line of every summary the model sees.
const HEADER: &str = "Summary of earlier work in this session. Axio compacted older \
items into it; the user's prompts and final answers before it are kept as they were. \
Carry on from its next steps rather than starting over, and read a file again only for \
what it does not record.";

/// Bytes kept of one tool call, tool result or reasoning item in a request.
const ITEM_LIMIT: usize = 2_000;
/// Bytes kept of one prompt, message or earlier summary in a request.
const TEXT_LIMIT: usize = 8_000;
/// Bytes of reasoning kept whole in one request, newest first. Older
/// reasoning past it is shortened as other items are.
const REASONING_LIMIT: usize = 64 * 1024;
/// Bytes of transcript in one request. Older entries past it are left out.
const REQUEST_LIMIT: usize = 256 * 1024;

/// The prompt of a summary request: the entries to replace as a
/// transcript, newest kept when it is too long, the reasoning among the
/// entries `kept` after them, and the user's note on what to keep, if any.
pub fn request(entries: &[Entry], kept: &[Entry], note: &str) -> String {
    let mut reasoning = REASONING_LIMIT;
    let mut size = 0;
    let mut latest = Vec::new();
    for entry in kept.iter().rev() {
        if !matches!(entry, Entry::Item(Item::Reasoning { text }) if !text.trim().is_empty()) {
            continue;
        }
        let part = render(entry, &mut reasoning);
        if size + part.len() > REQUEST_LIMIT {
            break;
        }
        size += part.len();
        latest.push(part);
    }
    let mut parts = Vec::new();
    for entry in entries.iter().rev() {
        let part = render(entry, &mut reasoning);
        if size + part.len() > REQUEST_LIMIT {
            break;
        }
        size += part.len();
        parts.push(part);
    }
    let omitted = entries.len() - parts.len();
    let mut text = String::from("Summarise this conversation.\n\n<transcript>\n");
    if omitted > 0 {
        text.push_str(&format!("[{omitted} earlier entries omitted]\n\n"));
    }
    for part in parts.iter().rev() {
        text.push_str(part);
    }
    text.push_str("</transcript>\n");
    if !latest.is_empty() {
        text.push_str(
            "\nThe conversation keeps the items after this transcript, but the model may \
             not see this reasoning among them again. Carry its findings and plan into the \
             summary.\n\n<latest reasoning>\n",
        );
        for part in latest.iter().rev() {
            text.push_str(part);
        }
        text.push_str("</latest reasoning>\n");
    }
    let note = note.trim();
    if !note.is_empty() {
        text.push_str("\nThe user asked for this summary with a note: ");
        text.push_str(note);
        text.push('\n');
    }
    text
}

/// An entry as the transcript shows it. Reasoning is whole while
/// `reasoning` bytes of allowance remain, which it uses up.
fn render(entry: &Entry, reasoning: &mut usize) -> String {
    let (label, body, limit) = match entry {
        Entry::Prompt(text) | Entry::Item(Item::Steer { text }) => {
            ("[user]".to_owned(), text.as_str(), TEXT_LIMIT)
        }
        Entry::Summary(text) => ("[earlier summary]".to_owned(), text.as_str(), TEXT_LIMIT),
        Entry::Item(Item::Message { text }) => {
            ("[assistant]".to_owned(), text.as_str(), TEXT_LIMIT)
        }
        Entry::Item(Item::Reasoning { text }) if text.len() <= *reasoning => {
            *reasoning -= text.len();
            ("[reasoning]".to_owned(), text.as_str(), text.len())
        }
        Entry::Item(Item::Reasoning { text }) => {
            ("[reasoning]".to_owned(), text.as_str(), ITEM_LIMIT)
        }
        Entry::Item(Item::ToolCall {
            name, arguments, ..
        }) => (
            format!("[tool call: {name}]"),
            arguments.as_str(),
            ITEM_LIMIT,
        ),
        Entry::Item(Item::ToolResult { output, .. }) => {
            ("[tool result]".to_owned(), output.as_str(), ITEM_LIMIT)
        }
    };
    format!("{label}\n{}\n\n", shorten(body, limit))
}

/// The start and end of `text` within `limit` bytes, cut at character
/// boundaries, with the number of bytes left out between them.
fn shorten(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut head = limit / 2;
    while !text.is_char_boundary(head) {
        head -= 1;
    }
    let mut tail = text.len() - limit / 2;
    while !text.is_char_boundary(tail) {
        tail += 1;
    }
    format!(
        "{}\n… {} bytes cut …\n{}",
        &text[..head],
        tail - head,
        &text[tail..]
    )
}

/// The summary Axio keeps from the model's reply: its sections in the
/// documented order, with every ledger entry of the `previous` summary
/// first and the reply's new entries after them. Text before the first
/// section or under another heading counts as progress, and an empty
/// section says so.
pub fn summary(reply: &str, previous: Option<&str>) -> String {
    let mut sections: [String; 4] = Default::default();
    let mut ledger: Vec<String> = previous
        .map(ledger)
        .unwrap_or_default()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut current = Some(2);
    for line in reply.lines() {
        if let Some(index) = heading(line) {
            current = (index < 4).then_some(index);
            continue;
        }
        match current {
            Some(index) => {
                sections[index].push_str(line);
                sections[index].push('\n');
            }
            // Only list lines are entries, so a remark such as "None."
            // is not mistaken for one.
            None => {
                let line = line.trim();
                let entry = ["- ", "* ", "• "]
                    .iter()
                    .find_map(|marker| line.strip_prefix(marker))
                    .map(str::trim);
                if let Some(entry) = entry
                    && !entry.is_empty()
                    && !ledger.iter().any(|known| known == entry)
                {
                    ledger.push(entry.to_owned());
                }
            }
        }
    }
    let mut text = format!("{HEADER}\n");
    for (name, body) in SECTIONS.iter().zip(&sections) {
        let body = body.trim();
        let body = if body.is_empty() {
            "None recorded."
        } else {
            body
        };
        text.push_str(&format!("\n## {name}\n{body}\n"));
    }
    text.push_str("\n## Ledger\n");
    if ledger.is_empty() {
        text.push_str("None recorded.\n");
    }
    for entry in &ledger {
        text.push_str(&format!("- {entry}\n"));
    }
    text
}

/// The section a heading line opens: a line that starts with `#` or is
/// bold or ends in a colon, naming a section in any case.
fn heading(line: &str) -> Option<usize> {
    let line = line.trim();
    if !(line.starts_with('#') || line.starts_with("**") || line.ends_with(':')) {
        return None;
    }
    let name = line
        .trim_start_matches('#')
        .trim()
        .trim_matches('*')
        .trim_end_matches(':')
        .trim_matches('*')
        .trim();
    SECTIONS
        .iter()
        .position(|section| section.eq_ignore_ascii_case(name))
}

/// The ledger entries of a summary written by [`summary`], in order.
pub fn ledger(summary: &str) -> Vec<&str> {
    summary
        .lines()
        .skip_while(|line| *line != "## Ledger")
        .skip(1)
        .take_while(|line| !line.starts_with("## "))
        .filter_map(|line| line.strip_prefix("- "))
        .collect()
}
