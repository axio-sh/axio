//! Foreground-only, half-duplex fallback when the playback reference cannot
//! be acquired. Neither echo nor an onset alone may reach the recognizer.
use super::{audio, config};
use libloading::Library;
use std::{collections::VecDeque, ffi::c_void};

const FRAME: usize = 320; // 20 ms of mono PCM at 16 kHz
type Block = [i16; FRAME];
#[derive(PartialEq, Debug, Clone, Copy, Default)]
pub(super) enum Action {
    #[default]
    Wait,
    Pause,
    Resume,
    Interrupt,
}

#[derive(Default)]
struct Gate {
    recent: u8,
    probe: Option<u8>,
    pending: VecDeque<Block>,
    open: bool,
}

pub(super) fn voiced(frame: &Block) -> bool {
    // A click can be louder than a vowel. Require pitch-period repetition.
    let mean = frame.iter().map(|x| f32::from(*x)).sum::<f32>() / FRAME as f32;
    let samples: [f32; FRAME / 2] = std::array::from_fn(|i| f32::from(frame[2 * i]) - mean);
    let energy = samples.iter().map(|x| x * x).sum::<f32>();
    if energy < 240. * 240. * samples.len() as f32 {
        return false;
    }
    (19..=105).any(|lag| {
        let (mut product, mut power) = (0., 0.);
        for i in lag..samples.len() {
            let (a, b) = (samples[i], samples[i - lag]);
            product += a * b;
            power += a * a + b * b;
        }
        power > 0.4 * energy && 2. * product > 0.65 * power
    })
}

impl Gate {
    fn frame(&mut self, block: Block, echo: bool, send: &mut Vec<i16>) -> Action {
        if self.open {
            send.extend(block);
            return Action::Wait;
        }
        // Hold the start of the word in memory while the speaker is paused.
        if self.probe.is_none() && self.pending.len() >= 7 {
            self.pending.pop_front();
        }
        let speech = !echo && voiced(&block);
        self.pending
            .push_back(if echo { [0; FRAME] } else { block });
        if let Some(age) = self.probe.as_mut() {
            *age += 1;
            // Ignore the sound still in the output device and room. If
            // speech stops with playback, resume without transcribing it.
            if *age > 6 {
                self.recent = (self.recent << 1) | u8::from(speech);
                if self.recent.count_ones() >= 3 {
                    self.open = true;
                    send.extend(self.pending.drain(..).flatten());
                    return Action::Interrupt;
                }
            }
            if *age == 15 {
                *self = Self::default();
                return Action::Resume;
            }
        } else {
            self.recent = ((self.recent << 1) | u8::from(speech)) & 31;
            if self.recent.count_ones() >= 3 {
                self.probe = Some(0);
                self.recent = 0;
                return Action::Pause;
            }
        }
        Action::Wait
    }
}

fn user_words<'a>(reply: &str, phrase: &'a str) -> Option<&'a str> {
    let split = |c: char| !c.is_alphanumeric();
    let words = phrase
        .split(split)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    if words.is_empty() {
        return None;
    }
    let spoken = reply
        .split(split)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>();
    let normalized = words.iter().map(|s| s.to_lowercase()).collect::<Vec<_>>();
    for window in spoken.windows(words.len()) {
        if window
            .iter()
            .zip(&normalized)
            .filter(|(a, b)| a != b)
            .count()
            <= words.len() / 5
        {
            return None;
        }
    }
    for len in (3..words.len().min(spoken.len() + 1)).rev() {
        if spoken.ends_with(&normalized[..len]) {
            let i = words[len].as_ptr() as usize - phrase.as_ptr() as usize;
            return Some(&phrase[i..]);
        }
    }
    Some(phrase)
}

