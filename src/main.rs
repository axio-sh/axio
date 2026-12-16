use std::ffi::OsString;
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::process::ExitCode;

use axio_core::Turn;

mod ask;
mod auth;
mod compaction;
mod config;
mod context;
mod doctor;
mod help;
mod interactive;
mod launcher;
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

Usage: axio [SESSION] [--model ID] | axio [--help | --version]
       axio ask [OPTIONS] [PROMPT]
       axio COMMAND [OPTIONS]
       axio help [COMMAND [SUBCOMMAND]]

Get started:
  axio providers              See which providers are ready to use
  axio auth login chatgpt     Use your ChatGPT plan with chatgpt:ID
  axio auth set openai        Save a key, or set OPENAI_API_KEY; also
                              anthropic and opencode-go
  axio models --ready         List the models you can use now
  axio doctor                 Check the setup, with a fix for each problem
  axio --model ID             Start a session with a model from the list
  axio ask \"Fix the tests\"    Run one task without a terminal
  axio --continue             Continue this folder's latest session
  axio sessions export --latest -o session.md
                              Save the latest session as Markdown

Commands:
  ask, -p, --print  Run one task without a terminal
  auth              Sign in with ChatGPT or manage provider keys
  providers         Show whether each provider is ready, and its models
  models            List the models Axio knows, with prices and windows
  doctor            Check folders, settings, the default model and keys
  config            Inspect settings or change a user default
  sessions          List sessions; sessions export writes one as Markdown
  help              Show a command's help, as axio COMMAND --help does
  -h, --help        Show this help
  -V, --version     Print the version, and the commit of a stamped build

In an interactive session (no arguments, stdin and stdout terminals):
  Enter             Send the prompt; Axio asks before changing files or
                    running commands
  /model [ID]       Pick a model, or choose ID; Enter uses it for this
                    session and Ctrl+S also saves it as your default
  /provider [NAME]  Browse providers, add a key or view models
  /                 List the commands as you type; /help explains each
  Esc, Ctrl+C       Stop a command, or the turn
  Ctrl+D            Exit, as does Ctrl+C twice

SESSION is --continue, --session ID or --new-session ID; see axio help
ask. Ctrl+O opens the details of a finished call. /new and /resume start
or reopen sessions, /branch revises an earlier prompt, /undo reverts the
latest file changes, /undo list browses sets and /undo N reviews one. /compact
summarises older work, and a turn near a known model's context limit
does so first. /reasoning [LEVEL] shows or changes reasoning and
/permissions lists the approval rules. /status shows the workspace and
resume command, /usage shows totals, and /exit closes the session.
/jobs manages background work. /tasks shows the plan. /queue lists drafts.
/stop stops the turn and restores pending drafts.
/copy requests a clipboard copy of the reply. /palette searches commands.
/composer and /activity change the display. /config shows settings.
/settings saves terminal preferences, including notifications.
/appearance previews /layout and /theme. /keybindings picks its shortcut.
Ctrl+G opens providers with a draft. F3 or /inspect opens session details.

Run axio COMMAND --help or axio help COMMAND for options and examples.

Exit status: 0 success, 1 failure, 2 usage or input error, 130 interrupted.";

const MAX_PROMPT: usize = 65_536;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    let command = first.as_deref().and_then(|arg| arg.to_str());
    match command {
        Some("ask") => return ask::main(args, false).into(),
        Some("-p" | "--print") => return ask::main(args, true).into(),
        Some("auth") => {
            let args: Vec<OsString> = args.collect();
            let words: Vec<_> = args.iter().map(|arg| arg.to_str()).collect();
            return match help::asked("auth", &words) {
                Some(text) => print_help(text),
                None => auth::main(args.into_iter()),
            }
            .into();
        }
        Some("models") => return models::main(args).into(),
        Some("providers") => return models::providers_main(args).into(),
        Some("help") => {
            let args: Vec<OsString> = args.collect();
            let words: Option<Vec<&str>> = args.iter().map(|arg| arg.to_str()).collect();
            return match words.as_deref().and_then(help::topic) {
                Some(text) => print_help(text),
                None => report(
                    2,
                    &crate::launcher::hint(
                        "No help for that command. Run axio help to list the commands.",
                    ),
                ),
            }
            .into();
        }
        Some("doctor") => return doctor::main(args).into(),
        Some("config") => return config::main(args).into(),
        Some("sessions") => {
            let args: Vec<OsString> = args.collect();
            let words: Vec<_> = args.iter().map(|arg| arg.to_str()).collect();
            return match help::asked("sessions", &words) {
                Some(text) => print_help(text),
                None => sessions::main(args.into_iter()),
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
                &crate::launcher::hint(
                    "An interactive session needs a terminal. To continue a session without one, \
                 use the same flag with axio ask and a prompt.",
                ),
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
        _ => {
            return report(
                2,
                &crate::launcher::hint("Unsupported arguments. Run axio --help for the commands, axio help COMMAND for one, or \
                 axio ask PROMPT to run one task."),
            )
            .into();
        }
    };
    print_help(text).into()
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

fn print_help(text: &'static str) -> u8 {
    print(&launcher::hint(text))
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
