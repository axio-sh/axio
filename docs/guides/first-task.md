# Your first task

This series is available from source. No installer, shortcut or desktop
app ships with the candidate. Keep your old executable, settings and
sessions. The new CLI does not migrate earlier data from `~/.axio` or
`AXIO_HOME`. A project's `.axio` folder is separate from that home folder.

## Build and identify your copy

Use Git, Rust through rustup (the checkout pins the toolchain), and a
native linker. On macOS install the command line tools. On Linux install
a C toolchain, pkg-config and OpenSSL development headers. On Windows
use Visual Studio Build Tools with C++ and a Windows SDK. The rehearsal
targets Apple silicon, Linux x86-64 with glibc and Windows x86-64 with
MSVC. Windows interactive use is still being tested.

In a fresh checkout of the reviewed revision, run:

```sh
git rev-parse HEAD
cargo build --release --locked
./target/release/axio --version
```

In PowerShell use `.\target\release\axio.exe --version` for the last
step. Keep the Git revision alongside the version. Plain Cargo builds
can omit the revision. On a clean checkout with Bash and just, `just
build` embeds a short revision. Check `type -a axio` or PowerShell's
`Get-Command axio -All` to identify older installations. Use the absolute
path of the new executable wherever this guide says `axio`.

## Keep the trial separate

If you already use Axio, choose a new private folder outside the project.
Set `AXIO_DIR` in a dedicated terminal before setting up a key or model.
For example, in Bash or Zsh, run

```sh
export AXIO_DIR="$HOME/.local/share/axio-trial"
```

In PowerShell, run

```powershell
$env:AXIO_DIR = Join-Path $HOME 'axio-trial'
```

Use the same absolute path in each new terminal for every trial command,
including `auth`, `config`, `doctor` and `sessions`. It selects the settings,
saved keys and session history. Changing the executable name alone leaves
these locations unchanged. Environment variables and project settings
can still affect the trial.

## Try Desktop offline

Axio Desktop builds separately from the CLI. Follow the Desktop link in
the [overview](../../README.md) for platform requirements and launch
commands. Choose **Try Nocturne** to explore a disposable sample without
signing in. Change a line, open **Changes** and review the unsaved edit.
Select text in the editor and choose **Add selection**. Read the draft,
then undo the insertion. Nothing goes to a provider during these steps.

For an agent turn, check the project and model in the send confirmation.
**Read only** blocks file changes and shell commands. **Review actions**
lets you review each proposed change or command separately. Approving a
command runs it with your account permissions and can return its output
to the provider. Both modes can send project data and incur charges.

## Choose a model

With a build from source, you can use your ChatGPT plan or credits.
The published first alpha predates sign-in. On macOS, your first
sign-in uses private files by default. Programs running as you can read
the key and account file. If you prefer Keychain, run
`axio auth storage chatgpt keychain` first.

Run `axio auth login chatgpt` in a terminal and approve Axio in your
browser. Run `axio models --provider chatgpt` and choose a listed
`chatgpt:ID`.

In a disposable project with a `notes.txt` containing the word `draft`,
start `axio` and type `/provider`. Move with ↑ and ↓. Under **Needs a key**,
press Enter on a built-in provider, enter your key at the hidden prompt
and press Enter again. Use → to view models, type to filter and press
Enter on one to use it for the session. Use ← to change providers.
**Authenticated** means Axio found a key or a signed-in account.
Axio checks API key access when you send a request. Highlight a
provider to see which credentials it uses. Move to the model pane
before using Ctrl+S to save a default.

If a model or built-in key is missing, press Enter on the empty prompt
to open setup. Already typing? Ctrl+G keeps your draft while you choose.
Esc closes the picker. Choosing a model never submits the draft.
Review it and press Enter to send.

For shell setup, run `axio providers` and `axio models --provider opencode-go`.
Choose a model your account allows. For example:

```sh
axio auth set opencode-go
axio auth list
axio --model opencode-go:deepseek-v4.1-flash
```

