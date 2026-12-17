# Axio Desktop for macOS

Open a project, ask about saved code and make your own edits in one window.
This experimental source build includes the Axio CLI from the same checkout.
It leaves installed commands alone. The alpha archives contain only the CLI.

## Build and open

Use a Mac with Xcode command line tools, Python 3, rustup and the toolchains in
[the CLI](../rust-toolchain.toml) and [desktop](rust-toolchain.toml).
From the repository root, prepare the dependencies while online. Repeat
this on a fresh machine or after a lockfile change. The script also
resolves the separate lockfile GPUI reads when building its Apple shaders.

```sh
./desktop/fetch.sh
```

Then build offline and open the locally signed development bundle.

```sh
./desktop/build.sh
open desktop/target/debug/Axio.app
```

These paths assume the default Cargo target directory. If you override
`CARGO_TARGET_DIR`, use a dedicated directory for this checkout. The build
prints the app path. The ad hoc signature is for local use only.

## Try it without a provider

1. Choose **Try Nocturne**. The build puts an editable copy of the sample
   beside the app. Rebuilding preserves it. Cleaning the target directory
   deletes that copy, so keep work you care about elsewhere.
2. In `guide.json`, change `UTC` to `Australia/Perth`. Open **Files**,
   select the sample README and return to the guide. The edit stays open.
3. Open **Changes** and choose **Review** under **Unsaved edits**.
   Press **⇧⌘D** to return to the editor. Save with **⌘S**.
4. Press **⌘J** and run `cat guide.json` to see the saved value. Switch
   projects and return. The terminal keeps its working directory.

## Review the interface offline

A development script stands in for the provider, so you can review
replies, tool steps and failures without signing in. Start the app
binary from a terminal so it inherits two variables, and pass a project
folder to open.

```sh
review=$(mktemp -d)
cat > "$review/script.json" <<'EOF'
{"replies": [
  [{"text": "Reading. "},
   {"tool_call": {"id": "r1", "name": "read_file", "arguments": {"path": "README.md"}}}],
  [{"pause_ms": 1500}, {"text": "The README describes the project."}]
]}
EOF
AXIO_DIR="$review" AXIO_DEV_SCRIPT="$review/script.json" \
  desktop/target/debug/Axio.app/Contents/MacOS/Axio path/to/project
```

- `AXIO_DEV_SCRIPT` names a JSON file of at most 1 MiB with a `replies`
  array. Each reply answers one request to the model, in order. A turn
  that calls tools makes another request after them, so the next reply
  answers the tool results. Every turn runs a new engine and starts
  again from the first reply. A request with no reply left fails as a
  provider error.
- Each reply is an array of steps. A step is an object with exactly one
  key: `text` or `reasoning` with a string, `tool_call` with an `id`, a
  `name` and `arguments` as an object or a JSON string, `pause_ms` with
  a number of milliseconds, or `fail` with `true` to end the reply with a
  provider error. Any other step makes the turn fail to start.
- `AXIO_DIR` must be an absolute path. The bundled engine keeps its
  settings, credentials and sessions there, so the review leaves yours
  alone and **Load saved chats** lists only sessions from that folder.

The composer shows **Offline fixture** in place of the model, and each
send asks **Run the offline fixture?** first. The agent still refuses
shell commands and file changes. The terminal does not inherit either
variable, so `axio doctor` there checks your usual setup.

## Work beside a chat

Use **Files** or **Changes** to open a pane beside the conversation.
Drag the divider to resize it. In a narrow window, choose **Chat** to
return to the conversation. **⌘L** focuses the prompt and keeps the pane
open when the window has room for both. **⌘W** closes the pane.
**Terminal** opens below the workspace and stays with the project.

**Changes** separates two comparisons.

- **Unsaved edits** compares each draft with the last loaded or saved
  copy. You can review drafts even outside a Git repository.
- In a Git working tree, the first visit also compares tracked files
  on disk with HEAD. Expand a file to inspect its patch. **Refresh**
  takes a new snapshot. The snapshot is marked out of date after you
  save a file, submit a command in the terminal or a turn ends. Typing
  without pressing Return leaves it alone. Refresh yourself after
  switching branches or changing files elsewhere, which can go
  undetected.

The snapshot combines staged and unstaged changes. It skips hidden and
untracked paths, submodules and mode-only changes. It compares raw bytes
without running filters, so line endings and filtered files can differ
from Git's own diff. Large comparisons may be partial. The view lists up
to 500 changes and shows up to 400 patch lines per file. Binary files
and files over 1 MiB have no text preview.

## Ask about a project

Open a folder and type in the composer, or write on the scratchpad and
choose **Move draft to project**. If the project already has a draft, the
scratchpad keeps yours. Opening a folder never sends a prompt.

**Default model** follows the CLI configuration. **ChatGPT** selects
`chatgpt:gpt-6-luna` for this chat. New chats inherit that choice.
Reopened sessions start with **Default model**. Availability
depends on the account. The helper uses the CLI's settings, credentials
and session storage. Run `axio doctor` in the terminal to check setup.

Click **Send** or press **⌘Return** and review the project and model.
The provider may receive the prompt, previous conversation, instructions
and saved files, including hidden files that the editor omits. Usage may
incur charges. Only use folders you trust. Unsaved buffers and terminal
output are not attached automatically. The app denies shell commands and
file changes to the agent. This restriction does not apply to you.

One turn can run per project. While it runs, type a follow-up and send
it yourself when ready. **View run** returns to the active chat.
**Stop** interrupts the turn and keeps the partial reply visible.
**Use prompt again** fills an empty composer without sending.

