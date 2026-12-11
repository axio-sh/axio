//! The host half of OAuth sign-in: saying the browser is opening. Discovery,
//! PKCE, tokens, refresh and the browser launch are in axio-core, which
//! takes the open as an injected callback.

pub use axio_core::oauth::{login, logout, open_url, set_home, signed_in};

/// Opens `url` in the user's browser and prints it in case that fails.
pub fn open_browser(url: &str) {
    eprintln!("Opening your browser to sign in. If it does not open, visit:\n{url}");
    open_url(url);
}