Enter the key only at the hidden prompt. Use the [provider table](../../README.md)
for other providers, environment overrides and storage details.
`axio doctor` checks local configuration without validating a key online.
A launch flag lasts for that session. To save a default, highlight a
model in `/model` and press Ctrl+S. To run one task on any platform,
including Windows, use
`axio ask --model opencode-go:deepseek-v4.1-flash "Summarise notes.txt"`.

## Review the work

Sending a prompt can incur charges and send project context to your
provider. Review any project trust question before accepting. Start
with “Read notes.txt and explain what it says.” Then ask “Change draft
to final in notes.txt using edit_file.” Inspect the path and diff.
Decline if the proposal changes anything else. Ask for a revision or
approve the intended change and inspect the file yourself. For a shell
proposal check the entire command and its working directory. Declining
a call leaves that operation unperformed. `/undo` covers file tools and
cannot reverse a shell command.

To find a change, type `/undo list`. Use ↑ and ↓ to choose a set,
then press Enter to review it. To go straight to the latest review,
type `/undo 1`. Check which files will be restored
and which newly created files will be removed. Scroll with ↑ and ↓.
If the list cannot fit, enlarge the terminal. Esc cancels. Press
`r` to confirm. If a conflict blocks the latest changes, `/undo 2`
can review the previous independent change set. Numbers count remaining
change sets from newest to oldest. Shell changes stay in the list
even after you undo the file edits from the same turn. You can
review those paths, but Axio leaves them untouched.

Use Ctrl+R to find a prompt on the current branch. Enter copies it
into the editor for changes. Esc leaves your original draft alone.
Check `/status` for the current workspace, model and resume command.
Use `/usage` for costs and token counts. Exit with `/exit` or Ctrl+D
while idle.

## Resume the task

Return to the same working folder with the same `AXIO_DIR`. Run
`axio --continue` to reopen the latest session. The command shown by
`/status` and on exit includes the launcher name, but omits its directory
and `AXIO_DIR`. If you run from a build folder or use an alias, replace
the launcher name with your absolute executable path or trial alias.
Keep any `--model` argument to reuse your selection. To switch models,
use `/model` before the next prompt. The new model receives the earlier
conversation and a note about the change with that prompt.

In Desktop, open the same project and choose **Load saved chats**.
Use **Search saved** to find a question across chats in that folder.
Within a long chat, open Find and press Return to include replies on
other pages. Shift-Return goes back. A restored chat keeps its session
ID. Choose **Copy ID** in the title menu and use `axio --session ID`
in the same folder to continue in the CLI.

Use `/resume` to choose another or `/branch`
to revise an earlier prompt. See [local commands](../commands.txt) and
[troubleshooting](troubleshooting.md).

## Personalise the terminal

Open `/settings` between turns. The heading names the profile Enter
will update (`default` on first use). Up and Down select a field. Left
and Right preview a value, with its previous value alongside when
space permits. End jumps to Notifications. Choose `off` to mute the
terminal bell. One row above, set Reasoning to `hidden` to hide summary
previews and their timer. Ctrl+T still shows tool activity. Enter saves
the whole profile for future sessions. Esc discards the preview.

To keep a different layout for one folder, open `/settings workspace`.
Enter saves a copy of the current design with your edits. The heading
**Settings · this workspace** tells you that further `/settings` edits
apply only here. Other folders, including subfolders, keep their own
defaults. Run `/settings reset-workspace` to remove this folder's copy
and immediately return to the global profile.

Axio stores these copies in `workspace-appearance.json` in your user
configuration directory. Moving a folder changes its identity. A
symlink to the same folder uses the same copy.

For session-only changes, open `/appearance`. Use Up and Down to choose a setting,
Left and Right to preview it, Enter to apply or Esc to go back. Use
`/keybindings f2` or `/keybindings f4` to open the same picker over a
draft. `/keybindings off` disables that shortcut.

Try `/layout conversation`, `/theme iris` and `/composer box`. Use
`/layout` and `/theme` without arguments to list the choices. The
classic layout keeps the original terminal defaults. A small terminal
can drop a frame or the status line to keep room for input. Colours
depend on terminal support and respect `NO_COLOR`.