type Cancel = unsafe extern "C" fn(*mut c_void, *const i16, *const i16, *mut i16);
type Destroy = unsafe extern "C" fn(*mut c_void);
struct Echo {
    state: *mut c_void,
    cancel: Cancel,
    destroy: Destroy,
    _lib: Library,
}
impl Echo {
    fn open() -> Option<Self> {
        // SAFETY: the explicitly configured library must implement the SpeexDSP
        // C ABI. Resolve every symbol before allocating our sole state.
        unsafe {
            let lib = Library::new(config("AXIO_SPEEXDSP")?).ok()?;
            let init = *lib
                .get::<unsafe extern "C" fn(i32, i32) -> *mut c_void>(b"speex_echo_state_init")
                .ok()?;
            let ctl = *lib
                .get::<unsafe extern "C" fn(*mut c_void, i32, *mut c_void) -> i32>(
                    b"speex_echo_ctl",
                )
                .ok()?;
            let destroy = *lib.get::<Destroy>(b"speex_echo_state_destroy").ok()?;
            let cancel = *lib.get::<Cancel>(b"speex_echo_cancellation").ok()?;
            let state = init(FRAME as i32, 12 * FRAME as i32);
            if state.is_null() {
                return None;
            }
            let echo = Self {
                state,
                cancel,
                destroy,
                _lib: lib,
            };
            const SET_SAMPLING_RATE: i32 = 24;
            let mut rate = 16000_i32;
            (ctl(state, SET_SAMPLING_RATE, (&raw mut rate).cast()) == 0).then_some(echo)
        }
    }
    fn filter(&mut self, mic: &Block, playback: &Block) -> Block {
        let mut out = [0; FRAME];
        // SAFETY: all three non-overlapping buffers have exactly the size used at init.
        unsafe {
            (self.cancel)(
                self.state,
                mic.as_ptr(),
                playback.as_ptr(),
                out.as_mut_ptr(),
            );
        }
        out
    }
}
impl Drop for Echo {
    fn drop(&mut self) {
        // SAFETY: destroy the state before unloading its library.
        unsafe {
            (self.destroy)(self.state);
        }
    }
}

struct Monitor {
    wave: Vec<i16>,
    reference: usize,
    filter: Echo,
    gate: Gate,
}
impl Monitor {
    fn new(wave: Vec<i16>) -> Option<Self> {
        Some(Self {
            wave,
            reference: 0,
            filter: Echo::open()?,
            gate: Gate::default(),
        })
    }
    fn frame(&mut self, block: &Block, data: &mut Vec<i16>) -> Action {
        let mut far = [0i16; FRAME];
        if self.gate.probe.is_none() {
            let count = (self.wave.len() - self.reference).min(FRAME);
            far[..count].copy_from_slice(&self.wave[self.reference..self.reference + count]);
            self.reference += count;
        }
        let clean = self.filter.filter(block, &far);
        // Reject residual input correlated with recent output, including
        // the device's playback tail while we check a possible onset.
        let start = self.reference.saturating_sub(12 * FRAME);
        let echo = voiced(&clean) && correlated(block, &self.wave[start..self.reference]);
        self.gate.frame(clean, echo, data)
    }
}

// Keep half of the cancellation window for the acoustic path. A stalled
// output or a delayed capture queue no longer supplies a usable reference.
fn aligned(reference: usize, played: usize) -> bool {
    reference.abs_diff(played) <= 6 * FRAME
}

pub(super) struct Duplex {
    reply: String,
    speaker: Option<audio::Device>,
    monitor: Monitor,
    block: Block,
    filled: usize,
    tail: usize,
    started: bool,
}

impl Duplex {
    pub fn new(reply: String, wave: Vec<i16>) -> Option<Self> {
        let speaker = audio::Device::playback(&wave)?;
        Some(Self {
            reply,
            speaker: Some(speaker),
            monitor: Monitor::new(wave)?,
            block: [0; FRAME],
            filled: 0,
            tail: 0,
            started: false,
        })
    }
    pub fn speak(&mut self, words: &std::ffi::CStr) -> bool {
        if self.started || self.reply.as_bytes() != words.to_bytes() {
            return false;
        }
        let Some(player) = &self.speaker else {
            return false;
        };
        self.started = true;
        player.pause(false);
        true
    }
    pub fn speaking(&self) -> bool {
        self.started && self.speaker.as_ref().is_some_and(|s| s.queued() > 0)
    }
    pub fn stop(&mut self) {
        self.speaker = None;
    }
    pub fn words<'a>(&self, text: &'a str) -> Option<&'a str> {
        if self.tail > 62 {
            Some(text)
        } else {
            user_words(&self.reply, text)
        }
    }
    pub fn process(&mut self, data: &mut Vec<i16>) -> Option<Action> {
        if !self.started {
            data.clear();
            return Some(Action::Wait);
        }
        if let Some(speaker) = &self.speaker {
            let played = self.monitor.wave.len().checked_sub(speaker.queued())?;
            if !aligned(self.monitor.reference, played) {
                return None;
            }
        }
        let mut action = Action::Wait;
        for sample in std::mem::take(data) {
            self.block[self.filled] = sample;
            self.filled += 1;
            if self.filled < FRAME {
                continue;
            }
            self.filled = 0;
            if self.monitor.gate.open {
                data.extend(self.block);
                continue;
            }
            let Some(player) = self.speaker.as_ref().filter(|p| p.queued() > 0) else {
                self.stop();
                self.tail += 1;
                if self.tail > 12 {
                    data.extend(self.block);
                }
                continue;
            };
            let event = self.monitor.frame(&self.block, data);
            match event {
                Action::Pause => player.pause(true),
                Action::Resume => player.pause(false),
                Action::Interrupt => self.stop(),
                Action::Wait => continue,
            }
            action = event;
        }
        Some(action)
    }
}

