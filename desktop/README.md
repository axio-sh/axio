# Axio Desktop

Ask about your project, review proposed edits and run checks in one window.
This experimental source build includes the Axio CLI from the same checkout.
It leaves installed commands alone. The alpha archives contain only the CLI.

| To try | Start here |
| --- | --- |
| Edit files, review changes or ask an agent | [Build the regular app](#build-and-open). Confirm each agent turn and choose whether to review proposed actions. |
| Test dictation controls without audio | [Run the fixed-text demo](#try-the-voice-demo-offline). |
| Talk to a local model | Build with `--voice-local` for [macOS](#macos-local-voice-trial) or [Windows and Linux](#windows-and-linux-local-voice-trial). The trial starts with generated speech. Sending a draft to an agent requires a separate opt-in. |

## Build and open

Use Git, Bash, Python 3, rustup and the toolchains in
[the CLI](../rust-toolchain.toml) and [desktop](rust-toolchain.toml).
Install the desktop prerequisites for the platform you are building on.

- **macOS** needs Xcode command line tools. Only the optional Apple speech
  build invokes Swift. The ordinary app uses AppKit text controls.
- **Linux** needs Bash, a C/C++ compiler, pkg-config, the X11, Wayland,
  xkbcommon, XCB and fontconfig development packages, and a Vulkan driver
  for the window. The [desktop CI job](../.github/workflows/ci.yml) lists
  the Ubuntu packages. Both X11 and Wayland backends are enabled.
- **Windows** needs the MSVC C++ build tools and Windows SDK, a Windows
  version with ConPTY, and Git Bash for these scripts. Changes uses
  Git for Windows installed under Program Files. The Windows SDK supplies
  `fxc.exe` for the Direct3D shaders. If discovery fails on Windows, set
  `GPUI_FXC_PATH` to that executable.

For a Windows cross-build from another OS, a passing check or test suite
does not establish that the app can open a window. GPUI permits debug
checks with empty shader objects. For a runnable build set
`GPUI_SHADERS_DIR` to the directory of compiled `.cso` files from a
Windows build of the exact same `gpui_renderer_d3d11` version and shader
source. Without those files the cross-build warns and window creation
fails. Use the build script below on native hosts.

On Linux and Windows the GPUI editor and conversation view are written in
Rust. Neither platform needs the Apple SDK. These builds are experimental.
Run native tests on the intended host before relying on them for daily work.

On these platforms, ↑ and ↓ move by wrapped row and remember the horizontal
position across short lines. Hold Shift to select. Page Up and Page Down
move by the visible height with one row of overlap. Ctrl+Z undoes a run of
typing, Backspace or Delete. A one-second pause, moving the caret or leaving
the field ends the run. Paste, dictation and prompt recall each have their
own undo step. Undoing a replacement restores the original selection.

From the repository root, prepare the dependencies while online. Repeat
this on a fresh machine or after a lockfile change. The script also
resolves the separate lockfile GPUI reads when building its Apple shaders.

```sh
./desktop/fetch.sh
```

Build offline. On macOS open the locally signed development bundle.

```sh
./desktop/build.sh
open desktop/target/debug/Axio.app
```

On Linux and Windows, run the same build script in Bash. Launch
`desktop/target/debug/axio-desktop` on Linux or
`desktop/target/debug/axio-desktop.exe` on Windows. Keep the matching
`axio` or `axio.exe` helper beside the executable. No installed engine is
selected from PATH.

These paths assume the default Cargo target directory. If you override
`CARGO_TARGET_DIR`, use a dedicated directory for this checkout. The build
prints the app path. The ad hoc signature is for local use only.

## Try it without a provider

The shortcut examples use Mac labels. On Linux and Windows use Ctrl for
⌘, Shift for ⇧, Alt for ⌥ and Enter for Return. Ctrl+Y also redoes an edit.
Use Ctrl+Backspace or Ctrl+Delete to delete by word. In the terminal use
Ctrl+Shift+C, Ctrl+Shift+V and Ctrl+Shift+F for copy, paste and find.
Ctrl+C interrupts the foreground command.

1. Choose **Try Nocturne**. The build puts an editable copy of the sample
   beside the app. Rebuilding preserves it. Cleaning the target directory
   deletes that copy, so keep work you care about elsewhere.
2. In `guide.json`, change `UTC` to `Australia/Perth`. Open **Files**,
   select the sample README and return to the guide. The edit stays open.
3. Open **Changes** and choose **Review** under **Unsaved edits**.
   Press **⇧⌘D** to return to the editor. Save with **⌘S**.
4. Press **⌘J** and run `cat guide.json` (`type guide.json` on Windows)
   to see the saved value. Switch projects and return. The terminal keeps
   its working directory.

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
case "$(uname -s)" in
  Darwin) app=desktop/target/debug/Axio.app/Contents/MacOS/Axio ;;
  Linux) app=desktop/target/debug/axio-desktop ;;
  MINGW*|MSYS*) app=desktop/target/debug/axio-desktop.exe ;;
