//! A bounded copy of a child's output that keeps its start and its end.

use std::collections::VecDeque;

/// Caps on the output kept from a child, each split evenly between the
/// start and the end of the output. Memory stays within them however much
/// the child writes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub bytes: usize,
    pub lines: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            bytes: 32 * 1024,
            lines: 1000,
        }
    }
}

/// Receives the whole output of a child whose output is cut, for a caller
/// that keeps it outside memory. Nothing reaches it while the output fits
/// within its limits.
pub trait Keep: Send {
    /// The next bytes of the output, in order from its first byte. Called
    /// on the I/O thread while the child runs, so it must not block for
    /// long.
    fn write(&mut self, bytes: &[u8]);

    /// Ends the copy, on the caller's thread, and says where it went.
    fn finish(self: Box<Self>) -> Kept;
}

/// What became of the whole output of a cut result.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Kept {
    /// Saved under `handle`: `bytes` from its start, which is all of it
    /// when `complete`.
    Saved {
        handle: String,
        bytes: u64,
        complete: bool,
    },
    /// Not saved, for this reason.
    Failed(String),
}

/// What a child wrote to standard output and standard error, in the order
/// it was read, cut in the middle when it is longer than its limits.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Output {
    head: Vec<u8>,
    tail: Vec<u8>,
    omitted_bytes: u64,
    omitted_lines: u64,
}

impl Output {
    /// The start of the output, or all of it when nothing was cut.
    pub fn head(&self) -> &[u8] {
        &self.head
    }

    /// The end of the output after the cut. Empty when nothing was cut.
    pub fn tail(&self) -> &[u8] {
        &self.tail
    }

    /// Bytes cut from the middle.
    pub fn omitted_bytes(&self) -> u64 {
        self.omitted_bytes
    }

    /// Line breaks among the bytes cut from the middle.
    pub fn omitted_lines(&self) -> u64 {
        self.omitted_lines
    }

    pub fn is_cut(&self) -> bool {
        self.omitted_bytes > 0
    }

    pub fn is_empty(&self) -> bool {
        self.head.is_empty() && self.tail.is_empty()
    }
}

/// Keeps the first half of each limit as the output arrives and a ring of
/// the last bytes after that, so memory stays within the limits.
pub(crate) struct Capture {
    head_bytes: usize,
    head_lines: usize,
    tail_bytes: usize,
    tail_lines: usize,
    head: Vec<u8>,
    head_breaks: usize,
    head_full: bool,
    tail: VecDeque<u8>,
    total: u64,
    breaks: u64,
    keep: Option<Box<dyn Keep>>,
    /// Every byte so far, until the output is longer than the byte limit
    /// and goes to the keeper as it arrives. Output under the byte limit
    /// can still be cut by the line limit, and then goes to the keeper at
    /// the end.
    early: Vec<u8>,
    /// The keeper has had everything so far.
    keeping: bool,
    /// The output since the last [`Capture::take_fresh`], within the same
    /// limits, for a background child that is read as it runs.
    fresh: Option<Box<Capture>>,
}

impl Capture {
    pub(crate) fn new(limits: Limits) -> Capture {
        let head_bytes = limits.bytes / 2;
        let head_lines = limits.lines / 2;
        Capture {
            head_bytes,
            head_lines,
            tail_bytes: limits.bytes - head_bytes,
            tail_lines: limits.lines - head_lines,
            head: Vec::new(),
            head_breaks: 0,
            head_full: head_bytes == 0 || head_lines == 0,
            tail: VecDeque::new(),
            total: 0,
            breaks: 0,
            keep: None,
            early: Vec::new(),
            keeping: false,
            fresh: None,
        }
    }

    /// A capture that also holds the output since it was last taken.
    pub(crate) fn tracking(self, limits: Limits) -> Capture {
        Capture {
            fresh: Some(Box::new(Capture::new(limits))),
            ..self
        }
    }

    /// The output since the last call, cut in the middle like any output
    /// when it is longer than the limits. Empty for a capture that does
    /// not track it.
    pub(crate) fn take_fresh(&mut self) -> Output {
        match &mut self.fresh {
            Some(fresh) => {
                let limits = Limits {
                    bytes: fresh.head_bytes + fresh.tail_bytes,
                    lines: fresh.head_lines + fresh.tail_lines,
                };
                std::mem::replace(&mut **fresh, Capture::new(limits)).output()
            }
            None => Output::default(),
        }
    }

    /// Whether output arrived since the last [`Capture::take_fresh`].
    pub(crate) fn has_fresh(&self) -> bool {
        self.fresh.as_ref().is_some_and(|fresh| fresh.total > 0)
    }

    /// A capture that hands the whole output to `keep` once it is cut.
    pub(crate) fn keeping(limits: Limits, keep: Box<dyn Keep>) -> Capture {
        Capture {
            keep: Some(keep),
            ..Capture::new(limits)
        }
    }

