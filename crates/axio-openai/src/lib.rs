//! Offline encoding and playback of a single text response.

use axio_core::{Stop, Stream};

mod sse;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Input,
    Limit,
    Protocol,
    Refusal,
    Failed,
    Incomplete,
    EarlyEof,
    Stopped(Stop),
}

impl From<Error> for Stop {
    fn from(error: Error) -> Self {
        match error {
            Error::Stopped(stop) => stop,
            _ => Stop::Provider,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub total: u64,
    pub cached: Option<u64>,
    pub reasoning: Option<u64>,
}

pub fn request(_model: &str, _prompt: &str) -> Result<Vec<u8>, Error> {
    todo!()
}

pub fn decode<'a>(
    chunks: impl IntoIterator<Item = &'a [u8]>,
    _stream: &mut Stream<'_>,
) -> Result<Option<Usage>, Error> {
    let mut frame = sse::Frame::default();
    for byte in chunks.into_iter().flatten() {
        frame.push(*byte)?;
    }
    todo!()
}

#[cfg(test)]
mod tests;
