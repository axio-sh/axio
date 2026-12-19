//! Offline voice trial for GPUI hosts without Apple speech services.
//! A turn owns its queues. Dropping it disconnects all late results.
mod audio;
mod batch;
mod duplex;
mod output;
#[cfg(test)]
mod tests;
#[cfg(test)]
use output::prompt_line;
pub use output::{cancel, reply, reply_poll};
use std::{
    cell::RefCell,
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Mutex,
    sync::atomic::{AtomicBool, Ordering},
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread,
};

// Workers can outlive a closed project. Keep its canonical root excluded
// from later library, executable and model lookups until the app exits.
static PROJECTS: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

pub fn exclude_project(root: &Path) {
    PROJECTS.lock().unwrap().insert(root.to_owned());
}

fn component(p: PathBuf, directory: bool) -> Option<PathBuf> {
    if !p.is_absolute() {
        return None;
    }
    let path = p.canonicalize().ok()?;
    if PROJECTS
        .lock()
        .ok()?
        .iter()
        .any(|root| path.starts_with(root))
    {
        return None;
    }
    (if directory {
        path.is_dir()
    } else {
        path.is_file()
    })
    .then_some(path)
}

fn config(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .map(PathBuf::from)
        .and_then(|p| component(p, false))
}
fn model_dir() -> Option<PathBuf> {
    std::env::var_os("AXIO_VOSK_MODEL")
        .map(PathBuf::from)
        .and_then(|p| component(p, true))
}
pub fn uses_batch_recognition() -> bool {
    batch::requested()
}

