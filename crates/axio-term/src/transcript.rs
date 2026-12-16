//! The renderer's own transcript model. A host translates its events
//! into these calls; the renderer knows nothing of the engine.
//!
//! A transcript holds the blocks that have not yet been committed to
//! scrollback, in order. Every piece of text is made terminal-safe when
//! it arrives, so nothing untrusted is stored.

use std::collections::VecDeque;

use crate::markdown::Markdown;
use crate::sanitize::{Sanitizer, sanitize};

/// A block in the transcript. Ids are never reused.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub struct BlockId(u64);

/// How a running block ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Done,
    /// Shown with a mark and in the failure style.
    Failed,
}

/// The weight of a notice.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Notice {
    /// Dim text, such as a retry.
    Info,
    /// A failure that needs the user, with a mark.
    Failure,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Kind {
    /// The user's prompt. Finished when added.
    Prompt(crate::Appearance),
    /// Assistant text, which streams in and is rendered as Markdown.
    Text,
    /// One activity row whose sentence the host rewrites.
    Activity,
    /// A tool result: an activity row with output below it.
    Output,
    Notice(Notice),
}

#[derive(Clone, Debug)]
pub(crate) struct Block {
    pub(crate) kind: Kind,
    /// The activity sentence, on one line.
    pub(crate) title: String,
    /// Text not yet committed.
    pub(crate) body: String,
    sanitizer: Sanitizer,
    /// For assistant text, what the committed lines leave open, such as a
    /// code block or a table still being measured.
    pub(crate) markdown: Markdown,
    pub(crate) outcome: Option<Outcome>,
    /// Lines of the body already committed, which decides the prefix of
    /// the next one.
    pub(crate) committed_lines: usize,
    /// Whether the activity row has been committed.
    pub(crate) header_committed: bool,
    /// Whether plain mode has printed the running row.
    pub(crate) announced: bool,
    /// Whether any row of the block, or the blank row before it, has
    /// been committed.
    pub(crate) started: bool,
    pub(crate) compact: bool,
}

impl Block {
    fn new(kind: Kind, title: &str, outcome: Option<Outcome>) -> Block {
        Block {
            kind,
            title: one_line(title),
            body: String::new(),
            sanitizer: Sanitizer::new(),
            markdown: Markdown::new(),
            outcome,
            committed_lines: 0,
            header_committed: false,
            announced: false,
            started: false,
            compact: false,
        }
    }

    pub(crate) fn has_header(&self) -> bool {
        matches!(self.kind, Kind::Activity | Kind::Output)
    }

    /// Whether finished lines of the body commit before the block ends.
    pub(crate) fn streams(&self) -> bool {
        matches!(self.kind, Kind::Text)
    }
}

fn one_line(text: &str) -> String {
    sanitize(text).replace('\n', " ")
}

/// The blocks not yet in scrollback.
#[derive(Clone, Debug, Default)]
pub struct Transcript {
    blocks: VecDeque<Block>,
    appearance: crate::Appearance,
    compact: bool,
    /// The id of `blocks[0]`, or of the next block when empty.
    first: u64,
}

impl Transcript {
    pub fn new() -> Transcript {
        Transcript::default()
    }

    /// Adds the user's prompt, finished.
    pub fn prompt(&mut self, text: &str) -> BlockId {
        let id = self.add(Block::new(
            Kind::Prompt(self.appearance),
            "",
            Some(Outcome::Done),
        ));
        self.write(id, text);
        id
    }

    /// Starts assistant text, filled by [`append`](Self::append).
    pub fn text(&mut self) -> BlockId {
        self.add(Block::new(Kind::Text, "", None))
    }

    /// Starts an activity row, such as `Reading 6 files`.
    pub fn activity(&mut self, sentence: &str) -> BlockId {
        self.add(Block::new(Kind::Activity, sentence, None))
    }

    /// Starts a tool result: an activity row whose output is added by
    /// [`append`](Self::append).
    pub fn output(&mut self, sentence: &str) -> BlockId {
        self.add(Block::new(Kind::Output, sentence, None))
    }

    /// Adds a finished notice.
    pub fn notice(&mut self, notice: Notice, text: &str) -> BlockId {
        let id = self.add(Block::new(Kind::Notice(notice), "", Some(Outcome::Done)));
        self.write(id, text);
        id
    }

    /// Adds text to running assistant text or tool output. Returns false,
    /// changing nothing, for any other block or one that has finished.
    pub fn append(&mut self, id: BlockId, text: &str) -> bool {
        match self.get(id) {
            Some(block)
                if block.outcome.is_none() && matches!(block.kind, Kind::Text | Kind::Output) =>
            {
                block.sanitizer.push(text, &mut block.body);
                true
            }
            _ => false,
        }
    }

