//! Inline, scrollback-first rendering.
//!
//! Finished lines are written once, below the shell's own output, with
//! autowrap on, so the terminal keeps them in its scrollback. Assistant
//! text is rendered as Markdown and committed as rows wrapped between
//! words at the width of the moment, except code lines, which stay whole
//! for the terminal to wrap. Notices are prose too and wrap the same
//! way. Other lines are committed as logical lines the terminal can
//! reflow. A blank row separates the user's prompt, the assistant's
//! answer and activity wherever one follows another. Below them sits a live region of at
//! most half the window, drawn with autowrap off and redrawn by
//! changed cells only. Between frames the cursor rests at the start of
//! the live region, so a resize, which may rewrap rows, never leaves the
//! renderer unsure where its own rows begin. The cursor is hidden there.
//! When the host sets a cursor, such as the prompt editor's edit point,
//! it rests there instead and is shown, and each frame first moves back
//! to the start of the region. Leaving shows it again.
//!
//! The renderer only ever writes text, carriage returns, line feeds,
//! SGR, cursor up, cursor down, cursor to a column, erase to the end of
//! the line, erase below the cursor, autowrap (DEC mode 7), cursor
//! visibility (DEC mode 25) and synchronized output (DEC mode 2026). It never erases the screen or
//! scrollback, so it cannot touch a committed row or anything written
//! before it started.

use std::io::{self, Write};

use crate::markdown::{Fit, Item, lay_out};
use crate::sanitize::sanitize;
use crate::style::{Capabilities, Style, sgr, theme};
use crate::text::{Pool, Row, Span, clusters, push_grouped, truncate, wrap};
use crate::transcript::{Block, Kind, Notice, Outcome, Transcript};

mod links;
#[cfg(test)]
mod tests;

/// The terminal's size in cells.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

/// Committed text one frame may carry. A larger burst continues in the
/// following frames, so an unsent frame stays small.
const COMMIT_BUDGET: usize = 64 * 1024;

/// Lines of a running tool's output shown in the live region.
const OUTPUT_TAIL: usize = 5;

/// Unchanged cells shorter than this between two changes are rewritten
/// rather than skipped with a cursor movement.
const GAP: usize = 4;

const SHOW: &[u8] = b"\x1b[?25h";
const HIDE: &[u8] = b"\x1b[?25l";

/// Where the host wants the terminal's cursor after each frame: a row of
/// the footer and a column, in cells.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Cursor {
    pub row: usize,
    pub column: usize,
}

/// What [`Inline::draw`] did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Drawn {
    /// Nothing changed and nothing was written.
    Unchanged,
    /// A frame was written in full.
    Frame,
    /// Part of a frame is still unsent because the writer would block.
    /// The next draw sends the rest before it builds a new frame, which
    /// then carries every change made in the meantime.
    Pending,
}

/// Draws a [`Transcript`] inline. See the [module](self) documentation.
#[derive(Debug)]
pub struct Inline {
    links: Option<links::Links>,
    size: Size,
    caps: Capabilities,
    /// The live region as the terminal shows it once the pending frame
    /// is sent.
    shown: Vec<Row>,
    next: Vec<Row>,
    /// Rendered Markdown of the live region, kept for its capacity.
    items: Vec<Item>,
    /// Rows no longer shown, kept for their buffers.
    pool: Pool,
    footer: Vec<Vec<(String, Style)>>,
    /// Where the host wants the cursor, in the footer.
    cursor: Option<Cursor>,
    /// The row and column of the live region where the cursor rests once
    /// the pending frame is sent.
    rest: (usize, usize),
    /// Whether the terminal shows its cursor once the pending frame is
    /// sent. Terminals start with it shown.
    visible: bool,
    /// Draw the live region from scratch, after a resize.
    redraw: bool,
    /// The frame being sent and how much of it the writer accepted.
    pending: Vec<u8>,
    sent: usize,
    /// The group of the last block committed, which decides whether the
    /// next one starts after a blank row.
    last: Option<Group>,
}

