//! The trial defaults to generated audio. Only an explicit microphone launch
//! and a hold or an explicitly started, foreground conversation can record.
use super::*;
#[cfg(axio_apple_voice)]
use std::ffi::c_char;
use std::time::{Duration, Instant};

#[cfg(axio_apple_voice)]
unsafe extern "C" {
    fn axio_pause_reply(pause: bool) -> bool;
    fn axio_microphone_allowed() -> bool;
    fn axio_speech_start(id: u64, source: i32, reply: *const c_char);
    fn axio_speech_end(id: u64, release: bool);
    fn axio_speech_poll(id: u64, bytes: *mut u8, capacity: usize, playing: bool) -> i32;
}

pub fn microphone() -> bool {
    std::env::var("AXIO_VOICE_SOURCE").as_deref() == Ok("microphone")
}

pub fn conversation_sample() -> bool {
    matches!(
        std::env::var("AXIO_VOICE_SOURCE").as_deref(),
        Ok("sample-conversation" | "sample-interrupt")
    )
}

fn interruption_sample() -> bool {
    std::env::var("AXIO_VOICE_SOURCE").as_deref() == Ok("sample-interrupt")
}

pub fn has_echo_control() -> bool {
    #[cfg(axio_apple_voice)]
    {
        true
    }
    #[cfg(not(axio_apple_voice))]
    {
        crate::local::overlap_available()
    }
}

pub fn overlap_enabled(session: voice::HandsFree) -> bool {
    has_echo_control()
        && session.can_interrupt
        && (microphone() || (cfg!(axio_apple_voice) && interruption_sample() && session.turn == 1))
}

pub fn allowed() -> bool {
    #[cfg(not(axio_apple_voice))]
    {
        crate::local::available()
    }
    #[cfg(axio_apple_voice)]
    // Read the existing grant only. Never ask macOS to change it.
    unsafe {
        axio_microphone_allowed()
    }
}

pub fn end(id: u64, release: bool) {
    #[cfg(not(axio_apple_voice))]
    crate::local::end(id, release);
    #[cfg(axio_apple_voice)]
    // SAFETY: all three Swift entry points run on the AppKit main thread.
    unsafe {
        axio_speech_end(id, release)
    }
}

pub(crate) const BATCH_TIMEOUT: Duration = Duration::from_secs(45);

fn expired(total: Duration, listening: Duration, finishing: Option<Duration>, batch: bool) -> bool {
    // Only allow the slower decoder extra time once input has closed.
    total >= Duration::from_secs(90)
        || match finishing {
            Some(elapsed) if batch => elapsed >= BATCH_TIMEOUT,
            _ => {
                listening >= Duration::from_secs(30)
                    || finishing.is_some_and(|elapsed| elapsed >= Duration::from_secs(8))
            }
        }
}