    /// Replaces what running tool output shows so far, such as with a
    /// command's latest lines. What is appended afterwards starts afresh.
    /// Returns false, changing nothing, for any other block or one that
    /// has finished.
    pub fn replace(&mut self, id: BlockId, text: &str) -> bool {
        match self.get(id) {
            Some(block) if block.outcome.is_none() && block.kind == Kind::Output => {
                block.sanitizer = Sanitizer::new();
                block.body = sanitize(text);
                true
            }
            _ => false,
        }
    }

    /// Replaces the sentence of a running activity or tool result, such
    /// as with its past tense before it finishes. Line breaks become
    /// spaces. Returns false for any other block or one that has finished.
    pub fn set_title(&mut self, id: BlockId, sentence: &str) -> bool {
        match self.get(id) {
            Some(block) if block.outcome.is_none() && block.has_header() => {
                block.title = one_line(sentence);
                true
            }
            _ => false,
        }
    }

    /// Ends a running block. Returns false if it has already ended.
    pub fn finish(&mut self, id: BlockId, outcome: Outcome) -> bool {
        match self.get(id) {
            Some(block) if block.outcome.is_none() => {
                block.sanitizer.finish(&mut block.body);
                block.outcome = Some(outcome);
                true
            }
            _ => false,
        }
    }

    /// Abandons assistant text that is no longer part of the answer, such
    /// as a reply that broke off: what is not committed yet is dropped and
    /// the block ends. Lines already committed to scrollback stay. Returns
    /// false, changing nothing, for any other block or one committed in
    /// full.
    pub fn abandon(&mut self, id: BlockId) -> bool {
        match self.get(id) {
            Some(block) if block.kind == Kind::Text => {
                block.body.clear();
                block.sanitizer = Sanitizer::new();
                block.markdown = Markdown::new();
                block.outcome.get_or_insert(Outcome::Done);
                true
            }
            _ => false,
        }
    }

    /// Whether every block has been committed.
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// Bytes of titles and text waiting for the inline renderer.
    pub fn pending_bytes(&self) -> usize {
        self.blocks
            .iter()
            .map(|block| block.title.len() + block.body.len())
            .sum()
    }

    /// Capture display preferences at insertion so committed and pending rows agree.
    pub fn presentation(&mut self, appearance: crate::Appearance, compact: bool) {
        self.appearance = appearance;
        self.compact = compact;
    }

    fn add(&mut self, mut block: Block) -> BlockId {
        block.compact = self.compact;
        self.blocks.push_back(block);
        BlockId(self.first + self.blocks.len() as u64 - 1)
    }

    fn write(&mut self, id: BlockId, text: &str) {
        if let Some(block) = self.get(id) {
            block.body = sanitize(text);
        }
    }

    fn get(&mut self, id: BlockId) -> Option<&mut Block> {
        let index = id.0.checked_sub(self.first)?;
        self.blocks.get_mut(usize::try_from(index).ok()?)
    }

    pub(crate) fn blocks(&self) -> impl Iterator<Item = &Block> {
        self.blocks.iter()
    }

    pub(crate) fn blocks_mut(&mut self) -> impl Iterator<Item = &mut Block> {
        self.blocks.iter_mut()
    }

    pub(crate) fn front_mut(&mut self) -> Option<&mut Block> {
        self.blocks.front_mut()
    }

