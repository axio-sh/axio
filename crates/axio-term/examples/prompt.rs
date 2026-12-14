//! A prompt in the terminal: type, edit, paste and send drafts, and each
//! one is reported in the transcript. It puts raw mode, the key decoder,
//! the editor, the control state machine and the renderer together, and
//! the pseudo-terminal tests drive it. Sending `panic` panics, to test
//! that the terminal is restored.
//!
//! Run it with `cargo run -p axio-term --example prompt`. Ctrl+D or
//! Ctrl+C twice exits, and Ctrl+Z suspends.

use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use axio_term::{
    Capabilities, Command, Control, Decoder, Drawn, ESCAPE_TIMEOUT, Event, Inline, Notice, Size,
    Terminal, Transcript,
};

fn main() -> io::Result<()> {
    run()
}

pub fn run() -> io::Result<()> {
    let mut terminal = Terminal::enter()?;
    let mut size = window(&terminal);
    let caps = Capabilities::from_env(|name| std::env::var_os(name), false);
    let mut inline = Inline::new(size, caps);
    let mut transcript = Transcript::new();
    let mut control = Control::new();
    let mut decoder = Decoder::new();
    let mut events = Vec::new();
    let mut commands = Vec::new();
    let mut stdin = io::stdin();
    let mut out = io::stdout().lock();
    let mut buffer = [0; 4096];

    'session: loop {
        let rows = usize::from(size.rows / 2).max(1);
        let view = control.editor_mut().view(usize::from(size.cols), rows);
        let spans = view.rows();
        let footer: Vec<_> = spans.iter().map(Vec::as_slice).collect();
        inline.set_footer(&footer);
        inline.set_cursor(Some(view.cursor()));
        draw(&mut inline, &mut transcript, &mut out)?;

        let timeout = decoder.is_waiting().then_some(ESCAPE_TIMEOUT);
        match wait(timeout)? {
            Ready::Input => {
                let count = stdin.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                decoder.push(&buffer[..count], &mut events);
            }
            Ready::Timeout => decoder.timeout(&mut events),
            Ready::Interrupted => {}
        }
        if terminal.resumed() {
            inline.leave();
        }
        let now = window(&terminal);
        if now != size {
            size = now;
            inline.resize(size);
        }

        for event in events.drain(..) {
            match event {
                Event::Reply(reply) => terminal.reply(reply)?,
                Event::Resize(now) => {
                    size = now;
                    inline.resize(size);
                }
                event => control.event(event, Instant::now(), &mut commands),
            }
        }
        for command in commands.drain(..) {
            match command {
                Command::Submit(text) | Command::Steer(text) | Command::Queue(text) => {
                    assert_ne!(text, "panic", "asked to panic");
                    let first = text.lines().next().unwrap_or("");
                    let report = format!(
                        "Sent {} lines, {} bytes: {first}",
                        text.lines().count(),
                        text.len()
                    );
                    transcript.notice(Notice::Info, &report);
                }
                Command::Warn => {
                    transcript.notice(Notice::Info, "Press Ctrl+C again to exit");
                }
                Command::Exit => break 'session,
                Command::Suspend => {
                    inline.leave();
                    while !inline.flush(&mut out)? {}
                    out.flush()?;
                    terminal.suspend()?;
                }
                _ => {}
            }
        }
    }

    inline.set_footer(&[]);
    inline.set_cursor(None);
    draw(&mut inline, &mut transcript, &mut out)?;
    inline.leave();
    while !inline.flush(&mut out)? {}
    out.flush()?;
    terminal.restore()
}

fn window(terminal: &Terminal) -> Size {
    match terminal.size() {
        Ok(size) if size.cols > 0 && size.rows > 0 => size,
        _ => Size { cols: 80, rows: 24 },
    }
}

fn draw(inline: &mut Inline, transcript: &mut Transcript, out: &mut impl Write) -> io::Result<()> {
    while inline.draw(transcript, out)? == Drawn::Pending {}
    out.flush()
}

// Windows reads block, so only Input is used there.
#[cfg_attr(not(unix), allow(dead_code))]
enum Ready {
    Input,
    Timeout,
    /// A signal, such as the one that continues the process after a
    /// suspend, interrupted the wait.
    Interrupted,
}

/// Waits for input on standard input, for at most `timeout`.
#[cfg(unix)]
fn wait(timeout: Option<Duration>) -> io::Result<Ready> {
    let mut poll = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    let millis = timeout.map_or(-1, |timeout| timeout.as_millis() as libc::c_int);
    // SAFETY: one valid pollfd.
    match unsafe { libc::poll(&mut poll, 1, millis) } {
        -1 => {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                Ok(Ready::Interrupted)
            } else {
                Err(error)
            }
        }
        0 => Ok(Ready::Timeout),
        _ => Ok(Ready::Input),
    }
}

/// Reads block on Windows, so a lone Esc waits for the next key.
#[cfg(not(unix))]
fn wait(_timeout: Option<Duration>) -> io::Result<Ready> {
    Ok(Ready::Input)
}