A failed turn says why in one line, such as a missing model, sign-in or
an unreachable provider. **Show details** reveals the engine's error
output with credentials, keys, tokens, email addresses and home folder
paths removed, up to 24 lines or 2,000 bytes. Removal relies on
patterns, so read the text before you share it. **Check setup in the
terminal** opens the terminal with `axio doctor` typed but not run.
Press Return there to run it. If a command is still running, the app
asks you to type it once the shell is free.

## Read a reply

Replies render Markdown, including headings, emphasis, lists, quotes,
tables and code. Select any part of the conversation and copy it with
**⌘C**. **Copy** beside a reply or a code block copies just that text.
Long code lines wrap. Tables are simplified to plain rows of text, and
HTML in a reply is shown as text.

Each tool step names what it acted on, such as the file it read or the
pattern it searched for, up to 80 characters. A file inside the project
is shown as a link. A link to a file in the project opens it beside the
chat. A web link
asks first and shows the full address. Any other link is refused. In
the conversation, Tab and ⇧Tab walk its links and Return follows the
selected one. While you read earlier text, a reply that is still
arriving leaves your place alone. The view follows new text only when
you are at the end. VoiceOver announces when a reply finishes.

## Return to a chat

Choose **New chat** to keep a separate draft. **Search chats** filters
by title or project path. Use the title menu to pin, rename or archive
a chat. Choose a row in **Archived chats** to restore it. These choices
and unsent drafts last only for this window. Archiving leaves the saved
session intact.

After restarting, open the same folder and choose **Load saved chats**.
The bundled CLI lists up to 50 recent sessions for that folder.
Choose a ready chat to read its redacted history and continue it.
**Refresh history** updates the list. Chats in use, damaged logs and
newer formats cannot be opened here. Loading history sends no prompt.

To continue in the CLI, choose **Copy ID** from the title menu and use
`axio --session ID` in the same folder. The CLI uses its own permission
settings when you resume there.

## Terminal and shortcuts

**Terminal** starts an interactive zsh in the project folder. Commands
run with your user permissions and can change files and access the network.
The shell starts with `-f`, a minimal environment, your home directory and
the bundled `axio` first on PATH. It omits interactive startup files,
aliases and inherited API keys. Hiding or expanding the pane keeps it alive.

| Action | Shortcut |
| --- | --- |
| Open a project | ⌘O |
| Start a new chat or search chats | ⌘N or ⌘K |
| Focus the prompt or the open file | ⌘L or ⇧⌘E |
| Move to the next or previous control | Tab or ⇧Tab |
| Follow the link selected in the conversation | Return |
| Move to the next or previous region | ⌃Tab or ⌃⇧Tab |
| Close the open pane, or the window | ⌘W or ⇧⌘W |
| Toggle Files or Changes | ⌘1 or ⌘2 |
| Review a prompt before sending | ⌘Return |
| Stop the project’s agent turn | ⌘. |
| Show or hide the terminal | ⌘J |
| Interrupt a command or exit an idle shell | Ctrl+C or Ctrl+D |
| Copy the visible terminal screen or paste plain text | ⌘C or ⌘V |
| Save or save a separate copy | ⌘S or ⇧⌘S |
| Undo or redo in the focused editor | ⌘Z or ⇧⌘Z |
| Toggle edit review or reload from disk | ⇧⌘D or ⇧⌘R |
| Toggle the sidebar or adjust its width | ⌘B or ⌥⌘← / ⌥⌘→ |

Every control can be reached and used without a pointer. Tab follows
reading order through the sidebar, header, conversation, prompt, side
pane and terminal, and Return or Space activates the focused control.
A light ring marks it. Tab indents in a file you are editing and goes to
the shell in the terminal, so use ⌃Tab to leave either. The regions are
the sidebar, chat, side pane and terminal. ⌘W closes the terminal when
it has the keyboard, then the side pane, then a terminal that is still
open, and only then the window. With no file open, ⇧⌘E opens **Files**.

Errors stay in a red strip below the workspace, above any open
terminal, until you choose **Dismiss**. VoiceOver announces them. A confirmation clears at your
next action.

Use **Restart** after shell exit. Refresh **Files** to see new files.
Multiline paste requires bracketed paste support. The terminal keeps
2,000 scrollback rows. Resizing can truncate earlier lines. Mouse reporting
and selection within the terminal are unavailable. Detached processes and
jobs that ignore hangup may survive closing the window.

## Limits

- Each chat displays up to 100 new turns, with a 4 MiB limit per message
  or event, and lists up to 128 tool steps per turn. Failure details
  read the first 16 KiB of the engine's error output. Saved history shows the last 200 parts of an export up to
  4 MiB. There is no draft recovery after closing.
- Replies show images as links and never load them. Nested lists stop
  indenting after seven levels.
- The file browser lists up to 500 entries per folder and skips hidden
  paths and symbolic links. The editor handles UTF-8 text up to 1 MiB.
  Disk operations can pause the UI.
- Each file and each chat draft keeps its own undo history while the
  window is open, for the 64 most recent files and the 64 most recent
  drafts. Reloading a file from disk, sending a draft or replacing it
  with **Use prompt again** starts a new history.
- Draft review shows one replacement block, which can include unchanged
  lines between edits.
- Save checks for external changes before replacing a file. If it detects
  a conflict, use **Save copy** before **Reload**. A simultaneous write
  can still race the replacement. Mode bits are preserved, extended
  attributes and custom ACLs are not. Use disposable projects for evaluation.

## Check the build

Run `./desktop/check.sh` from the repository root after fetching dependencies.
It uses a temporary target by default and runs formatting, Clippy, packaging,
signature verification and tests. The tests use real local shells and a
scripted provider with isolated settings. They need no sign-in or live call.
The CLI's separate `just check` stays independent of the macOS toolchain.
