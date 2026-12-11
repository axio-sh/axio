//! `axio -p --output-format json|stream-json`: one turn as JSON on stdout,
//! for scripts and CI, in place of the terminal's drawing.

use crate::agent::{Agent, Ui};
use crate::provider::{Delta, Stop, Usage};
use serde_json::{Value, json};
use std::io::Write;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Format {
    #[default]
    Text,
    /// One object once the turn has ended.
    Json,
    /// A line for each step as it happens, then the same object.
    StreamJson,
}

impl Format {
    pub fn parse(s: &str) -> Result<Format, String> {
        match s {
            "text" => Ok(Format::Text),
            "json" => Ok(Format::Json),
            "stream-json" => Ok(Format::StreamJson),
            _ => Err(format!(
                "--output-format takes text, json or stream-json, not {s}"
            )),
        }
    }
}

/// Keeps what the final object needs, and in stream mode writes each step
/// as a line. Once the reader has gone, the turn stops.
struct Lines<'a> {
    out: &'a mut dyn Write,
    stream: bool,
    usage: Usage,
    /// The call the next `tool_end` is about.
    call: Option<(String, Value)>,
    /// Calls that needed a permission no one was there to give.
    refused: Vec<Value>,
    gone: bool,
}

impl Lines<'_> {
    fn emit(&mut self, v: Value) {
        if writeln!(self.out, "{v}")
            .and_then(|_| self.out.flush())
            .is_err()
        {
            self.gone = true;
        }
    }

    fn step(&mut self, v: Value) {
        if self.stream {
            self.emit(v);
        }
    }
}

impl Ui for Lines<'_> {
    fn delta(&mut self, d: Delta) {
        if let Delta::Text(text) = d {
            self.step(json!({"type": "text", "text": text}));
        }
    }
    fn tool_start(&mut self, name: &str, input: &Value) {
        self.step(json!({"type": "tool", "name": name, "input": input}));
        self.call = Some((name.into(), input.clone()));
    }
    fn tool_end(&mut self, result: &Result<String, String>) {
        let (ok, text) = match result {
            Ok(text) => (true, text),
            Err(text) => (false, text),
        };
        self.step(json!({"type": "tool_end", "ok": ok, "text": text}));
        if let Some((name, input)) = self.call.take()
            && !ok
            && text.starts_with("not run:")
        {
            self.refused
                .push(json!({"name": name, "input": input, "reason": text}));
        }
    }
    fn stopped(&mut self, _: &Stop) {}
    fn usage(&mut self, u: Usage) {
        self.usage.input += u.input;
        self.usage.output += u.output;
        self.usage.cache_read += u.cache_read;
        self.usage.cache_write += u.cache_write;
    }
    fn interrupted(&mut self) -> bool {
        self.gone
    }
    fn notice(&mut self, text: &str) {
        if self.stream {
            self.emit(json!({"type": "notice", "text": text}));
        } else {
            eprintln!("axio: {text}");
        }
    }
}

/// Runs one prompt and writes it as `format` asks. Returns whether the turn
/// succeeded; a failure is the last line too, as an `error` object.
pub fn run(
    agent: &mut Agent,
    source: &str,
    prompt: &str,
    format: Format,
    out: &mut dyn Write,
) -> bool {
    let session = agent.session.as_ref().map(|s| s.path.display().to_string());
    let model = format!("{}/{}", agent.model.provider, agent.model.id);
    let mut lines = Lines {
        out,
        stream: format == Format::StreamJson,
        usage: Usage::default(),
        call: None,
        refused: Vec::new(),
        gone: false,
    };
    lines.step(json!({"type": "start", "model": model, "session": session,
                      "cwd": agent.cwd, "tools": agent.tool_names()}));
    let result = agent
        .start(source, &mut lines)
        .and_then(|()| agent.prompt(prompt, &mut lines));
    agent.end("other", &mut lines);
    let u = lines.usage;
    let mut last = json!({
        "model": model,
        "session": session,
        "usage": {"input": u.input, "output": u.output,
                  "cacheRead": u.cache_read, "cacheWrite": u.cache_write},
        "spend": agent.spent(),
        "refused": std::mem::take(&mut lines.refused),
    });
    let ok = result.is_ok();
    match result {
        Ok(()) => {
            last["type"] = json!("result");
            last["text"] = json!(
                agent
                    .messages
                    .last()
                    .filter(|m| matches!(m, crate::message::Message::Assistant { .. }))
                    .map(|m| m.text())
                    .unwrap_or_default()
            );
        }
        Err(e) => {
            last["type"] = json!("error");
            last["message"] = json!(e);
        }
    }
    lines.emit(last);
    ok
}
