use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use tokio::sync::Notify;

pub(crate) type Wake = dyn Fn() + Send + Sync;

/// A sticky cancellation signal. Clones share one state, so a signal
/// dispatcher, the caller and the I/O thread can each hold one.
#[derive(Clone, Default)]
pub struct Cancel(Arc<Inner>);

#[derive(Default)]
struct Inner {
    cancelled: AtomicBool,
    notify: Notify,
    wakes: Mutex<Vec<Weak<Wake>>>,
}

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Request cancellation from any thread. Later calls do nothing. It
    /// takes a lock, so call it from a dispatcher thread, never from inside
    /// a signal handler.
    pub fn cancel(&self) {
        if self.0.cancelled.swap(true, Ordering::SeqCst) {
            return;
        }
        self.0.notify.notify_waiters();
        let wakes = std::mem::take(&mut *self.0.wakes.lock().unwrap());
        for wake in wakes.iter().filter_map(Weak::upgrade) {
            wake();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    pub(crate) async fn cancelled(&self) {
        // Enable the waiter before reading the flag, so a cancellation that
        // lands between the two still wakes it.
        let mut notified = pin!(self.0.notify.notified());
        notified.as_mut().enable();
        if !self.is_cancelled() {
            notified.await;
        }
    }

    /// Run `wake` on cancellation for as long as the caller keeps it alive.
    /// Returns false, without registering, if cancellation already happened.
    pub(crate) fn register(&self, wake: &Arc<Wake>) -> bool {
        let mut wakes = self.0.wakes.lock().unwrap();
        if self.is_cancelled() {
            return false;
        }
        wakes.retain(|wake| wake.strong_count() > 0);
        wakes.push(Arc::downgrade(wake));
        true
    }
}
