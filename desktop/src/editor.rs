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
    fn axio_text_release(view: *mut c_void);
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
    fn axio_text_history(redo: bool);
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
pub struct Changes(RefCell<(bool, Option<Waker>)>);
impl Changes {
    pub async fn next(&self) {
        std::future::poll_fn(|cx| {
            let mut state = self.0.borrow_mut();
            if std::mem::take(&mut state.0) {
                Poll::Ready(())
            } else {
                state.1 = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn axio_text_changed(context: *const Changes) {
    // SAFETY: Editor holds the allocation for the lifetime of the callback,
    // which runs synchronously on the same AppKit thread.
    let changes = unsafe { &*context };
    let waker = {
        let mut state = changes.0.borrow_mut();
        state.0 = true;
        state.1.take()
    };
    if let Some(w) = waker {
        w.wake()
    }
}

pub struct Editor {
    pub view: NativeView,
    pub changes: Rc<Changes>,
    raw: NonNull<c_void>,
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
    pub fn focused(&self, window: &Window, cx: &App) -> bool {
        self.view.focus_handle(cx).is_focused(window)
    }
    pub fn focus_text(&self) {
        // The scroll view stays attached while the editor owns it.
        unsafe { axio_text_focus(self.raw.as_ptr()) }
    }
    pub fn cursor(&self) -> usize {
        unsafe { axio_cursor(self.raw.as_ptr()) }
    }
    // `key` names the buffer whose undo history this text continues. An
    // empty key starts a history that is dropped when the text is replaced.
    pub fn set(&self, text: &str, mode: i32, cursor: usize, key: &str, cx: &mut App) {
        let key = history_key(key);
        self.view.set_background(
            if mode == 0 || mode >= 3 {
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