    /// Drops the first block once it is wholly committed.
    pub(crate) fn pop_front(&mut self) {
        if self.blocks.pop_front().is_some() {
            self.first += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bodies(transcript: &Transcript) -> Vec<(Kind, String, String, Option<Outcome>)> {
        transcript
            .blocks()
            .map(|block| {
                (
                    block.kind,
                    block.title.clone(),
                    block.body.clone(),
                    block.outcome,
                )
            })
            .collect()
    }

    #[test]
    fn pending_text_counts_titles_and_replaced_output() {
        let mut transcript = Transcript::new();
        let id = transcript.output("Read");
        transcript.append(id, "notes");
        assert_eq!(transcript.pending_bytes(), 9);
        transcript.replace(id, "界");
        assert_eq!(transcript.pending_bytes(), 7);
        transcript.pop_front();
        assert_eq!(transcript.pending_bytes(), 0);
    }

    #[test]
    fn blocks_keep_their_order_and_state() {
        let mut transcript = Transcript::new();
        let prompt = transcript.prompt("Fix the build");
        let text = transcript.text();
        let read = transcript.activity("Reading 6 files");
        let test = transcript.output("Running cargo test");
        let notice = transcript.notice(Notice::Failure, "Network unreachable.");
        assert!(prompt < text && text < read && read < test && test < notice);

        assert!(transcript.append(text, "The build "));
        assert!(transcript.append(text, "fails.\n"));
        assert!(transcript.append(test, "running 3 tests\n"));
        assert!(transcript.set_title(read, "Read 6 files · 1,240 lines"));
        assert!(transcript.finish(read, Outcome::Done));
        assert!(transcript.finish(test, Outcome::Failed));

        assert_eq!(
            bodies(&transcript),
            [
                (
                    Kind::Prompt(crate::Appearance::default()),
                    "".into(),
                    "Fix the build".into(),
                    Some(Outcome::Done)
                ),
                (Kind::Text, "".into(), "The build fails.\n".into(), None),
                (
                    Kind::Activity,
                    "Read 6 files · 1,240 lines".into(),
                    "".into(),
                    Some(Outcome::Done)
                ),
                (
                    Kind::Output,
                    "Running cargo test".into(),
                    "running 3 tests\n".into(),
                    Some(Outcome::Failed)
                ),
                (
                    Kind::Notice(Notice::Failure),
                    "".into(),
                    "Network unreachable.".into(),
                    Some(Outcome::Done)
                ),
            ]
        );
    }

    #[test]
    fn finished_and_unsuitable_blocks_refuse_changes() {
        let mut transcript = Transcript::new();
        let prompt = transcript.prompt("hello");
        let read = transcript.activity("Reading a.txt");
        let text = transcript.text();
        assert!(!transcript.append(prompt, "more"), "prompts are finished");
        assert!(
            !transcript.append(read, "output"),
            "activity rows have no body"
        );
        assert!(!transcript.set_title(text, "title"), "text has no title");
        assert!(transcript.finish(text, Outcome::Done));
        assert!(
            !transcript.finish(text, Outcome::Failed),
            "the first outcome stays"
        );
        assert!(!transcript.append(text, "late"));
        assert!(!transcript.append(BlockId(99), "unknown"));
        assert_eq!(
            transcript.blocks().nth(2).unwrap().outcome,
            Some(Outcome::Done)
        );
    }

    #[test]
    fn every_piece_of_text_is_made_safe_on_arrival() {
        let mut transcript = Transcript::new();
        transcript.prompt("pasted\x1b[2J text");
        let tool = transcript.output("Running \x1b]0;title\x07make\nnow");
        let text = transcript.text();
        assert!(transcript.append(text, "split \x1b]52;c;"));
        assert!(transcript.append(text, "c2VjcmV0\x07end\r"));
        assert!(transcript.finish(text, Outcome::Done));
        assert!(transcript.set_title(tool, "Ran \u{202e}make"));

        let blocks = bodies(&transcript);
        assert_eq!(blocks[0].2, "pasted text");
        assert_eq!(blocks[1].1, "Ran <U+202E>make");
        assert_eq!(blocks[2].2, "split end\n");
    }

    #[test]
    fn running_output_can_be_replaced_until_it_finishes() {
        let mut transcript = Transcript::new();
        let text = transcript.text();
        let tool = transcript.output("Running make");
        assert!(transcript.append(tool, "partial \x1b]0;"));
        assert!(transcript.replace(tool, "line 4\nline 5\x1b[2J\r\n"));
        assert_eq!(bodies(&transcript)[1].2, "line 4\nline 5\n");
        // What follows a replacement starts afresh.
        assert!(transcript.append(tool, "line 6"));
        assert_eq!(bodies(&transcript)[1].2, "line 4\nline 5\nline 6");
        assert!(transcript.replace(tool, ""));
        assert!(transcript.finish(tool, Outcome::Done));
        assert_eq!(bodies(&transcript)[1].2, "");
        assert!(!transcript.replace(tool, "late"), "finished output stays");
        assert!(!transcript.replace(text, "text"), "only tool output");
    }

    #[test]
    fn committed_blocks_keep_their_ids_invalid() {
        let mut transcript = Transcript::new();
        let first = transcript.text();
        let second = transcript.text();
        transcript.pop_front();
        assert!(!transcript.append(first, "gone"));
        assert!(transcript.append(second, "kept"));
        let third = transcript.text();
        assert!(second < third);
        assert!(transcript.append(third, "new"));
        transcript.pop_front();
        transcript.pop_front();
        assert!(transcript.is_empty());
        assert!(transcript.text() > third);
    }

    #[test]
    fn abandoned_text_drops_what_is_not_committed_and_ends() {
        let mut transcript = Transcript::new();
        let text = transcript.text();
        let tool = transcript.output("Ran it");
        assert!(transcript.append(text, "Partial\nline"));
        assert!(transcript.abandon(text));
        assert_eq!(bodies(&transcript)[0].2, "");
        assert!(!transcript.append(text, "late"), "abandoned text has ended");
        assert!(transcript.abandon(text), "abandoning again changes nothing");
        assert!(!transcript.abandon(tool), "only assistant text");
        transcript.pop_front();
        assert!(!transcript.abandon(text), "committed in full");
    }
}
