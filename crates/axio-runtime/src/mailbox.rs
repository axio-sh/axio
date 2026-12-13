//! The handoff between an exchange on the I/O thread and its caller. It
//! holds one item, so a slow reader holds back the connection.

use std::pin::pin;
use std::sync::{Arc, Condvar, Mutex};

use hyper::HeaderMap;
use hyper::body::Bytes;
use tokio::sync::Notify;

use crate::{Cancel, Error, Kind, Phase};

pub(crate) enum Item {
    Head(u16, HeaderMap),
    Data(Bytes),
}

struct Slot {
    item: Option<Item>,
    end: Option<Result<(), Error>>,
    producer_gone: bool,
    phase: Phase,
}

pub(crate) struct Mailbox {
    slot: Mutex<Slot>,
    changed: Condvar,
    taken: Notify,
}

impl Default for Mailbox {
    fn default() -> Self {
        Self {
            slot: Mutex::new(Slot {
                item: None,
                end: None,
                producer_gone: false,
                phase: Phase::Lookup,
            }),
            changed: Condvar::new(),
            taken: Notify::new(),
        }
    }
}

impl Mailbox {
    /// Block until an item, the end, cancellation or the I/O thread stopping.
    /// A cancellation is reported before any item still waiting here.
    pub(crate) fn take(&self, cancel: &Cancel) -> Result<Option<Item>, Error> {
        let mut slot = self.slot.lock().unwrap();
        loop {
            if cancel.is_cancelled() {
                return Err(Error::new(Kind::Cancelled, Some(slot.phase), "by request"));
            }
            if let Some(item) = slot.item.take() {
                self.taken.notify_one();
                return Ok(Some(item));
            }
            if let Some(end) = &slot.end {
                return end.clone().map(|()| None);
            }
            if slot.producer_gone {
                return Err(Error::new(
                    Kind::Closed,
                    Some(slot.phase),
                    "the exchange was stopped",
                ));
            }
            slot = self.changed.wait(slot).unwrap();
        }
    }

    /// Wake a blocked `take` so it can observe cancellation.
    pub(crate) fn wake(&self) {
        let _slot = self.slot.lock().unwrap();
        self.changed.notify_all();
    }
}

/// The I/O side of a mailbox. Dropping it without `finish`, as when the
/// I/O thread aborts the exchange, reports that the exchange stopped.
pub(crate) struct Producer(pub(crate) Arc<Mailbox>);

impl Producer {
    pub(crate) fn enter(&self, phase: Phase) {
        self.0.slot.lock().unwrap().phase = phase;
    }

    /// Wait until the caller has taken the previous item.
    pub(crate) async fn put(&self, item: Item) {
        let mut item = Some(item);
        loop {
            let mut taken = pin!(self.0.taken.notified());
            taken.as_mut().enable();
            {
                let mut slot = self.0.slot.lock().unwrap();
                if slot.item.is_none() {
                    slot.item = item.take();
                    self.0.changed.notify_all();
                    return;
                }
            }
            taken.await;
        }
    }

    pub(crate) fn finish(&self, end: Result<(), Error>) {
        let mut slot = self.0.slot.lock().unwrap();
        slot.end.get_or_insert(end);
        self.0.changed.notify_all();
    }
}

impl Drop for Producer {
    fn drop(&mut self) {
        let mut slot = self.0.slot.lock().unwrap();
        slot.producer_gone = true;
        self.0.changed.notify_all();
    }
}