impl Inline {
    /// Starts below whatever the terminal shows. The cursor must be at
    /// the start of an empty line, as it is after a shell prompt's
    /// command line.
    pub fn new(size: Size, caps: Capabilities) -> Inline {
        Inline {
            links: None,
            size,
            caps,
            shown: Vec::new(),
            next: Vec::new(),
            items: Vec::new(),
            pool: Pool::new(),
            footer: Vec::new(),
            cursor: None,
            rest: (0, 0),
            visible: true,
            redraw: false,
            pending: Vec::new(),
            sent: 0,
            last: None,
        }
    }

    /// Link visible URLs in committed prose and, with a local workspace,
    /// regular non-executable files beneath its canonical root.
    pub fn with_links(mut self, root: Option<&std::path::Path>) -> Self {
        self.links = Some(links::Links {
            root: root.and_then(|path| path.canonicalize().ok()),
        });
        self
    }

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn capabilities(&self) -> Capabilities {
        self.caps
    }

    /// Changes what the terminal is sent, such as once it reports
    /// synchronized output. The live region is redrawn.
    pub fn set_capabilities(&mut self, caps: Capabilities) {
        if caps != self.caps {
            self.caps = caps;
            self.redraw = true;
        }
    }

    /// Records a new terminal size. The next frame redraws the live
    /// region below the committed rows; scrollback is left to the
    /// terminal's own reflow.
    pub fn resize(&mut self, size: Size) {
        if size != self.size {
            self.size = size;
            self.redraw = true;
        }
    }

    /// Sets the rows a host keeps at the bottom of the live region, such
    /// as a prompt editor and a status line. Each is cut to the width
    /// with `…`. Plain mode does not print them.
    pub fn set_footer(&mut self, rows: &[&[Span]]) {
        self.footer = rows
            .iter()
            .map(|spans| {
                spans
                    .iter()
                    .map(|span| (sanitize(span.text).replace('\n', " "), span.style))
                    .collect()
            })
            .collect();
    }

    /// Places the terminal's cursor in the footer after each frame, at a
    /// row of [`set_footer`](Self::set_footer) and a column in cells, so
    /// input methods open their windows at the edit point, and shows it.
    /// With None, or when that row is folded away, it rests hidden at the
    /// start of the live region. Plain mode ignores it.
    ///
    /// After a resize the next frame moves up from the cursor by the rows
    /// the region had, which is exact unless the terminal rewrapped rows
    /// above the cursor that were wider than the new window. The region
    /// then redraws a little lower, leaving the start of those rows behind,
    /// rather than ever reaching a committed row.
    pub fn set_cursor(&mut self, cursor: Option<Cursor>) {
        self.cursor = cursor;
    }

    /// Erases the live region and leaves the cursor shown at its start, so the
    /// host can exit, suspend or let another program write below the
    /// transcript. The host sends it with [`flush`](Self::flush). The next
    /// draw starts the live region again at the cursor, which must then be
    /// at the start of an empty line. Plain mode has nothing to erase.
    pub fn leave(&mut self) {
        if self.caps.plain {
            return;
        }
        if !self.is_pending() {
            self.pending.clear();
            self.sent = 0;
        }
        travel(&mut self.pending, self.rest, (0, 0));
        self.pending.extend_from_slice(b"\r\x1b[J");
        if !self.visible {
            self.pending.extend_from_slice(SHOW);
            self.visible = true;
        }
        self.shown.clear();
        self.rest = (0, 0);
        self.redraw = true;
    }

    /// Whether part of a frame is still unsent.
    pub fn is_pending(&self) -> bool {
        self.sent < self.pending.len()
    }

