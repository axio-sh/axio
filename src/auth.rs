//! `axio auth`: manage ChatGPT sign-in and provider API keys.
//!
//! A key never comes from the arguments, which other processes and shell
//! history can see. `set` reads it hidden from the terminal, or from a
//! pipe with `--stdin`, and both are bounded in size and, at the
//! terminal, in time. `list` shows credential sources and account numbers
//! without disclosing credentials. Storage belongs to [`crate::saved`].

use std::ffi::OsString;
use std::io::{self, IsTerminal, Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use axio_runtime::places::Places;
use axio_term::{Decoder, Event, KeyCode, Modifiers, Terminal};

use crate::saved::Store;
use crate::{print, report};

mod chatgpt;
mod entry;

pub(crate) use entry::{Entry, Progress};

/// Longer than any provider's key, short enough to refuse a stray file.
const MAX_KEY: usize = 4096;
/// How long the terminal prompt waits for the key.
const TIMEOUT: Duration = Duration::from_secs(300);

const USAGE: &str = "Usage: axio auth set PROVIDER [--stdin] | axio auth list | \
                     axio auth remove PROVIDER | axio auth login chatgpt [--new | NUMBER] | \
                     axio auth logout chatgpt [NUMBER] | axio auth storage chatgpt [file | keychain] (macOS). \
                     Key providers are openai, anthropic and opencode-go. \
                     A key is never an argument.";

struct Provider {
    id: &'static str,
    name: &'static str,
    variable: &'static str,
}

const PROVIDERS: [Provider; 3] = [
    Provider {
        id: "openai",
        name: "OpenAI",
        variable: "OPENAI_API_KEY",
    },
    Provider {
        id: "anthropic",
        name: "Anthropic",
        variable: "ANTHROPIC_API_KEY",
    },
    Provider {
        id: "opencode-go",
        name: "OpenCode Go",
        variable: "OPENCODE_GO_API_KEY",
    },
];

type Failure = (u8, &'static str);

pub(crate) fn main(args: impl Iterator<Item = OsString>) -> u8 {
    let args: Vec<OsString> = args.collect();
    let args: Vec<&str> = match args.iter().map(|arg| arg.to_str()).collect() {
        Some(args) => args,
        None => return report(2, &crate::launcher::hint(USAGE)),
    };
    match args.as_slice() {
        ["-h" | "--help"] => crate::print_help(crate::help::AUTH),
        ["set", provider] => set(provider, false),
        ["set", provider, "--stdin"] | ["set", "--stdin", provider] => set(provider, true),
        ["list"] => list(),
        ["login", "chatgpt", rest @ ..] => chatgpt::run(true, rest),
        ["logout", "chatgpt", rest @ ..] => chatgpt::run(false, rest),
        ["storage", "chatgpt", rest @ ..] => chatgpt::storage(rest),
        ["remove", provider] => remove(provider),
        // Never echo the arguments: a mistaken one may be a key.
        _ => report(2, &crate::launcher::hint(USAGE)),
    }
}

const UNKNOWN: &str = "Unknown provider. Choose openai, anthropic or opencode-go.";
const NO_DATA: &str = "Could not find the data folder. Set HOME, or AXIO_DIR to an absolute path.";
const NOT_SAVED: &str = "Could not save the key.";
const TIMED_OUT: &str = "No key was entered in time. Nothing was saved.";

/// The built-in provider named `id`. Custom endpoints have no saved key.
fn find(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|provider| provider.id == id)
}

/// The provider named `id`. An unknown name is not repeated, since it
/// may be a key typed in the wrong place.
fn provider(id: &str) -> Result<&'static Provider, u8> {
    find(id).ok_or_else(|| report(2, UNKNOWN))
}

fn store() -> Result<Store, u8> {
    let places = Places::from_env().map_err(|error| report(2, &format!("{error}.")))?;
    let data = places.data.ok_or_else(|| report(1, NO_DATA))?;
    Ok(Store::new(&data))
}

