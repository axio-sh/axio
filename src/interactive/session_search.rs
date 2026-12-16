//! Explicit inspection of the recorded branch, including pre-compaction items.
use super::{Backend, Job, Log, Message, Session, Store, wording};
use axio_core::Item;
use axio_runtime::session::Body;
use std::sync::{Weak, mpsc::Sender};

pub(super) struct Request {
    pub token: Weak<()>,
    pub query: String,
}

#[derive(Default)]
pub(super) struct Results {
    pub count: usize,
    pub note: Option<&'static str>,
    entries: Vec<Entry>,
}

struct Entry {
    first: usize,
    kind: &'static str,
    text: String,
}

impl Results {
    pub fn selected(&self, index: usize) -> Option<(&str, &str, usize)> {
        let end = self.entries.partition_point(|e| e.first <= index);
        let entry = self.entries.get(end.checked_sub(1)?)?;
        Some((entry.kind, &entry.text, index - entry.first))
    }
}

impl Request {
    pub fn run(self, store: &Store, id: &str, head: u64, sender: &Sender<Message>) {
        if self.token.strong_count() == 0 {
            return;
        }
        let results = self.find(store, id, head).unwrap_or(Results {
            note: Some("Could not read the recorded branch."),
            ..Results::default()
        });
        let _ = sender.send(Message::Matches(self.token, results));
    }

    fn find(&self, store: &Store, id: &str, mut head: u64) -> Option<Results> {
        let log = store.read(id).ok()?;
        let mut chain = Vec::new();
        while head != 0 {
            let record = log.records.get(head as usize - 1)?;
            chain.push(&record.body);
            head = record.parent.unwrap_or(0);
        }
        let mut results = Results::default();
        for body in chain.into_iter().rev() {
            if self.token.strong_count() == 0 {
                return None;
            }
            let action;
            let (kind, text) = match body {
                Body::Prompt { text, .. } | Body::Item(Item::Steer { text }, _) => ("Prompt", text),
                Body::Item(Item::Message { text }, _) => ("Reply", text),
                Body::Item(Item::ToolResult { output, .. }, _) => ("Result", output),
                Body::Item(
                    Item::ToolCall {
                        call_id,
                        name,
                        arguments,
                    },
                    _,
                ) => {
                    action = wording::action(&wording::Call::new(call_id, name, arguments));
                    ("Call", &action)
                }
                _ => continue,
            };
            let text = axio_term::sanitize(text).replace('\t', "    ");
            let hits = axio_term::match_ranges(&text, &self.query).len();
            if hits > 0 {
                results.entries.push(Entry {
                    first: results.count,
                    kind,
                    text,
                });
                results.count += hits;
            }
        }
        Some(results)
    }
}

impl Session {
    pub(super) fn search_session(&self, request: Request) {
        let token = request.token.clone();
        let note = match &self.backend {
            _ if self.turn.is_some() => Some("Search recorded history when the turn finishes."),
            Backend::Started { jobs, .. } => {
                if jobs.send(Job::Search(request)).is_ok() {
                    return;
                }
                Some("Session closed.")
            }
            Backend::Ready(model) => {
                if let Log::Continue { store, writer, .. } = &model.log {
                    // Reading a resumed log must not start a turn or write instructions.
                    let store = store.clone();
                    let sender = self.sender.clone();
                    let id = writer.id().to_owned();
                    let head = writer.head();
                    if std::thread::Builder::new()
                        .name("axio-session-search".into())
                        .spawn(move || request.run(&store, &id, head, &sender))
                        .is_ok()
                    {
                        return;
                    }
                    Some("Could not start session search.")
                } else {
                    None
                }
            }
            _ => None,
        };
        let _ = self.sender.send(Message::Matches(
            token,
            Results {
                note,
                ..Results::default()
            },
        ));
    }
}
