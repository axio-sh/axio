//! The host half of OAuth sign-in: opening the user's browser. Discovery,
//! PKCE, tokens and refresh are in axio-core, which takes the open as an
//! injected callback.

pub use axio_core::oauth::{login, logout, set_home, signed_in};

/// Opens `url` in the user's browser and prints it in case that fails.
pub fn open_browser(url: &str) {
    eprintln!("Opening your browser to sign in. If it does not open, visit:\n{url}");
    open_url(url);
}

/// Opens `url` in the user's browser without printing anything.
pub fn open_url(url: &str) {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(opener)
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}
