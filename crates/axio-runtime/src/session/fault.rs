//! A write layer for tests that fails on a chosen call. A failing write
//! leaves a chosen prefix of its bytes in the file, as a process killed
//! mid-write would. Syncs are recorded but not performed: the fault model
//! is the process dying, which keeps whatever reached the file.

use std::fs::File;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug)]
pub(super) enum Fault {
    None,
    /// Write call number `call` (from 0) stores `keep` bytes, then fails.
    Write {
        call: usize,
        keep: usize,
    },
    /// Sync call number `call` (from 0) fails.
    Sync {
        call: usize,
    },
    /// Every write stores at most this many bytes and reports it.
    Short(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Op {
    Write(usize),
    Sync,
}

pub(super) type Journal = Arc<Mutex<Vec<Op>>>;

pub(super) struct Faulty {
    file: File,
    fault: Fault,
    writes: usize,
    syncs: usize,
    journal: Journal,
}

impl Faulty {
    pub(super) fn new(file: File, fault: Fault, journal: Journal) -> Self {
        Self {
            file,
            fault,
            writes: 0,
            syncs: 0,
            journal,
        }
    }

    pub(super) fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let call = self.writes;
        self.writes += 1;
        let (stored, result) = match self.fault {
            Fault::Write { call: at, keep } if at == call => {
                let keep = keep.min(buf.len());
                self.file.write_all(&buf[..keep])?;
                (keep, Err(io::Error::other("injected write fault")))
            }
            Fault::Short(most) => {
                let n = self.file.write(&buf[..most.min(buf.len())])?;
                (n, Ok(n))
            }
            _ => {
                let n = self.file.write(buf)?;
                (n, Ok(n))
            }
        };
        self.journal.lock().unwrap().push(Op::Write(stored));
        result
    }

    pub(super) fn sync(&mut self) -> io::Result<()> {
        let call = self.syncs;
        self.syncs += 1;
        if let Fault::Sync { call: at } = self.fault
            && at == call
        {
            return Err(io::Error::other("injected sync fault"));
        }
        self.journal.lock().unwrap().push(Op::Sync);
        Ok(())
    }
}