esac
AXIO_DIR="$review" AXIO_DEV_SCRIPT="$review/script.json" "$app" path/to/project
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
send asks **Run the offline fixture?** first. **Read only** blocks shell
commands and file changes. **Review actions** can apply real edits and
run real commands after confirmation. Use a disposable folder for that
test. The terminal does not inherit either variable, so `axio doctor`
there checks your usual setup.

## Try the voice demo offline

Regular builds have no voice controls. For a deterministic test without
any audio, run `cargo run --locked --offline --features voice-demo -- path/to/project`
from `desktop/`. The two hold buttons supply fixed text.

### Windows and Linux local voice trial

Build with `./desktop/build.sh --voice-local` and launch the resulting
desktop executable from the same shell. Configure absolute paths to
trusted, locally installed components in the launch environment. Libraries
run inside the app. Executables run with your user permissions. Never use
libraries, programs or models supplied by the project you are inspecting.
Axio resolves each configured path and refuses targets inside any project
opened since launch, even after you close that project. This check cannot
verify the origin or behaviour of components installed elsewhere.

| Setting | Local component |
| --- | --- |
| `AXIO_WHISPER_CLI` | Local whisper-cli executable with WAV input on stdin |
| `AXIO_WHISPER_MODEL` | Local whisper.cpp speech model file |
| `AXIO_VOSK` | Vosk shared library with the C API |
| `AXIO_VOSK_MODEL` | Extracted speech model directory for the spoken language |
| `AXIO_ESPEAK_NG` | eSpeak NG executable for generated samples and spoken replies |
| `AXIO_SDL2` | SDL2 shared library for explicit microphone mode and paired playback |
| `AXIO_SPEEXDSP` | Optional SpeexDSP 1.2 shared library for interrupting a spoken reply |
| `AXIO_LLAMA_COMPLETION` | Optional llama-completion executable with offline single-turn and simple I/O support |
| `AXIO_LOCAL_GGUF` | Optional local chat model file with a conversation template |

Choose one recognition engine for the trial.

- Set both Whisper paths for English transcription after a pause or on
  release. Axio holds up to 30 seconds of mono audio in memory and pipes
  a WAV to the executable. Hands-free input closes after about 720 ms of
  quiet following speech. Transcription can continue for up to 45 seconds
  with the microphone off. Escape cancels it. A smaller model can reduce
  delays on CPU-only machines.
- For streaming recognition with Vosk, leave both Whisper settings unset
  and set the Vosk library and model directory. If either Whisper setting
  is present, Axio requires the complete Whisper setup.

The sample route uses generated speech from eSpeak NG. Typed workspace
status works without speech components. Nothing downloads a model or
falls back to a service. Free-form replies require both conversation
paths. Axio sends the question and recent completed turns to the local
process through standard input. Text appears as the local process writes
it. Use a model that returns a direct answer or marks leading reasoning
with explicit tags. Axio hides supported reasoning blocks and the
completion program's `[end of text]` marker. A missing terminator or an
unfinished block prevents speech and recall of that answer.

Only `AXIO_VOICE_SOURCE=microphone` enables the microphone route. Start
capture by holding a voice control or explicitly starting a foreground
conversation. The OS controls device permissions. Escape ends the turn.

With SpeexDSP configured, Axio can listen during its own spoken reply in
a foreground conversation. When **Speak to interrupt** appears, start
talking and keep going through the pause. A short noise may briefly pause
the reply. If you keep talking, Axio stops playback and keeps the start of
your question. A phrase that repeats the reply may be filtered out.

Without echo control, or if it fails to start, Axio waits for the reply
to finish before listening again. Use **Speak now** to cut the reply
short. If the audio streams lose sync, Axio ends the turn. Start a new
conversation to try again. Headphones can reduce speaker feedback.

For the Linux audio checks, set the eSpeak NG, SDL2 and SpeexDSP paths
above and run `AXIO_TEST_PORTABLE_AUDIO=1 ./desktop/check.sh --voice-local`.
The extra tests use generated voices, delayed echo and the SDL dummy
output driver. They do not open a microphone or require a model. Test
real device timing and recognition separately before relying on them.

To test installed models on any desktop host, set the two Whisper paths,
the eSpeak NG executable and both conversation paths. Run
`./desktop/check.sh --models` from the repository root. This opt-in test
generates speech, checks dictation, status and stop confirmation, asks a
follow-up question and renders answers in memory. Set `AXIO_SPEEXDSP`
to also transcribe a generated interruption over delayed echo. These
tests use no microphone, speaker or live service. Accuracy and timings
depend on the installed models and hardware.

### macOS local voice trial

For on-device recognition, use macOS 26 or later, an SDK that includes
SpeechAnalyzer and an installed English speech model. The separate
**Axio Trial** bundle starts with generated speech. The sample needs an
installed compact US English voice. From the repository root, run

