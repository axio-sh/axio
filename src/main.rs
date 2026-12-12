use std::io::{self, BufRead, Read, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use axio_core::{Stop, Stream, Turn};

mod stdio;

const HELP: &str = "Axio

Usage: axio [demo | --help | --version]

  demo             Stream counts for one line of stdin offline (temporary)
  -h, --help       Show this help
  -V, --version    Print the installed version";

const MAX_PROMPT: usize = 65_536;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let text = match (args.next(), args.next()) {
        (None, None) => HELP,
        (Some(flag), None) if flag == "--help" || flag == "-h" => HELP,
        (Some(flag), None) if flag == "--version" || flag == "-V" => {
            concat!("axio ", env!("CARGO_PKG_VERSION"))
        }
        (Some(command), None) if command == "demo" => return run_demo().into(),
        _ => return report(2, "Unsupported arguments. Run axio --help for usage.").into(),
    };
    match writeln!(io::stdout().lock(), "{text}") {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

fn start_turn() -> Result<Turn, u8> {
    let (turn, cancel) = axio_core::turn();
    ctrlc::try_set_handler(move || cancel.request())
        .map_err(|_| report(1, "Could not register the interrupt handler."))?;
    Ok(turn)
}

fn run_demo() -> u8 {
    let turn = match start_turn() {
        Ok(turn) => turn,
        Err(code) => return code,
    };
    let token = turn.stop_token();
    let prompt = match read_prompt(stdio::input(&token)) {
        Ok(prompt) => prompt,
        Err((code, message)) => {
            return if turn.reject() == Stop::Cancelled {
                report(130, "Interrupted.")
            } else {
                report(code, message)
            };
        }
    };
    run_turn(turn, &prompt, demo, stdio::Output(&token))
}

fn report(code: u8, message: &str) -> u8 {
    stdio::diagnostic(message);
    code
}

fn read_prompt(input: impl BufRead) -> Result<String, (u8, &'static str)> {
    let mut input = Read::take(input, MAX_PROMPT as u64 + 1);
    let mut bytes = Vec::new();
    let read_error = |_| (1, "Could not read stdin.");
    input.read_until(b'\n', &mut bytes).map_err(read_error)?;

    // Only a possible CRLF at the limit needs one more byte.
    if bytes.len() == MAX_PROMPT + 1 && bytes.ends_with(b"\r") {
        input.set_limit(1);
        input.read_until(b'\n', &mut bytes).map_err(read_error)?;
    }
    if bytes.ends_with(b"\n") {
        bytes.pop();
        if bytes.ends_with(b"\r") {
            bytes.pop();
        }
    }
    if bytes.len() > MAX_PROMPT {
        return Err((2, "Prompt exceeds 65536 bytes."));
    }
    let prompt = String::from_utf8(bytes).map_err(|_| (2, "Expected a UTF-8 prompt."))?;
    if prompt.trim().is_empty() {
        return Err((2, "Expected a non-empty prompt on stdin."));
    }
    Ok(prompt)
}

fn demo(prompt: &str, stream: &mut Stream<'_>) -> Result<(), Stop> {
    stream.text(&format!("bytes={}", prompt.len()))?;
    stream.wait_until(Some(Instant::now() + Duration::from_secs(1)))?;
    stream.text(&format!(" words={}\n", prompt.split_whitespace().count()))
}

fn run_turn(
    turn: Turn,
    prompt: &str,
    provider: impl FnOnce(&str, &mut Stream<'_>) -> Result<(), Stop>,
    mut output: impl Write,
) -> u8 {
    let mut broken_pipe = false;
    let result = turn.run(prompt, provider, |text| {
        write_fragment(&mut output, text).inspect_err(|error| {
            broken_pipe = error.kind() == io::ErrorKind::BrokenPipe;
        })
    });
    match result {
        Ok(()) => 0,
        Err(Stop::Cancelled) => report(130, "Interrupted."),
        Err(Stop::Input) => report(1, "Could not read stdin."),
        Err(Stop::Provider) => report(1, "Provider failed."),
        Err(Stop::Output) if broken_pipe => 1,
        Err(Stop::Output) => report(1, "Could not write the response."),
    }
}

fn write_fragment(output: &mut impl Write, text: &str) -> io::Result<()> {
    output.write_all(text.as_bytes())?;
    output.flush()
}

#[cfg(test)]
mod interrupt;
#[cfg(test)]
mod tests;