    /// Commits finished lines and redraws the live region, writing as
    /// much as `out` accepts without blocking. `out` should be unbuffered
    /// and nonblocking; a writer that blocks makes this block too.
    pub fn draw(&mut self, transcript: &mut Transcript, out: &mut impl Write) -> io::Result<Drawn> {
        if !self.flush(out)? {
            return Ok(Drawn::Pending);
        }
        self.pending.clear();
        self.sent = 0;
        if self.caps.plain {
            self.plain(transcript);
        } else {
            self.frame(transcript);
        }
        if self.pending.is_empty() {
            return Ok(Drawn::Unchanged);
        }
        Ok(if self.flush(out)? {
            Drawn::Frame
        } else {
            Drawn::Pending
        })
    }

    /// Sends what `out` accepts of the pending frame. Returns whether
    /// all of it has been sent.
    pub fn flush(&mut self, out: &mut impl Write) -> io::Result<bool> {
        while self.sent < self.pending.len() {
            match out.write(&self.pending[self.sent..]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(count) => self.sent += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                Err(error) => return Err(error),
            }
        }
        Ok(true)
    }

    fn frame(&mut self, transcript: &mut Transcript) {
        let caps = self.caps;
        let out = &mut self.pending;
        if caps.synchronized_output {
            out.extend_from_slice(b"\x1b[?2026h");
        }
        let start = out.len();

        // Back to the start of the live region.
        travel(out, self.rest, (0, 0));
        let back = out.len();
        out.extend_from_slice(b"\r\x1b[J");
        let cols = usize::from(self.size.cols);
        let writer = Writer::Styled(caps, self.links.as_ref());
        let committed = commit(
            transcript,
            out,
            writer,
            cols,
            &mut self.pool,
            &mut self.last,
        );
        if committed || self.redraw {
            self.shown.clear();
            self.redraw = false;
        } else {
            out.truncate(back);
        }

        let footer_row = layout(
            transcript,
            self.last,
            &self.footer,
            self.size,
            &mut self.next,
            &mut self.items,
            &mut self.pool,
        );
        let before = out.len();
        out.extend_from_slice(b"\x1b[?7l");
        if paint(out, &self.shown, &self.next, self.size, caps) {
            out.extend_from_slice(b"\x1b[?7h");
        } else {
            out.truncate(before);
        }
        std::mem::swap(&mut self.shown, &mut self.next);

        // Then to where the cursor rests.
        let (rest, visible) = match self.cursor {
            Some(cursor) if cursor.row >= footer_row.1 && cursor.row < self.footer.len() => {
                let row = footer_row.0 + cursor.row - footer_row.1;
                let column = cursor
                    .column
                    .min(usize::from(self.size.cols).saturating_sub(1));
                ((row, column), true)
            }
            _ => ((0, 0), false),
        };
        if out.len() == back {
            // Nothing else changed: move straight there.
            out.truncate(start);
            travel(out, self.rest, rest);
        } else {
            travel(out, (0, 0), rest);
        }
        self.rest = rest;
        if visible != self.visible {
            out.extend_from_slice(if visible { SHOW } else { HIDE });
            self.visible = visible;
        }

        if out.len() == start {
            out.clear();
        } else if caps.synchronized_output {
            out.extend_from_slice(b"\x1b[?2026l");
        }
    }

    /// Prints committed lines, and each running row once, as plain lines.
    fn plain(&mut self, transcript: &mut Transcript) {
        let out = &mut self.pending;
        let cols = usize::from(self.size.cols);
        let last = &mut self.last;
        commit(transcript, out, Writer::Plain, cols, &mut self.pool, last);
        for block in transcript.blocks_mut() {
            if block.outcome.is_some() {
                continue;
            }
            if block.has_header() && !block.announced {
                open(out, Writer::Plain, last, block);
                plain_line(out, &header(block));
                block.announced = true;
            }
            if block.streams() {
                // Later rows wait, so the text that streams in stays in order.
                break;
            }
        }
    }
}

