//! The conversation a log holds. Records form a tree through their parent
//! links; the active branch is the chain of parents from the last record,
//! and it is rebuilt here as the turns the next turn continues.

use std::collections::HashSet;

use axio_core::{Exchange, Item, Kind, Status, Stop};

use super::{Body, Log, Record};

/// What the model is told about a call whose result the log lacks.
pub const SETTLED: &str = "Axio stopped while this call was running, so its outcome is unknown \
                           and it may have partly run. It was not run again.";

/// The active branch of a log, as turns.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct History {
    /// Each turn's prompt and items, oldest first. A tool call the log has
    /// no result for is answered as interrupted, so every call is followed
    /// by its result and the conversation can be sent again.
    pub exchanges: Vec<Exchange>,
    /// Where each exchange's prompt is in the log.
    pub prompts: Vec<Point>,
    /// How the latest turn ended.
    pub ending: Ending,
    /// Records on the branch this version cannot interpret, written by a
    /// newer Axio.
    pub unknown: usize,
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

impl History {
    /// The tool calls of the latest turn that may have partly run: their
    /// result is interrupted, or was missing from the log.
    pub fn uncertain(&self) -> impl Iterator<Item = &Item> {
        let items = self.exchanges.last().map_or(&[][..], |last| &last.items);
        let interrupted: HashSet<&str> = items
            .iter()
            .filter_map(|item| match item {
                Item::ToolResult {
                    call_id,
                    status: Status::Interrupted,
                    ..
                } => Some(call_id.as_str()),
                _ => None,
            })
            .collect();
        items.iter().filter(move |item| {
            matches!(item, Item::ToolCall { call_id, .. } if interrupted.contains(call_id.as_str()))
        })
    }

    /// Keeps the first `turns` exchanges, as when a branch starts before
    /// the next one's prompt.
    pub fn truncate(&mut self, turns: usize) {
        if turns < self.exchanges.len() {
            self.exchanges.truncate(turns);
            self.prompts.truncate(turns);
            self.missing.clear();
            self.ending = if turns == 0 {
                Ending::Empty
            } else {
                Ending::Finished
            };
        }
    }
}

impl Log {
    /// The active branch: the chain of parents from the last record.
    pub fn history(&self) -> History {
        self.history_from(self.records.len() as u64)
    }

    /// The branch that ends at record `leaf`.
    pub fn history_from(&self, leaf: u64) -> History {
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
        project(&chain)
    }
}

fn project(chain: &[&Record]) -> History {
    let mut history = History::default();
    let mut stop = None;
    for record in chain {
        match &record.body {
            Body::Prompt { text } => {
                close(&mut history, false);
                history.exchanges.push(Exchange {
                    prompt: text.clone(),
                    items: Vec::new(),
                });
                history.prompts.push(Point {
                    seq: record.seq,
                    parent: record.parent.unwrap_or(0),
                });
                stop = None;
            }
            Body::Item(item) => match history.exchanges.last_mut() {
                Some(exchange) => exchange.items.push(item.clone()),
                None => history.unknown += 1,
            },
            Body::Interrupted(reason) => stop = Some(*reason),
            Body::Commit => {}
            Body::Unknown { .. } => history.unknown += 1,
        }
    }
    close(&mut history, true);
    history.ending = match (history.exchanges.last(), stop) {
        (None, _) => Ending::Empty,
        (Some(_), Some(stop)) => Ending::Stopped(stop),
        (Some(_), None) if !history.missing.is_empty() => Ending::Unfinished,
        (Some(last), None) => match last.items.last().map(Item::kind) {
            Some(Kind::Message | Kind::Reasoning) => Ending::Finished,
            _ => Ending::Unfinished,
        },
    };
    history
}

/// Answers each call of the latest exchange that has no result. For the
/// final exchange the answers are also kept to be recorded.
fn close(history: &mut History, last: bool) {
    let Some(exchange) = history.exchanges.last_mut() else {
        return;
    };
    let answered: HashSet<&str> = exchange
        .items
        .iter()
        .filter_map(|item| match item {
            Item::ToolResult { call_id, .. } => Some(call_id.as_str()),
            _ => None,
        })
        .collect();
    let missing: Vec<Item> = exchange
        .items
        .iter()
        .filter_map(|item| match item {
            Item::ToolCall { call_id, .. } if !answered.contains(call_id.as_str()) => {
                Some(Item::ToolResult {
                    call_id: call_id.clone(),
                    status: Status::Interrupted,
                    output: SETTLED.into(),
                })
            }
            _ => None,
        })
        .collect();
    exchange.items.extend(missing.iter().cloned());
    if last {
        history.missing = missing;
    }
}