impl Axio {
    pub fn start_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.voice_allowed(window)
            || self.voice.active.is_some()
            || self.voice.hands_free.is_some()
            || (!microphone() && !conversation_sample())
        {
            return;
        }
        if microphone() && !allowed() {
            self.voice_message(
                "Microphone unavailable. Check local speech setup and permissions.".into(),
            );
            return;
        }
        self.interrupt_reply();
        self.focus_editor(window, cx);
        if let Some(id) = self.voice.start_conversation(self.target()) {
            self.listen(id, window, cx);
        } else {
            self.voice_message("Focus the prompt to start a conversation.".into());
        }
    }

    // Only a foreground conversation may reopen input during a spoken reply.
    // Without voice processing, wait for playback and the speaker tail to finish.
    fn wait_for_reply(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let mut quiet = None;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let more = this.update_in(cx, |app, window, cx| {
                    let Some(session) = app.voice.hands_free.filter(|s| s.id == id) else {
                        return false;
                    };
                    let target = app.target();
                    if !app.voice_allowed(window) || !session.matches(target) {
                        app.cancel_voice();
                        app.interrupt_reply();
                        cx.notify();
                        return false;
                    }
                    // read_aloud only leaves a reply queued for paired playback.
                    // Rechecking paths here could strand the queue on device removal.
                    let overlap = app.replies.queued.is_some();
                    if !overlap && app.replies.busy() {
                        quiet = None;
                        return true;
                    }
                    if !overlap
                        && quiet.get_or_insert_with(Instant::now).elapsed()
                            < Duration::from_millis(450)
                    {
                        return true;
                    }
                    if conversation_sample() && session.turn >= 2 {
                        app.cancel_voice();
                        app.voice_message("Two sample turns complete.".into());
                    } else if let Some(next) = app.voice.resume_conversation(id, target) {
                        app.listen(next, window, cx);
                    }
                    cx.notify();
                    false
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn listen(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let source = if let Some(session) = self.voice.hands_free {
            if session.can_interrupt && self.replies.queued.is_some() && microphone() {
                8
            } else if microphone() {
                5
            } else if interruption_sample() && session.turn == 1 {
                10
            } else if interruption_sample() && self.replies.queued.is_some() {
                9
            } else if session.turn == 1 {
                6
            } else {
                7
            }
        } else if microphone() {
            0
        } else if self.voice.holding(voice::Mode::Dictate) {
            1
        } else {
            match std::env::var("AXIO_VOICE_SOURCE").as_deref() {
                Ok("sample-stop") => 3,
                Ok("sample-chat") => 4,
                _ => 2,
            }
        };
        self.recording = false;
        self.voice_message = None;
        // Wait until the listening indicator has been drawn. A release in this
        // interval must never start the microphone.
        let this = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = this.update(cx, |app, cx| {
                let Some(hold) = app.voice.active.filter(|h| h.id == id) else {
                    return;
                };
                if !app.voice_allowed(window)
                    || !app.voice.valid(app.target())
                    || (matches!(source, 0 | 5 | 8) && hold.released)
                {
                    app.cancel_voice();
                    app.interrupt_reply();
                    cx.notify();
                    return;
                }
                let reply = app.replies.queued.as_ref();
                let source = match (source, reply) {
                    (8, None) => 5,
                    (9, None) => 7,
                    _ => source,
                };
                #[cfg(not(axio_apple_voice))]
                crate::local::start(id, source, reply.map(|s| s.as_c_str()));
                #[cfg(axio_apple_voice)]
                // SAFETY: Swift copies the current reply synchronously. No other chat is consulted.
                unsafe {
                    axio_speech_start(id, source, reply.map_or(std::ptr::null(), |s| s.as_ptr()))
                }
                if source == 9 {
                    app.play_queued(window, cx);
                    cx.notify();
                }
                if hold.released {
                    end(id, true);
                }
                app.poll_speech(id, window, cx);
            });
        });
    }

    fn poll_speech(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let start = Instant::now();
            let mut listening = start;
            let mut finalizing = None;
            #[cfg(not(axio_apple_voice))]
            let batch = crate::local::uses_batch_recognition();
            #[cfg(axio_apple_voice)]
            let batch = false;
            let mut buffer = vec![0u8; 65_536];
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(24))
                    .await;
                let more = this.update_in(cx, |app, window, cx| {
                    let Some(hold) = app.voice.active.filter(|h| h.id == id) else {
                        return false;
                    };
                    let now = app.target();
                    if !app.voice_allowed(window) || !app.voice.valid(now) {
                        app.cancel_voice();
                        app.interrupt_reply();
                        cx.notify();
                        return false;
                    }
                    if hold.released {
                        finalizing.get_or_insert_with(Instant::now);
                    }
                    let playing = app.replies.speaking || app.replies.queued.is_some();
                    if playing {
                        listening = Instant::now();
                    }
                    let timed_out = expired(start.elapsed(), listening.elapsed(), finalizing.map(|t| t.elapsed()), batch);
                    // SAFETY: Swift copies at most capacity bytes during the call.
                    let result = if timed_out {
                        -5
                    } else {
                        #[cfg(not(axio_apple_voice))]
                        { crate::local::poll(id, &mut buffer, app.replies.queued.is_some()) }
                        #[cfg(axio_apple_voice)]
                        unsafe { axio_speech_poll(id, buffer.as_mut_ptr(), buffer.len(), playing) }
                    };
                    if result == -8 && app.voice.disable_overlap(id) {
                        end(id, false);
                        app.recording = false;
                        app.play_queued(window, cx);
                        app.wait_for_reply(id, window, cx);
                        cx.notify();
                        return false;
                    }
                    #[cfg(not(axio_apple_voice))]
                    if result == -11 && app.voice.accepts_interruption(id,now) {
                        app.cancel_voice();
                        app.interrupt_reply();
                        app.voice_message("Heard the speaker. Conversation ended. Mic off.".into());
                        cx.notify();
                        return false;
                    }
                    if matches!(result, -9 | -10) && app.voice.accepts_interruption(id, now) {
                        if app.replies.speaking {
                            // SAFETY: only the active foreground turn controls this playback.
                            let paused = result == -9;
                            #[cfg(not(axio_apple_voice))]
                            { app.replies.paused = paused; }
                            #[cfg(axio_apple_voice)]
                            if unsafe { axio_pause_reply(paused) } {
                                app.replies.paused = paused;
                            } else if !paused && app.replies.paused {
                                app.replies.quiet();
                            }
                            cx.notify();
                        }
                        return true;
                    }
                    if result == -7 && app.voice.accepts_interruption(id, now) {
                        // Quiet the speaker but keep this recognizer and its first words.
                        app.replies.quiet();
                        cx.notify();
                        return true;
                    }
                    if result == 0 || result == 1 {
                        if app.recording != (result == 1) {
                            app.recording = result == 1;
                            if app.recording {
                                app.play_queued(window, cx);
                            }
                            cx.notify();
                        }
                        return true;
                    }
                    if result == -6
                        && app.voice.release(voice::Mode::Conversation, now, false) == Some(id)
                    {
                        end(id, true);
                        app.recording = false;
                        cx.notify();
                        return true;
                    }
                    if result > 1 {
                        let words = buffer
                            .get(..(result - 1) as usize)
                            .and_then(|b| std::str::from_utf8(b).ok())
                            .unwrap_or_default();
                        let effect = app.voice.event(id, 1, true, now, words);
                        end(id, false);
                        app.recording = false;
                        app.apply_voice(effect, false, window, cx);
                        if app.voice.hands_free.is_some_and(|s| s.id == id) {
                            app.wait_for_reply(id, window, cx);
                        }
                    } else {
                        let hands_free = app.voice.hands_free.is_some();
                        app.cancel_voice();
                        app.interrupt_reply();
                        app.voice_message(
                            match result {
                                #[cfg(not(axio_apple_voice))]
                                -2 => "Local recognition unavailable. Check the speech libraries and model.",
                                #[cfg(axio_apple_voice)]
                                -2 => "On-device English recognition unavailable. No audio sent.",
                                -3 => "Hold the button until recording starts.",
                                -4 => "Microphone unavailable. Check local speech setup and permissions.",
                                -5 if hands_free => "Conversation timed out. Mic off.",
                                -5 => "Time limit reached. Try a shorter phrase.",
                                _ => "Could not transcribe locally. No changes made.",
                            }
                            .to_string(),
                        );
                    }
                    cx.notify();
                    false
                });
                if !matches!(more, Ok(true)) {
                    end(id, false);
                    break;
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn batch_decoding_can_finish_after_input_closes_without_extending_capture() {
        let s = Duration::from_secs;
        assert!(!expired(s(38), s(38), Some(s(10)), true));
        assert!(expired(s(38), s(38), None, true));
        assert!(expired(s(19), s(19), Some(s(8)), false));
        assert!(expired(s(59), s(59), Some(s(45)), true));
        assert!(expired(s(90), s(5), Some(s(2)), true));
    }
}
