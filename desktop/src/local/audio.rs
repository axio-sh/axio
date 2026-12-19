//! Optional, explicitly configured local engines. Resolve every symbol before
//! opening the device. The UI thread owns capture and never owns a decoder.
use super::*;
use libloading::Library;
use std::ffi::{CString, c_char, c_void};
use std::ptr::{null, null_mut};

// SDL2's queued signed 16-bit capture format. No callbacks into application
// memory are installed, and the requested format cannot be negotiated away.
#[repr(C)]
#[derive(Default)]
struct Spec {
    frequency: i32,
    format: u16,
    channels: u8,
    silence: u8,
    samples: u16,
    padding: u16,
    size: u32,
    callback: Option<unsafe extern "C" fn(*mut c_void, *mut u8, i32)>,
    userdata: *mut c_void,
}
type Open = unsafe extern "C" fn(*const c_char, i32, *const Spec, *mut Spec, i32) -> u32;
type Queue = unsafe extern "C" fn(u32, *const c_void, u32) -> i32;
type Queued = unsafe extern "C" fn(u32) -> u32;
type ReadAudio = unsafe extern "C" fn(u32, *mut c_void, u32) -> u32;
type DeviceFn = unsafe extern "C" fn(u32);
type Pause = unsafe extern "C" fn(u32, i32);
pub(super) struct Device {
    _library: Library,
    id: u32,
    read: ReadAudio,
    pause: Pause,
    queued: Queued,
    close: DeviceFn,
    quit: DeviceFn,
}
const AUDIO: u32 = 0x10;
impl Device {
    pub fn capture() -> Option<Self> {
        Self::open(None)
    }
    pub fn playback(wave: &[i16]) -> Option<Self> {
        Self::open(Some(wave))
    }
    fn open(wave: Option<&[i16]>) -> Option<Self> {
        let path = config("AXIO_SDL2")?;
        // SAFETY: a trusted absolute SDL2 library is explicitly selected by
        // the launcher. All function pointers are scoped to that library.
        unsafe {
            let lib = Library::new(path).ok()?;
            let init = *lib
                .get::<unsafe extern "C" fn(u32) -> i32>(b"SDL_InitSubSystem")
                .ok()?;
            let open = *lib.get::<Open>(b"SDL_OpenAudioDevice").ok()?;
            let pause = *lib.get::<Pause>(b"SDL_PauseAudioDevice").ok()?;
            let read = *lib.get::<ReadAudio>(b"SDL_DequeueAudio").ok()?;
            let close = *lib.get::<DeviceFn>(b"SDL_CloseAudioDevice").ok()?;
            let quit = *lib.get::<DeviceFn>(b"SDL_QuitSubSystem").ok()?;
            let queue = *lib.get::<Queue>(b"SDL_QueueAudio").ok()?;
            let queued = *lib.get::<Queued>(b"SDL_GetQueuedAudioSize").ok()?;
            let spec = Spec {
                frequency: 16000,
                format: 0x8010,
                channels: 1,
                samples: 256,
                ..Default::default()
            };
            if init(AUDIO) != 0 {
                return None;
            }
            // Test builds never open a device on a host audio driver, even
            // if SDL was already initialized or ignored the requested driver.
            #[cfg(all(test, feature = "audio-fixtures"))]
            {
                let driver = lib
                    .get::<unsafe extern "C" fn() -> *const c_char>(b"SDL_GetCurrentAudioDriver")
                    .ok()
                    .map(|get| get())
                    .filter(|name| !name.is_null());
                if !driver.is_some_and(|name| std::ffi::CStr::from_ptr(name) == c"dummy") {
                    quit(AUDIO);
                    return None;
                }
            }
            let id = open(null(), i32::from(wave.is_none()), &spec, null_mut(), 0);
            if id == 0 {
                quit(AUDIO);
                return None;
            }
            let device = Self {
                _library: lib,
                id,
                read,
                close,
                quit,
                pause,
                queued,
            };
            if let Some(samples) = wave {
                // QueueAudio copies the bounded mono buffer before returning.
                if queue(
                    id,
                    samples.as_ptr().cast(),
                    size_of_val(samples).try_into().ok()?,
                ) != 0
                {
                    return None;
                }
            } else {
                device.pause(false);
            }
            Some(device)
        }
    }
    pub fn pause(&self, paused: bool) {
        // SAFETY: this device owns a live SDL audio handle.
        unsafe { (self.pause)(self.id, paused.into()) }
    }
    pub fn queued(&self) -> usize {
        // SAFETY: device and library live through this call. SDL counts bytes.
        unsafe { (self.queued)(self.id) as usize / size_of::<i16>() }
    }
    pub fn drain(
        &self,
        tx: &SyncSender<Vec<i16>>,
        mut duplex: Option<&mut duplex::Duplex>,
    ) -> Option<duplex::Action> {
        let mut action = duplex::Action::Wait;
        for _ in 0..8 {
            let mut samples = vec![0i16; 1024];
            // SAFETY: capacity is supplied in bytes and SDL copies synchronously.
            let n = unsafe { (self.read)(self.id, samples.as_mut_ptr().cast(), 2048) };
            if n == 0 {
                return Some(action);
            }
            if n > 2048 || n % 2 != 0 {
                return None;
            }
            samples.truncate(n as usize / 2);
            if let Some(d) = duplex.as_deref_mut() {
                let event = d.process(&mut samples)?;
                if event != duplex::Action::Wait {
                    action = event;
                }
            }
            if !samples.is_empty() {
                enqueue(tx, samples)?;
            }
        }
        None
    }
}
// A speech endpoint can close the receiver before the UI sees the final
// transcript. A full queue instead means audio would be lost mid-utterance.
pub(super) fn enqueue(tx: &SyncSender<Vec<i16>>, samples: Vec<i16>) -> Option<()> {
    match tx.try_send(samples) {
        Ok(()) | Err(mpsc::TrySendError::Disconnected(_)) => Some(()),
        Err(mpsc::TrySendError::Full(_)) => None,
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: close is the only destruction site for a successfully opened device.
        unsafe {
            (self.close)(self.id);
            (self.quit)(AUDIO);
        }
    }
}