/// Writes one committed line with its styles, closing them at the end.
fn line(out: &mut Vec<u8>, spans: &[Span], caps: Capabilities) {
    let mut current = Style::PLAIN;
    clusters(spans, |cluster, _, style| {
        let style = style.limit(caps.colours);
        if style != current {
            sgr(out, style);
            current = style;
        }
        out.extend_from_slice(cluster.as_bytes());
        true
    });
    if current != Style::PLAIN {
        sgr(out, Style::PLAIN);
    }
    out.extend_from_slice(b"\r\n");
}

/// Writes one committed row with its styles, closing them at the end.
fn row_line(out: &mut Vec<u8>, row: &Row, caps: Capabilities, links: &[links::Link]) {
    let mut links = links.iter().peekable();
    let mut offset = 0;
    let mut current = Style::PLAIN;
    for column in 0..row.width() {
        let (text, width, style) = row.cell(column);
        if width == 0 {
            continue;
        }
        let style = style.limit(caps.colours);
        if style != current {
            sgr(out, style);
            current = style;
        }
        if let Some(link) = links.peek()
            && link.start == offset
        {
            out.extend_from_slice(b"\x1b]8;;");
            out.extend_from_slice(link.target.as_bytes());
            out.extend_from_slice(b"\x1b\\");
        }
        out.extend_from_slice(text.as_bytes());
        offset += text.len();
        if links.peek().is_some_and(|link| link.end == offset) {
            out.extend_from_slice(b"\x1b]8;;\x1b\\");
            links.next();
        }
    }
    if current != Style::PLAIN {
        sgr(out, Style::PLAIN);
    }
    out.extend_from_slice(b"\r\n");
}

/// Writes one line with no escape sequence at all.
fn plain_line(out: &mut Vec<u8>, spans: &[Span]) {
    clusters(spans, |cluster, _, _| {
        out.extend_from_slice(cluster.as_bytes());
        true
    });
    out.push(b'\n');
}

/// How committed lines are written.
#[derive(Clone, Copy)]
enum Writer<'a> {
    Styled(Capabilities, Option<&'a links::Links>),
    /// Plain mode: no escape sequence and no wrapping.
    Plain,
}

impl Writer<'_> {
    fn spans(self, out: &mut Vec<u8>, spans: &[Span]) {
        match self {
            Writer::Styled(caps, _) => line(out, spans, caps),
            Writer::Plain => plain_line(out, spans),
        }
    }

    /// Writes a line wrapped between words at `cols`, with later rows
    /// indented by `indent`. Plain mode leaves it whole.
    fn wrapped(
        self,
        out: &mut Vec<u8>,
        spans: &[Span],
        indent: usize,
        rows: &mut Vec<Row>,
        cols: usize,
        pool: &mut Pool,
    ) {
        match self {
            Writer::Styled(caps, _) => {
                wrap(spans, cols, indent, rows, pool);
                for row in rows.iter() {
                    row_line(out, row, caps, &[]);
                }
                pool.give(rows);
            }
            Writer::Plain => plain_line(out, spans),
        }
    }

    /// Lays out rendered Markdown at `cols` and writes it.
    fn items(
        self,
        out: &mut Vec<u8>,
        items: &mut Vec<Item>,
        rows: &mut Vec<Row>,
        cols: usize,
        pool: &mut Pool,
    ) {
        let fit = match self {
            Writer::Styled(..) => Fit::Scrollback(cols),
            Writer::Plain => Fit::Plain,
        };
        for item in items.drain(..) {
            lay_out(&item, fit, rows, pool);
            for (i, row) in rows.iter().enumerate() {
                match self {
                    Writer::Styled(caps, links) => {
                        let targets = links
                            .filter(|_| matches!(item, Item::Prose { .. }))
                            .map_or_else(Vec::new, |links| {
                                links.scan(row.text(), i == 0, i + 1 == rows.len())
                            });
                        row_line(out, row, caps, &targets);
                    }
                    Writer::Plain => {
                        for column in 0..row.width() {
                            out.extend_from_slice(row.cell(column).0.as_bytes());
                        }
                        out.push(b'\n');
                    }
                }
            }
            pool.give(rows);
        }
    }
}

