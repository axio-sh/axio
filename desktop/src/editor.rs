use super::theme;
use gpui::{App, Focusable, NativeView, Window};
use std::{
    cell::RefCell,
    ffi::{c_char, c_void},
    ptr::NonNull,
    rc::Rc,
    task::{Poll, Waker},
};

unsafe extern "C" {
    fn axio_text_create(context: *mut c_void) -> *mut c_void;
    fn axio_text_scale(view: *mut c_void, scale: f64);
    fn axio_text_release(view: *mut c_void);
    fn axio_review_lines(view: *mut c_void, marks: *const u8, count: usize);
    fn axio_text_set(
        view: *mut c_void,
        text: *const c_char,
        length: usize,
        mode: i32,
        cursor: usize,
        key: *const c_char,
    );
    fn axio_text_forget(view: *mut c_void, key: *const c_char);
    fn axio_text_focus(view: *mut c_void);
    fn axio_text_height(view: *mut c_void, line: *mut f64) -> f64;
    fn axio_revision(view: *mut c_void) -> u64;
    fn axio_recover(view: *mut c_void, revision: u64, text: *const c_char, length: usize) -> bool;
    fn axio_selection(view: *mut c_void, start: *mut usize, end: *mut usize) -> bool;
    fn axio_append_context(view: *mut c_void, text: *const c_char, length: usize) -> bool;
    fn axio_draft_stamp(view: *mut c_void) -> u64;
    fn axio_draft_insert(view: *mut c_void, stamp: u64, text: *const c_char, length: usize)
    -> bool;
    #[cfg(feature = "voice-demo")]
    fn axio_dictate(view: *mut c_void, stamp: u64, text: *const c_char, length: usize) -> bool;
    fn axio_prompt_history(view: *mut c_void, bytes: *const u8, length: usize);
    fn axio_text_history(redo: bool);
    fn axio_current_line(view: *mut c_void) -> usize;
    fn axio_current_column(view: *mut c_void) -> usize;
    fn axio_jump_line(view: *mut c_void, line: usize) -> bool;
    fn axio_jump_to(view: *mut c_void, line: usize, column: usize) -> bool;
    fn axio_cursor(view: *mut c_void) -> usize;
    fn axio_text_get(view: *mut c_void, length: *mut usize) -> *const c_char;
}

pub fn history(redo: bool, _cx: &mut App) {
    // SAFETY: GPUI delivers menu actions on the main thread. AppKit chooses
    // the first responder so a hidden buffer cannot receive an edit.
    unsafe { axio_text_history(redo) }
}