```sh
./desktop/build.sh --voice-local
(
  set -eu
  demo=$(mktemp -d)
  trap 'rm -rf "$demo"' EXIT
  mkdir "$demo/project"
  cp desktop/Nocturne/README.md "$demo/project/"
  echo '{"replies":[[{"text":"Reading. "},{"pause_ms":20000},{"text":"Done."}]]}' > "$demo/script.json"
  AXIO_DIR="$demo" AXIO_DEV_SCRIPT="$demo/script.json" \
    "desktop/target/debug/Axio Trial.app/Contents/MacOS/Axio" "$demo/project"
)
```

- Focus the project prompt with ⌘L. Select a word, hold **Hold to dictate**
  and release over the button. The final words replace the selection.
  Edit the result, undo with ⌘Z or redo with ⇧⌘Z. Nothing is sent.
- Escape, releasing outside the button, changing the selection or
  switching away cancels the insertion. In sample mode, ⇧⌘I and ⇧⌘U
  start dictation and questions. Repeat the shortcut to finish.
- By default the generated **Hold to ask** sample says “What are my agents doing?” The answer shows how
  many turns are running in this window and the current chat’s state.
  Type `workspace status` and choose **Ask text** or ⇧⌘Return for the same
  answer. Status checks and spoken questions leave the draft intact.
- Only a configured offline script enables **Run fixture**. Choose it
  and confirm to run the bundled engine. In another chat in that project,
  ask `show running turn` to return. If there are two running turns
  and neither is selected, choose one in **Activity** first.
  Ask `stop this turn` to open the
  same confirmation as ⌘. The turn must still be the one you asked about.
  Only a manual confirmation stops it. To exercise the spoken stop request
  with generated audio, set `AXIO_VOICE_SOURCE=sample-stop` on launch.

### Have a conversation on this Mac

