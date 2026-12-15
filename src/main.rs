use std::ffi::OsString;
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::process::ExitCode;

use axio_core::Turn;

mod ask;
mod auth;
mod compaction;
mod context;
mod doctor;
mod help;
mod interactive;
mod models;
mod provider;
mod reasoning;
mod redact;
mod saved;
mod session;
mod sessions;
mod settings;
mod stdio;
mod usage;

const HELP: &str = "Axio

Usage: axio [SESSION] [--model ID] | axio ask [OPTIONS] [PROMPT] | axio [--help | --version]
       axio COMMAND [OPTIONS]

Get started:
  axio auth set openai        Save a key, or set OPENAI_API_KEY; also
                              anthropic and opencode-go
  axio models                 Find a model and check which keys are set
  axio doctor                 Check the setup, with a fix for each problem
  axio --model ID             Start a session with a model from the list
  axio ask \"Fix the tests\"    Run one task without a terminal
  axio --continue             Continue this folder's latest session
  axio sessions               List this folder's sessions
  axio sessions export --latest -o session.md
                              Save the latest session as Markdown

Commands:
  ask, -p, --print  Run one task without a terminal
  auth              Save, list or remove provider keys
  models            List the models Axio knows, with prices and windows
  doctor            Check folders, settings, the default model and keys
  sessions          List sessions; sessions export writes one as Markdown
  -h, --help        Show this help
  -V, --version     Print the version, and the commit of a stamped build

Run axio COMMAND --help for its options and examples. axio ask --help
also covers sessions, approval rules, AGENTS.md and settings.

With no arguments, when stdin and stdout are both terminals, axio opens
an interactive session: type a prompt and press Enter. It asks before
changing files or running commands. Esc stops a command, Ctrl+C stops
the turn, Ctrl+O opens the details of a finished call, and Ctrl+D or
Ctrl+C twice exits. --model ID chooses the model for the session, as
axio ask's flag does, and SESSION is --continue, --session ID or
--new-session ID. Otherwise it shows this help.

A draft that starts with / and a command name runs the command and is
never sent to the model; / alone lists them, and the list filters as
you type. /help lists the commands. /model opens a picker of known
models with their context windows, prices and reasoning levels, and
/model ID chooses one; the choice applies from the next request, for
the session only, unless Ctrl+S in the picker also saves it as your
default. /new starts a new session and keeps the current one to resume.
/resume lists this folder's other sessions to continue one. /branch
goes back to before an earlier prompt to revise it. /undo reverts the
latest turn's file changes after checking their hashes. /compact, with an
optional note on what to keep, summarises older work, and a turn near a
known model's context limit does so on its own first. /reasoning shows
the model's reasoning levels and the one in effect, and /reasoning
LEVEL changes it from the next request. /permissions lists the approval
rules that apply.

Exit status: 0 success, 1 failure, 2 usage or input error, 130 interrupted.";

const MAX_PROMPT: usize = 65_536;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    let command = first.as_deref().and_then(|arg| arg.to_str());
    match command {
        Some("ask") => return ask::main(args, false).into(),
        Some("-p" | "--print") => return ask::main(args, true).into(),
        Some("auth") => return auth::main(args).into(),
        Some("models") => return models::main(args).into(),
        Some("doctor") => return doctor::main(args).into(),
        Some("sessions") => {
            let args: Vec<OsString> = args.collect();
            let words: Vec<_> = args.iter().map(|arg| arg.to_str()).collect();
            return match words.as_slice() {
                [Some("-h" | "--help")] => print(help::SESSIONS),
                [Some("export"), Some("-h" | "--help")] => print(help::EXPORT),
                _ => sessions::main(args.into_iter()),
            }
            .into();
        }
        _ => {}
    }
    let terminal = io::stdin().is_terminal() && io::stdout().is_terminal();
    if first.as_ref().is_some_and(|flag| {
        flag.to_str()
            .and_then(|flag| flag.split('=').next())
            .is_some_and(|flag| {
                ["--continue", "--session", "--new-session", "--model"].contains(&flag)
            })
    }) {
        let (choice, model) = match session::parse(first.into_iter().chain(args)) {
            Ok(parsed) => parsed,
            Err(message) => return report(2, &message).into(),
        };
        if !terminal {
            return report(
                2,
                "An interactive session needs a terminal. To continue a session without one, \
                 use the same flag with axio ask and a prompt.",
            )
            .into();
        }
        return interactive::main(choice, model).into();
    }
    let text = match (first, args.next()) {
        (None, None) if terminal => {
            return interactive::main(session::Choice::New, None).into();
        }
        (None, None) => HELP,
        (Some(flag), None) if flag == "--help" || flag == "-h" => HELP,
        (Some(flag), None) if flag == "--version" || flag == "-V" => {
            return print(&version(option_env!("AXIO_REVISION"))).into();
        }
        _ => return report(2, "Unsupported arguments. Run axio --help for usage.").into(),
    };
    print(text).into()
}

/// The version line, naming the commit when the build was stamped with
/// one, as `just build` does, so a report can say exactly what ran.
fn version(revision: Option<&str>) -> String {
    let plain = concat!("axio ", env!("CARGO_PKG_VERSION"));
    match revision.filter(|revision| !revision.is_empty()) {
        Some(revision) => format!("{plain} ({revision})"),
        None => plain.to_owned(),
    }
}

fn print(text: &str) -> u8 {
    match writeln!(io::stdout().lock(), "{text}") {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

fn start_turn() -> Result<Turn, u8> {
    let (turn, cancel) = axio_core::turn();
    ctrlc::try_set_handler(move || cancel.request())
        .map_err(|_| report(1, "Could not register the interrupt handler."))?;
    Ok(turn)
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
    decode_prompt(bytes)
}

fn read_print_prompt(input: impl Read) -> Result<String, (u8, &'static str)> {
    // Allow a final CRLF and one extra byte to detect an oversized prompt.
    let mut bytes = Vec::new();
    input
        .take(MAX_PROMPT as u64 + 3)
        .read_to_end(&mut bytes)
        .map_err(|_| (1, "Could not read stdin."))?;
    decode_prompt(bytes)
}

fn decode_prompt(mut bytes: Vec<u8>) -> Result<String, (u8, &'static str)> {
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

#[cfg(test)]
mod interrupt;
#[cfg(test)]
mod tests;