/// The row of an activity or tool result.
fn header(block: &Block) -> [Span<'_>; 2] {
    let title = block.title.as_str();
    match block.outcome {
        None => [
            Span::new("• ", theme::RUNNING_MARK),
            Span::new(title, theme::RUNNING),
        ],
        Some(Outcome::Done) => [Span::new("• ", theme::MARK), Span::new(title, theme::DONE)],
        Some(Outcome::Failed) => [
            Span::new("✗ ", theme::FAILED),
            Span::new(title, theme::FAILED),
        ],
    }
}

/// A line of a block's body, with the prefix its position calls for.
fn body(kind: Kind, index: usize, text: &str) -> [Span<'_>; 2] {
    let first = index == 0;
    match kind {
        Kind::Prompt(appearance) => [
            Span::new(
                if first { "› " } else { "  " },
                if appearance.theme == crate::Theme::Native {
                    theme::PROMPT_MARK
                } else {
                    appearance.composer().bold()
                },
            ),
            Span::new(text, theme::PROMPT),
        ],
        Kind::Text | Kind::Activity => [Span::new("", theme::TEXT), Span::new(text, theme::TEXT)],
        Kind::Output => [
            Span::new("  ", theme::OUTPUT),
            Span::new(text, theme::OUTPUT),
        ],
        Kind::Notice(Notice::Info) => {
            [Span::new("", theme::NOTICE), Span::new(text, theme::NOTICE)]
        }
        Kind::Notice(Notice::Failure) => [
            Span::new(if first { "✗ " } else { "  " }, theme::FAILED),
            Span::new(text, theme::FAILED),
        ],
    }
}

/// The indent of a block's wrapped rows in the live region.
fn indent(kind: Kind) -> usize {
    match kind {
        Kind::Prompt(_) | Kind::Output | Kind::Notice(Notice::Failure) => 2,
        Kind::Text | Kind::Activity | Kind::Notice(Notice::Info) => 0,
    }
}

/// Kinds of block that sit together without a blank row between them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Group {
    Prompt,
    /// Activity rows, tool results and notices.
    Work,
    Answer,
}

fn group(kind: Kind) -> Group {
    match kind {
        Kind::Prompt(_) => Group::Prompt,
        Kind::Text => Group::Answer,
        Kind::Activity | Kind::Output | Kind::Notice(_) => Group::Work,
    }
}

/// Whether a block of `group` starts after a blank row.
fn separated(last: Option<Group>, group: Group) -> bool {
    last.is_some_and(|last| last != group)
}

/// Commits the blank row a block starts after, if any, before its first
/// row.
fn open(out: &mut Vec<u8>, writer: Writer<'_>, last: &mut Option<Group>, block: &mut Block) {
    if block.started {
        return;
    }
    block.started = true;
    let group = group(block.kind);
    if !block.compact && separated(*last, group) {
        writer.spans(out, &[]);
    }
    if group == Group::Prompt && matches!(writer, Writer::Styled(..)) {
        out.extend_from_slice(b"\x1b]133;A\x07");
    }
    *last = Some(group);
}

/// Writes one line of a block's body. Notices wrap between words, since
/// they are prose; other lines stay whole for copying and reflow.
#[allow(clippy::too_many_arguments)]
fn commit_line(
    out: &mut Vec<u8>,
    writer: Writer<'_>,
    kind: Kind,
    index: usize,
    text: &str,
    rows: &mut Vec<Row>,
    cols: usize,
    pool: &mut Pool,
) {
    let spans = body(kind, index, text);
    if matches!(kind, Kind::Notice(_)) {
        writer.wrapped(out, &spans, indent(kind), rows, cols, pool);
    } else {
        writer.spans(out, &spans);
    }
}

