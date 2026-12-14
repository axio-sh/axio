use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::process::ExitCode;
use std::time::Duration;

use axio_core::script::{self, Step};
use axio_core::{Event, Item, Kind, Stop, Stream, Turn};

mod ask;
mod context;
mod interactive;
mod provider;
mod session;
mod settings;
mod stdio;

const HELP: &str = "Axio

Usage: axio [SESSION] | axio ask [OPTIONS] [PROMPT] | axio [demo | --help | --version]

With no arguments, when stdin and stdout are both terminals, axio opens
an interactive session: type a prompt and press Enter. It asks before
changing files or running commands. Esc stops a command, Ctrl+C stops
the turn, and Ctrl+D or Ctrl+C twice exits. /branch goes back to before
an earlier prompt to revise it. /compact, with an optional note on what
to keep, summarises older work. Otherwise it shows this help.

Requests carry AGENTS.md instruction files: a personal one from
~/.config/axio (%APPDATA%\\axio on Windows), then the project's from
the repository root to the working directory.

Settings are JSON files: user-settings.json in that same folder, then
the project's .axio/project-settings.json and .axio/local-settings.json
once you trust its folder, which axio asks about once. AXIO_MODEL and
flags override them. A project's settings can choose the model and add
ask and deny rules, but never allow rules.

SESSION chooses the session to record into, for axio and axio ask:
  --continue       Continue the latest session in this folder
  --session ID     Continue a session by its id, a unique start of it,
                   or the path of its log
  --new-session ID Start a session with this id, if it is unused

  ask              Run one task without a terminal. The prompt is the
                   argument, or the first line of stdin
    --json         Write events as JSON Lines (experimental)
    --model ID     Answer with this model instead of AXIO_MODEL. An
                   OpenAI model takes its key from OPENAI_API_KEY. Prefix
                   anthropic: for an Anthropic model, whose key comes
                   from ANTHROPIC_API_KEY
    --allow RULE   Run calls that match RULE without approval
    --ask RULE     Require approval for calls that match RULE
    --deny RULE    Refuse calls that match RULE
  demo             Stream counts for one line of stdin offline (temporary)
  -h, --help       Show this help
  -V, --version    Print the installed version

A RULE names a tool, optionally with a pattern: edit_file,
edit_file:src/** or \"shell:cargo test *\". The tools are read_file,
edit_file, write_file and shell. Deny wins over ask, and ask over allow.
By default reads inside the working directory run, and other calls need
approval, which a headless run cannot give, so it refuses them.

Exit status: 0 success, 1 failure, 2 usage or input error, 130 interrupted.";

const MAX_PROMPT: usize = 65_536;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_ref().is_some_and(|command| command == "ask") {
        return ask::main(args).into();
    }
    let terminal = io::stdin().is_terminal() && io::stdout().is_terminal();
    if first.as_ref().is_some_and(|flag| {
        flag.to_str()
            .and_then(|flag| flag.split('=').next())
            .is_some_and(|flag| ["--continue", "--session", "--new-session"].contains(&flag))
    }) {
        let choice = match session::parse(first.into_iter().chain(args)) {
            Ok(choice) => choice,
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
        return interactive::main(choice).into();
    }
    let text = match (first, args.next()) {
        (None, None) if terminal => {
            return interactive::main(session::Choice::New).into();
        }
        (None, None) => HELP,
        (Some(flag), None) if flag == "--help" || flag == "-h" => HELP,
        (Some(flag), None) if flag == "--version" || flag == "-V" => {
            concat!("axio ", env!("CARGO_PKG_VERSION"))
        }
        (Some(command), None) if command == "demo" => return run_demo().into(),
        _ => return report(2, "Unsupported arguments. Run axio --help for usage.").into(),
    };
    print(text).into()
}

fn usage() -> u8 {
    print(HELP)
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
    run_turn(
        turn,
        &prompt,
        |prompt, stream| script::play(&demo(prompt), stream),
        |text| stdio::output(&token, text),
    )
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

fn demo(prompt: &str) -> Vec<Step> {
    vec![
        Step::Text(format!("bytes={}", prompt.len())),
        Step::Pause(Duration::from_secs(1)),
        Step::Text(format!(" words={}\n", prompt.split_whitespace().count())),
    ]
}

fn run_turn(
    turn: Turn,
    prompt: &str,
    provider: impl FnOnce(&str, &mut Stream<'_>) -> Result<(), Stop>,
    mut output: impl FnMut(&str) -> io::Result<()>,
) -> u8 {
    let mut failure = None;
    let result = turn.run_events(prompt, provider, |event| {
        render(event, &mut output).inspect_err(|error| {
            failure.get_or_insert(error.kind());
        })
    });
    let broken_pipe = failure == Some(io::ErrorKind::BrokenPipe);
    match result {
        Ok(()) => 0,
        Err(Stop::Cancelled) => report(130, "Interrupted."),
        Err(Stop::Input) => report(1, "Could not read stdin."),
        Err(Stop::Provider) => report(1, "Provider failed."),
        Err(Stop::Output) if broken_pipe => 1,
        Err(Stop::Output) => report(1, "Could not write the response."),
        Err(Stop::StepLimit) => report(1, "Reached the step limit."),
        Err(Stop::Tool) => report(1, "A tool could not run."),
    }
}

/// Writes assistant text as it streams. Tools do not run yet, so a
/// completed call is only named.
fn render(event: Event<'_>, output: &mut impl FnMut(&str) -> io::Result<()>) -> io::Result<()> {
    match event {
        Event::ItemDelta {
            kind: Kind::Message,
            delta,
            ..
        } => output(delta),
        Event::ItemCompleted {
            item: Item::ToolCall { name, .. },
            stop: None,
            ..
        } => output(&format!("[tool call {name} not run]\n")),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod interrupt;
#[cfg(test)]
mod tests;