fn set(id: &str, from_stdin: bool) -> u8 {
    let provider = match provider(id) {
        Ok(provider) => provider,
        Err(code) => return code,
    };
    let stdin = io::stdin();
    if from_stdin && stdin.is_terminal() {
        return report(
            2,
            "--stdin reads the key from a pipe, not a terminal. Leave it out to type the key \
             hidden.",
        );
    }
    if !from_stdin && !(stdin.is_terminal() && io::stdout().is_terminal()) {
        return report(
            2,
            "Typing a key needs a terminal. To pipe the key instead, add --stdin.",
        );
    }
    // Find the store first, so nobody types a key that cannot be kept.
    let store = match store() {
        Ok(store) => store,
        Err(code) => return code,
    };
    let key = if from_stdin {
        read_piped(stdin.lock())
    } else {
        prompt(provider, timeout())
    };
    let key = match key {
        Ok(key) => key,
        Err((code, message)) => return report(code, message),
    };
    match store.set(provider.id, &key) {
        Ok(()) => print(&format!("Saved the {} key.", provider.name)),
        Err(_) => report(1, NOT_SAVED),
    }
}

fn list() -> u8 {
    let store = match store() {
        Ok(store) => store,
        Err(code) => return code,
    };
    let mut lines = Vec::new();
    let mut code = 0;
    for provider in &PROVIDERS {
        let variable = std::env::var_os(provider.variable).is_some_and(|value| !value.is_empty());
        let saved = store.contains(provider.id).ok();
        let state = match (variable, saved) {
            (true, Some(true)) => format!("available  {}, saved", provider.variable),
            (true, _) => format!("available  {}", provider.variable),
            (false, Some(true)) => "available  saved".to_owned(),
            (false, Some(false)) => "not set".to_owned(),
            (false, None) => {
                code = 1;
                "unknown    could not read the saved key".to_owned()
            }
        };
        lines.push(format!("{:<10} {state}", provider.id));
    }
    match crate::saved::chatgpt().and_then(|s| s.accounts().map_err(str::to_owned)) {
        Ok(accounts) => {
            for account in accounts {
                let state = if account.active {
                    "active"
                } else if account.signed_in {
                    "signed in"
                } else {
                    "signed out"
                };
                lines.push(format!("chatgpt    account {}  {state}", account.number));
            }
        }
        Err(_) => {
            code = 1;
            lines.push("chatgpt    unknown    could not read accounts".into());
        }
    }
    match print(&lines.join("\n")) {
        0 => code,
        failed => failed,
    }
}

fn remove(id: &str) -> u8 {
    let provider = match provider(id) {
        Ok(provider) => provider,
        Err(code) => return code,
    };
    let store = match store() {
        Ok(store) => store,
        Err(code) => return code,
    };
    match store.remove(provider.id) {
        Ok(true) => print(&format!("Removed the saved {} key.", provider.name)),
        Ok(false) => print(&format!("No saved {} key.", provider.name)),
        Err(_) => report(1, "Could not remove the key."),
    }
}

fn read_piped(input: impl Read) -> Result<String, Failure> {
    // Room for a CRLF ending and one byte more, to detect an oversized key.
    let mut bytes = Vec::new();
    input
        .take(MAX_KEY as u64 + 3)
        .read_to_end(&mut bytes)
        .map_err(|_| (1, "Could not read stdin."))?;
    if bytes.len() > MAX_KEY + 2 {
        return Err(too_long());
    }
    checked(bytes)
}

fn too_long() -> Failure {
    (2, "The key exceeds 4096 bytes.")
}

/// The key in `bytes`, without surrounding whitespace, if it is one line
/// of visible ASCII text.
fn checked(bytes: Vec<u8>) -> Result<String, Failure> {
    let key = String::from_utf8(bytes).map_err(|_| (2, "Expected a UTF-8 key."))?;
    let key = key.trim();
    if key.len() > MAX_KEY {
        return Err(too_long());
    }
    if key.is_empty() {
        return Err((2, "Expected a key."));
    }
    if key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err((2, "A key is one line without spaces or control characters."));
    }
    if !key.is_ascii() {
        return Err((2, "Expected a visible ASCII key."));
    }
    Ok(key.to_owned())
}

/// Development builds can shorten the wait, so tests can reach it.
fn timeout() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(millis) = std::env::var("AXIO_DEV_AUTH_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.parse().ok())
    {
        return Duration::from_millis(millis);
    }
    TIMEOUT
}

/// Asks for the key in raw mode, so nothing typed is echoed. The terminal
/// is restored on every return, and by [`Terminal`]'s own handlers on a
/// signal or panic.
fn prompt(provider: &Provider, timeout: Duration) -> Result<String, Failure> {
    let deadline = Instant::now() + timeout;
    let mut terminal = Terminal::enter().map_err(|_| (1, "Could not set up the terminal."))?;
    let mut out = io::stdout().lock();
    let shown = write!(
        out,
        "{} API key (hidden; Enter saves, Esc or Ctrl+C cancels): ",
        provider.name
    )
    .and_then(|()| out.flush());
    let entered = match shown {
        Ok(()) => {
            let (sender, input) = mpsc::channel();
            std::thread::spawn(move || read_input(&sender));
            entry(&mut terminal, &input, deadline)
        }
        Err(_) => Err((1, "Could not write to the terminal.")),
    };
    // Raw mode leaves line endings alone, so return the cursor as well.
    let _ = out.write_all(b"\r\n").and_then(|()| out.flush());
    drop(out);
    terminal
        .restore()
        .map_err(|_| (1, "Could not restore the terminal."))?;
    entered
}

