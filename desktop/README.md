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
2. In `guide.json`, change `UTC` to `Australia/Perth`. Open the sample
   README and return. The blue dot marks the unsaved edit.
3. Press **⇧⌘D** to compare the draft with the last loaded or saved copy.
   Press it again to return to the editor. Save with **⌘S**.
4. Press **⌘J** and run `cat guide.json` to see the saved value. Switch
   projects and return. The terminal keeps its working directory.

## Ask about a project

Choose **Agent** after opening a folder, or write on the scratchpad and
choose **Move draft to project**. If the project already has a draft, the
scratchpad keeps yours. Opening a folder never sends a prompt.

**Default model** follows the CLI configuration. **ChatGPT** selects
`chatgpt:gpt-6-luna` for the current project in this window. Availability
depends on the account. The helper uses the CLI's settings, credentials
and session storage. Run `axio doctor` in the terminal to check setup.

Click **Send** or press **⌘Return** and review the project and model.
The provider may receive the prompt, previous conversation, instructions
and saved files, including hidden files that the editor omits. Usage may
incur charges. Only use folders you trust. Unsaved buffers and terminal
output are not attached automatically. The app denies shell commands and
file changes to the agent. This restriction does not apply to you.

**Stop** interrupts a turn and keeps the partial reply visible.
**Use prompt again** fills an empty composer without sending.
**New** starts a fresh conversation. Copy the session ID before switching
if you want to continue it later with `axio --session ID` in the same folder.
The CLI uses its own permission settings when you resume there.

## Terminal and shortcuts

**Terminal** starts an interactive zsh in the project folder. Commands
run with your user permissions and can change files and access the network.
The shell starts with `-f`, a minimal environment, your home directory and
the bundled `axio` first on PATH. It omits interactive startup files,
aliases and inherited API keys. Hiding or expanding the pane keeps it alive.

| Action | Shortcut |
| --- | --- |
| Open a project | ⌘O |
| Return to the agent or scratchpad | ⌘N |
| Review a prompt before sending | ⌘Return |
| Stop the project’s agent turn | ⌘. |
| Show or hide the terminal | ⌘J |
| Interrupt a command or exit an idle shell | Ctrl+C or Ctrl+D |
| Copy the visible terminal screen or paste plain text | ⌘C or ⌘V |
| Save or save a separate copy | ⌘S or ⇧⌘S |
| Toggle edit review or reload from disk | ⇧⌘D or ⇧⌘R |
| Toggle the sidebar or adjust its width | ⌘B or ⌥⌘← / ⌥⌘→ |

Use **Restart** after shell exit. Refresh **Files** to see new files.
Multiline paste requires bracketed paste support. The terminal keeps
2,000 scrollback rows. Resizing can truncate earlier lines. Mouse reporting
and selection within the terminal are unavailable. Detached processes and
jobs that ignore hangup may survive closing the window.

## Limits

- Each project keeps one active conversation in this window. The view
  holds 100 turns, with a 4 MiB limit per message or event. There is no
  saved-session browser or crash recovery. Save drafts before closing.
- The file browser lists up to 500 entries per folder and skips hidden
  paths and symbolic links. The editor handles UTF-8 text up to 1 MiB.
  Switching documents resets undo history. Disk operations can pause the UI.
- Review shows one replacement block, which can include unchanged lines
  between edits. It does not use Git.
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
