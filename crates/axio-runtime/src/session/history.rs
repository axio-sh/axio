//! The conversation a log holds. Records form a tree through their parent
//! links; the active branch is the chain of parents from the last record.
//! It is rebuilt here in one pass as the conversation the next turn
//! continues, with each compaction recorded on the branch applied where
//! it was recorded.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use axio_core::{Entry, History, Item, Kind, Status, Stop};

use super::{Body, Log, Reasoning, Record};
use crate::background;
use crate::files::{self, Digest, Seen};
use crate::usage::Totals;

/// What the model is told about a call whose result the log lacks.
pub const SETTLED: &str = "Axio stopped while this call was running, so its outcome is unknown \
                           and it may have partly run. It was not run again.";

/// The active branch of a log.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct Branch {
    /// The conversation as the model sees it, each entry marked with the
    /// sequence number of its record. A compaction replaces the entries
    /// before its boundary with its summary, keeping every prompt and
    /// final answer. A tool call the log has no result for is answered as
    /// interrupted, so every call is followed by its result and the
    /// conversation can be sent again.
    pub history: History,
    /// Where each prompt of the branch is in the log, oldest first.
    /// Compaction keeps every prompt, so the n-th names the n-th prompt
    /// of `history`.
    pub prompts: Vec<Point>,
    /// How the latest turn ended.
    pub ending: Ending,
    /// Records on the branch this version cannot interpret, written by a
    /// newer Axio.
    pub unknown: usize,
    /// The latest reasoning level the branch records, or the default when
    /// it records none.
    pub reasoning: Reasoning,
    /// What the model last saw of each file on the branch, as its file
    /// calls recorded it when the branch was rebuilt, sorted by path: the
    /// change ledger a resumed session or a branch starts with.
    pub seen: Vec<Seen>,
    /// The highest number of a background handle any result of the log
    /// names as started, on every branch, or 0 for none. The session's
    /// next handles count on from it, so a handle the model saw in an
    /// earlier run or on another branch never names a new command.
    pub background: u64,
    /// The calls of the latest turn that may have partly run.
    uncertain: Vec<Item>,
    /// Results the latest turn lacks in the log, which
    /// [`Writer::settle`](super::Writer::settle) records.
    pub(super) missing: Vec<Item>,
}

/// A prompt record and the record it follows. A branch that starts before
/// this prompt follows `parent`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Point {
    pub seq: u64,
    pub parent: u64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum Ending {
    /// The branch has no turns.
    #[default]
    Empty,
    /// The latest turn ended with the model's answer.
    Finished,
    /// The latest turn stopped early for this reason.
    Stopped(Stop),
    /// The log ends inside the latest turn: Axio exited before it ended.
    Unfinished,
}

impl Branch {
    /// The tool calls of the latest turn, as the log holds them, that may
    /// have partly run: their result is interrupted, or was missing from
    /// the log. A later compaction does not hide them.
    pub fn uncertain(&self) -> impl Iterator<Item = &Item> {
        self.uncertain.iter()
    }
}

impl Log {
    /// Usage and cost summed over every reply the log records, on every
    /// branch: spending is not undone by going back.
    pub fn spent(&self) -> Totals {
        let mut totals = Totals::default();
        for record in &self.records {
            if let Body::Usage(spent) = &record.body {
                totals.add(spent);
            }
        }
        totals
    }

    /// The active branch: the chain of parents from the last record.
    pub fn branch(&self) -> Branch {
        self.branch_from(self.records.len() as u64)
    }

    /// The branch that ends at record `leaf`.
    pub fn branch_from(&self, leaf: u64) -> Branch {
        let mut chain = Vec::new();
        let mut next = Some(leaf);
        // Parents always name earlier records, so this ends.
        while let Some(seq) = next.filter(|&seq| seq > 0) {
            let Some(record) = self.records.get(seq as usize - 1) else {
                break;
            };
            chain.push(record);
            next = record.parent;
        }
        chain.reverse();
        let mut branch = project(&chain);
        branch.background = self.background();
        branch
    }

    fn background(&self) -> u64 {
        self.records
            .iter()
            .filter_map(|record| match &record.body {
                Body::Item(
                    Item::ToolResult {
                        status: Status::Done,
                        output,
                        ..
                    },
                    _,
                ) => background::started(output),
                _ => None,
            })
            .max()
            .unwrap_or(0)
    }
}

