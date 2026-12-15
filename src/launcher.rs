//! Keep copyable commands on the invoked channel. Never print arbitrary argv[0].
use std::borrow::Cow;
use std::path::Path;
use std::sync::OnceLock;

pub(crate) fn name() -> &'static str {
    static NAME: OnceLock<&str> = OnceLock::new();
    NAME.get_or_init(|| {
        std::env::args_os()
            .next()
            .as_deref()
            .and_then(|arg| Path::new(arg).file_name())
            .and_then(|file| file.to_str())
            .map(channel)
            .unwrap_or("axio")
    })
}

fn channel(file: &str) -> &'static str {
    #[cfg(windows)]
    let file = file.to_ascii_lowercase();
    match file.strip_suffix(".exe").unwrap_or(file.as_ref()) {
        "axio-alpha" => "axio-alpha",
        "axio-beta" => "axio-beta",
        "axio-dev" => "axio-dev",
        _ => "axio",
    }
}

/// Only static help and diagnostics. A preceding space excludes configuration paths.
pub(crate) fn hint(text: &'static str) -> Cow<'static, str> {
    match name() {
        "axio" => Cow::Borrowed(text),
        launcher => Cow::Owned(text.replace(" axio ", &format!(" {launcher} "))),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_known_channel_names_appear_in_hints() {
        for (file, expected) in [
            (
                "AXIO-ALPHA.EXE",
                if cfg!(windows) { "axio-alpha" } else { "axio" },
            ),
            ("axio-beta", "axio-beta"),
            ("axio-dev.exe", "axio-dev"),
            ("axio-alpha.exe.exe", "axio"),
            ("axio-dev; echo", "axio"),
            ("other", "axio"),
        ] {
            assert_eq!(super::channel(file), expected);
        }
    }
}