For live input, [enable the microphone at launch](#use-a-microphone-for-a-local-trial).
For generated input, set `AXIO_VOICE_SOURCE=sample-conversation` or
`AXIO_VOICE_SOURCE=sample-interrupt`. The default single-question sample
keeps the hands-free control hidden.

In **Axio Trial**, choose **Start conversation** (**Talk** in a narrow
pane) to speak hands-free. Wait for **Listening**, speak and pause.
While Axio thinks, the microphone is off. When **Speak to interrupt**
appears, the microphone is on during playback. Start speaking to cut
the reply short. The **Listening** indicator changes to **Keep talking**
as soon as the audio suggests a voice. Playback pauses before the first
recognized word. If no independent words arrive within about 1.5 seconds,
the reply can resume. Keep talking through the pause. The same recognizer
keeps the start of your question.

Axio uses system echo cancellation and checks incoming words against
the reply. A short phrase that repeats the reply may be filtered out.
If voice processing cannot start, Axio keeps the mic closed during
playback for this session. **Speak now** still cuts the reply short.
Say “stop listening” or “end conversation”, press Escape or click **End conversation**
to finish. Speech can be misheard, so check that the listening indicator
has gone. Leaving the window, changing chats or editing the draft also
ends the session. Listening times out after 30 seconds without playback,
with a 90-second limit including playback.
Hands-free input can ask for local status but cannot control an agent.

To exercise two hands-free turns without a microphone, launch with
`AXIO_VOICE_SOURCE=sample-conversation` and choose **Start conversation**.
The sample finishes automatically after the second reply.
With spoken replies on, `AXIO_VOICE_SOURCE=sample-interrupt` uses a
generated question about snow to interrupt a reply about a lighthouse.

For one question, hold **Hold to ask** and release for an answer, or
type a question and choose **Ask text** (⇧⌘Return).
The reply appears as it arrives and an installed English
voice reads the finished answer. **Mute** silences playback and keeps
future replies quiet until you unmute. **Stop reply**, Escape in the
prompt or a new hold interrupts the current reply. Switching chats or
leaving the app also stops it.

Try “Let's name our imaginary island Topaz.” Then ask “What did we name
the island?” To try the second question with generated speech, launch
with `AXIO_VOICE_SOURCE=sample-chat` and use **Hold to ask**.

Free-form replies need the on-device system language model to be available.
The trial keeps up to 100 local exchanges per chat in memory. It gives
the model your question (up to 4 KiB) and up to six recent completed
exchanges from that chat (6,000 bytes total). **New chat** starts fresh.
The model has no access to files, agent history, the screen or tools.
Its answers can be wrong. The exact agent requests above are handled
separately. Generated replies cannot run actions or approve anything.

### Send a dictated draft to an agent

For a mixed workflow, launch the `--voice-local` build with
`AXIO_VOICE_AGENT=1`. This opt-in lasts for that launch. With an idle
composer, dictate or type a draft and edit it. Choose **Send to agent…**
or press ⌘Return (Ctrl+Enter on Windows and Linux). Check the model and
project in the [send confirmation](#ask-about-a-project). The agent
receives the draft and can see its own session history. Axio does not
attach the local voice conversation. Copied or recalled text in the
draft will be included.

**Ask text**, **Hold to ask** and hands-free questions still use local
processing. Speech cannot send the draft or approve a tool. End a
conversation and finish recording or playback before sending.

### Use a microphone for a local trial

Set `AXIO_VOICE_SOURCE=microphone` on the trial launch only if you want
to use a microphone. This needs an existing microphone grant for the
launch context. The app never requests permission or downloads a model.
If either is missing, it refuses capture. A different launch context
or a rebuilt app may have a different grant.

Choose **Start conversation** or hold a voice button with the pointer.
For a hold, wait for
**Recording**, speak, then release to finish. The shortcuts cannot turn on
the microphone. Escape or leaving the window cancels. A hold times out
after 30 seconds and finalization after eight seconds. Audio stays in
memory during recognition. Axio saves no audio, has no cloud fallback
and accepts only final text. Enabling the microphone leaves agent sends
off. There is no background listening or screen capture.

## Navigate from the keyboard

Press ⇧⌘P to search common workspace commands. Use ↑ and ↓ to select
a result, Return to open it or Escape to go back. Tab and ⇧Tab also
step through the results. Shortcut hints appear
next to the commands.

Open **Settings** with Command-comma or Ctrl-comma to change recovery, adjust
text size, resize the sidebar and terminal or reset the layout. The same
menu offers the chat model when it can be changed and spoken replies in
the local voice trial. These choices apply to the open window or chat.
Only project recovery can keep layout information after quit.

Use ⌘+ or ⌘− to change text size from 85% to 150%. ⌘= also zooms
in. ⌘0 returns to 100%. On Windows and Linux use Ctrl in place of ⌘.
The editor, conversation, review, controls and terminal resize together.
Zooming keeps the current selection, undo history and search text.
It also changes the number of rows and columns the shell can use.

The project list and Files each take one Tab stop. Use ↑ and ↓ to
browse, Home or End to reach the first or last control and Return to
open the focused item. In Files, opening a folder puts focus on
**Up from**. Press Return to go back to that folder in the parent list.
Moving focus leaves the open file and chat alone.

Use **Files → New file** or ⌥⌘N (Ctrl+Alt+N) to create an empty file.
Enter a project-relative path such as `src/notes.md`. The field starts
in the folder shown in Files. Press Return to create the file and open
it, or Escape to cancel. The parent folder must exist. Axio refuses
hidden paths, linked folders, existing destinations and names that are
invalid on Windows. Creating a file leaves the Git index unchanged.

Press ⌘P in a project to open a file by name or part of its path.
Type `src/clock.rs:42` to place the caret on line 42, or
`src/clock.rs:42:8` to jump to column 8 on that line. Quick Open also
accepts backslashes in project paths. Use `:42` or `:42:8` for the
current file. Links in a reply can include a line and column or a line
fragment such as `src/clock.rs#L42`. Lines and columns start at one.
Each composed character counts as one column. An invalid position leaves
the caret at its previous location in the file.
The gutter numbers logical lines and highlights the current one.
Return keeps the line ending and leading whitespace. Tab advances to
the next indent or shifts the selected lines together. Shift-Tab moves
them back. Axio infers tabs or spaces from the beginning of the file.
Undo reverses the whole indentation change in one step.

Open files have tabs in the order you opened them. A dot marks edits.
Press ⇧⌘[ or ⇧⌘] to switch tabs. **Close file** (⌥⌘W) closes the current
file only after you save or reload any edits. ⇧⌘T reopens a closed file
from disk. Each project remembers up to 32 closed paths in this window.
Hide the pane with ⌘W to keep all its tabs and edits.

Quick Open scans names in the background, skipping hidden paths, links
and folders named `build`, `dist`, `node_modules` or `target`. It inspects
up to 20,000 entries and displays the first 80 matches. **Partial list**
means the scan hit its limit or could not read part of the tree. Browse
**Files** to reach a folder Quick Open skipped. The usual file checks
apply when you open a result.

## Find in project

Press ⇧⌘F to search for a phrase in the current project. Axio looks
in unsaved edits first and uses the same case and Unicode matching
as Find. Use ↑ and ↓ to choose a line and Return to open it. The first
match on that line is selected. Use ⌘G and ⇧⌘G for individual matches
in that file. Escape closes the search.

Results show up to 80 matching lines. The scan uses Quick Open’s
exclusions, skips likely credential filenames, hard links and binary
files, and reads up to 32 MiB of UTF-8 text, at most 1 MiB per file.
It can include untracked and Git-ignored files. Results stay in the
window. **Partial list** means the scan stopped early or skipped a
path it couldn't read. Search again after changing a file.

## Find in a file, review or conversation

Focus the file or its review, or focus a conversation or its prompt.
Press ⌘F and type text. Find searches the displayed text without regard
to case, including equivalent composed and decomposed Unicode. Return
or ⌘G moves to the next match. ⇧Return or ⇧⌘G goes back. Both wrap.
Escape returns focus. A growing reply updates the count without scrolling
to newly arriving matches. Press ⇧⌘L to jump to the latest reply.

In a long restored conversation, **This page** searches messages on
screen as you type. Press Return or ⇧Return to search **All pages** of
this chat. Find moves to the next or previous match, wraps around and
counts new replies once. It searches the words shown in questions,
replies and code, excluding navigation labels and hidden link addresses.
No match leaves the current page and selection in place.

While a turn is running, wait for it to finish before searching other
pages. Limit the phrase to one line of up to 4 KiB. A phrase must fit
inside one displayed message block or fragment. Changing the phrase or
closing Find cancels the pending search and clears its match counts.
The search runs locally and never sends a prompt.

Use ⌥⌘F in the file editor to open **Find and Replace**. Replace
changes the selected match and advances. With no match selected it
selects the first match. Replace all applies one undoable edit. An empty
replacement deletes matches. Review, terminal output and conversations
are read-only. Changes stay in the editor until you save.

## Keep a draft across restarts

Choose **File → Save Draft Copy…** to save your prompt or scratchpad
without clearing it, even while a file is open. For file edits use
**Save Copy…**. Pick a new, nonhidden `.md` or `.txt` file outside the
project if you want to keep it out of source control. These are plain
text files created with owner-only permissions. You control their
location and deletion. Automatic copies are off by default.

Choose **File → Recover Draft…** in an empty prompt or **Recover File
Edits…** in an unmodified editor. Pick a regular UTF-8 text copy up to
1 MiB. Axio rejects symbolic links, empty files, and binary data. If
the destination changed while the picker was open, try again. Recovery
is an undoable edit. It never sends a prompt or writes to the open file.

### Opt in to project recovery

**File → Draft Recovery…** asks before keeping copies for the current
project in this window. Choose **Drafts only** for unsent prompts and
unsaved edits. **Drafts + layout** also records up to 16 visible file
tabs, their order, the active file, cursor positions, sidebar visibility,
pane sizes and text size. It keeps the active tab and the most recently opened
eligible tabs. Clean file contents stay out of the recovery copy.
When enabled, Axio checks for edits about every
two seconds and again when you close the window. A crash can lose the
latest changes. The sidebar reports failures and skipped drafts.
Scratchpad, replies, undo history and terminal output stay out of these
copies. A submitted prompt can remain in the last snapshot until the
engine acknowledges it and the next check finishes.

Copies include relative file paths and live under `desktop/drafts` in the
[Axio data folder](../crates/axio-runtime/src/places.rs). On macOS and Linux,
Axio stores **unencrypted text** in owner-only folders and files. On Windows,
Axio uses DPAPI for the current user and refuses a plaintext fallback. Other programs running as
you and system backups may read them. Axio skips likely credentials
and sensitive filenames, but detection is imperfect. Keep recovery off
for sensitive work. Each project can keep up to 128 drafts and 4 MiB
of text, with 64 KiB per prompt and 1 MiB per file.

Reopen the same folder and choose **Recover workspace…**. Restore
drafts alone, include the layout or delete the copies. Restoring a
layout reads clean tabs from disk again, skips unavailable files and
adjusts cursors to fit. It never restarts a shell or agent. Choosing
drafts alone discards any stored layout. Recovered prompts start in separate unsent chats. Recovered
file edits open in memory. If the file changed on disk, save a copy
or reload it. Copies expire seven days after the last change to that
draft. The layout expires separately after seven days without a
layout change. Axio removes expired copies while recovery is active or on the
next open of that project. They can remain on disk until then.

Select **Recovery on** to change whether the layout is included.
**Turn off and delete** removes the recovery copies and leaves your
edits open.
**File → Remove Project…** also discards the project’s open chats,
edits and saved chat organization after confirmation. Finish active
work and exit its shell first.
Project files, manually saved copies and saved sessions stay on disk.

## Work beside a chat

Use **Files** or **Changes** to open a pane beside the conversation.
Drag the divider to resize it. In a narrow window, choose **Back to chat** to
return to the conversation. **⌘L** focuses the prompt and keeps the pane
open when the window has room for both. **⌘W** closes the pane.
**Terminal** opens below the workspace and stays with the project.

**Changes** separates two comparisons.

- **Unsaved edits** compares each draft with the last loaded or saved
  copy. You can review drafts even outside a Git repository. If another
  program changes a file, returning to Axio checks the open editor.
  Axio keeps the current text and warns you. **Review** compares it
  with the changed version on disk. Save a copy before reloading.
  Missing or unreadable files keep their last available text.
  In **Review**, the margin shows additions (+), removals (−) and
  **EOF** for a line with no final line break. Find and Copy use the
  displayed text without the margin. Selecting across a replacement
  includes both its old and new lines. Choose **Edit** to return to
  the draft with its undo history intact.
- In a Git working tree, the first visit also compares tracked files
  on disk with HEAD. Expand a file to inspect its patch. **Refresh**
  takes a new snapshot. The snapshot is marked out of date after you
  save a file, submit a command in the terminal or a turn ends. Typing
  without pressing Return leaves it alone. Refresh yourself after
  switching branches or changing files elsewhere, which can go
  undetected.

Use the four views to check exactly what you are about to commit.

| View | What it compares |
| --- | --- |
| Tracked | Tracked files on disk with HEAD, including staged deletions |
| Staged | The Git index with HEAD, even if later edits cancel out the staged change |
| Unstaged | Saved working files with the Git index |
| Untracked | New text files Git lists after applying ignore rules |

**Untracked** reads files only when you request that view. It skips
Axio’s data folder and linked, binary, oversized or sensitive-looking
files. Secret detection can miss sensitive text or hide ordinary files.
Use the command palette to switch comparisons from the keyboard.
**Open working copy** opens the file on disk. These views never stage
files or write the Git index.

Expand a file to see old and new line numbers. Click a line with a new
number to open it in the editor. **Jump to line** (or **Jump to changed
line** in Commands) searches added lines by path, line number or text.
It searches the first 1,000 additions, using up to 160 characters per
line, and lists up to 80 matches. A jump requires the saved file to match
the right side of the comparison, with no unsaved edits. For a staged
patch, later edits on disk can prevent a jump.

Choose **Add patch to draft** on an expanded file to append a labelled
snapshot of that file's patch, including deletions and context. Undo
removes it in one step. This requires a complete text preview with no
shortened lines and a draft under the 64 KiB limit. Refresh a comparison
marked stale first. The snapshot reflects the last comparison, even if
another program has since changed the file. Check for sensitive content
before sending. Axio can miss secrets.

The comparison skips hidden paths and can miss submodule or mode-only
changes. It compares raw bytes without running filters, so line endings
and filtered files can differ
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
output are not attached automatically.

To include an unsaved excerpt, select text in a file and choose
**Add selection** in the file footer or **Add file selection to draft**
from Commands. Axio appends the project-relative file name, starting
line and exact selection. Undo removes it in one step. The whole draft
must fit in 64 KiB. Axio skips likely secrets, but detection is imperfect.
Read the draft before sending.

Choose **Read only** to block file changes and shell commands for the
turn. Choose **Review actions** to consider each proposal individually.

- **Review change** shows the full hunk for a project file. Choose
  **Apply…** and confirm **Apply once** to write it to disk. Save any
  unsaved edits to that file first. A changed base requires a fresh
  proposal. Hidden paths, links and previews over 32 KiB are refused.
- **Review command** shows the full command. **Run…** and **Run once**
  run it from the project folder with your account permissions. It can
  read or change other files and use the network. The command runs
  outside the manual terminal. Only single-line foreground requests up
  to 4 KiB are offered. Output can go to the provider.
- **Chat** returns to the conversation without deciding. **Decline**
  skips only that action. **Tool refused** can mean you declined or a
  rule blocked the action. An allow rule cannot skip review. **Stop**
  asks to interrupt the turn.
- Command results include a short, redacted excerpt. Redaction can miss
  secrets. **Finished with errors** means a tool failed during the turn,
  even if a later retry succeeded. Check each result.

Axio refuses commands, paths and changes containing invisible formatting
controls, fillers or variation selectors. Even a legitimate emoji can
include a variation selector. Check the original text before making
such a change by hand.

Two read-only turns can run in separate chats in the same open project.
Each requires its own confirmation, uses a separate session and can
incur provider charges. A turn with **Review actions** needs the project
to itself until the engine exits. You can type a follow-up while waiting.
**View run** returns to the only running chat. With two turns running,
use **Activity** to choose one.
Choose **Stop** and confirm to interrupt that turn and keep the partial reply visible.
The prompt grows to fit up to eight lines, including wrapped text. It
scrolls sooner if space is tight. **Use prompt again** fills an empty
composer without sending. Undo removes the inserted prompt in one step.

A failed turn says why in one line, such as a missing model, sign-in or
an unreachable provider. **Show details** reveals the engine's error
output with credentials, keys, tokens, email addresses and home folder
paths removed, up to 24 lines or 2,000 bytes. Removal relies on
patterns, so read the text before you share it. **Check setup in the
terminal** opens the terminal. On macOS and Linux, Axio types `axio doctor`
at an idle prompt and waits for you to press Return. On Windows or if
the shell is busy, type the command yourself once the prompt is ready.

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

Choose **New chat** to keep a separate draft. In an empty prompt, ↑
recalls the last question in this chat. Keep pressing ↑ for older prompts
or ↓ to return to a newer one and then the empty draft. Editing exits
recall. Each step is undoable. Recall uses the last 64 nonempty prompts
from the conversation, collapsing consecutive repeats. For saved history
Axio keeps up to 64 KiB of whole recent questions for recall. Browsing
earlier pages keeps the same recall order.

**Search chats** (⌘K) filters by title, project path and questions in
loaded conversations. Return opens the first matching active chat. If a
question matches, Find selects the text in the conversation. To search
the current project's saved prompts, type a phrase and choose **Search
saved**. The phrase travels to the bundled CLI over a pipe. Results
include questions on any branch, even when the title differs. Replies
are excluded. Open a ready result to jump to the first matching question
on the active branch. Find can then step through replies too.

Use the title menu to pin, rename or archive a chat. Clear a custom
name and choose **Reset** to use the original title again. Choose a row
in **Archived chats** to restore it. These choices last only for this
window by default. Archiving leaves the saved session intact.

To keep these choices after a restart, open **Settings → Saved chat
organization…** and choose **Remember in this project**. This applies
to current and future choices for up to 128 saved chats in this folder.
A new chat needs a saved session before it can be remembered. This
setting works independently of draft recovery. It never saves unsent
text, generated titles or messages.

Axio keeps the names you enter, pins and archive choices in its data
folder. On macOS and Linux these are private, unencrypted files.
On Windows they are encrypted for your account. Avoid secrets in names.
Axio skips some sensitive names but cannot detect all of them.
Each chat’s settings expire seven days after you last change them.
Axio prunes expired entries on the next change or reopen. After seven
days without changes, reopening also turns the setting off. To remove
these choices sooner, choose **Turn off and delete**. Open chats keep
their current labels and order for this window.

After restarting, open the same folder and choose **Load saved chats**.
Remembered pins appear first, including older sessions. Search by a
custom name or open **Archived chats** to find a hidden chat.
Use **Older chats** and **Newer chats** to browse this folder's history
or saved search results in pages of 50. Pins from other pages can add
rows. Open and archived sessions count toward the page size and are
hidden from the saved list. If chats
move between pages, use **Refresh history** or repeat the search.
Choose a ready chat to read its redacted history and continue it. In a
long chat, use **Show earlier messages** at the top or **Show newer
messages** at the bottom. **Jump to latest** returns to the end when
several newer pages remain. Each page shows its number and the total.
Scrolling through pages leaves your draft alone. A long message that
spans pages appears as plain text with a continuation label.

Use **Find** and Return for questions and replies across pages of the
open chat. Use **Search saved** to locate a question across chats in
this project. Each read checks that the saved
conversation still matches. If another writer changes the earlier
history, Axio keeps the current page. Chats in use, damaged logs and
newer formats cannot be opened here. Loading history sends no prompt.

To continue in the CLI, choose **Copy ID** from the title menu and use
`axio --session ID` in the same folder. The CLI uses its own permission
settings when you resume there.

## Check on a running turn

Open **Activity** (⇧⌘A) to see the latest agent turn in each open,
unarchived chat across this window. Pending reviews appear first,
followed by other running turns and unread results. The sidebar counts
waiting reviews even in collapsed projects. Press ⌥⌘A (Ctrl+Alt+A)
to cycle directly through pending proposals. This only opens a preview.
Approving or declining still takes a separate action. Filter by **Running**,
**Needs review** or **Unread**, or use the corresponding Activity command
in the command palette. Running includes turns waiting for review.
Search for a phrase in the project name or chat title, then press Return
to open that chat. Changing filters keeps your search. The list stays
in order as statuses update. It
shows elapsed time and marks a turn that needs your review. Other running
turns show how long they have been quiet after 15 seconds without an
engine event. A quiet turn may still be working.
Press ⌥⌘U (Ctrl+Alt+U) to jump to the next unread reply, including
in a collapsed project. Returning to the chat clears its unread mark.
Stop still asks for
confirmation and checks the selected turn.

## Terminal and shortcuts

**Terminal** starts zsh on macOS, Bash on Linux and cmd.exe on Windows in
the project folder. Commands
run with your user permissions and can change files and access the network.
The shell receives a minimal environment, your home directory and
the bundled `axio` first on PATH. Axio uses `-f` for zsh,
`--noprofile --norc` for Bash and `/D` to disable AutoRun for cmd.exe.
The shell skips user startup scripts and inherited API keys. Hiding or
expanding the pane keeps the shell alive.
On Windows, Axio queues early keystrokes until the first command prompt
appears. Type the setup command yourself because the console cannot
prove that the shell is idle later. Stopping a Windows agent terminates the
specific child process and may leave a partial session.

Drag the terminal’s top edge or press ⌥⌘↑ or ⌥⌘↓ to change its
height. Double-click the edge to reset it. Drag over text to select it,
or double-click a word. ⌘C copies the selection or the visible screen.
New output can clear the grid selection. For a stable selection, press
⌘F in the terminal or click **Find**. The snapshot includes scrollback
and joins wrapped rows. ⌘A in the grid selects the entire snapshot.
The shell keeps running. The live terminal exposes the visible screen
as its accessibility value. Use **Refresh** for newer snapshot output, or press
Escape to return to the live shell. ⇧Page Up and ⇧Page Down scroll a
page. ⌘↑ and ⌘↓ jump to the oldest retained row and back to the prompt.

| Action | Shortcut |
| --- | --- |
| Open a project | ⌘O |
| Quick Open or search commands | ⌘P or ⇧⌘P |
| Jump to the latest reply | ⇧⌘L |
| Recall older or newer prompts from an empty draft | ↑ or ↓ |
| Start a new chat or search chats | ⌘N or ⌘K |
| Focus the prompt or the open file | ⌘L or ⇧⌘E |
| Move to the next or previous control | Tab or ⇧Tab |
| Browse projects, chats or files | ↑, ↓, Home or End, then Return |
| Make text larger, smaller or return to 100% | ⌘+ or ⌘=, ⌘−, ⌘0 |
| Follow the link selected in the conversation | Return |
| Move to the next or previous region | ⌃Tab or ⌃⇧Tab |
| Close the open pane, or the window | ⌘W or ⇧⌘W |
| Toggle Files or Changes | ⌘1 or ⌘2 |
| Review a prompt before sending | ⌘Return |
| See agent activity | ⇧⌘A |
| Visit the next pending review | ⌥⌘A |
| Visit the next unread reply | ⌥⌘U |
| Open Settings | ⌘, |
| Create a file | ⌥⌘N |
| Switch to the previous or next file | ⇧⌘[ or ⇧⌘] |
| Close or reopen a file | ⌥⌘W or ⇧⌘T |
| Find in a file, review, conversation or terminal | ⌘F |
| Find in project | ⇧⌘F |
| Find and replace in the editor | ⌥⌘F |
| Indent or outdent selected lines | Tab or ⇧Tab |
| Next or previous match | ⌘G or ⇧⌘G |
| Ask to stop this chat’s turn | ⌘. |
| Show or hide the terminal | ⌘J |
| Interrupt a command or exit an idle shell | Ctrl+C or Ctrl+D |
| Copy the selection or visible terminal screen, or paste plain text | ⌘C or ⌘V |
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
2,000 scrollback rows. Resizing can truncate earlier lines. Terminal programs
cannot receive mouse events. Detached processes and
jobs that ignore hangup may survive closing the window.

## Limits

- Each chat displays up to 100 new turns, with a 4 MiB limit per message
  or event, and lists up to 128 tool steps per turn. Failure details
  read the first 16 KiB of the engine's error output. Each page of saved
  history displays up to 200 parts and 128 KiB of text. The CLI still
  reads the log for each page. A read taking over 20 seconds times out.
  To keep drafts across restarts, save copies or opt in to
  project recovery.
- Replies show images as links and never load them. Nested lists stop
  indenting after seven levels.
- The file browser lists up to 500 entries per folder and skips hidden
  paths and symbolic links. The editor handles UTF-8 text up to 1 MiB
  and refuses files with multiple hard links. Disk operations can pause
  the UI.
- Each file and each chat draft keeps its own undo history while the
  window is open, for the 64 most recent files and the 64 most recent
  drafts. Reloading a file from disk or sending a draft starts a new
  history.
- For very large changes, draft and Git comparisons use a faster
  alignment that can group nearby insertions and removals together.
- Save checks for external changes before replacing a file. If it detects
  a conflict, use **Save copy** before **Reload**. A simultaneous write
  can still race the replacement. Mode bits are preserved, extended
  attributes and custom ACLs are not. Use disposable projects for evaluation.

## Check the build

Run `./desktop/check.sh` from the repository root after fetching dependencies.
It uses a temporary target by default and runs formatting, Clippy, builds
and tests including the offline voice demo. macOS also verifies the
development signature and runs the portable text and voice tests. The
tests use real local shells and a scripted provider with isolated settings.
They need no sign-in or live call.

Run `./desktop/check.sh --window` in a graphical session for the Rust
editor interaction test. It dispatches keyboard and pointer events to a
hidden GPUI window with disposable projects. It checks two separate
edits in review, returns to the draft and undoes them. It searches
changed lines, undoes a patch insertion, filters Activity, visits an unread reply,
switches between two scripted reviews, rejects a stale decision, declines
both edits and checks the original files. The trial changes text size
with a selection, a filtered list and a running shell. On Unix it compares
the shell’s reported dimensions with the visible grid. A second process
checks that recovery waits for a choice, restores the layout and drafts,
then browses 100 chats, more than 100 files and a nested folder by keyboard.
A third process pages through 53 sessions made with the bundled CLI,
searches and opens an older chat, then pins, names and archives chats.
A fourth process checks these choices after restart, resets a name,
leaves the archive during a restore, reopens a chat and deletes the
settings. It also follows message links, searches for a question on a
different page, checks recall and discards a late page after switching
chats. Return and ⇧Return visit matches across pages, skip hidden link
addresses and count a new reply once. The trial changes the query during
a search, checks cancellation and compares all session logs byte for byte.
On macOS the trial requests its own accessibility tree to check Send,
list positions and terminal text. It leaves the system clipboard alone
and uses in-memory paste text. On Linux without a desktop,
use `xvfb-run -a ./desktop/check.sh --window` with Xvfb, xauth, fonts and
a Vulkan driver such as Mesa's software renderer. On macOS this command
exercises the Rust views separately from the regular AppKit checks.

Use `./desktop/check.sh --voice-local` to also build and check the trial,
including portable input, cancellation and audio format checks. On macOS
this also tests recognition of generated audio, a local follow-up, rejection
of synthesized reply fragments, an interruption at speaking speed and
synthesis into memory when installed assets allow it.

For just the Swift speech and conversation checks, run
`./desktop/check.sh --speech`. The overlap test plays a zero-volume
reply, feeds generated speech at its original speed and checks when
the synthesizer pauses and when recognition confirms the interruption.
It repeats with 100 ms input batches and a 24 ms polling interval.
These checks exclude the physical audio route and its echo cancellation.
No test requires microphone access. The CLI's separate `just check` stays independent of the macOS toolchain.