type Handle = *mut c_void;
type Dispose = unsafe extern "C" fn(Handle);
type ResultText = unsafe extern "C" fn(Handle) -> *const c_char;
type Accept = unsafe extern "C" fn(Handle, *const i16, i32) -> i32;
struct Resource(Handle, Dispose);
impl Drop for Resource {
    fn drop(&mut self) {
        // SAFETY: each successful constructor has exactly one matching release.
        unsafe {
            (self.1)(self.0);
        }
    }
}
pub(super) struct Decoder {
    recognizer: Resource,
    _model: Resource,
    accept: Accept,
    result: ResultText,
    finish: ResultText,
    _library: Library,
}
impl Decoder {
    pub fn open() -> Option<Self> {
        let path = config("AXIO_VOSK")?;
        let model = CString::new(model_dir()?.to_str()?).ok()?;
        // SAFETY: trusted Vosk C API. Recognizer is destroyed before the model,
        // and both are dropped before unloading their code on this worker.
        unsafe {
            let lib = Library::new(path).ok()?;
            let create = *lib
                .get::<unsafe extern "C" fn(*const c_char) -> Handle>(b"vosk_model_new")
                .ok()?;
            let free = *lib.get::<Dispose>(b"vosk_model_free").ok()?;
            let new = *lib
                .get::<unsafe extern "C" fn(Handle, f32) -> Handle>(b"vosk_recognizer_new")
                .ok()?;
            let release = *lib.get::<Dispose>(b"vosk_recognizer_free").ok()?;
            let accept = *lib
                .get::<Accept>(b"vosk_recognizer_accept_waveform_s")
                .ok()?;
            let result = *lib.get::<ResultText>(b"vosk_recognizer_result").ok()?;
            let finish = *lib
                .get::<ResultText>(b"vosk_recognizer_final_result")
                .ok()?;
            let raw = create(model.as_ptr());
            if raw.is_null() {
                return None;
            }
            let model = Resource(raw, free);
            let r = new(model.0, 16000.);
            if r.is_null() {
                return None;
            }
            Some(Self {
                recognizer: Resource(r, release),
                _model: model,
                accept,
                result,
                finish,
                _library: lib,
            })
        }
    }
    fn text(&self, f: ResultText) -> Option<String> {
        // SAFETY: Vosk owns the result through the next recognition call.
        let ptr = unsafe { f(self.recognizer.0) };
        if ptr.is_null() {
            return None;
        }
        let raw = unsafe { std::ffi::CStr::from_ptr(ptr) }.to_bytes();
        let doc: serde_json::Value = serde_json::from_slice(raw).ok()?;
        Some(doc.get("text")?.as_str()?.trim().to_owned())
    }
    pub fn recognize(&self, chunks: Receiver<Vec<i16>>, auto: bool) -> Option<String> {
        let mut words = Vec::new();
        for data in chunks {
            // SAFETY: the synchronous call takes a count of i16 samples.
            match unsafe {
                (self.accept)(
                    self.recognizer.0,
                    data.as_ptr(),
                    data.len().try_into().ok()?,
                )
            } {
                0 => continue,
                1 => {
                    let text = self.text(self.result)?;
                    if !text.is_empty() {
                        words.push(text);
                        if auto {
                            break;
                        }
                    }
                }
                _ => return None,
            }
        }
        let last = self.text(self.finish)?;
        if !last.is_empty() {
            words.push(last);
        }
        let phrase = words.join(" ");
        (!phrase.is_empty()).then_some(phrase)
    }
}