// AppKit callbacks can arrive during GPUI dispatch. Wake the foreground
// executor instead of borrowing the app reentrantly.
#[derive(Default)]
pub struct Changes(RefCell<(Option<bool>, Option<Waker>)>);
impl Changes {
    pub async fn next(&self) -> bool {
        std::future::poll_fn(|cx| {
            let mut state = self.0.borrow_mut();
            if let Some(edited) = state.0.take() {
                Poll::Ready(edited)
            } else {
                state.1 = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn axio_text_changed(context: *const Changes, edited: bool) {
    // SAFETY: Editor holds the allocation for the lifetime of the callback,
    // which runs synchronously on the same AppKit thread.
    let changes = unsafe { &*context };
    let waker = {
        let mut state = changes.0.borrow_mut();
        // A resize can join a pending edit but must never swallow it.
        state.0 = Some(edited || state.0 == Some(true));
        state.1.take()
    };
    if let Some(w) = waker {
        w.wake()
    }
}

pub struct Editor {
    pub view: NativeView,
    pub changes: Rc<Changes>,
    pub(crate) raw: NonNull<c_void>,
}

impl Editor {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        let changes = Rc::new(Changes::default());
        // SAFETY: The new scroll view is retained, unattached and main-thread only.
        let raw = NonNull::new(unsafe { axio_text_create(Rc::as_ptr(&changes).cast_mut().cast()) })
            .unwrap();
        let view = unsafe { NativeView::new(raw, window, cx) }.expect("Attach macOS editor");
        // A native view is left out of the tab order unless its handle asks.
        let _ = view.focus_handle(cx).tab_stop(true);
        Self { view, raw, changes }
    }
    pub fn text(&self) -> String {
        // Copy the AppKit-owned bytes before any other call can mutate them.
        let mut size = 0;
        let bytes = unsafe { axio_text_get(self.raw.as_ptr(), &mut size) };
        assert!(!bytes.is_null());
        String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(bytes.cast(), size) })
            .into_owned()
    }
    pub fn set_scale(&self, scale: f32) {
        // SAFETY: the view belongs to this window on the main thread.
        unsafe { axio_text_scale(self.raw.as_ptr(), f64::from(scale)) }
    }
    pub fn focused(&self, window: &Window, cx: &App) -> bool {
        self.view.focus_handle(cx).is_focused(window)
    }
    pub fn focus_text(&self) {
        // The scroll view stays attached while the editor owns it.
        unsafe { axio_text_focus(self.raw.as_ptr()) }
    }
    pub fn set_prompts(&self, prompts: &[&str]) {
        let recent = &prompts[prompts.len().saturating_sub(64)..];
        let bytes = serde_json::to_vec(recent).expect("prompt strings serialize");
        // SAFETY: the owned native view copies this JSON before returning.
        unsafe { axio_prompt_history(self.raw.as_ptr(), bytes.as_ptr(), bytes.len()) }
    }
    pub fn prompt_height(&self) -> (gpui::Pixels, gpui::Pixels) {
        let mut line = 0.;
        // SAFETY: AppKit uses the attached view and writes one line height.
        let content = unsafe { axio_text_height(self.raw.as_ptr(), &mut line) };
        (gpui::px(content as f32), gpui::px(line as f32))
    }
    pub fn revision(&self) -> u64 {
        // SAFETY: the editor owns the main-thread text view.
        unsafe { axio_revision(self.raw.as_ptr()) }
    }
    pub fn recover(&self, revision: u64, text: &str) -> bool {
        // SAFETY: the native view validates its generation and copies the text.
        unsafe {
            axio_recover(
                self.raw.as_ptr(),
                revision,
                text.as_ptr().cast(),
                text.len(),
            )
        }
    }
    pub fn selection(&self) -> Option<std::ops::Range<usize>> {
        let (mut start, mut end) = (0, 0);
        // SAFETY: The attached AppKit view writes two UTF-8 offsets synchronously.
        unsafe { axio_selection(self.raw.as_ptr(), &mut start, &mut end) }.then_some(start..end)
    }
    pub fn append_context(&self, text: &str) -> bool {
        // SAFETY: The main-thread view copies the supplied bytes before returning.
        unsafe { axio_append_context(self.raw.as_ptr(), text.as_ptr().cast(), text.len()) }
    }
    pub fn draft_stamp(&self) -> u64 {
        // SAFETY: The editor owns this view and runs on the main thread.
        unsafe { axio_draft_stamp(self.raw.as_ptr()) }
    }
    pub fn insert(&self, stamp: u64, words: &str) -> bool {
        // SAFETY: AppKit copies the bytes before returning. It validates
        // focus and the selection again at the point of insertion.
        unsafe { axio_draft_insert(self.raw.as_ptr(), stamp, words.as_ptr().cast(), words.len()) }
    }
    #[cfg(feature = "voice-demo")]
    pub fn dictate(&self, stamp: u64, words: &str) -> bool {
        // SAFETY: the native editor validates the stamp and copies the bytes synchronously.
        unsafe { axio_dictate(self.raw.as_ptr(), stamp, words.as_ptr().cast(), words.len()) }
    }
    pub fn line(&self) -> usize {
        // SAFETY: the main thread owns the attached editor.
        unsafe { axio_current_line(self.raw.as_ptr()) }
    }
    pub fn column(&self) -> usize {
        // SAFETY: the current selection belongs to this main-thread editor.
        unsafe { axio_current_column(self.raw.as_ptr()) }
    }
    pub fn jump(&self, line: usize) -> bool {
        // SAFETY: AppKit validates the line against the displayed text.
        unsafe { axio_jump_line(self.raw.as_ptr(), line) }
    }
    pub fn jump_to(&self, line: usize, column: usize) -> bool {
        // SAFETY: AppKit checks both coordinates before moving the selection.
        unsafe { axio_jump_to(self.raw.as_ptr(), line, column) }
    }
    pub fn cursor(&self) -> usize {
        unsafe { axio_cursor(self.raw.as_ptr()) }
    }
    // `key` names the buffer whose undo history this text continues. An
    // empty key starts a history that is dropped when the text is replaced.
    pub fn review(&self, review: crate::project::Review, cx: &mut App) {
        self.set(&review.text, 2, 0, "", cx);
        // SAFETY: The native view copies the tag bytes on the main thread.
        unsafe { axio_review_lines(self.raw.as_ptr(), review.marks.as_ptr(), review.marks.len()) }
    }
    pub fn set(&self, text: &str, mode: i32, cursor: usize, key: &str, cx: &mut App) {
        let key = history_key(key);
        self.view.set_background(
            if mode == 0 || (mode >= 3 && mode != 9) {
                theme::SURFACE_INPUT
            } else {
                theme::SURFACE_SUNKEN
            },
            cx,
        );

        // SAFETY: The native setter copies its input before returning.
        unsafe {
            axio_text_set(
                self.raw.as_ptr(),
                text.as_ptr().cast(),
                text.len(),
                mode,
                cursor,
                key.as_ptr(),
            )
        }
    }
    // Drop a buffer's undo history, for example after reloading it from disk.
    pub fn forget(&self, key: &str) {
        let key = history_key(key);
        // SAFETY: The native side copies the key before returning.
        unsafe { axio_text_forget(self.raw.as_ptr(), key.as_ptr()) }
    }
}
fn history_key(key: &str) -> std::ffi::CString {
    std::ffi::CString::new(key.replace('\0', "")).unwrap_or_default()
}
impl Drop for Editor {
    fn drop(&mut self) {
        // Clear the callback before releasing our ownership of its context.
        unsafe { axio_text_release(self.raw.as_ptr()) }
    }
}