/// Writes every line that can no longer change, in transcript order,
/// and drops what it wrote from the transcript. A block's lines wait
/// until every earlier block is committed. Running text commits what
/// each finished line completes, laid out at `cols`; other blocks commit
/// when they end. Returns whether it wrote anything.
fn commit(
    transcript: &mut Transcript,
    out: &mut Vec<u8>,
    writer: Writer<'_>,
    cols: usize,
    pool: &mut Pool,
    last: &mut Option<Group>,
) -> bool {
    let limit = out.len() + COMMIT_BUDGET;
    let mut any = false;
    let mut items = Vec::new();
    let mut rows = Vec::new();
    while let Some(block) = transcript.front_mut() {
        let finished = block.outcome.is_some();
        if block.has_header() && !block.header_committed {
            if !finished {
                break;
            }
            open(out, writer, last, block);
            writer.spans(out, &header(block));
            block.header_committed = true;
            any = true;
        }
        if !finished && !block.streams() {
            break;
        }
        if block.kind == Kind::Text {
            let mut used = 0;
            while out.len() < limit {
                let Some(end) = block.body[used..].find('\n') else {
                    break;
                };
                block
                    .markdown
                    .line(&block.body[used..used + end], &mut items);
                used += end + 1;
                if !items.is_empty() {
                    open(out, writer, last, block);
                    any = true;
                }
                writer.items(out, &mut items, &mut rows, cols, pool);
            }
            block.body.drain(..used);
            if !finished || out.len() >= limit {
                break;
            }
            if !block.body.is_empty() {
                block.markdown.line(&block.body, &mut items);
                block.body.clear();
            }
            block.markdown.finish(&mut items);
            if !items.is_empty() {
                open(out, writer, last, block);
                any = true;
            }
            writer.items(out, &mut items, &mut rows, cols, pool);
            transcript.pop_front();
            continue;
        }
        let mut used = 0;
        while out.len() < limit {
            let Some(end) = block.body[used..].find('\n') else {
                break;
            };
            open(out, writer, last, block);
            let text = &block.body[used..used + end];
            let index = block.committed_lines;
            commit_line(out, writer, block.kind, index, text, &mut rows, cols, pool);
            block.committed_lines += 1;
            used += end + 1;
            any = true;
        }
        block.body.drain(..used);
        if !finished || out.len() >= limit {
            break;
        }
        if !block.body.is_empty() {
            open(out, writer, last, block);
            let index = block.committed_lines;
            commit_line(
                out,
                writer,
                block.kind,
                index,
                &block.body,
                &mut rows,
                cols,
                pool,
            );
            any = true;
        }
        transcript.pop_front();
    }
    any
}

