//! `axio export`: the command-line half — which session, which file, stdout
//! or `-o`. The Markdown itself is in axio-core.

use crate::session;
use std::io::Write;
use std::path::Path;

pub const USAGE: &str = "usage: axio export [-s <session>] [-o <file>] [--full]";

pub fn main(args: &[String], home: &Path, cwd: &Path) -> Result<(), String> {
    let (mut given, mut to, mut full) = (None, None, false);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-s" | "--session" => given = Some(it.next().ok_or("--session needs a value")?),
            "-o" | "--output" => to = Some(it.next().ok_or("--output needs a file")?),
            "--full" => full = true,
            _ => return Err(USAGE.into()),
        }
    }
    let path = match given {
        Some(given) => session::named(home, Path::new(given))?,
        None => session::latest(&session::dir_for(home, cwd))
            .ok_or("no saved sessions in this directory")?,
    };
    let text = axio_core::export::markdown(&path, full)?;
    match to {
        Some(file) => std::fs::write(file, text).map_err(|e| format!("{file}: {e}")),
        None => {
            // A reader that stops early, such as `head`, is not a failure.
            let _ = std::io::stdout().write_all(text.as_bytes());
            Ok(())
        }
    }
}
