# Axio

Axio is a terminal coding agent in development at Umbral. It reads your
code, proposes edits and commands, and records sessions for later use.
By default it asks before changing files or running commands. Your
permission rules can allow or deny those actions in advance.

This rewrite starts a new version series. Its first alpha,
`0.1.0-alpha.1`, ships as an opt-in, unsigned prerelease that installs
beside earlier releases ([install the alpha](#install-the-alpha)).
Earlier sessions and settings are not migrated. Working names in the
documentation may still change.
To build from source, run `cargo build --release --locked` in this
repository and run `target/release/axio`. Keep the output of
`git rev-parse HEAD` for bug reports. Use [`just build`](#try-it-on-real-work)
to embed the revision in `--version`. `ax` is the intended shortcut. This
repository does not install it or replace an existing executable.

Start with [your first task](docs/guides/first-task.md) or
[troubleshooting](docs/guides/troubleshooting.md).

On macOS, Linux and Windows, you can also [build Axio Desktop](desktop/README.md)
to create files, search a project, jump from a Git patch to the editor
and add a patch or selection to a draft. Run two read-only turns in
separate chats or [review individual edits and commands](desktop/README.md#ask-about-a-project)
in one chat. Try the [sample project](desktop/README.md#try-it-without-a-provider)
without signing in.

[Find](desktop/README.md#find-in-a-file-review-or-conversation) can reach
earlier questions and replies across pages of a long chat. You can opt
into [draft and layout recovery](desktop/README.md#opt-in-to-project-recovery)
per project and [remember pins, custom names and archived chats](desktop/README.md#return-to-a-chat)
separately.
[Local dictation and spoken replies](desktop/README.md#try-the-voice-demo-offline)
require a separate trial build. The alpha archives contain only the CLI.

Run `axio --help` for common tasks or `axio COMMAND --help` for
examples and options, such as `axio sessions export --help`. You can
also look up a topic with `axio help auth set`.

## Install the alpha

The first alpha ships on the [releases page](https://github.com/umbral-au/axio/releases)
as an opt-in prerelease for macOS on Apple silicon, Linux on x86-64
and Windows on x86-64. Its archives are unsigned. Check each download
against the release's `SHA256SUMS`, which shows that the file is the
one the release published, not who built it
([verify a download](docs/alpha.md#verify-a-download)).

Install it as `axio-alpha`, beside any `axio` or `ax` from an earlier
release, which it never replaces. On macOS or Linux:

```sh
version=0.1.0-alpha.1
target=aarch64-apple-darwin   # on Linux: x86_64-unknown-linux-gnu
url="https://github.com/umbral-au/axio/releases/download/v$version"
curl -fLO "$url/axio-$version-$target.tar.gz"
curl -fLO "$url/SHA256SUMS"
shasum -a 256 --check --ignore-missing SHA256SUMS   # on Linux: sha256sum
mkdir -p alpha ~/.local/bin
tar -xzf "axio-$version-$target.tar.gz" -C alpha
mv alpha/axio ~/.local/bin/axio-alpha
```

`~/.local/bin` must be on your `PATH`. Give the alpha its own
`AXIO_DIR`, so its settings, keys and sessions stay apart from any
other build, by adding this line to your shell's startup file, such as
`~/.zshrc` or `~/.bashrc`:

```sh
alias axio-alpha='AXIO_DIR="$HOME/.local/share/axio-alpha" axio-alpha'
```

If macOS refuses to open `axio-alpha`, a browser download has marked it
as quarantined. [The macOS quarantine flag](docs/alpha.md#the-macos-quarantine-flag)
explains how to clear it and what that gives up.

On Windows, in PowerShell:

```powershell
$version = "0.1.0-alpha.1"
$name = "axio-$version-x86_64-pc-windows-msvc.zip"
$url = "https://github.com/umbral-au/axio/releases/download/v$version"
Invoke-WebRequest "$url/$name" -OutFile $name
Invoke-WebRequest "$url/SHA256SUMS" -OutFile SHA256SUMS
$expected = (Select-String -Path SHA256SUMS -SimpleMatch "  $name").Line.Split(" ")[0]
if ((Get-FileHash $name -Algorithm SHA256).Hash -ne $expected) { throw "Checksum mismatch" }
Expand-Archive $name -DestinationPath alpha
$bin = "$env:LOCALAPPDATA\Programs\axio-alpha"
New-Item -ItemType Directory -Force $bin | Out-Null
Move-Item -Force alpha\axio.exe "$bin\axio-alpha.exe"
```

Then add this function to your PowerShell profile (`notepad $PROFILE`),
which gives the alpha its own `AXIO_DIR` for each run:

```powershell
function axio-alpha {
    $env:AXIO_DIR = "$env:LOCALAPPDATA\axio-alpha"
    try { & "$env:LOCALAPPDATA\Programs\axio-alpha\axio-alpha.exe" @args }
    finally { Remove-Item Env:AXIO_DIR }
}
```

Use `axio-alpha` in place of `axio` in every example. Its help and
resume commands already say `axio-alpha`.

## Choose a model

Set a model with `--model ID`, the `AXIO_MODEL` variable or a settings
file. A colon separates the provider from its model id. Axio refuses
an unknown provider. For an OpenAI id such as `ft:example`, write
`openai:ft:example`.

| Provider | Model id | Authentication |
| --- | --- | --- |
| ChatGPT plan | `chatgpt:ID` | `axio auth login chatgpt` |
| OpenAI Responses | `ID` or `openai:ID` | `OPENAI_API_KEY` |
| Anthropic Messages | `anthropic:ID` | `ANTHROPIC_API_KEY` |
| OpenCode Go | `opencode-go:deepseek-v4.1-flash` or `opencode-go:ID` | `OPENCODE_GO_API_KEY` |
| An endpoint in your user settings | `NAME:ID` | Its `key_variable`, if any |

Run `axio auth set opencode-go` to type a key with input hidden. Use
`openai` or `anthropic` for the other built-in providers. For automation,
`auth set PROVIDER --stdin` reads one line from a pipe. `axio auth list`
shows sources and `axio auth remove PROVIDER` removes the local copy.
A configured environment key takes precedence. Saving a key makes no
request. Check setup offline with `axio doctor`. Inspect effective settings
with `axio config` or trace a single value with `axio config get model --json`.
Use `/config` inside a session to include its overrides. To save a
default for future sessions, use `axio config set --user reasoning high`.
Remove that default with `axio config unset --user reasoning`.

Keys are scoped to the data directory. Axio uses macOS Keychain,
Windows Credential Manager or a private plaintext file on Linux.
Commands running as your user can read that file. A system store error
never switches to file storage. Custom endpoints use their own variables.

### Sign in with ChatGPT

In a build from this branch, run these commands in a terminal on the
machine with your browser. The published first alpha predates sign-in.

On macOS, your first ChatGPT sign-in uses private files by default.
Programs running as you can read both the key and the account file.
To use Keychain instead, run `axio auth storage chatgpt keychain`
before signing in. Existing ChatGPT accounts keep their storage setting.

```sh
axio auth login chatgpt
axio models --provider chatgpt
```

Continue with ChatGPT in your browser and approve plan access for Axio.
Return to your terminal to confirm which account is active. Keep the
callback URL private. Ctrl+C cancels the sign-in.

Choose a listed `chatgpt:ID` with `/model` or pass the full name to
`axio --model`. Login leaves your default alone.
To make a listed model your default, use
`axio config set --user model chatgpt:ID` with its actual ID.

Only the `chatgpt:` prefix uses your ChatGPT plan or credits.
`openai:ID` and bare IDs still use the API key. Axio never switches
between the two on failure. [Manage usage](https://chatgpt.com/settings/usage)
to check plan or app limits. The provider sets output limits for plan
requests. Axio reports tokens without estimating an API charge.
If you already have a custom endpoint named `chatgpt`, rename it and
update its model references before using either route.

`axio auth list` shows numbered accounts and which one is active.
Use `axio auth login chatgpt --new` for another account or workspace.
Use `axio auth login chatgpt NUMBER` to authorize a saved account
again and refresh its model list. Select the model again in open
sessions after switching accounts. `axio auth logout chatgpt` signs
out the active account. Append a number to sign out a different one.
Axio tries to revoke access and removes the local tokens. If revocation
cannot be confirmed, disconnect Axio in ChatGPT settings.

Axio encrypts account records in the data folder and checks for account
changes and sign-out on each request. On Linux, the key is in a private
file. On Windows, it is in Credential Manager.

On macOS, `axio auth storage chatgpt` shows the current setting without
unlocking the account. If it shows `keychain` and you want to avoid
prompts on later launches, run `axio auth storage chatgpt file` and type
`file` to confirm. Keychain may ask for access during the switch. To
switch back, run `axio auth storage chatgpt keychain` and type `keychain`.
All ChatGPT accounts in this data folder switch together. Your sign-in
and API keys stay intact.

**Keep the credentials directory private.** On Linux and in macOS file
mode, anyone with a copy of both files can recover the tokens.

### Custom endpoints

An endpoint is a server that speaks the Chat Completions API, such as a
gateway or a model server on your machine. Define it in
`user-settings.json`, with the models it serves:

```json
{
  "model": "local:coder",
  "endpoints": {
    "local": {"base_url": "http://127.0.0.1:8080/v1", "models": ["coder"], "local": true},
    "gateway": {
      "base_url": "https://gateway.example.test/v1",
      "models": ["model-a"],
      "key_variable": "GATEWAY_API_KEY"
    }
  }
}
```

An endpoint must use HTTPS unless it is marked `"local": true`. A local
endpoint may use plain HTTP, connects only to loopback addresses and
never receives `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`,
`OPENCODE_GO_API_KEY` or another
endpoint's key. Without `key_variable` it sends no key. A project's
settings can choose one of these models but cannot define an endpoint.
Give a model its context window with `"context_windows": {"coder":
32768}` in its endpoint, so Axio can show how full the context is and
compact it before it overflows.

### Reasoning level

Choose how much the model reasons with `--reasoning LEVEL`, the
`reasoning` setting or `/reasoning LEVEL` in a session: `off`,
`minimal`, `low`, `medium`, `high`, `xhigh` or `max`, or `default` for
the model's own. `/reasoning` shows the levels the model has and the
one in effect. A level the model lacks becomes the nearest it has, with
a notice. Axio sends a level only where its bundled model list, or an
endpoint's `"reasoning"` list such as `["low", "medium", "high"]`, says
which levels the model accepts; otherwise the model uses its default
and a notice says so.

## Work in a session

Run `axio` in a terminal to open an interactive session. Type a prompt
and press Enter. Answers render as Markdown as they stream, with
headings, lists, code and tables fitted to the window, and links that
show where they go. By default, Axio asks before changing files or running commands,
showing each edit as a diff and each command it would run. Keys typed
as a review opens go into the draft. Backspace removes them.
The status row shows the active model and, when available and space
allows, context use, estimated spend and the folder. A running
command shows its latest lines and how long it has run. Esc stops a
running command, Ctrl+C stops the turn, Ctrl+O opens the details of a
finished call, including its bounded result, and Ctrl+D or Ctrl+C
twice exits. Type `/` for local commands. `/status` shows the workspace,
model and resume command. `/usage` shows the latest breakdown and
session totals. `/exit` closes an idle session.

While Axio works, Enter queues a follow-up. `/queue` counts waiting
prompts. `/queue edit` returns all of them to your draft in order.
`/stop` cancels the turn and brings queued work back to the editor.

Type `@` to pick a file in this folder. Reopening the picker refreshes
the list in the background, including changes made in other editors.
Sending `@path` or
`@path:10-40` attaches that file, or those lines, as a read.
Quote paths with spaces, as in `@"my notes/plan.md":10-40`.
Press Ctrl+G while idle to choose a provider without losing a draft.
Use ↑ and ↓ beyond the draft's lines to recall prompts on this branch.
Ctrl+R searches them. Enter fills the editor and Esc cancels the search.

Use `/permissions` to inspect the approval rules that apply. Use
`/undo list` to choose a change set and review the files before
restoring them. Undo leaves changes made by shell commands alone.

`/provider` opens
the provider list. Select a provider to see its models. Enter adds a
missing built-in key at a hidden prompt. Switch columns with Tab or
the left and right arrows. Type to filter, then press Enter on a model
to use it for this session or Ctrl+S to save it as your default.
`/model` opens the same picker at your current model.
`axio --model ID` chooses one at
launch. `/new` starts a new session and keeps the current one to
resume. `/resume` lists this
folder's other sessions to continue one, `/branch` goes back to
before an earlier prompt to revise it, `/compact` summarises older
work, with an optional note on what to keep, and `/reasoning` shows or
changes the reasoning level. Near a known model's context limit, a turn
summarises older work on its own before its next request and says so.

## Try it on real work

Keep an evaluation build apart from the checkouts you develop in, so
the version you use stays put while the code changes. From a checkout:

```sh
git worktree add --detach ../axio-eval origin/main
cd ../axio-eval
just build
```

`target/release/axio --version` then names the commit it was built
from, which belongs in every bug report. Run it by its full path, or
define an alias of your own. `AXIO_DIR` gives it one folder for its
settings, instruction file, sessions and trust decisions, apart from
any other install:

```sh
alias axio-eval='AXIO_DIR="$HOME/.local/share/axio-eval" /path/to/axio-eval/target/release/axio'
```

Use `axio-eval` in place of `axio` in every example and resume command.
The binary cannot see the shell alias. Recreate it in each new shell.
The evaluation build leaves your installed executables and `PATH` alone.
To move to a newer commit, run `git fetch` and
`git switch --detach origin/main` in the evaluation checkout, then
`just build` again.

## Run one task

`axio ask "Fix the failing test"` runs one task without a terminal. The
prompt can also be the first line of stdin. Use `axio -p` or
`axio --print` to read a whole pipe as one prompt, including internal
line breaks. End the pipe to submit it. The limit is 65,536 bytes
excluding one final LF or CRLF. Both forms take the same options and
single prompt argument as `ask`.

Answer text goes to stdout and diagnostics to stderr, including a line
for each call, such as `Ran cargo test · done in 4.2 s`, unless `--json`
is given. By default, reads inside the working
directory run and every other call needs approval, which a headless run
cannot give, so it refuses them. Rules widen or narrow that:

```sh
axio ask --allow edit_file --allow "shell:cargo test *" "Fix the failing test"
```

`--ask` and `--deny` add the other kinds of rule, and deny wins over ask
and ask over allow. `--json` writes events as JSON Lines (experimental).
Exit codes are 0 for success, 1 for a failure, 2 for a usage or input
error and 130 when interrupted.

By default a completed turn can exit 0 even if a tool failed or was
refused. Use `axio ask --strict` or `axio -p --strict` to exit 1 if any
tool call did not succeed or command cleanup was incomplete. The run
still finishes and keeps completed edits. A successful retry does not
clear an earlier failure. In the last JSON line, compare `turn_outcome`
with `outcome` and inspect `tool_calls`, `refusals` and `cleanup`.

## Usage and cost

After each turn, Axio shows the tokens it used and an estimated cost,
such as `1,250 tokens in (730 cached) · 101 out · ~$0.0037`. Once a
session has earlier turns, each line adds its cost so far, and an
interactive session shows its total on exit. `axio ask` writes the line
to stderr, and its `--json` events carry the same counts and costs.
Estimates use prices bundled with Axio for the OpenAI and Anthropic
models it knows, each recorded with its source page and the date it was
checked; your provider's bill is authoritative. A model without bundled
prices has no cost estimate. The interactive turn line omits missing
prices. Check `/usage`, the exit summary or `axio ask` for an explicit
`cost unknown`.

The line ends with how much of the model's context window the
conversation fills, from the latest reply's count, such as `context
529 of 2,000 tokens (26%)`. An estimate starts with `~`. When the window
is unknown, the interactive line shows only the token count.
`/usage` and `axio ask` spell out `estimated` and `window unknown` when
applicable. With `--json` the result's `context` carries the same
value. When a provider refuses a request as too long for the model
before replying, Axio compacts the conversation once, says so, and
sends the request again; if it is still too long, the turn ends.

## Sessions

Sessions live in Axio's data folder. If you set `AXIO_DIR`, use the same
value when resuming. `--continue`
continues the latest session in the current folder, `--session ID`
continues a session by its id, a unique start of it or its log path,
and `--new-session ID` starts one with an unused id. Each works with
`axio` and `axio ask`. For a session from another folder, `axio ask`
exits 2. Run it in the original folder or use `axio --session ID` to
review both paths and confirm. Continuing here leaves the recorded
folder unchanged, so Axio asks again next time.

`axio sessions` lists the current folder's sessions, newest first, with
their ids, when each was last written, their turns and first prompts.
`--search TEXT` keeps those with a prompt that contains the text.
`--offset N` skips N matching sessions before applying `--limit N`
(50 by default). For example, `axio sessions --offset 50` lists the next
page. Add `--json` for one object per session. Lists and paged exports
exclude session IDs that Axio would need to redact.

`axio sessions export ID` writes Markdown to stdout. Use `--latest` in
place of the ID for the latest session here. Add `--full` for each tool
call's arguments and output or `--output FILE` to write a new file.
`axio sessions export ID --json` writes a transcript with message roles
to stdout only, for a session in the current folder. Both formats redact
credentials and omit reasoning, settings and the session's environment.
Neither command opens a connection.

For long transcripts, add `--page latest` with an exact ID, then
use the returned snapshot with `--page N --snapshot TOKEN` to read
an earlier page. Use `--page all --snapshot TOKEN` for
[one JSON line per page](docs/architecture.md#listing-and-export).

## Settings and project trust

`axio config set --user NAME VALUE` and `axio config unset --user NAME`
change just `model`, `reasoning` or `turn.max_steps` in your user file.
They keep other settings and print the value that applies here, so you
can see if a project or environment override still wins. Add `--json`
for the same output as `config get NAME --json`. These commands work
offline and leave project files and trust decisions alone.

Settings are JSON files. `user-settings.json` sits in `~/.config/axio`
(`%APPDATA%\axio` on Windows), beside a personal `AGENTS.md`. If you
set `AXIO_DIR` to an absolute path, Axio looks for both files directly
in that folder and stores its session data there too. A
project's `.axio/project-settings.json` and `.axio/local-settings.json`
apply only after you trust its folder. `axio` asks once, and again when
what those files would apply changes. A project can choose the model
and reasoning level and add ask and deny rules, never allow rules or
endpoints. Your own settings can also set `compaction.thresholds`, the
context use in tokens at which a model's turns compact on their own,
which wins over the threshold a model's window gives, and
`turn.max_steps`, the most requests one turn may send: 200 by default,
1 to 1,000, or `axio ask --max-steps N` for one run.
`AXIO_MODEL` and flags
override every file. Requests also carry the project's `AGENTS.md`
files, from the repository root to the working directory, and a short
note of where the session started: the folder, operating system,
shell, date, model, what runs without approval and the Git branch. In a
trusted project, Axio also runs Git, with the project's hooks and
filters switched off, to summarise the working tree.

`axio providers` lists providers, key availability and model counts.
Try `axio models --provider opencode-go --ready flash` to narrow the
catalogue by provider, local readiness and name. A configured key
does not guarantee account access. `axio doctor`
checks the folders, settings files, project trust, default model, its
key and your endpoints, and gives a fix for each problem. All three read
settings, the environment and saved credentials without printing keys
or making requests. `--json` writes one object per line.

## Development

Start with the [architecture](docs/architecture.md), [roadmap](docs/roadmap.md)
and [performance plan](docs/performance.md). The [vision](docs/vision.md),
[capability specification](docs/capabilities/README.md),
[target architecture](docs/target-architecture.md) and
[interaction design](docs/interaction.md) describe where Axio is going.
The owner's [decisions](docs/decisions.md) settle the choices they left
open.

The [CLI](src/main.rs) uses the [turn engine](crates/axio-core/src/lib.rs),
the [runtime](crates/axio-runtime/src/lib.rs) and the
[terminal renderer](crates/axio-term/src/lib.rs). The runtime owns
providers, tools and session storage. Two codec packages handle
OpenAI Responses and Chat Completions, and Anthropic Messages.

GitHub Actions runs the [checks](.github/workflows/ci.yml) on Linux,
macOS and Windows with the [pinned Rust toolchain](rust-toolchain.toml).
Code changes require Linux and Windows to pass. The macOS check is
advisory for merges. Documentation-only changes get a shorter Linux
check. [Release rehearsal and the alpha release](docs/alpha.md) require
all three platforms.
The [development setup](CONTRIBUTING.md#development-setup) covers
prerequisites, the optional `just` helpers, local checks, worktrees and
T3 Code.

Contributions are welcome. Start with a [bug report](https://github.com/umbral-au/axio/issues/new/choose),
a documentation improvement or a small fix. For larger changes, discuss
the idea in an issue first. See [Contributing](CONTRIBUTING.md) for how
we review and merge changes.

Please report sensitive issues [privately](SECURITY.md).

## Licence

[Apache License 2.0](LICENSE)
