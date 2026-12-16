//! The conversation a turn continues, and the planner that decides what
//! compaction replaces.
//!
//! A [`History`] holds the entries before a turn's prompt as the model
//! sees them: earlier prompts, finished items and compaction summaries.
//! Compaction keeps every prompt and each turn's final answer verbatim,
//! keeps the newest entries within a budget, and replaces everything else
//! with one summary. It never separates a tool call from its result.

use crate::{Item, Tool};

/// One entry of the conversation before a turn's prompt.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Entry {
    /// The prompt that opened a turn.
    Prompt(String),
    /// A finished item of a turn.
    Item(Item),
    /// A compaction summary, standing in for the entries it replaced.
    Summary(String),
}

impl Entry {
    /// The bytes of content a request sends for the entry.
    pub fn bytes(&self) -> usize {
        match self {
            Entry::Prompt(text) | Entry::Summary(text) => text.len(),
            Entry::Item(item) => item_bytes(item),
        }
    }

    /// A rough token count: one token for every four bytes of content.
    pub fn tokens(&self) -> u64 {
        (self.bytes() as u64).div_ceil(4)
    }
}

fn item_bytes(item: &Item) -> usize {
    match item {
        Item::Steer { text } | Item::Message { text } | Item::Reasoning { text } => text.len(),
        Item::ToolCall {
            call_id,
            name,
            arguments,
        } => call_id.len() + name.len() + arguments.len(),
        Item::ToolResult {
            call_id, output, ..
        } => call_id.len() + output.len(),
    }
}

/// How many tokens the next request of a turn carries: the latest count a
/// provider reported, plus a conservative estimate for what was appended
/// since. A host keeps one for a turn's requests, to decide before each
/// one whether to compact first.
///
/// A reply's input and output cover the request it answered and the items
/// it wrote, so after a reported count only the tool results that follow
/// are estimated. A reply that reports nothing leaves its own items to the
/// estimate too.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Measure {
    /// Tokens of the request up to the turn's item at `from`.
    counted: u64,
    from: usize,
    /// Whether a reported count covers the reply's own items from `from`,
    /// so only results after it need estimating.
    replied: bool,
}

/// Bytes per token of [`Measure::estimate`].
const ESTIMATE_BYTES: u64 = 3;

impl Measure {
    /// A conservative token count for `bytes` of text that no provider has
    /// counted: one token for every three bytes, rounded up. Every token
    /// covers at least one byte, so no text has more tokens than bytes and
    /// the estimate is at most three times too low, for text as dense as
    /// one byte a token. Prose and code in Latin scripts take three to four
    /// bytes a token, so for them it is about right or at most a third too
    /// high.
    pub fn estimate(bytes: usize) -> u64 {
        (bytes as u64).div_ceil(ESTIMATE_BYTES)
    }

    /// Starts at `tokens` for a request that carries the turn's first
    /// `items` items.
    pub fn new(tokens: u64, items: usize) -> Measure {
        Measure {
            counted: tokens,
            from: items,
            replied: false,
        }
    }

    /// The estimate of a whole request, before any provider counted it:
    /// its instructions, tool declarations, conversation and prompt,
    /// followed by the turn's first `items` items, which `entries` holds.
    pub fn estimated(
        instructions: &str,
        tools: &[Tool],
        entries: &[Entry],
        prompt: &str,
        items: usize,
    ) -> Measure {
        let declared: usize = tools.iter().map(Tool::bytes).sum();
        let conversation: usize = entries.iter().map(Entry::bytes).sum();
        let bytes = instructions.len() + declared + conversation + prompt.len();
        Measure::new(Measure::estimate(bytes), items)
    }

    /// The tokens of a request that carries the turn's `items`.
    pub fn tokens(&self, items: &[Item]) -> u64 {
        let since = items.get(self.from..).unwrap_or_default();
        let estimated: u64 = since
            .iter()
            .filter(|item| {
                !self.replied || matches!(item.kind(), crate::Kind::ToolResult | crate::Kind::Steer)
            })
            .map(|item| Measure::estimate(item_bytes(item)))
            .sum();
        self.counted.saturating_add(estimated)
    }

    /// Whether [`Measure::tokens`] for a request that carries the turn's
    /// `items` is a provider's count alone, with nothing estimated: the
    /// latest reply reported its usage and no tool result or steer came after it.
    pub fn reported(&self, items: &[Item]) -> bool {
        self.replied
            && items
                .get(self.from..)
                .unwrap_or_default()
                .iter()
                .all(|item| !matches!(item.kind(), crate::Kind::ToolResult | crate::Kind::Steer))
    }

    /// Takes account of the reply to a request that carried the turn's
    /// `items`. `reported` is the reply's input and output tokens as its
    /// provider reported them, or `None` when it reported none.
    pub fn replied(&mut self, items: &[Item], reported: Option<u64>) {
        *self = match reported {
            Some(tokens) => Measure {
                counted: tokens,
                from: items.len(),
                replied: true,
            },
            None => Measure::new(self.tokens(items), items.len()),
        };
    }
}

