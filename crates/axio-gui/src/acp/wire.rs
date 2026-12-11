use super::Error;
use serde_json::Value;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::thread;
use std::time::{Duration, Instant};

pub const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_PENDING_REQUESTS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessExit {
    pub success: bool,
    pub code: Option<i32>,
}

pub trait AgentProcess: Send {
    fn try_wait(&mut self) -> io::Result<Option<ProcessExit>>;
    fn terminate(&mut self);
}

impl AgentProcess for Child {
    fn try_wait(&mut self) -> io::Result<Option<ProcessExit>> {
        Ok(Child::try_wait(self)?.map(|status| ProcessExit {
            success: status.success(),
            code: status.code(),
        }))
    }

    fn terminate(&mut self) {
        if self.kill().is_ok() {
            let _ = self.wait();
        } else {
            let _ = Child::try_wait(self);
        }
    }
}

struct OwnedProcess(Box<dyn AgentProcess>);

impl Drop for OwnedProcess {
    fn drop(&mut self) {
        self.0.terminate();
    }
}

pub struct SpawnedAgent {
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    process: OwnedProcess,
}

impl SpawnedAgent {
    pub fn new(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        process: impl AgentProcess + 'static,
    ) -> Self {
        Self {
            reader: Box::new(reader),
            writer: Box::new(writer),
            process: OwnedProcess(Box::new(process)),
        }
    }
}

pub trait SpawnAgent {
    fn spawn(&mut self) -> io::Result<SpawnedAgent>;
}

impl SpawnAgent for Command {
    fn spawn(&mut self) -> io::Result<SpawnedAgent> {
        let mut child = self
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        match (child.stdout.take(), child.stdin.take()) {
            (Some(reader), Some(writer)) => Ok(SpawnedAgent::new(reader, writer, child)),
            _ => {
                child.terminate();
                Err(io::Error::other("agent stdio unavailable"))
            }
        }
    }
}

pub(super) struct Wire {
    incoming: Receiver<Result<Vec<u8>, Error>>,
    outgoing: SyncSender<Vec<u8>>,
    process: Option<OwnedProcess>,
}

impl Wire {
    pub(super) fn connect(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
    ) -> io::Result<Self> {
        Self::start(reader, writer, None)
    }

    pub(super) fn spawned(agent: SpawnedAgent) -> io::Result<Self> {
        Self::start(agent.reader, agent.writer, Some(agent.process))
    }

    fn start(
        reader: impl Read + Send + 'static,
        mut writer: impl Write + Send + 'static,
        process: Option<OwnedProcess>,
    ) -> io::Result<Self> {
        let (read_tx, incoming) = mpsc::sync_channel(4);
        let (outgoing, write_rx) = mpsc::sync_channel::<Vec<u8>>(2 * MAX_PENDING_REQUESTS + 1);
        let write_errors = read_tx.clone();
        thread::Builder::new()
            .name("acp-write".into())
            .spawn(move || {
                for frame in write_rx {
                    if let Err(error) = writer.write_all(&frame).and_then(|()| writer.flush()) {
                        let _ = write_errors.send(Err(Error::Io(error)));
                        break;
                    }
                }
            })?;
        thread::Builder::new()
            .name("acp-read".into())
            .spawn(move || {
                let mut reader = BufReader::new(reader);
                loop {
                    let frame = read_frame(&mut reader);
                    let failed = frame.is_err();
                    if read_tx.send(frame).is_err() || failed {
                        break;
                    }
                }
            })?;
        Ok(Self {
            incoming,
            outgoing,
            process,
        })
    }

    pub(super) fn send(&mut self, message: &Value) -> Result<(), Error> {
        let mut frame = Frame(Vec::new());
        // Serializing a JSON value can fail here only when the bounded writer refuses it.
        serde_json::to_writer(&mut frame, message).map_err(|_| Error::LineTooLong)?;
        frame.0.push(b'\n');
        match self.outgoing.try_send(frame.0) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => Err(Error::Backpressure),
            Err(TrySendError::Disconnected(_)) => Err(self.exit_error(Error::Closed)),
        }
    }

    pub(super) fn receive(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, Error> {
        let started = Instant::now();
        loop {
            let remaining = wait.saturating_sub(started.elapsed());
            // A descendant can keep stdout open after the owned child exits.
            let slice = if self.process.is_some() {
                remaining.min(Duration::from_millis(50))
            } else {
                remaining
            };
            match self.incoming.recv_timeout(slice) {
                Ok(Ok(frame)) => return Ok(Some(frame)),
                Ok(Err(error @ (Error::UnexpectedEof { .. } | Error::Io(_)))) => {
                    return Err(self.exit_error(error));
                }
                Ok(Err(error)) => return Err(error),
                Err(RecvTimeoutError::Disconnected) => return Err(self.exit_error(Error::Closed)),
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(process) = &mut self.process
                        && let Some(exit) = process.0.try_wait()?
                    {
                        return Err(if exit.success {
                            Error::Closed
                        } else {
                            Error::ChildCrashed(exit)
                        });
                    }
                    if slice == remaining {
                        return Ok(None);
                    }
                }
            }
        }
    }

    fn exit_error(&mut self, fallback: Error) -> Error {
        match self.process.as_mut().map(|process| process.0.try_wait()) {
            Some(Ok(Some(exit))) if !exit.success => Error::ChildCrashed(exit),
            _ => fallback,
        }
    }
}

fn read_frame(reader: &mut impl BufRead) -> Result<Vec<u8>, Error> {
    let mut frame = Vec::new();
    loop {
        let bytes = match reader.fill_buf() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if bytes.is_empty() {
            return Err(Error::UnexpectedEof {
                partial: !frame.is_empty(),
            });
        }
        let newline = bytes.iter().position(|&b| b == b'\n');
        let len = newline.unwrap_or(bytes.len());
        if frame.len() + len > MAX_LINE_BYTES {
            return Err(Error::LineTooLong);
        }
        frame.extend_from_slice(&bytes[..len]);
        reader.consume(len + usize::from(newline.is_some()));
        if newline.is_some() {
            return Ok(frame);
        }
    }
}

struct Frame(Vec<u8>);

impl Write for Frame {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_LINE_BYTES - self.0.len() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
