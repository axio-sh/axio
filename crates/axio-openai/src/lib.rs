//! Offline encoding and playback of a single text response.

use axio_core::{Stop, Stream};

mod events;
mod fields;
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

/// Encode a single bounded text request. Model approval belongs to the caller.
pub fn request(model: &str, prompt: &str) -> Result<Vec<u8>, Error> {
    #[derive(serde::Serialize)]
    struct Request<'a> {
        model: &'a str,
        input: &'a str,
        stream: bool,
        store: bool,
        max_output_tokens: u32,
    }

    if prompt.len() > 65_536 || model.len() > 256 {
        return Err(Error::Limit);
    }
    if prompt.trim().is_empty() || model.is_empty() || !model.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(Error::Input);
    }

    // Even six bytes per input byte (JSON control escapes) plus the fixed
    // envelope fits below 512 KiB. No unbounded field reaches the encoder.
    serde_json::to_vec(&Request {
        model,
        input: prompt,
        stream: true,
        store: false,
        max_output_tokens: 1024,
    })
    .map_err(|_| Error::Input)
}

/// Replay available chunks synchronously, returning at the terminal event.
/// The iterator must not block. Discard usage if Core rejects the turn.
pub fn decode<'a>(
    chunks: impl IntoIterator<Item = &'a [u8]>,
    stream: &mut Stream<'_>,
) -> Result<Option<Usage>, Error> {
    let mut frame = sse::Frame::default();
    let mut state = events::State::default();
    let mut remaining = 4 * 1024 * 1024;
    let mut chunks = chunks.into_iter();
    loop {
        stream.check().map_err(Error::Stopped)?;
        let chunk = chunks.next().ok_or(Error::EarlyEof)?;
        // Even a large comment-only chunk must yield to a pending stop.
        for block in chunk.chunks(8192) {
            stream.check().map_err(Error::Stopped)?;
            for &byte in block {
                if remaining == 0 {
                    return Err(Error::Limit);
                }
                remaining -= 1;
                if let Some((name, data)) = frame.push(byte)? {
                    stream.check().map_err(Error::Stopped)?;
                    if let std::ops::ControlFlow::Break(usage) = state.accept(name, data, stream)? {
                        return Ok(usage);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
