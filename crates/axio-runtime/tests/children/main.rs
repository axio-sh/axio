//! Tests that start child processes, in a test binary of their own. A
//! child holds copies of the parent's file descriptors between fork and
//! exec, so starting children alongside the session store's tests could
//! briefly share a session's lock with them.

mod background;
mod common;
mod door;
mod shell;
#[cfg(unix)]
mod watcher;
