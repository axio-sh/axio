use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::process::ExitCode;

use axio_core::Turn;

mod ask;
mod auth;
mod compaction;
mod context;
mod doctor;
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
       axio models [--json] [WORD...] | axio doctor [--json]
       axio sessions [--search TEXT] [--limit N] [--json]
       axio sessions export (ID | --latest) [--full] [--output FILE]
       axio auth set PROVIDER [--stdin] | axio auth list | axio auth remove PROVIDER

With no arguments, when stdin and stdout are both terminals, axio opens
an interactive session: type a prompt and press Enter. It asks before
changing files or running commands. Esc stops a command, Ctrl+C stops
the turn, Ctrl+O opens the details of a finished call, and Ctrl+D or
Ctrl+C twice exits. --model ID chooses the model for the session, as
axio ask's flag does. Otherwise it shows this help.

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

Requests carry AGENTS.md instruction files: a personal one from
~/.config/axio (%APPDATA%\\axio on Windows), then the project's from
the repository root to the working directory.

Settings are JSON files: user-settings.json in that same folder, then
the project's .axio/project-settings.json and .axio/local-settings.json
once you trust its folder. axio asks once, and again when what those
files would apply changes. AXIO_MODEL and flags override them. A
project's settings can choose the model and reasoning level and add ask
and deny rules, but never allow rules or endpoints.

SESSION chooses the session to record into, for axio and axio ask:
  --continue       Continue the latest session in this folder
  --session ID     Continue a session by its id, a unique start of it,
                   or the path of its log
  --new-session ID Start a session with this id, if it is unused

  ask              Run one task without a terminal. The prompt is the
                   argument, or the first line of stdin
  -p, --print      Same options as ask. Without a prompt argument, read
                   all of stdin as one prompt, up to 65536 bytes
    --json         Write events as JSON Lines (experimental)
    --model ID     Answer with this model instead of AXIO_MODEL. An
                   OpenAI model takes its key from OPENAI_API_KEY. Prefix
                   anthropic: for an Anthropic model, whose key comes
                   from ANTHROPIC_API_KEY, or NAME: for a model of the
                   endpoint NAME in your user settings
    --reasoning LEVEL
                   Reason at LEVEL: off, minimal, low, medium, high,
                   xhigh or max, or default for the model's own. A level
                   the model lacks becomes the nearest it has, and none
                   is sent to a model whose levels are unknown
    --allow RULE   Run calls that match RULE without approval
    --ask RULE     Require approval for calls that match RULE
    --deny RULE    Refuse calls that match RULE
  models           List the models /model offers, with each one's
                   window, prices and reasoning levels where known, and
                   the variable its key needs when that is unset. WORDs
                   keep the models whose provider:id holds every one
  doctor           Check the folders, settings, project trust, default
                   model, its key and the endpoints, with a fix for each
                   problem. Exits 1 when a check fails
    --json         For models and doctor, one JSON object per line
  sessions         List this folder's sessions, newest first: id, when
                   each was last written in UTC, turns and first prompt.
                   Reads the logs only and opens no connection
    --search TEXT  Only sessions with a prompt that contains TEXT,
                   ignoring case
    --limit N      List at most N sessions (default 50)
    --json         One JSON object per line: id, modified, turns,
                   partial, state and first
  sessions export  Write a session as Markdown to stdout: each prompt,
                   reply and tool call of its active branch. Credentials
                   are redacted; reasoning and settings are left out
    ID | --latest  The session by id, unique start or log path, or the
                   latest in this folder
    --full         Add each call's arguments and output
    -o, --output FILE
                   Write a new file instead; an existing one is kept
  auth set PROVIDER
                   Save an API key for openai or anthropic. Type it at
                   the hidden prompt, which waits 5 minutes; a key is
                   never an argument
    --stdin        Read the key from a pipe instead, up to 4096 bytes
  auth list        Show whether each provider's key is available, and
                   whether it comes from its variable or was saved,
                   never the key itself
  auth remove PROVIDER
                   Delete the saved key for PROVIDER
  -h, --help       Show this help
  -V, --version    Print the version, and the commit of a stamped build

A RULE names a tool, optionally with a pattern: edit_file,
edit_file:src/** or \"shell:cargo test *\". The tools are read_file,
edit_file, write_file, find_files, search_files, shell, process and
read_output. A read_output rule takes no pattern. A find_files or
search_files pattern matches the folder or file searched. Deny wins
over ask, and ask over allow. By default
reads and searches inside the working directory run, as do reads of
command output the session saved and polling or stopping the
session's background commands. Other calls, including writes to a
background command's input, need approval, which a headless run
cannot give, so it refuses them. A
search never lists a path that a read_file deny rule or a deny rule
for that search tool matches, and search_files never reads a file
that a read_file ask rule matches.

Exit status: 0 success, 1 failure, 2 usage or input error, 130 interrupted.";

const MAX_PROMPT: usize = 65_536;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    match first.as_deref().and_then(|arg| arg.to_str()) {
        Some("ask") => return ask::main(args, false).into(),
        Some("-p" | "--print") => return ask::main(args, true).into(),
        Some("auth") => return auth::main(args).into(),
        Some("models") => return models::main(args).into(),
        Some("doctor") => return doctor::main(args).into(),
        Some("sessions") => return sessions::main(args).into(),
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

fn usage() -> u8 {
    print(HELP)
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
