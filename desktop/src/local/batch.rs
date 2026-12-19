//! Bound one offline recognition request to a single foreground turn.
use super::{Event, config, duplex, output};
use std::{
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender},
    },
};

const HZ: usize = 16_000;
const FRAME: usize = HZ / 50;
const MAX: usize = HZ * 30;

#[derive(Default)]
pub(super) struct Utterance {
    samples: Vec<i16>,
    recent: u8,
    started: bool,
    quiet: u8,
}

impl Utterance {
    pub(super) fn push(&mut self, input: &[i16], auto: bool) -> Option<bool> {
        if input.len() > MAX - self.samples.len() {
            return None;
        }
        let next = self.samples.len() / FRAME * FRAME;
        self.samples.extend_from_slice(input);
        for block in self.samples[next..].as_chunks::<FRAME>().0 {
            if !self.started {
                self.recent = ((self.recent << 1) | u8::from(duplex::voiced(block))) & 31;
                self.started = self.recent.count_ones() >= 3;
            } else if auto {
                // After onset count even unvoiced consonants as activity.
                let energy = block.iter().map(|&v| i64::from(v).pow(2)).sum::<i64>();
                if energy < 180 * 180 * FRAME as i64 {
                    self.quiet += 1;
                    if self.quiet >= 36 {
                        return Some(true);
                    }
                } else {
                    self.quiet = 0;
                }
            }
        }
        Some(false)
    }

    pub(super) fn wav(self) -> Option<Vec<u8>> {
        if !self.started {
            return None;
        }
        let bytes = u32::try_from(self.samples.len() * 2).ok()?;
        let mut wav = Vec::with_capacity(bytes as usize + 44);
        wav.extend(b"RIFF");
        wav.extend((bytes + 36).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend((HZ as u32).to_le_bytes());
        wav.extend((2 * HZ as u32).to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(bytes.to_le_bytes());
        wav.extend(self.samples.into_iter().flat_map(i16::to_le_bytes));
        Some(wav)
    }
}

pub(super) fn requested() -> bool {
    std::env::var_os("AXIO_WHISPER_CLI").is_some()
        || std::env::var_os("AXIO_WHISPER_MODEL").is_some()
}

pub(super) fn command() -> Option<Command> {
    let mut cmd = output::offline("AXIO_WHISPER_CLI")?;
    // A bare "-" input can also select stdout as the output *file*, which
    // disables live text on newer builds. Set a base name without enabling
    // any file format so that stdout is the only result stream.
    cmd.arg("--model")
        .arg(config("AXIO_WHISPER_MODEL")?)
        .args([
            "--threads",
            "4",
            "--no-fallback",
            "--no-timestamps",
            "--no-prints",
            "--beam-size",
            "1",
            "--best-of",
            "1",
            "--output-file",
            "axio-stdout",
            "-",
        ])
        .stdout(Stdio::piped());
    Some(cmd)
}

pub(super) fn recognize(
    cmd: Command,
    chunks: Receiver<Vec<i16>>,
    auto: bool,
    events: &SyncSender<Event>,
    cancelled: &AtomicBool,
) -> Option<String> {
    let mut turn = Utterance::default();
    for chunk in chunks {
        if cancelled.load(Ordering::Relaxed) {
            return None;
        }
        if turn.push(&chunk, auto)? {
            events.send(Event::Endpoint).ok()?;
            break;
        }
    }
    let bytes = output::capture(
        cmd,
        turn.wav()?,
        65535,
        crate::speech::BATCH_TIMEOUT,
        cancelled,
    )?;
    let text = std::str::from_utf8(&bytes).ok()?.trim();
    if text.is_empty() || text.contains('\0') || text.eq_ignore_ascii_case("[blank_audio]") {
        return None;
    }
    Some(text.split_whitespace().collect::<Vec<_>>().join(" "))
}
