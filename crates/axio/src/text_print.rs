//! One plain-text turn in the CLI-only build.

use axio_core::agent::Agent;
use axio_core::front_end::{Event, FrontEnd};
use axio_core::provider::Stop;
use axio_core::{background, text};
use std::io::{self, StdoutLock, Write};

struct Plain<'a> {
    out: StdoutLock<'a>,
    shown_text: bool,
    mid_line: bool,
    error: Option<io::Error>,
}

impl Plain<'_> {
    fn write(&mut self, text: &str) {
        if self.error.is_some() {
            return;
        }
        self.error = self
            .out
            .write_all(text.as_bytes())
            .and_then(|()| self.out.flush())
            .err();
    }

    fn text(&mut self, part: &str) {
        let part = text::clean(part);
        if part.is_empty() {
            return;
        }
        // The redirected TUI skips blank deltas until the first visible text.
        self.mid_line = !part.ends_with('\n');
        self.shown_text |= !part.trim().is_empty();
        if self.shown_text {
            self.write(&part);
        }
    }

    fn finish_line(&mut self) {
        if std::mem::take(&mut self.mid_line) {
            self.write("\n");
        }
    }

    fn notice(&mut self, message: &str) {
        self.finish_line();
        diagnostic(message);
    }
}

fn diagnostic(message: &str) {
    eprintln!("axio: {}", text::clean(message));
}

impl FrontEnd for Plain<'_> {
    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Text(part) => self.text(part),
            Event::ToolCallDelta(_) | Event::Stopped(Stop::EndTurn | Stop::ToolUse) => {
                self.finish_line();
            }
            Event::ToolStart { name, .. } => {
                self.shown_text = false;
                self.notice(name);
            }
            Event::Notice(message) => self.notice(message),
            Event::ToolEnd(Err(message)) => diagnostic(message),
            Event::Stopped(Stop::MaxTokens) => {
                self.notice("stopped: the reply hit the output limit")
            }
            Event::Stopped(Stop::Refusal) => self.notice("stopped: the model declined"),
            Event::Stopped(Stop::Pause) => {
                self.notice("stopped: the search was paused too many times")
            }
            Event::Stopped(Stop::Other(reason)) => self.notice(&format!("stopped: {reason}")),
            Event::SubagentDone {
                label,
                result,
                summary,
                ..
            } => {
                let detail = match result {
                    Ok(_) => summary,
                    Err(error) => error,
                };
                diagnostic(&format!("{label}: {detail}"));
            }
            _ => {}
        }
    }

    fn interrupted(&mut self) -> bool {
        self.error.is_some()
    }
}

pub fn run(
    agent: &mut Agent,
    source: &str,
    prompt: impl FnOnce() -> Result<String, String>,
) -> Result<(), String> {
    let mut front = Plain {
        out: io::stdout().lock(),
        shown_text: false,
        mid_line: false,
        error: None,
    };
    agent.start(source, &mut front)?;
    let prompt = prompt()?;
    let result = agent.prompt(&prompt, &mut front);
    agent.end("other", &mut front);
    background::stop_all();
    front.error.map_or(result, |error| Err(error.to_string()))
}