Changes last for this session. `/appearance save studio` saves or
replaces the named design in `appearance.json` in the user configuration
directory and selects it at the next launch. Use `/layout studio` to
recall it. If another session saved first, restart before saving.

### Choose a layout

| Command | Composer | Activity |
| --- | --- | --- |
| `/layout compact` | Bare prompt, tight spacing | Groups related reads and searches |
| `/layout comfortable` | Horizontal rules and extra space | Groups related reads and searches |
| `/layout detailed` | Box when space permits | Individual calls and an expanded activity panel |

These three layouts keep your theme, status fields and notification
preferences. Ctrl+T folds or expands activity. Choose the same layouts
from `/settings` to save one for future sessions. If a saved profile
shares a name, `/layout compact` recalls the profile and
`/layout preset compact` selects the built-in layout.

### Choose footer fields

Open `/status fields` between turns. Move with Up and Down, toggle
with Space and check the preview at the bottom. Enter applies the
selection. Esc cancels. Open `/settings` and press Enter to save it.
The approval policy and `no sandbox` stay visible when the footer fits,
even with all optional fields off. Use `/permissions` to see the rules.

### Custom colours

Try `/theme custom #ffddaa #112233` for warm text on a dark surface.
Enter applies the preview and Esc leaves your theme alone. To keep
several pairs, create `themes.json` beside your user `appearance.json`.

```json
{
  "dawn": { "accent": "#123456", "surface": "#ffffff" },
  "night": { "accent": "#ffddaa", "surface": "#112233" }
}
```

Run `/theme import` to browse, or `/theme import night` to start on
night. Each import reads the file again. Use up to 64 names of 1–32
ASCII letters, digits, hyphens or underscores. Each entry needs exactly
two six-digit hex colours with at least 4.5:1 contrast. If any entry
is invalid the catalogue stays closed. Project files are ignored.

The accent always carries its background. In 256-colour terminals
Axio uses the nearest cube colours and switches the text to black
or white if necessary. Basic terminals use their own palette and
`NO_COLOR` still applies. Save with `/settings` to keep a copy even if
the original file changes. Reopen `/theme import` to take later edits.

### Inspect a session

Press F3 or enter `/inspect` while Axio works or between turns.
Scroll up to pause following a reply and press End to follow it again.
Esc returns to the draft while work continues. Ctrl+C also stops the turn.
Axio returns inline for approvals, when a turn ends or when 256 KiB of
output is waiting for scrollback.

Tab cycles through the
workspace, inspector, review and command centre. Choose the initial view
with `/layout workspace`, `/layout inspector`, `/layout review` or
`/layout command-centre`. The conversation stays in normal scrollback.

Use Left and Right to select an item, Up and Down to scroll, and
Page Up, Page Down, Home or End to move farther. At 72 columns or wider,
a list appears on the right. Use `[` and `]` to change the split.
F3, Esc or q closes the view and returns to the draft. The viewer shows
up to 100 recent prompts with reply previews up to 48 KiB each. In
the workspace press `/` to search prompts and replies, Enter to keep
the filter and Left or Right to navigate. Esc clears the filter first.
The inspector shows the session's
recent call details. It cannot approve actions or run tools.

In `/appearance` or `/settings`, select **Motion** and use ← or →.
The default, **still**, shows elapsed time. **Pulse** adds a mark that
changes once a second. **Reduced** hides the pulse, live timers and
retry countdowns. You can still see what Axio is doing, why it is
waiting and how to stop it. Completed work can still show its duration.

### Try an offline session from source

Build with `cargo build --locked` and run `python3 scripts/terminal_demo.py`
from the repository root in an interactive terminal with Python 3.10
or later. The demo opens the debug binary in a disposable workspace.
Try `/layout conversation`, then send a prompt. The script reads two
files and proposes a one-line change. Approve or decline, inspect the
result with F3, then use Esc and Ctrl+D to exit. The script uses no
provider and removes the demo settings and workspace when it exits.