/// What a turn sends before its own items: standing instructions, the
/// conversation so far and the turn's prompt.
#[derive(Clone, Copy, Debug, Default)]
pub struct Prompt<'a> {
    /// The system prompt and instruction files. Empty for none.
    pub instructions: &'a str,
    /// The conversation before this turn, in order.
    pub history: &'a [Entry],
    /// The user's prompt for this turn.
    pub text: &'a str,
}

impl<'a> From<&'a str> for Prompt<'a> {
    fn from(text: &'a str) -> Self {
        Prompt {
            text,
            ..Prompt::default()
        }
    }
}

/// The conversation as the model sees it. Each entry has a mark, a number
/// the host chooses, such as the sequence number of the session record it
/// came from, so a compaction recorded by its boundary can be replayed.
/// Marks of prompts and items must not decrease.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct History {
    entries: Vec<Entry>,
    marks: Vec<u64>,
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn marks(&self) -> &[u64] {
        &self.marks
    }

    pub fn push(&mut self, mark: u64, entry: Entry) {
        self.entries.push(entry);
        self.marks.push(mark);
    }

    /// The estimated tokens of every entry.
    pub fn tokens(&self) -> u64 {
        self.entries.iter().map(Entry::tokens).sum()
    }

    /// Where to cut for a compaction that keeps at most `keep` estimated
    /// tokens verbatim at the end: the position of the first entry kept,
    /// which may be the length when nothing is. The newest whole turns
    /// that fit are kept. When even the latest turn does not fit, it is
    /// cut after a tool result or between other items, so its older part
    /// is summarised and its newer part kept. No cut leaves a tool call on
    /// one side and its result on the other. `None` when there is nothing
    /// older than what is kept to drop: every entry before the cut would
    /// be kept anyway, as a prompt, a final answer or an earlier summary.
    pub fn plan(&self, keep: u64) -> Option<usize> {
        let finals = self.finals();
        let length = self.entries.len();
        let first = (0..length).find(|&index| droppable(&self.entries[index], finals[index]))?;
        // Walk back from the end, tracking calls whose results are kept.
        let mut kept = 0;
        let mut open: Vec<&str> = Vec::new();
        let mut best_boundary = length;
        let mut best_within = length;
        let last_prompt = self
            .entries
            .iter()
            .rposition(|entry| matches!(entry, Entry::Prompt(_)))
            .unwrap_or(0);
        for cut in (1..length).rev() {
            let entry = &self.entries[cut];
            kept += entry.tokens();
            match entry {
                Entry::Item(Item::ToolResult { call_id, .. }) => open.push(call_id),
                Entry::Item(Item::ToolCall { call_id, .. }) => {
                    open.retain(|open| open != call_id);
                }
                _ => {}
            }
            if kept > keep {
                break;
            }
            if !open.is_empty() {
                continue;
            }
            if matches!(entry, Entry::Prompt(_)) {
                best_boundary = cut;
            } else if cut > last_prompt {
                best_within = cut;
            }
        }
        let cut = if best_boundary < length {
            best_boundary
        } else {
            best_within
        };
        (cut > first).then_some(cut)
    }

    /// The position a recorded boundary names: the first prompt or item
    /// whose mark is at least `boundary`, or the length when none is.
    pub fn cut_at(&self, boundary: u64) -> usize {
        (0..self.entries.len())
            .find(|&index| {
                !matches!(self.entries[index], Entry::Summary(_)) && self.marks[index] >= boundary
            })
            .unwrap_or(self.entries.len())
    }

    /// Replaces the entries before `cut` with `summary`, marked `mark`,
    /// keeping every prompt and final answer among them in order before
    /// it. Earlier summaries before the cut are dropped: the new summary
    /// carries their ledger forward.
    pub fn compact(&mut self, cut: usize, mark: u64, summary: String) {
        let finals = self.finals();
        let rest_entries = self.entries.split_off(cut);
        let rest_marks = self.marks.split_off(cut);
        let entries = std::mem::take(&mut self.entries);
        let marks = std::mem::take(&mut self.marks);
        for ((entry, mark), last) in entries.into_iter().zip(marks).zip(finals) {
            if matches!(entry, Entry::Prompt(_)) || last {
                self.push(mark, entry);
            }
        }
        self.push(mark, Entry::Summary(summary));
        self.entries.extend(rest_entries);
        self.marks.extend(rest_marks);
    }

    /// Whether each entry is its turn's final answer: the last assistant
    /// message after the turn's prompt.
    fn finals(&self) -> Vec<bool> {
        let mut finals = vec![false; self.entries.len()];
        let mut last = None;
        for (index, entry) in self.entries.iter().enumerate() {
            match entry {
                Entry::Prompt(_) => {
                    if let Some(last) = last.take() {
                        finals[last] = true;
                    }
                }
                Entry::Item(Item::Message { .. }) => last = Some(index),
                _ => {}
            }
        }
        if let Some(last) = last {
            finals[last] = true;
        }
        finals
    }
}

/// Whether compaction would drop the entry rather than keep it verbatim.
/// Summaries are replaced, but replacing only them gains nothing.
fn droppable(entry: &Entry, last: bool) -> bool {
    matches!(entry, Entry::Item(_)) && !last
}