pub fn available() -> bool {
    config("AXIO_SDL2").is_some()
        && if batch::requested() {
            batch::command().is_some()
        } else {
            config("AXIO_VOSK").is_some() && model_dir().is_some()
        }
}
#[derive(PartialEq, Debug, Clone, Copy)]
enum Input {
    Microphone,
    Sample(&'static str),
}
fn input_kind(source: i32) -> Option<Input> {
    Some(match source {
        0 | 5 => Input::Microphone,
        1 => Input::Sample("Explain how this project handles cancellation."),
        2 => Input::Sample("What are my agents doing?"),
        3 => Input::Sample("Stop this turn."),
        4 | 7 => Input::Sample("What did we name the island?"),
        6 => Input::Sample("Let's name our island Topaz."),
        9 => Input::Sample("Wait, tell me about snow instead."),
        10 => Input::Sample("Describe a lighthouse in three sentences."),
        _ => return None,
    })
}

// eSpeak's stdout stream is mono PCM with a provisional length in the header.
// Reject other formats and use the actual bounded pipe length.
fn pcm(data: &[u8]) -> Option<Vec<i16>> {
    if data.len() <= 44
        || data.len() > 2_000_000
        || !data.len().is_multiple_of(2)
        || &data[..4] != b"RIFF"
        || &data[8..16] != b"WAVEfmt "
        || data[16..24] != [16, 0, 0, 0, 1, 0, 1, 0]
        || data[34..36] != [16, 0]
        || &data[36..40] != b"data"
    {
        return None;
    }
    let rate = u32::from_le_bytes(data[24..28].try_into().ok()?) as usize;
    if !(8000..=48000).contains(&rate) {
        return None;
    }
    let n = (data.len() - 44) / 2;
    let sample = |i: usize| i16::from_le_bytes([data[44 + i * 2], data[45 + i * 2]]) as i64;
    Some(
        (0..n * 16000 / rate)
            .map(|i| {
                let (at, part) = (i * rate / 16000, (i * rate % 16000) as i64);
                ((sample(at) * (16000 - part) + sample((at + 1).min(n - 1)) * part) / 16000) as i16
            })
            .collect(),
    )
}
enum Recognizer {
    Vosk(audio::Decoder),
    Whisper(std::process::Command),
}
impl Recognizer {
    fn open() -> Option<Self> {
        if batch::requested() {
            batch::command().map(Self::Whisper)
        } else {
            audio::Decoder::open().map(Self::Vosk)
        }
    }
}

enum Event {
    Endpoint,
    Ready,
    Prepared(String, Vec<i16>),
    Words(String),
    Failed(i32),
}
impl Event {
    fn for_playback(self, queued: bool) -> Self {
        // Mute or Speak now can clear the queue while synthesis is running.
        // No playback will start, so the listener must not wait for a reference.
        match self {
            Self::Prepared(..) if !queued => Self::Ready,
            event => event,
        }
    }
}

struct Listening {
    id: u64,
    auto: bool,
    device: Option<audio::Device>,
    duplex: Option<duplex::Duplex>,
    chunks: Option<SyncSender<Vec<i16>>>,
    rx: Receiver<Event>,
    pending: Option<String>,
    released: bool,
    delivered: bool,
    cancelled: std::sync::Arc<AtomicBool>,
}
impl Drop for Listening {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}
impl Listening {
    fn sample(id: u64, auto: bool) -> (Self, SyncSender<Event>) {
        let (tx, rx) = mpsc::sync_channel(2);
        (
            Self {
                id,
                auto,
                device: None,
                duplex: None,
                chunks: None,
                rx,
                pending: None,
                released: false,
                delivered: false,
                cancelled: Default::default(),
            },
            tx,
        )
    }
    fn start(id: u64, source: i32, reply: Option<&std::ffi::CStr>) -> Self {
        let auto = source >= 5;
        let (mut trial, tx) = Self::sample(id, auto);
        // The ordinary capture path must never admit an overlap request.
        let reply = reply
            .filter(|_| source == 8 && overlap_available())
            .and_then(|s| s.to_str().ok())
            .map(str::to_owned);
        let Some(input) = input_kind(source).or_else(|| reply.as_ref().map(|_| Input::Microphone))
        else {
            let _ = tx.send(Event::Failed(-8));
            return trial;
        };
        let (send, chunks) = mpsc::sync_channel(24);
        let mic = input == Input::Microphone;
        if mic {
            if !available() {
                let _ = tx.send(Event::Failed(-2));
                return trial;
            }
            trial.chunks = Some(send.clone());
        }
        let cancelled = trial.cancelled.clone();
        let _ = thread::Builder::new()
            .name("offline-speech".into())
            .spawn(move || {
                let Some(decoder) = Recognizer::open() else {
                    let _ = tx.send(Event::Failed(-2));
                    return;
                };
                match input {
                    Input::Microphone => {
                        let event = if let Some(text) = reply {
                            let Some(wave) = output::render(&text).and_then(|b| pcm(&b)) else {
                                let _ = tx.send(Event::Failed(-8));
                                return;
                            };
                            Event::Prepared(text, wave)
                        } else {
                            Event::Ready
                        };
                        if tx.send(event).is_err() {
                            return;
                        }
                    }
                    Input::Sample(phrase) => {
                        let Some(samples) = output::sample(phrase).and_then(|b| pcm(&b)) else {
                            let _ = tx.send(Event::Failed(-2));
                            return;
                        };
                        if send.send(samples).is_err() {
                            return;
                        }
                    }
                }
                drop(send);
                let words = match decoder {
                    Recognizer::Vosk(decoder) => decoder.recognize(chunks, auto),
                    Recognizer::Whisper(command) => {
                        batch::recognize(command, chunks, auto && mic, &tx, &cancelled)
                    }
                };
                let event = words.map_or(Event::Failed(-1), Event::Words);
                let _ = tx.send(event);
            });
        trial
    }
    fn release(&mut self) {
        self.released = true;
        if let (Some(device), Some(tx)) = (self.device.take(), &self.chunks)
            && device.drain(tx, self.duplex.as_mut()).is_none()
        {
            self.delivered = true;
        }
        self.chunks = None;
    }
    fn poll(&mut self, id: u64, bytes: &mut [u8], queued: bool) -> i32 {
        if self.id != id || self.delivered {
            return -1;
        }
        if self.pending.is_none() {
            match self.rx.try_recv().map(|e| e.for_playback(queued)) {
                Ok(Event::Failed(code)) => return code,
                Ok(Event::Endpoint) if self.auto && !self.released => return -6,
                Ok(Event::Endpoint) => {}
                Ok(event @ (Event::Ready | Event::Prepared(..))) => {
                    if self.released {
                        return -3;
                    }
                    if let Event::Prepared(text, wave) = event {
                        self.duplex = duplex::Duplex::new(text, wave);
                        if self.duplex.is_none() {
                            return -8;
                        }
                    }
                    self.device = audio::Device::capture();
                    if self.device.is_none() {
                        return -4;
                    }
                }
                Ok(Event::Words(words)) => {
                    self.device = None;
                    self.pending = Some(if let Some(d) = &self.duplex {
                        let Some(user) = d.words(&words) else {
                            return -11;
                        };
                        user.to_owned()
                    } else {
                        words
                    });
                }
                Err(TryRecvError::Disconnected) => return -1,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(words) = &self.pending {
            if !self.released {
                return if self.auto { -6 } else { 0 };
            }
            if words.is_empty() || words.len() >= bytes.len() {
                return -1;
            }
            let n = words.len();
            bytes[..n].copy_from_slice(words.as_bytes());
            self.delivered = true;
            self.pending = None;
            return n as i32 + 1;
        }
        if let (Some(d), Some(tx)) = (&self.device, &self.chunks) {
            return match d.drain(tx, self.duplex.as_mut()) {
                Some(duplex::Action::Pause) => -9,
                Some(duplex::Action::Resume) => -10,
                Some(duplex::Action::Interrupt) => -7,
                Some(duplex::Action::Wait) => 1,
                None => -1,
            };
        }
        0
    }
}
thread_local! {static INPUT:RefCell<Option<Listening>>=const{RefCell::new(None)};}
pub fn overlap_available() -> bool {
    available() && config("AXIO_SPEEXDSP").is_some() && config("AXIO_ESPEAK_NG").is_some()
}
pub fn speak(words: &std::ffi::CStr) -> bool {
    let paired = INPUT.with_borrow_mut(|s| s.as_mut()?.duplex.as_mut().map(|d| d.speak(words)));
    paired.unwrap_or_else(|| output::speak(words))
}
pub fn speaking() -> bool {
    INPUT
        .with_borrow(|s| s.as_ref()?.duplex.as_ref().map(duplex::Duplex::speaking))
        .unwrap_or_else(output::speaking)
}
pub fn silence() {
    INPUT.with_borrow_mut(|s| {
        if let Some(d) = s.as_mut().and_then(|s| s.duplex.as_mut()) {
            d.stop()
        }
    });
    output::silence();
}
pub fn start(id: u64, source: i32, reply: Option<&std::ffi::CStr>) {
    INPUT.set(Some(Listening::start(id, source, reply)));
}
pub fn poll(id: u64, bytes: &mut [u8], queued: bool) -> i32 {
    INPUT.with_borrow_mut(|s| s.as_mut().map_or(-1, |s| s.poll(id, bytes, queued)))
}
pub fn end(id: u64, release: bool) {
    INPUT.with_borrow_mut(|s| {
        if let Some(t) = s.as_mut().filter(|t| t.id == id) {
            if release {
                t.release();
            } else {
                *s = None;
            }
        }
    });
}

#[cfg(all(test, feature = "audio-fixtures"))]
pub fn generated_audio(text: &str) -> Option<Vec<i16>> {
    pcm(&output::render(text)?)
}
