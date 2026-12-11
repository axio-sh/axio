//! A blocking duplex for the fake host and driver tests.

use crate::Conn;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::{Arc, Condvar, Mutex};

const CAPACITY: usize = 2 * axio_protocol::MAX_FRAME;

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    buffers: [VecDeque<u8>; 2],
    closed: bool,
}

struct End {
    shared: Arc<Shared>,
    side: usize,
}

impl End {
    fn shutdown(&self) {
        self.shared.state.lock().unwrap().closed = true;
        self.shared.changed.notify_all();
    }
}

impl Drop for End {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(Clone)]
pub struct Pipe(Arc<End>);

pub fn pipe() -> (Pipe, Pipe) {
    let shared = Arc::new(Shared {
        state: Mutex::new(State::default()),
        changed: Condvar::new(),
    });
    (
        Pipe(Arc::new(End {
            shared: Arc::clone(&shared),
            side: 0,
        })),
        Pipe(Arc::new(End { shared, side: 1 })),
    )
}

impl Read for Pipe {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let shared = &self.0.shared;
        let side = self.0.side;
        let state = shared.state.lock().unwrap();
        let mut state = shared
            .changed
            .wait_while(state, |state| {
                state.buffers[side].is_empty() && !state.closed
            })
            .unwrap();
        let source = &mut state.buffers[side];
        let count = source.len().min(bytes.len());
        for (byte, next) in bytes.iter_mut().zip(source.drain(..count)) {
            *byte = next;
        }
        Ok(count)
    }
}

impl Write for Pipe {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let shared = &self.0.shared;
        let mut state = shared.state.lock().unwrap();
        if state.closed {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let target = &mut state.buffers[1 - self.0.side];
        let count = bytes.len().min(CAPACITY - target.len());
        if count == 0 && !bytes.is_empty() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        target.extend(&bytes[..count]);
        shared.changed.notify_all();
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Conn for Pipe {
    fn try_clone(&self) -> Result<Box<dyn Conn>, String> {
        Ok(Box::new(self.clone()))
    }

    fn shutdown(&self) {
        self.0.shutdown();
    }
}