/// Lays out the live region: what is not yet committed, then the
/// footer, folded to half the window. Returns the row where the footer
/// starts and the index of the first footer row shown there.
fn layout(
    transcript: &Transcript,
    mut last: Option<Group>,
    footer: &[Vec<(String, Style)>],
    size: Size,
    rows: &mut Vec<Row>,
    items: &mut Vec<Item>,
    pool: &mut Pool,
) -> (usize, usize) {
    pool.give(rows);
    let width = usize::from(size.cols);
    let max = size.live_rows();
    // Lines left out before laying out, counted in the fold.
    let mut hidden = 0;
    for block in transcript.blocks() {
        let group = group(block.kind);
        // The blank row goes in first, so rows come from the pool in
        // layout order, and back out if the block shows nothing.
        let gap = !block.compact && !block.started && separated(last, group);
        if gap {
            rows.push(truncate(&[], width, pool));
        }
        let before = rows.len();
        if block.has_header() && !block.header_committed {
            rows.push(truncate(&header(block), width, pool));
        }
        match block.kind {
            Kind::Activity => {}
            Kind::Text => {
                items.clear();
                block.markdown.preview(&block.body, items);
                let skip = items.len().saturating_sub(max);
                hidden += skip;
                for item in &items[skip..] {
                    lay_out(item, Fit::Live(width), rows, pool);
                }
                items.clear();
            }
            Kind::Output => {
                let (skip, lines) = tail(&block.body, OUTPUT_TAIL);
                for (index, text) in lines.enumerate() {
                    let index = block.committed_lines + skip + index;
                    rows.push(truncate(&body(block.kind, index, text), width, pool));
                }
            }
            kind => {
                let (skip, lines) = tail(&block.body, max);
                hidden += skip;
                for (index, text) in lines.enumerate() {
                    let index = block.committed_lines + skip + index;
                    wrap(&body(kind, index, text), width, indent(kind), rows, pool);
                }
            }
        }
        if rows.len() > before || block.started {
            last = Some(group);
        } else if gap && let Some(blank) = rows.pop() {
            pool.put(blank);
        }
    }

    let footer_start = footer.len().saturating_sub(max);
    let room = max - (footer.len() - footer_start);
    if hidden > 0 || rows.len() > room {
        let keep = room.saturating_sub(1).min(rows.len());
        let folded = hidden + rows.len() - keep;
        rows.drain(..rows.len() - keep);
        if room > 0 {
            let text = fold(folded);
            rows.insert(0, truncate(&[Span::new(&text, theme::FOLD)], width, pool));
        }
    }
    let footer_row = rows.len();
    for spans in &footer[footer_start..] {
        let spans: Vec<Span> = spans
            .iter()
            .map(|(text, style)| Span::new(text, *style))
            .collect();
        rows.push(truncate(&spans, width, pool));
    }
    (footer_row, footer_start)
}

/// The last `count` lines of a body, skipping an empty piece after a
/// final line feed, and how many lines come before them.
fn tail(text: &str, count: usize) -> (usize, std::str::Split<'_, char>) {
    let text = text.strip_suffix('\n').unwrap_or(text);
    if text.is_empty() {
        let mut empty = "".split('\n');
        empty.next();
        return (0, empty);
    }
    let lines = text.bytes().filter(|&byte| byte == b'\n').count() + 1;
    let skip = lines.saturating_sub(count);
    let start = if skip == 0 {
        0
    } else {
        text.match_indices('\n')
            .nth(skip - 1)
            .map_or(0, |(at, _)| at + 1)
    };
    (skip, text[start..].split('\n'))
}

/// `… 1 more line`, `… 1,240 more lines`.
fn fold(count: usize) -> String {
    let mut text = String::from("… ");
    push_grouped(&mut text, count);
    text.push_str(if count == 1 {
        " more line"
    } else {
        " more lines"
    });
    text
}

/// Writes what turns the `shown` live region into `next`, starting and
/// ending at the region's first cell. Returns whether it wrote anything.
fn paint(out: &mut Vec<u8>, shown: &[Row], next: &[Row], size: Size, caps: Capabilities) -> bool {
    let start = out.len();
    let mut pen = Pen {
        out,
        row: 0,
        column: Some(0),
        style: Style::PLAIN,
        // Rows of the live region on screen; the first is where the
        // cursor rests.
        existing: shown.len().max(1),
        cols: usize::from(size.cols),
        caps,
    };
    let mut runs = Vec::new();
    for (index, row) in next.iter().enumerate() {
        let old = shown.get(index);
        changed(old, row, &mut runs);
        let erase = old.is_some_and(|old| old.width() > row.width());
        if runs.is_empty() && !erase && index < pen.existing {
            continue;
        }
        pen.move_to_row(index);
        for &(from, to) in &runs {
            pen.move_to_column(from);
            for column in from..to {
                let (text, width, style) = row.cell(column);
                if width > 0 {
                    pen.text(text, width, style);
                }
            }
        }
        if erase {
            pen.move_to_column(row.width());
            pen.erase(b"\x1b[K");
        }
    }
    if next.len() < shown.len() {
        pen.move_to_row(next.len());
        pen.move_to_column(0);
        pen.erase(b"\x1b[J");
    }
    if pen.out.len() == start {
        return false;
    }
    pen.set_style(Style::PLAIN);
    pen.move_to_row(0);
    pen.move_to_column(0);
    true
}