// Check every delay, including those between the decimated sample
// positions. Confirm likely matches using all the samples in that frame.
fn correlated(mic: &Block, recent: &[i16]) -> bool {
    if recent.len() < FRAME {
        return false;
    }
    let power = mic
        .iter()
        .step_by(12)
        .map(|&v| f32::from(v).powi(2))
        .sum::<f32>();
    if power < 1. {
        return false;
    }
    recent.windows(FRAME).any(|w| {
        let (mut dot, mut sum) = (0., 0.);
        for j in (0..FRAME).step_by(12) {
            let x = f32::from(w[j]);
            dot += x * f32::from(mic[j]);
            sum += x * x;
        }
        if dot * dot < 0.32 * (power * sum + 1.) {
            return false;
        }
        let (mut dot, mut left, mut right) = (0., 0., 0.);
        for (&x, &y) in mic.iter().zip(w) {
            let (x, y) = (x as f32, y as f32);
            left += x * x;
            right += y * y;
            dot += x * y;
        }
        dot * dot > 0.52 * left * right
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tone(hz: f32) -> [i16; FRAME] {
        std::array::from_fn(|i| {
            (4000.0 * (std::f32::consts::TAU * i as f32 * hz / 16000.).sin()) as i16
        })
    }

    #[test]
    fn quiet_clicks_and_speaker_leakage_never_open_the_decoder() {
        let mut gate = Gate::default();
        let mut click = [0; FRAME];
        click[42] = 30000;
        let mut samples = vec![];
        for input in [[0; FRAME], click, tone(220.), tone(220.), tone(220.)] {
            let echo = input[0..20].iter().any(|&x| x != 0);
            assert_eq!(gate.frame(input, echo, &mut samples), Action::Wait);
        }
        assert!(samples.is_empty());
    }

    #[test]
    fn pause_is_reversible_and_a_real_interruption_keeps_the_first_word() {
        let mut gate = Gate::default();
        let mut samples = vec![];
        let voice = tone(190.);
        for _ in 0..2 {
            assert_eq!(gate.frame(voice, false, &mut samples), Action::Wait);
        }
        assert_eq!(gate.frame(voice, false, &mut samples), Action::Pause);
        let events = (0..20)
            .map(|_| gate.frame([0; FRAME], false, &mut samples))
            .collect::<Vec<_>>();
        assert_eq!(events.iter().filter(|s| **s == Action::Resume).count(), 1);
        assert!(samples.is_empty());
        let events = (0..30)
            .map(|_| gate.frame(voice, false, &mut samples))
            .collect::<Vec<_>>();
        assert_eq!(events.iter().position(|s| *s == Action::Pause), Some(2));
        assert_eq!(
            events.iter().filter(|s| **s == Action::Interrupt).count(),
            1
        );
        assert!(samples.ends_with(&voice.repeat(30)));
    }

    #[test]
    fn lagging_capture_or_stalled_playback_cannot_drive_the_echo_filter() {
        let position = 20 * FRAME;
        assert!(aligned(position, position + 256));
        assert!(aligned(position + 2 * FRAME, position));
        assert!(!aligned(position, position + 7 * FRAME));
        assert!(!aligned(position + 7 * FRAME, position));
    }

    #[test]
    fn reject_the_spoken_answer_and_preserve_the_new_question() {
        let reply = "Travel to the island by ferry.";
        assert_eq!(user_words(reply, "The island, by ferry!"), None);
        assert_eq!(user_words(reply, "travel to the islands by ferry"), None);
        assert_eq!(
            user_words(reply, "island by ferry wait what time?"),
            Some("wait what time?")
        );
        assert_eq!(user_words(reply, "stop listening"), Some("stop listening"));
    }
}

#[cfg(all(test, feature = "audio-fixtures"))]
mod fixture {
    use super::*;
    use crate::local::{output, pcm};

    fn generated(text: &str) -> Vec<i16> {
        pcm(&output::render(text).expect("configured eSpeak NG must produce audio")).unwrap()
    }

    #[test]
    fn dummy_playback_pairs_only_with_the_original_reply_and_stops() {
        use std::time::{Duration, Instant};
        assert_eq!(std::env::var("SDL_AUDIODRIVER").as_deref(), Ok("dummy"));
        let wave = generated("A story about an island by the sea.");
        let samples = wave.len();
        let mut duplex = Duplex::new("answer".into(), wave).unwrap();
        let remaining = |d: &Duplex| d.speaker.as_ref().unwrap().queued();
        assert_eq!(remaining(&duplex), samples);
        assert!(!duplex.speak(c"wrong"));
        assert!(!duplex.speaking());
        let mut pending = vec![320; FRAME];
        assert_eq!(duplex.process(&mut pending), Some(Action::Wait));
        assert!(pending.is_empty());
        assert_eq!(duplex.monitor.reference, 0);
        assert!(duplex.speak(c"answer"));
        assert!(!duplex.speak(c"answer"));
        let deadline = Instant::now() + Duration::from_secs(3);
        while remaining(&duplex) == samples {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let player = duplex.speaker.as_ref().unwrap();
        player.pause(true);
        let paused = remaining(&duplex);
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(remaining(&duplex), paused);
        assert!(duplex.speaking());
        player.pause(false);
        duplex.stop();
        assert!(!duplex.speaking());
    }

    // Drive the real filter in virtual 20 ms frames. Neither an input nor
    // an output device is opened, including on machines with a live mic.
    #[test]
    fn generated_speech_and_delayed_echo() {
        let reply = generated(
            "Here is a story about a far away island. It was a bright sunny morning and the lighthouse keeper was on the way to the ferry.",
        );
        let question = generated("Wait, tell me about the snow instead.");
        let begin = question
            .iter()
            .position(|v| v.unsigned_abs() > 600)
            .unwrap();
        for (delay, interrupt) in [
            (640, false),
            (1357, false),
            (2230, false),
            (640, true),
            (1357, true),
        ] {
            let mut filter = Monitor::new(reply.clone()).unwrap();
            let mut history = vec![0i16; FRAME * 13];
            let mut output = vec![];
            let mut events = vec![];
            for index in 0usize..240 {
                if filter.reference + FRAME > reply.len() {
                    break;
                }
                let pos = filter.reference;
                if filter.gate.probe.is_some() {
                    history.extend([0; FRAME]);
                } else {
                    history.extend_from_slice(&reply[pos..pos + FRAME]);
                }
                let near = if interrupt {
                    index.checked_sub(55usize).map(|n| n * FRAME + begin)
                } else {
                    None
                };
                let mic = std::array::from_fn(|i| {
                    let t = history.len() - FRAME + i;
                    let reflected = history[t - delay] / 4 + history[t - delay - 331] / 12;
                    let local = near
                        .and_then(|at| question.get(at + i))
                        .copied()
                        .unwrap_or_default();
                    reflected.saturating_add(local)
                });
                let action = filter.frame(&mic, &mut output);
                if action != Action::Wait {
                    events.push((index, action));
                }
                if action == Action::Interrupt {
                    break;
                }
            }
            eprintln!("echo delay {delay} samples, user {interrupt}, events {events:?}");
            if interrupt {
                let (at, action) = events[0];
                assert_eq!(action, Action::Pause);
                assert!((55..=65).contains(&at));
                assert_eq!(events.last().unwrap().1, Action::Interrupt);
                assert!(output.len() >= FRAME * 9);
                if std::env::var("AXIO_TEST_MODELS").as_deref() == Ok("1") {
                    // The monitor retained the first word. Once playback is
                    // interrupted, the remaining samples go straight through.
                    let last = events.last().unwrap().0;
                    let rest = begin + (last - 55 + 1) * FRAME;
                    output.extend_from_slice(&question[rest..]);
                    output.extend([0; 16_000]);
                    check_transcript(output);
                }
            } else {
                assert!(events.is_empty());
                assert!(output.is_empty());
            }
        }
    }

    fn check_transcript(output: Vec<i16>) {
        use crate::local::{Event, batch};
        use std::sync::{atomic::AtomicBool, mpsc};
        let (audio_tx, audio_rx) = mpsc::channel();
        let (events, rx) = mpsc::sync_channel(1);
        for frame in output.chunks(512) {
            audio_tx.send(frame.to_vec()).unwrap();
        }
        drop(audio_tx);
        let words = batch::recognize(
            batch::command().unwrap(),
            audio_rx,
            true,
            &events,
            &AtomicBool::new(false),
        )
        .expect("recognized interruption");
        assert!(matches!(rx.try_recv(), Ok(Event::Endpoint)));
        let words = words.to_lowercase();
        eprintln!("interrupt transcript {words}");
        assert!(words.starts_with("wait") && words.contains("snow") && words.contains("instead"));
        assert!(!words.contains("island") && !words.contains("lighthouse"));
    }
}