/// Reads key presses until Enter, a cancel, the deadline or the end of
/// input. Only the key's characters are kept, up to [`MAX_KEY`] bytes.
fn entry(
    terminal: &mut Terminal,
    input: &Receiver<Option<Vec<u8>>>,
    deadline: Instant,
) -> Result<String, Failure> {
    const CANCELLED: Failure = (130, "Cancelled. Nothing was saved.");
    let mut decoder = Decoder::new();
    let mut waiting_since: Option<Instant> = None;
    let mut events = Vec::new();
    let mut key = String::new();
    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err((1, TIMED_OUT));
        }
        let mut wait = deadline - now;
        if let (Some(pending), Some(since)) = (decoder.wait_for(), waiting_since) {
            wait = wait.min((since + pending).saturating_duration_since(now));
        }
        match input.recv_timeout(wait) {
            Ok(Some(bytes)) => {
                decoder.push(&bytes, &mut events);
                waiting_since = decoder.wait_for().map(|_| Instant::now());
            }
            Ok(None) | Err(RecvTimeoutError::Disconnected) => {
                return Err((1, "Input ended before a key was entered."));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if let (Some(pending), Some(since)) = (decoder.wait_for(), waiting_since)
            && since.elapsed() >= pending
        {
            decoder.timeout(&mut events);
            waiting_since = decoder.wait_for().map(|_| Instant::now());
        }
        for event in events.drain(..) {
            if let Event::Reply(reply) = event {
                let _ = terminal.reply(reply);
                continue;
            }
            match edit(&mut key, event) {
                Edited::Pending => {}
                Edited::Cancelled => return Err(CANCELLED),
                Edited::Entered(entered) => return entered,
            }
        }
    }
}

/// What one event did to a key being entered.
enum Edited {
    Pending,
    Cancelled,
    /// Enter was pressed or the key grew too long. The key is taken.
    Entered(Result<String, Failure>),
}

/// Applies a key press or paste to `key`. Enter checks the key; Esc,
/// Ctrl+C and Ctrl+D on an empty key cancel; Ctrl+U clears it.
fn edit(key: &mut String, event: Event) -> Edited {
    match event {
        // Whitespace around a pasted key is trimmed later, so allow for
        // a line ending before refusing.
        Event::Paste(text) if key.len() + text.len() > MAX_KEY + 2 => {
            key.clear();
            return Edited::Entered(Err(too_long()));
        }
        Event::Paste(text) => key.push_str(&text),
        Event::Key(pressed) => {
            let ctrl = pressed.mods.contains(Modifiers::CTRL);
            match pressed.code {
                KeyCode::Escape => return Edited::Cancelled,
                KeyCode::Char('c') if ctrl => return Edited::Cancelled,
                KeyCode::Char('d') if ctrl && key.is_empty() => return Edited::Cancelled,
                KeyCode::Char('u') if ctrl => key.clear(),
                KeyCode::Enter => {
                    return Edited::Entered(checked(std::mem::take(key).into_bytes()));
                }
                KeyCode::Backspace => {
                    key.pop();
                }
                KeyCode::Char(c) if pressed.mods.without(Modifiers::SHIFT).is_empty() => {
                    key.push(c);
                }
                _ => {}
            }
        }
        Event::Focus(_)
        | Event::Resize(_)
        | Event::Reply(_)
        | Event::WheelUp
        | Event::WheelDown => {}
    }
    if key.len() > MAX_KEY + 2 {
        key.clear();
        return Edited::Entered(Err(too_long()));
    }
    Edited::Pending
}

/// Passes standard input on until it ends. The thread stays blocked in a
/// read after the prompt returns; the process exits soon after.
fn read_input(sender: &Sender<Option<Vec<u8>>>) {
    let mut stdin = io::stdin();
    let mut buffer = [0; 1024];
    loop {
        match stdin.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                if sender.send(Some(buffer[..count].to_vec())).is_err() {
                    return;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let _ = sender.send(None);
}
