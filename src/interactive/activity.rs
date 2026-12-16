//! Successful adjacent reads stay in one live row until a boundary.
use super::{BlockId, Outcome, Transcript};

#[derive(Clone, Copy, Debug)]
pub(super) enum Operation {
    Read(usize),
    Search,
}

#[derive(Default)]
pub(super) struct Group {
    id: Option<BlockId>,
    reads: usize,
    lines: usize,
    searches: usize,
}

impl Group {
    pub(super) fn push(&mut self, transcript: &mut Transcript, op: Operation, title: &str) {
        match op {
            Operation::Read(lines) => {
                self.reads += 1;
                self.lines += lines;
            }
            Operation::Search => self.searches += 1,
        }
        if let Some(id) = self.id {
            let mut parts = Vec::new();
            if self.reads > 0 {
                parts.push(format!(
                    "{} {} · {} {}",
                    self.reads,
                    if self.reads == 1 { "read" } else { "reads" },
                    self.lines,
                    if self.lines == 1 { "line" } else { "lines" }
                ));
            }
            if self.searches > 0 {
                parts.push(format!(
                    "{} {}",
                    self.searches,
                    if self.searches == 1 {
                        "search"
                    } else {
                        "searches"
                    }
                ));
            }
            transcript.set_title(id, &format!("{} · Ctrl+O details", parts.join(" · ")));
        } else {
            self.id = Some(transcript.output(title));
        }
    }

    pub(super) fn finish(&mut self, transcript: &mut Transcript) {
        if let Some(id) = self.id {
            transcript.finish(id, Outcome::Done);
            *self = Self::default();
        }
    }
}