/// The column ranges of `row` that differ from `old`, each starting and
/// ending on a cluster boundary.
fn changed(old: Option<&Row>, row: &Row, runs: &mut Vec<(usize, usize)>) {
    runs.clear();
    let same = |column: usize| old.is_some_and(|old| old.same_cell(row, column));
    let width = row.width();
    let mut column = 0;
    while column < width {
        if same(column) {
            column += 1;
            continue;
        }
        let mut from = column;
        if row.cell(from).1 == 0 {
            from -= 1;
        }
        let mut to = column + 1;
        loop {
            if to < width && row.cell(to).1 == 0 {
                to += 1;
            } else if let Some(next) = (to..(to + GAP).min(width)).find(|&column| !same(column)) {
                to = next + 1;
            } else {
                break;
            }
        }
        runs.push((from, to));
        column = to;
    }
}

/// Tracks the cursor and style while painting.
struct Pen<'a> {
    out: &'a mut Vec<u8>,
    row: usize,
    /// None when the cursor's column is unknown, after the last column.
    column: Option<usize>,
    style: Style,
    existing: usize,
    cols: usize,
    caps: Capabilities,
}

impl Pen<'_> {
    fn move_to_row(&mut self, row: usize) {
        if row >= self.existing {
            self.move_to_row(self.existing - 1);
            // No style stays set across a line end.
            self.set_style(Style::PLAIN);
            while self.existing <= row {
                // A new row below the region, scrolling if at the bottom.
                self.out.extend_from_slice(b"\r\n");
                self.existing += 1;
                self.row += 1;
                self.column = Some(0);
            }
            return;
        }
        if row < self.row {
            csi(self.out, self.row - row, b'A');
        } else if row > self.row {
            csi(self.out, row - self.row, b'B');
        }
        self.row = row;
    }

    fn move_to_column(&mut self, column: usize) {
        if self.column == Some(column) {
            return;
        }
        if column == 0 {
            self.out.push(b'\r');
        } else {
            csi(self.out, column + 1, b'G');
        }
        self.column = Some(column);
    }

    fn text(&mut self, text: &str, width: usize, style: Style) {
        self.set_style(style.limit(self.caps.colours));
        self.out.extend_from_slice(text.as_bytes());
        let column = self.column.map(|column| column + width);
        self.column = column.filter(|&column| column < self.cols);
    }

    fn set_style(&mut self, style: Style) {
        if style != self.style {
            sgr(self.out, style);
            self.style = style;
        }
    }

    /// Erases with the default background.
    fn erase(&mut self, sequence: &[u8]) {
        self.set_style(Style::PLAIN);
        self.out.extend_from_slice(sequence);
    }
}

/// Moves the cursor between two cells of the live region, both on rows
/// the terminal shows.
fn travel(out: &mut Vec<u8>, from: (usize, usize), to: (usize, usize)) {
    if to.0 < from.0 {
        csi(out, from.0 - to.0, b'A');
    } else if to.0 > from.0 {
        csi(out, to.0 - from.0, b'B');
    }
    if to.1 != from.1 {
        if to.1 == 0 {
            out.push(b'\r');
        } else {
            csi(out, to.1 + 1, b'G');
        }
    }
}

/// Writes `CSI n x`, leaving out a count of one.
fn csi(out: &mut Vec<u8>, count: usize, command: u8) {
    out.extend_from_slice(b"\x1b[");
    if count != 1 {
        out.extend_from_slice(count.to_string().as_bytes());
    }
    out.push(command);
}