fn project(chain: &[&Record]) -> Branch {
    let mut branch = Branch::default();
    let mut stop = None;
    // Where the latest turn's records start in the chain.
    let mut latest = chain.len();
    let mut reads = Reads::default();
    for (index, record) in chain.iter().enumerate() {
        if let Body::Item(item, seen) = &record.body {
            reads.track(item, seen.as_ref());
        }
        match &record.body {
            Body::Prompt { text } => {
                close(&mut branch.history);
                branch.history.push(record.seq, Entry::Prompt(text.clone()));
                branch.prompts.push(Point {
                    seq: record.seq,
                    parent: record.parent.unwrap_or(0),
                });
                latest = index + 1;
                stop = None;
            }
            Body::Item(item, _) if !branch.prompts.is_empty() => {
                branch.history.push(record.seq, Entry::Item(item.clone()));
            }
            Body::Item(..) | Body::Unknown { .. } => branch.unknown += 1,
            Body::Interrupted(reason) => stop = Some(*reason),
            Body::Compaction(checkpoint) => {
                let cut = branch.history.cut_at(checkpoint.boundary);
                branch
                    .history
                    .compact(cut, record.seq, checkpoint.summary.clone());
            }
            Body::Reasoning(reasoning) => branch.reasoning = *reasoning,
            Body::Instructions(_) | Body::Usage(_) | Body::Commit => {}
        }
    }
    branch.missing = close(&mut branch.history);
    branch.seen = reads.seen();
    let turn = chain.get(latest..).unwrap_or_default();
    branch.uncertain = uncertain(turn);
    let last = turn.iter().rev().find_map(|record| match &record.body {
        Body::Item(item, _) => Some(item.kind()),
        _ => None,
    });
    branch.ending = match (branch.prompts.is_empty(), stop) {
        (true, _) => Ending::Empty,
        (false, Some(stop)) => Ending::Stopped(stop),
        (false, None) if !branch.missing.is_empty() => Ending::Unfinished,
        (false, None) => match last {
            Some(Kind::Message | Kind::Reasoning) => Ending::Finished,
            _ => Ending::Unfinished,
        },
    };
    branch
}

/// What the model last saw of each file along a chain, as the change
/// ledger held it. Each `done` result of a file call records the file the
/// call read or changed, in the order the calls ran.
#[derive(Default)]
struct Reads<'a> {
    seen: HashMap<&'a Path, Digest>,
    /// The tool each call on the chain called, by call id.
    tools: HashMap<&'a str, &'a str>,
}

impl<'a> Reads<'a> {
    fn track(&mut self, item: &'a Item, seen: Option<&'a Seen>) {
        match (item, seen) {
            (Item::ToolCall { call_id, name, .. }, _) => {
                self.tools.insert(call_id, name);
            }
            (
                Item::ToolResult {
                    status: Status::Done,
                    ..
                },
                Some(seen),
            ) => {
                self.seen.insert(&seen.path, seen.digest);
            }
            // A file call that records nothing, as an earlier Axio writes
            // them, leaves what the model last saw unknown, so nothing
            // recorded before it counts.
            (
                Item::ToolResult {
                    call_id,
                    status: Status::Done,
                    ..
                },
                None,
            ) if self
                .tools
                .get(call_id.as_str())
                .is_some_and(|name| [files::READ, files::EDIT, files::WRITE].contains(name)) =>
            {
                self.seen.clear();
            }
            _ => {}
        }
    }

    fn seen(self) -> Vec<Seen> {
        let mut seen: Vec<Seen> = self
            .seen
            .into_iter()
            .map(|(path, digest)| Seen {
                path: path.to_owned(),
                digest,
            })
            .collect();
        seen.sort_by(|a, b| a.path.cmp(&b.path));
        seen
    }
}

/// Answers each call of the latest turn of `history` that has no result,
/// and returns the answers. A compaction may have replaced a call of that
/// turn, and then it needs none. Each answer takes the latest entry's
/// mark: it has no record of its own until it is settled.
fn close(history: &mut History) -> Vec<Item> {
    let entries = history.entries();
    let start = entries
        .iter()
        .rposition(|entry| matches!(entry, Entry::Prompt(_)))
        .map_or(entries.len(), |index| index + 1);
    let turn = &entries[start..];
    let answered: HashSet<&str> = turn
        .iter()
        .filter_map(|entry| match entry {
            Entry::Item(Item::ToolResult { call_id, .. }) => Some(call_id.as_str()),
            _ => None,
        })
        .collect();
    let missing: Vec<Item> = turn
        .iter()
        .filter_map(|entry| match entry {
            Entry::Item(Item::ToolCall { call_id, .. }) if !answered.contains(call_id.as_str()) => {
                Some(Item::ToolResult {
                    call_id: call_id.clone(),
                    status: Status::Interrupted,
                    output: SETTLED.into(),
                })
            }
            _ => None,
        })
        .collect();
    let mark = history.marks().last().copied().unwrap_or(0);
    for item in &missing {
        history.push(mark, Entry::Item(item.clone()));
    }
    missing
}

/// The calls among the latest turn's records whose result is interrupted
/// or missing.
fn uncertain(turn: &[&Record]) -> Vec<Item> {
    let mut answered = HashSet::new();
    let mut interrupted = HashSet::new();
    for record in turn {
        if let Body::Item(
            Item::ToolResult {
                call_id, status, ..
            },
            _,
        ) = &record.body
        {
            answered.insert(call_id.as_str());
            if *status == Status::Interrupted {
                interrupted.insert(call_id.as_str());
            }
        }
    }
    turn.iter()
        .filter_map(|record| match &record.body {
            Body::Item(item @ Item::ToolCall { call_id, .. }, _)
                if interrupted.contains(call_id.as_str())
                    || !answered.contains(call_id.as_str()) =>
            {
                Some(item.clone())
            }
            _ => None,
        })
        .collect()
}