    /// The keeper, once the output so far is cut and it holds all of it;
    /// `None` when nothing was cut. Later output is not kept.
    pub(crate) fn take_keep(&mut self) -> Option<Box<dyn Keep>> {
        let mut keep = self.keep.take()?;
        let early = std::mem::take(&mut self.early);
        if !self.keeping {
            if !self.output().is_cut() {
                return None;
            }
            keep.write(&early);
            self.keeping = true;
        }
        Some(keep)
    }

    pub(crate) fn push(&mut self, mut data: &[u8]) {
        if let Some(fresh) = &mut self.fresh {
            fresh.push(data);
        }
        self.total += data.len() as u64;
        if let Some(keep) = &mut self.keep {
            if self.keeping {
                keep.write(data);
            } else {
                self.early.extend_from_slice(data);
                if self.early.len() > self.head_bytes + self.tail_bytes {
                    keep.write(&self.early);
                    self.early = Vec::new();
                    self.keeping = true;
                }
            }
        }
        self.breaks += breaks(data) as u64;
        if !self.head_full {
            let mut take = data.len().min(self.head_bytes - self.head.len());
            // Stop after the line break that reaches the line cap.
            let left = self.head_lines - self.head_breaks;
            if let Some(end) = data[..take]
                .iter()
                .enumerate()
                .filter(|(_, byte)| **byte == b'\n')
                .nth(left - 1)
                .map(|(index, _)| index + 1)
            {
                take = end;
            }
            let (taken, rest) = data.split_at(take);
            self.head.extend_from_slice(taken);
            self.head_breaks += breaks(taken);
            self.head_full =
                self.head.len() == self.head_bytes || self.head_breaks == self.head_lines;
            data = rest;
        }
        if data.len() >= self.tail_bytes {
            self.tail.clear();
            self.tail.extend(&data[data.len() - self.tail_bytes..]);
        } else {
            let excess = (self.tail.len() + data.len()).saturating_sub(self.tail_bytes);
            self.tail.drain(..excess);
            self.tail.extend(data);
        }
    }

    pub(crate) fn output(&self) -> Output {
        let mut head = self.head.clone();
        let mut tail: Vec<u8> = self.tail.iter().copied().collect();
        tail.drain(..line_start(&tail, self.tail_lines));
        if (head.len() + tail.len()) as u64 == self.total {
            head.append(&mut tail);
            return Output {
                head,
                ..Output::default()
            };
        }
        // Something was cut, so neither end may keep part of a character.
        head.truncate(whole_characters(&head));
        let split = tail
            .iter()
            .take(3)
            .take_while(|byte| **byte & 0xC0 == 0x80)
            .count();
        tail.drain(..split);
        let kept = (head.len() + tail.len()) as u64;
        let kept_breaks = (breaks(&head) + breaks(&tail)) as u64;
        Output {
            omitted_bytes: self.total - kept,
            omitted_lines: self.breaks - kept_breaks,
            head,
            tail,
        }
    }

    /// Every byte pushed so far, kept or not.
    pub(crate) fn written(&self) -> u64 {
        self.total
    }

    /// Replaces `out` with at most the last `max` bytes kept. Once the
    /// middle has been cut, only the end counts, since the start no
    /// longer leads into it. They may begin inside a line or a character.
    pub(crate) fn recent(&self, max: usize, out: &mut Vec<u8>) {
        out.clear();
        let from_tail = self.tail.len().min(max);
        let contiguous = (self.head.len() + self.tail.len()) as u64 == self.total;
        if contiguous && from_tail < max {
            let from_head = (max - from_tail).min(self.head.len());
            out.extend_from_slice(&self.head[self.head.len() - from_head..]);
        }
        out.extend(self.tail.range(self.tail.len() - from_tail..));
    }

    #[cfg(test)]
    pub(crate) fn retained(&self) -> usize {
        self.head.len() + self.tail.len() + self.early.len()
    }
}

fn breaks(bytes: &[u8]) -> usize {
    bytes.iter().filter(|byte| **byte == b'\n').count()
}

/// Where the last `lines` lines of `bytes` start. A final line break ends
/// the last line rather than starting another.
fn line_start(bytes: &[u8], lines: usize) -> usize {
    if lines == 0 {
        return bytes.len();
    }
    let body = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    body.iter()
        .enumerate()
        .rev()
        .filter(|(_, byte)| **byte == b'\n')
        .nth(lines - 1)
        .map_or(0, |(index, _)| index + 1)
}

/// The length of `bytes` without a UTF-8 sequence cut short at its end.
fn whole_characters(bytes: &[u8]) -> usize {
    for back in 1..=bytes.len().min(4) {
        let byte = bytes[bytes.len() - back];
        if byte & 0xC0 != 0x80 {
            let width = match byte {
                0xC0..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF7 => 4,
                _ => 1,
            };
            return if back < width {
                bytes.len() - back
            } else {
                bytes.len()
            };
        }
    }
    bytes.len()
}
