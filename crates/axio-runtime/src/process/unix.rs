//! Each child leads a new session, so it and everything it starts share a
//! process group of its own and have no controlling terminal. A command
//! that tries to prompt on the terminal fails instead of stopping, and
//! cannot write over Axio's display.
//!
//! The I/O thread ends each group itself. If Axio dies first, however it
//! dies, the [watcher](watcher) ends the groups instead. Each child
//! registers its group with the watcher before it runs its program.

use std::io;

use tokio::process::{Child, Command};

mod watcher;

pub(super) use watcher::Ticket;

pub(super) fn prepare(command: &mut Command) -> io::Result<Ticket> {
    let ticket = Ticket::new()?;
    let registration = ticket.registration();
    // SAFETY: the closure runs in the child between fork and exec and calls
    // only setsid, getpid and send, which are async-signal-safe. The
    // ticket keeps the socket it sends on open until after the spawn.
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            registration.send()
        });
    }
    Ok(ticket)
}

/// The child's process group, named by the child's process id.
///
/// The group id stays reserved while any member is alive, even after the
/// child itself has been reaped, so signals reach only this group. Once
/// the group is empty its id is reused only after the process ids wrap,
/// and the group is not signalled again once it is known to be empty.
/// The watcher forgets the group at that point too, or once the group has
/// been killed, after which nothing is left that a signal could end.
pub(super) struct Group {
    id: libc::pid_t,
    empty: bool,
    ticket: Option<Ticket>,
}

impl Group {
    pub(super) fn adopt(child: &Child, ticket: Ticket) -> io::Result<Group> {
        let id = child
            .id()
            .ok_or_else(|| io::Error::other("the child has no process id"))?;
        Ok(Group {
            id: libc::pid_t::try_from(id).map_err(io::Error::other)?,
            empty: false,
            ticket: Some(ticket),
        })
    }

    /// Sends `signal` to every member. False once no member is left.
    fn signal(&mut self, signal: libc::c_int) -> bool {
        if self.empty {
            return false;
        }
        // SAFETY: killpg only sends a signal.
        if unsafe { libc::killpg(self.id, signal) } == 0 {
            return true;
        }
        // EPERM means a member exists that Axio may not signal.
        if io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            self.empty = true;
            self.ticket = None;
        }
        !self.empty
    }

    /// Asks every member to stop, continuing stopped members so they can.
    pub(super) fn terminate(&mut self) {
        if self.signal(libc::SIGTERM) {
            self.signal(libc::SIGCONT);
        }
    }

    pub(super) fn kill(&mut self) {
        self.signal(libc::SIGKILL);
    }

    /// True once no member is left. Members that have exited but are not
    /// yet reaped still count.
    pub(super) fn is_empty(&mut self) -> bool {
        !self.signal(0)
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        // The ticket is dropped after this, so the watcher forgets the
        // group only once it has been killed.
        self.kill();
    }
}
