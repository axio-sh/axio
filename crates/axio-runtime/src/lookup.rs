//! Name lookup through the platform resolver.
//!
//! The system resolver call cannot be interrupted on every platform, so each
//! lookup runs on a thread of its own. Cancellation discards the answer at
//! once. The thread ends when the resolver returns, and shutdown joins it
//! with a bounded wait, handing back any thread still inside the resolver.

use std::io;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use tokio::sync::oneshot;

pub(crate) type Resolve = Arc<dyn Fn(&str, u16) -> io::Result<Vec<SocketAddr>> + Send + Sync>;
pub(crate) type Answer = oneshot::Receiver<io::Result<Vec<SocketAddr>>>;

pub(crate) fn system() -> Resolve {
    Arc::new(|host, port| Ok((host, port).to_socket_addrs()?.collect()))
}

#[derive(Default)]
pub(crate) struct Lookups {
    threads: Mutex<Vec<JoinHandle<()>>>,
    running: Mutex<usize>,
    idle: Condvar,
}

struct Running(Arc<Lookups>);

impl Drop for Running {
    fn drop(&mut self) {
        let mut running = self.0.running.lock().unwrap();
        *running -= 1;
        if *running == 0 {
            self.0.idle.notify_all();
        }
    }
}

impl Lookups {
    pub(crate) fn start(
        self: &Arc<Self>,
        resolve: &Resolve,
        host: &str,
        port: u16,
    ) -> io::Result<Answer> {
        let (sender, answer) = oneshot::channel();
        *self.running.lock().unwrap() += 1;
        let running = Running(self.clone());
        let (resolve, host) = (resolve.clone(), host.to_owned());
        let thread = thread::Builder::new()
            .name("axio-lookup".into())
            .spawn(move || {
                let _running = running;
                let _ = sender.send(resolve(&host, port));
            })?;
        let mut threads = self.threads.lock().unwrap();
        // Join lookups that already returned so a long-lived process keeps
        // no finished threads.
        for done in threads.extract_if(.., |thread| thread.is_finished()) {
            let _ = done.join();
        }
        threads.push(thread);
        Ok(answer)
    }

    /// Lookups still inside the resolver.
    #[cfg(test)]
    pub(crate) fn running(&self) -> usize {
        *self.running.lock().unwrap()
    }

    /// Join every lookup thread, waiting until `deadline` for those still
    /// inside the resolver. Returns the threads that did not finish.
    pub(crate) fn join(&self, deadline: Instant) -> Vec<JoinHandle<()>> {
        let running = self.running.lock().unwrap();
        let wait = deadline.saturating_duration_since(Instant::now());
        let (running, _) = self
            .idle
            .wait_timeout_while(running, wait, |running| *running > 0)
            .unwrap();
        let all_returned = *running == 0;
        drop(running);
        let mut lingering = Vec::new();
        for thread in std::mem::take(&mut *self.threads.lock().unwrap()) {
            // A thread that has returned from the resolver only has to exit.
            if all_returned || thread.is_finished() {
                let _ = thread.join();
            } else {
                lingering.push(thread);
            }
        }
        lingering
    }
}
