//! Draws a short synthetic transcript, inline when stdout is a terminal
//! and in plain mode otherwise. The size ledger measures this example,
//! since the CLI does not link the renderer yet.
//!
//! Run it with `cargo run -p axio-term --example inline`.

use std::io::{self, IsTerminal, Write};
use std::thread::sleep;
use std::time::Duration;

use axio_term::{Capabilities, Drawn, Inline, Outcome, Size, Transcript};

fn main() -> io::Result<()> {
    let stdout = io::stdout();
    let plain = !stdout.is_terminal();
    let caps = Capabilities::from_env(|name| std::env::var_os(name), plain);
    let size = Size {
        cols: number("COLUMNS").unwrap_or(80),
        rows: number("LINES").unwrap_or(24),
    };
    let mut out = stdout.lock();
    let mut inline = Inline::new(size, caps);
    let mut transcript = Transcript::new();
    let mut draw = |transcript: &mut Transcript| -> io::Result<()> {
        while inline.draw(transcript, &mut out)? == Drawn::Pending {}
        out.flush()?;
        sleep(Duration::from_millis(40));
        Ok(())
    };

    transcript.prompt("Explain the build");
    let read = transcript.activity("Reading 6 files");
    draw(&mut transcript)?;
    transcript.set_title(read, "Read 6 files · 1,240 lines");
    transcript.finish(read, Outcome::Done);
    let answer = transcript.text();
    let text = "The workspace resolves its dependencies from the lockfile, \
                compiles each crate once in dependency order and links one \
                executable.\nTests run against every package.\n";
    for word in text.split_inclusive(' ') {
        transcript.append(answer, word);
        draw(&mut transcript)?;
    }
    transcript.finish(answer, Outcome::Done);
    draw(&mut transcript)
}

fn number(name: &str) -> Option<u16> {
    std::env::var(name).ok()?.parse().ok().filter(|&n| n > 0)
}
