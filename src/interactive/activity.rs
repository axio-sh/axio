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

#[derive(Default)]
pub(super) struct Fold {
    pub calls: usize,
    started: Option<std::time::Instant>,
    summary: Option<(u64, String)>,
}

impl Fold {
    pub fn start(&mut self) {
        self.started = Some(std::time::Instant::now());
        self.summary = None;
    }

    pub fn finish(&mut self, text: String) {
        if let Some(start) = self.started.take()
            && !text.trim().is_empty()
        {
            self.summary = Some((start.elapsed().as_secs(), text));
        }
    }

    pub fn clear_summary(&mut self) {
        self.started = None;
        self.summary = None;
    }

    pub fn heading(&self, live_timers: bool) -> Option<String> {
        if let Some(start) = self.started {
            if !live_timers {
                return Some("Thinking".into());
            }
            return Some(format!("Thinking · {} s", start.elapsed().as_secs()));
        }
        self.summary
            .as_ref()
            .map(|(secs, _)| format!("Thought · {secs} s"))
    }

    pub fn preview(&self, width: usize, room: usize) -> Vec<String> {
        let mut rows: Vec<String> = Vec::new();
        let Some((_, text)) = &self.summary else {
            return rows;
        };
        for line in text.lines() {
            let mut rest = line;
            while !rest.is_empty() {
                if rows.len() == room {
                    if let Some(last) = rows.last_mut() {
                        let (part, _) = axio_term::split_at_width(last, width.saturating_sub(1));
                        *last = format!("{part}…");
                    }
                    return rows;
                }
                let (part, tail) = axio_term::split_at_width(rest, width);
                if part.is_empty() {
                    break;
                }
                rows.push(part.to_owned());
                rest = tail;
            }
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folded_summary_marks_the_cut_and_drops_discarded_content() {
        let mut fold = Fold::default();
        fold.start();
        assert!(fold.heading(true).unwrap().starts_with("Thinking · "));
        assert_eq!(fold.heading(false).as_deref(), Some("Thinking"));
        fold.finish("line\nmore\nlast".into());
        assert_eq!(fold.preview(10, 2), ["line", "more…"]);
        assert_eq!(fold.preview(4, 1), ["lin…"]);
        fold.clear_summary();
        assert!(fold.preview(10, 2).is_empty());
        assert!(fold.heading(true).is_none());
    }
}
