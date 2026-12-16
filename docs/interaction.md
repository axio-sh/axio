# Interaction design

This document describes how Axio works in a terminal and the scenarios
that prove it. It turns the [product vision](vision.md) into behaviour
for the tools, terminal and sessions stages of the [roadmap](roadmap.md).
See the [capability records](capabilities/README.md) for current coverage.

Everything here is a decision for the first terminal release unless it
appears under [open questions](#open-questions). Timings are starting
targets for hosted runners. As in the [performance plan](performance.md),
they guide work and do not gate merges on their own.

## Rules

These rules settle conflicts between the sections below.

1. **Input never waits.** Nothing on the input or render path waits on
   the network, a model, a child process, a terminal reply or storage.
   Slow work shows a waiting state at once.
2. **Scrollback belongs to you.** Axio only appends to it. It never
   clears it, rewrites a committed row or touches earlier output.
3. **One event stream.** Every surface, test and stored session is a
   projection of the same engine events.
4. **Quiet by default.** No banners, tips or spinners. While waiting,
   Axio writes at most one update per second.
5. **Nothing by accident.** No stray key, paste or model output can
   approve an action, run a command or change a setting.
6. **Every exit restores the terminal.**

## Surfaces

**Inline is the default.** Axio starts below your shell prompt and
writes the conversation into normal scrollback, so the terminal's
search, selection and copy mode keep working. Only the live region at
the bottom is repainted: running activity, queued messages, any open
picker or prompt, the editor and one status line. It never takes more
than half the window, and the excess folds into a count such as
`… 214 more lines`. Finished blocks enter scrollback once, in order,
when complete. Memory holds the live region and a bounded window of
rendered rows. The session file holds the rest.

**Jump between prompts.** Use your terminal’s previous and next
prompt actions to move between submitted messages in scrollback.
This requires OSC 133 support. Plain output omits the marks. In the
F3 workspace, use Left and Right to move between recent turns.

**One full-screen view at a time.** The alternate screen is used only
for the workspace (F3), its inspector and the proposed diff review
(`d`). The mouse wheel scrolls three rows per step in terminals that
support SGR mouse reports. Closing a view turns reporting off and
restores native scrolling and selection. Pickers, approvals and
questions stay inline.

F3 or `/inspect` opens a read-only view even while a turn runs. The
workspace follows the latest reply until you scroll back. End resumes
following. In the workspace, / searches the last 100 prompts and
their reply previews. Each result scrolls to its first match and
highlights matching text, including across wrapped rows. You can
scroll away to read the context. Enter keeps the filter, Left and Right move
between results and Esc clears the filter. Otherwise Esc closes the view without interrupting work. Ctrl+C closes
it and stops an active turn. Approvals and turn completion return to
the inline editor with the draft intact.

The inspector tab shows running calls and recent output. Left and Right
choose a call. Enter toggles a completed result between its preview
and its recorded detail. Reading results never repeats a call.

When idle, press `/` in the inspector, type a phrase and press Enter
to search the active branch from its first prompt. This includes
replies, call descriptions and recorded tool results, even those folded
or removed from model context by compaction. It skips reasoning and
external output files. Press `n` or Right for the next occurrence and
`p` or Left for the previous one. Esc clears the search.

The review tab groups applied edits from the last 32 calls by path,
newest first. Left and Right select a file. Press `n` for the next
older hunk and `p` to return to a newer one. Each file change contributes
one recorded hunk. Review uses the saved preview, so large changes may
be shortened and later edits on disk do not change what you see.

**Headless and protocol modes.** Without a terminal, or when `axio ask`
runs one prompt, Axio never enters raw mode or prompts. Answers go to
stdout and diagnostics to stderr; `--json` writes the event stream to
stdout as JSON Lines. Protocol mode serves the same events to editors.
Events are upserts keyed by item. The terminal view is a function of the
events plus view state, such as folds and width, which never enters the
stream. One wording function writes activity sentences for every surface.

## Launch and first run

`axio` with no arguments starts an interactive session when stdin and
stdout are terminals, and prints usage otherwise. Help, version and
status commands stay local. The first frame holds the editor, the status
line and at most one notice: a session to resume, a setup step or a
trust question. The editor placeholder reads `Ask Axio · / for commands`.

| Budget, warm, p95 | Linux and macOS | Windows |
| --- | ---: | ---: |
| Start to an editable prompt | 20 ms | 50 ms |
| Key to visible echo, idle / streaming | 8 / 16 ms | 16 / 24 ms |
| `@` or `/` to first results, 100,000 files | 16 ms | 24 ms |
| Ctrl+C to stopped work and a ready editor | 100 ms | 100 ms |

The [performance plan](performance.md#targets-for-the-agent)
holds the full list with stretch targets.

Model lists, tool servers and the file index load after the first frame
and report their state in words. Launch makes no network request; the
first one happens when you send a prompt. Keys typed while Axio starts
are kept in order. An Enter typed during startup sends that prompt,
which waits visibly until the session is ready.

**First run today.** With no model or a missing built-in key, Enter
on an empty prompt opens provider setup. Ctrl+G opens it while idle
and preserves the draft. Esc dismisses the picker. Selecting a model
leaves submission to the user. The shell also offers hidden entry
through `axio auth set PROVIDER`. Without a terminal,
running Axio with no arguments prints help.

**First-run target.** With no model configured, the notice becomes an inline
setup: provider, model, then sign-in or key. Secrets are never echoed,
and a stalled secret paste is wiped. Each answer is saved when given, so
an interrupted setup resumes where it stopped and never asks twice.
Without a terminal Axio never prompts. It prints one stderr line naming
the setup command and exits with status 2.

**Repository trust.** Settings, commands, hooks and tool servers that a
repository supplies stay off until you trust the folder. Axio asks once,
lists what would run and records the answer outside the repository.
Headless runs never ask and report ignored items in one line.

## The prompt editor

The editor is multiline, wraps at the window width and has the usual
line-editing keys, a kill ring and undo (Ctrl+_).

| Key | Action |
| --- | --- |
| Enter | Send. While Axio works, steer the current turn |
| Alt+Enter | While Axio works, queue a follow-up for after the turn |
| Ctrl+Home or Ctrl+End | Jump to the start or end of the draft |
| F6 next to a paste label | Expand the paste for editing. Ctrl+_ undoes expansion. |
| Shift+Enter, Ctrl+J, or `\` then Enter | New line |
| Ctrl+G | Open providers while idle, keeping the draft |
| Up, Down, Ctrl+R | Move between lines, then through history; search history |
| `@` / `/` at the start | Pick a file / pick a command |
| Page Up or Page Down in either menu | Move five choices at a time. Tab completes, and Ctrl+_ undoes completion. |
| Ctrl+D | Exit when the draft is empty |
| Ctrl+O | Open the detail view at the latest fold |
| Ctrl+T | Show or hide reasoning summaries |
| Ctrl+X Ctrl+E | Edit the draft in `$VISUAL` or `$EDITOR` |

Esc and Ctrl+C are described under [Control](#control). Shift+Enter
needs the kitty keyboard protocol or modifyOtherKeys. Axio requests both
where available and only modifyOtherKeys under tmux. `\` then Enter and
Ctrl+J work everywhere. History is per repository, local and deletable.
An unsent draft survives pickers, prompts, interrupts and restarts.

**Custom shortcuts.** In the user configuration folder, create
`keybindings.conf` and restart Axio. Run `/keybindings` to see
active replacements. Project files cannot change them.

```text
# Default key = replacement keys
Ctrl+R = F8, Alt+R
F3 = F9
```

This example moves prompt search to F8 or Alt+R and the workspace to
F9. List the original key on the right too if you want to keep it.
To exchange two keys, give each a line. Names ignore case. Use Ctrl,
Alt or Shift with a letter, arrow, Home, End, PageUp, PageDown, Tab,
Enter, Backspace, Delete, Escape or F1 through F12. Some terminals
send identical codes for different combinations. A duplicate or
conflict reports its line and keeps all defaults. Ctrl+C stays fixed.
Plain typing, approval answers and hidden credential entry retain
their usual keys. Some hints show default keys.

**External editor.** While idle, press Ctrl+X then Ctrl+E within
two seconds. Axio opens a temporary Markdown file with the full
draft, including folded pastes. Set `VISUAL` or, if empty, `EDITOR`
to an executable with optional arguments. Quote paths with spaces.
Use a wait option for graphical editors, for example `code --wait`.
Axio runs the program directly without shell expansion.

Save UTF-8 text up to 8 MiB and exit to return to the draft. Review
before sending. Ctrl+_ undoes the edit. An unchanged file or failed
editor leaves the original draft and cursor intact. Axio removes
the temporary folder on return. The editor may keep its own backups.

**Paste.** Bracketed paste is always on. Pasted text is literal: a
newline never sends and control sequences are removed. A paste over
1,000 characters or 20 lines becomes a placeholder such as
`[Pasted text 1 · 312 lines]` that expands on send and deletes as one.

**Files and images.** `@` opens a fuzzy picker over an ignore-aware
index built in the background without starting processes. Each time the
picker opens, it refreshes the index to find changes from other editors.
Changed and recent files come first. ↑ and ↓ choose, Tab completes the
path, Enter inserts it, and Enter sends when the draft names that file.
Esc hides the list. `@path` or `@path:10-40` attaches that file, or
exactly those lines, as a read when the prompt is sent, so a later edit
of a file that changed since is refused. A name that was not selected
is left as text and is not read. A path with spaces is written quoted,
as `@"my notes/plan.md":10-40`; inside the quotes `\"` is a quote and
`\\` a backslash. An image paste or path becomes a placeholder such as
`[Image 1 · 1280×720 PNG]`, refused before sending if the model cannot
take images. Over SSH, image paste needs a terminal clipboard protocol.

**Commands and keys.** `/` lists commands with a description, key and
source: built in, user or project. Unknown commands suggest the closest
match. One registry drives this list, `/keys`, help, completion and the
reference documentation, so they cannot disagree. Every binding except
Ctrl+C can be changed in the user configuration. A conflicting binding
is reported with its line number, and the default stays.

A draft whose first word is `/` and a name is a command: it runs in
Axio and never reaches the model. An unknown command stays in the
editor, nothing is sent, and the closest known command is named. A first
word with another `/`, such as `/usr/bin/env`, is an ordinary prompt.
While a draft is `/` and the start of a name, a menu lists the matching
commands: ↑ and ↓ choose, Tab completes, Enter runs and Esc hides it.
Tab also fills a unique layout, saved profile, theme, composer, activity
or appearance shortcut prefix at the end of the draft. Enter applies it.
The [command reference](commands.txt) matches `/help`. During a turn,
`/help`, `/status`, `/usage`, `/config`, `/permissions`, `/inspect`, `/jobs`, `/tasks`, `/queue` and
`/stop` run immediately. Other commands, including `/exit`, wait in
the editor for you to submit again.
The command and file menus keep the divider, prompt and workspace row
when space permits. At home the workspace reads `~`. Starting there or
at the filesystem root explains the scope of file reads.

`/theme custom #ffeebb #112233` previews an accent and its background.
`/theme import` opens the user theme list. Up and Down select a swatch,
Enter applies it for this session and Esc cancels. Save the pair with
`/settings` or `/appearance save NAME`. See
[custom colours](guides/first-task.md#custom-colours).

`/settings` previews terminal preferences between turns. Enter saves
the full design to the startup profile named in the heading, initially
`default`. Use `/settings workspace` to save a separate copy for the
current folder. When a copy exists, `/settings` updates it. Run
`/settings reset-workspace` to remove that copy and load the global
profile. Esc or a failed save restores the previous design. Choose
Reasoning → hidden to hide the summary and timer while retaining tool
activity. Notifications → off silences the bell. These preferences
change neither model requests nor permissions. `/appearance` still
applies appearance changes for the session without saving.

`/status` reports the workspace, model, reasoning when available and
how to resume a recorded session. `/usage` shows the last completed
turn and session totals. After resume or manual compaction it shows
session totals until another turn completes. Missing prices and limits
are explicit here and omitted from the short turn line. When the window
is known, a ten-step meter shows the share used and how many tokens
remain or exceed the limit. A tilde marks an estimate. This is the last
measurement, before any new draft or output allowance. If only some
replies have prices, a separate session subtotal shows how many it
covers. The full cost stays unknown.

**History today.** Up and Down move between lines before recalling
prompts on this branch. Down past the newest returns to the draft.
Ctrl+R searches the last 10,000 prompts, keeping up to 200 matches.
If a turn finishes during search, reopen Ctrl+R to include its prompt.
The preview shows the first line containing the match. Home and End
jump to the first and last results. Page Up and Page Down move five
results at a time. Enter fills the editor. Down past the newest prompt
returns to the original draft, including its cursor and folded pastes.
Esc or Ctrl+C cancels the search.

**Choosing a model.** Open `/provider [NAME]` to browse providers or
`/model` to start at the active model, even if unlisted. At 60 columns
or more, moving down the provider list updates the models alongside it.
Narrow terminals show the focused pane. Only the focused pane has a
selection arrow. The current model keeps its own label. The cursor sits
in the filter and disappears during hidden key entry. Tab switches panes. Left goes
to providers and Right to models. Type to filter across providers,
Ctrl+U to clear, Esc to close. Window, price and reasoning details
appear when known.

**Authenticated** includes providers with a local key and the active
ChatGPT account. Highlight a provider to see the key source or plan.
Axio does not test keys online from this screen. Run
`axio auth login chatgpt` in a terminal to sign in or refresh the model
list. Choose a model under ChatGPT or type `/model chatgpt:ID`. A short
name never selects a plan model. Under **Unavailable**, check the hint
for sign-in or a conflicting endpoint name.

Move to the models to see model details. Local and keyless endpoints
have separate groups. Under
**Needs a key**, Enter on a built-in provider opens hidden entry.
Enter saves the key and returns to its models. Esc cancels entry.
Custom endpoints use the variable shown. A saved key persists even
if you close the picker without selecting a model.

Enter on a ready model applies it to the next request in this session.
Ctrl+S saves the default only with focus on the model. In the provider
pane it asks you to choose a model first. Neither sends a request. `/model ID`
takes an exact id, `provider:id`, or an unambiguous part of an id.
Before a colon the provider name must match exactly. For example,
`openai:ft:example` selects the OpenAI id `ft:example`.

## Showing work

**Background commands.** Use `/jobs` even during a turn. ↑ and ↓
select a command. The panel shows elapsed time or exit status and up
to five recent output lines as space permits. Press `x` and then
`y` when prompted to stop the selected command and its children.
Press `n` to cancel or Esc to close the panel. The model can still
poll for the output and exit status. Finished commands leave the panel
when the model collects their final result. Switching sessions closes
the previous session's commands.

**Tasks.** When the model supplies a plan, the live area shows the
completed count and the current task. If none is active, it shows the
next pending task or marks the list complete. Ctrl+T previews up to five
tasks when there is room. Use `/tasks` for all twelve possible entries.
`[x]` means done, `[>]` active and `[ ]` pending. The list follows the
selected branch on resume and clears with `/new`. Task states describe
the model's progress and do not verify the work independently.

**Activity rows.** Each step is one plain sentence: present tense while
it runs, past tense when done, with counts.

| Running | Done |
| --- | --- |
| `Reading 6 files` | `Read 6 files · 1,240 lines` |
| `Editing src/term.rs` | `Edited src/term.rs +12 −3` |
| `Running cargo test` | `Ran cargo test · passed in 4.2 s` |

Consecutive reads and searches group into one row. Waits name their
reason, such as `Waiting for the model · 3 s` or
`Rate limited by openai · retrying in 8 s (attempt 2 of 4)`. By default the elapsed time changes once per second.
Motion set to `pulse` also alternates a mark beside the wait reason.
Choose `reduced` to suppress the mark, live timers and retry countdowns
in the conversation, inspector and background command list. Streaming
output and changes of state remain visible.

**Streaming.** Text is revealed in word steps, but nothing is held back
more than 100 ms after it arrives. A burst taller than the live region
appears at once. Markdown renders as it streams, with code highlighted
in the terminal's own palette and tables wrapped to the width. Prose
wraps between words, and a link shows its target after its label.
Crowded tables first drop the padding around column dividers. If the
grid still crowds the text, each row becomes a group of labelled values.
Long headers over 64 bytes appear once with a numbered key. Empty
headers use the column number.

**Untrusted text.** Model output, tool output and file contents lose
control characters, escape sequences and bidirectional overrides before
display, so they cannot set the clipboard, change the title or hide a
link. In committed reply prose Axio adds OSC 8 links for visible
HTTP and HTTPS addresses and local workspace files such as
`src/main.rs:12`. The terminal decides how to open a clicked target
and whether to honour the line fragment. Rendering never opens a link.
Only intact ASCII targets are eligible. Wrapped fragments, code blocks,
tables, symlinks and executable files stay plain. SSH sessions with
SSH_CONNECTION or SSH_TTY set skip local file links. Plain output
contains no link sequences.

**Reasoning and folding.** Responses shows elapsed time in one row
while thinking. Ctrl+T expands or folds a dimmed preview of the latest
completed provider summary and recent call titles above the draft.
The choice carries across turns. The panel uses up to six detail rows
and marks shortened summaries with an ellipsis. Other provider formats
show activity only. Opening the panel never requests more information.
A running command shows its last five lines, folded when it succeeds.
Applied diffs over 20 lines fold after one hunk. Ctrl+O expands folds.

**Layout density.** `/layout compact` uses a bare prompt with grouped
activity and tight spacing. `/layout comfortable` uses rules and extra
space with grouped activity. `/layout detailed` shows individual calls
and starts with the task and activity panel expanded when there is
content. Ctrl+T toggles the panel. The reasoning display preference
still applies. All three keep the current theme and status fields.

**Current layout.** A blank row separates prompts, activity and
answers. Waiting for a reply, receiving it and compacting show elapsed
time. The status row shows `default` or `custom rules` for approvals
and `no sandbox`. In a review at 40 columns or wider, `1 needs you`
appears beside this policy when there is room. A picker or review takes
focus. During the 300 ms review guard, early typing goes to the draft
and Backspace can remove it.

Use `/status fields` between turns to preview the footer. Space
toggles the selected field. Enter applies the selection for the session,
Esc discards it and `/settings` saves it with your other preferences.
Optional fields fit in order of context, session cost, model, folder,
turn count and details shortcut. Status off hides these optional fields.
The approval label reflects configured and session rules. See
`/permissions` for their details.

**Status line target.** One row shows the permission mode, what needs you,
context use, session cost and model, such as
`read-only · 1 needs you · ctx 38% · $0.42 · example-model`. It changes
only when a value changes. Narrow windows drop the model, then cost,
then context. The mode and the needs-you count always stay.

**Notifications.** By default Axio sends a terminal bell when a turn longer than
10 seconds ends or an approval opens. A focused terminal stays quiet
when it reports focus. Without focus reports, Axio sends the bell in
both cases. The terminal decides whether to play a sound or flash.
Where OSC 9;4 is supported, Axio reports working, paused, error and
idle, coalesced and off inside multiplexers unless configured. The title
shows the session and its state; exit restores the previous title.

**Failures.** A failure says what failed, why and what happens next,
such as `Network unreachable. Enter retries, Esc stops.` Retries are
dim, and red is reserved for failures that need you. Stack traces and
raw payloads stay in a redacted local record that the row names.

## Control

Ctrl+C means stop. Esc means back out one layer.

| State | Esc | Ctrl+C |
| --- | --- | --- |
| Picker or full-screen view open | Close it | Close it and stop any work |
| Approval or question open | Decline, focus the draft | Decline and stop the turn |
| A tool call is running | Stop that tool; the turn goes on | Stop the turn |
| The model is responding | Stop the turn | Stop the turn |
| Idle with a draft | Nothing | Clear the draft; Up restores it |
| Idle with an empty draft | Nothing | Warn; a second press within 2 s exits |

Esc again within a second stops the turn. A stopped tool reports
`stopped by you after 41 s` with its output so far, and the model goes
on from there. A stopped command's process group is killed if it has
not exited 3 seconds after the interrupt. One Ctrl+C stops the model,
every tool and every delegated agent.

**A stop keeps everything that happened.** Text already shown stays in
scrollback and the session, marked `stopped`. Completed changes stay and
remain undoable. Edits are atomic, so a stopped edit is whole or absent.
Queued messages return to the editor in order. The session records the
stop, so resuming never reruns the step. Headless runs exit with 130.

**Steering and follow-ups.** While Axio works, Enter marks a plain
prompt as a steer. After all tools in the step finish, Axio sends it
as your message after their results. It stays in the conversation.
If the turn finishes without another step, the prompt waits as a
follow-up. Alt+Enter always queues a separate turn. File mentions
also wait so Axio can check access before attaching files.

After each successful turn, Axio starts the oldest waiting
prompt as a separate turn. `/queue` lists first lines with stable numbers.
Use `/queue edit N` to take one back or `/queue drop N` to withdraw it.
Numbers stay attached to the same prompts as the queue advances.
Up on an empty draft takes back the latest prompt. `/queue edit` moves
all waiting prompts to the editor in order without stopping the turn. `/stop` or Ctrl+C stops the turn and
returns queued work to the draft ahead of any unfinished text.
The editor reports how many prompts came back. If a stop arrives
just before the completion message, queued prompts still return
for review. During an approval, use Ctrl+C.

## Review and permission

**Diffs.** An edit is a unified diff with the path, `+N −M` counts, line
numbers and three lines of context. Lines keep their `+` and `-` signs
without colour. Press `d` at the approval to read the complete proposed
change, including lines omitted from the preview. Scroll with ↑/↓,
Page Up/Down or Home/End. Esc, `q` or `d` returns to the prompt without
answering. Only the inline prompt accepts an approval.

The full review highlights changed words in paired removed and added
lines using inverse video. Long lines over 4 KiB or 128 tokens keep
their signs and full text without word highlighting.

Press `w` in the full review to toggle spaces (`·`), tabs (`→···`),
LF (`␊`), CRLF (`␍␊`), a final CR (`␍`) and a missing final newline
(`∅`). The markers come from the same snapshot as the proposal.

**Planned.** A one-line reason and size and hash for binary or oversized files.

**Approval binds to the exact action.** An edit shows its diff. A
command shows the full command line, working directory, environment
changes and sandbox, such as `writes: this repository · network: off`.
The approval covers that action and the current content of the files it
touches. If either changes before it runs, the prompt is withdrawn:

    src/term.rs changed since this edit was proposed. Nothing was written.

| Key | Choice | Scope shown before you choose |
| --- | --- | --- |
| `y` | Yes, once | This action only |
| `s` | Yes for this session | Each command of the line that no rule decides, exactly as written, such as `cargo test` |
| `a` | Always in this project | The rule, stored in your user settings |
| `n`, Esc | No | Decline immediately |
| `r` | Decline with reason | Send an explanation with the refusal |

Arrows and Enter select the highlighted choice, which starts on
`Yes, once`. A session rule lives in memory until the session ends; a
new or resumed session starts with none, and a deny or ask rule still
wins over it. Commands are offered session rules and edits are not: an
edit's approval binds to its diff, so each change is approved once. `a`
waits on [open question 10](#open-questions). Rules never live in the
repository, and `/permissions` lists them with where each comes from
and removes them. Only `/mode` changes the permission mode.

**Contained first.** Where the platform supports it (roadmap Stage 09),
commands run inside the operating-system sandbox. Axio asks for more
authority only after the sandbox blocks something, and asks only for
that:

    Blocked: network access to index.example.org:443
    Run `cargo fetch` again with network access?  y once · s session · n no

The rerun gets only the named authority. Effects of the contained
attempt stay and are shown. Where no sandbox is available, the status
line says `no sandbox` and every command asks first.

**Declining changes nothing.** No file is written, no command runs and
no rule is saved. The **Why** row explains which rule or default
prompted a tool review. Press `r` to open a separate editor. Enter
sends a nonempty reason up to 2,048 UTF-8 bytes as part of the
refused tool result. The session records that result. Pasting here
edits the reason and leaves the draft alone. Esc discards the reason
and returns to review with the 300 ms guard restored. Ctrl+C stops the
turn. Trust, session location and file attachment questions have no
reason editor.

**No accidental answers.** Pasted text goes to the draft. Keys typed in
the 300 ms before or after a prompt appears also go to the draft, and
the prompt says so. Pending prompts are saved with the session and
checked again on resume.

## Sessions in the interface

**Resume on launch.** If this directory has a recent or interrupted
session, the notice offers it without blocking:

    Last session “fix resize test” stopped at 14:02 · 2 changes unreviewed
    Enter on the empty draft continues it · type to start a new session

`axio --continue` resumes the latest session. Use `/resume` to browse
the newest 100 other sessions in this folder, or `/resume QUERY` to
start with a filter. Type or paste up to 128 characters. Each word
must match the session ID or the first prompt, ignoring case. Search
uses the bounded preview of each log, including later lines of that
prompt when available. The selected ID and match count appear below
the list. Use ↑ and ↓ to choose, Ctrl+U to clear the filter, Enter
to resume or Esc to leave the current session unchanged.
On exit Axio prints one copyable line that resumes the session.

**What changed since you left.** A resumed session does not reprint its
transcript. It shows the last request, the folded answer and a summary:
how the session ended, naming any interrupted step that will not rerun;
unreviewed changes; files changed outside Axio, found by comparing
hashes in the change ledger; new commits; checks and whether files
changed after them; and pending approvals, withdrawn if stale.

**Resume hints.** Use the same workspace and data directory. The exit
and `/new` hints retain a recognised channel launcher and a temporary
model when the id can be copied safely into a shell command. A wrapper
needs to preserve the executable name for Axio to recognise it.

**Branching.** `/branch` lists your earlier messages. Choosing one
asks Axio to start a branch just before it. Once the branch is saved,
the message appears ready to revise. If saving fails, your current
history and draft stay in place and you can retry. The
old branch stays resumable. Files change only if you also choose to
restore them, under the undo rules.

**Undo.** `/undo` reverts Axio's latest change set after listing the
files. A file is restored only if it still matches the hash Axio
recorded after its own write. If any file has changed, nothing is
restored until you choose:

    Kept src/term.rs: changed since Axio edited it. Nothing was restored.
    r restores the other 2 files · d shows the difference · Esc cancels

Use `/undo list` to browse outstanding changes. Selecting the undo
command from a partial match in the slash menu opens the same list.
Move with ↑ and ↓, Page Up and Page Down, Home or End. Enter opens
a review and Esc cancels. Neither browsing nor opening a review writes
files.

Use `/undo 1` to review the latest change set before restoring it, or
`/undo 2` to review the one before that. Numbers count outstanding
change sets on this branch, newest first, including command-only sets.
A numbered review separates files to restore from created files to
remove. The header keeps the removal count visible even when those
files are off screen. Use ↑ and ↓, Page Up and Page Down, or Home and
End to scroll.
Long paths wrap. If the review cannot show a header, one line and the
controls, enlarge the terminal before confirming. Press `r` to apply the listed operations to unchanged files,
or Esc to cancel. A newer change to any target path or an incomplete
newer command scan blocks the earlier restore.

Each file is checked again and restored atomically. Skipped and failed
edits stay available for retry, including after resume. Restoring a
whole change set removes it from the count only if no command changes
remain. Shell changes are listed as untracked and never restored.
After restoring the file edits in a mixed turn, its command paths and
any incomplete scan still count when reviewing earlier changes.

## Several agents in one terminal

Each delegated agent is one live row: task, state, current step, time
and spend, such as `check tests · needs you · 40 s · $0.01`. States are
`working`, `needs you`, `done`, `failed` and `stopped`. Four rows show
at most; the rest fold into `and 3 more working`. A finished agent
commits one summary row, and its transcript is in the detail view.

Requests from every agent join one queue in arrival order. Each prompt
names its agent and workspace, and the status line counts the rest.
Answering one never answers another, and no agent waits uncounted.
`/agents` lists every agent to read, steer or stop. Before delegated
work starts, Axio shows how many agents will run, where each writes and
its limits for time, tokens and money. Spend shows per agent and in
total. An agent at its limit starts no new step and asks you. Writing
agents use their own workspace and return diffs for review.

## Accessibility and terminal compatibility

**Colour.** Axio queries the foreground, background and palette (OSC 10,
11 and 4), fenced by a device-attributes request so a silent terminal
adds no wait. Theme colours reach a contrast ratio of at least 4.5:1 for
text and 3:1 for other marks against the real background. The
background selects light or dark, and colour-scheme notifications
(mode 2031) are followed live. Unreadable colours, or a non-empty
`NO_COLOR`, leave only bold, dim, italic, underline, reverse and
crossed out. Colour never carries meaning alone. Colours the terminal
does not report keep their existing defaults. Axio cannot correct the
terminal's own default text contrast. When the scheme is known, shell
commands receive `COLORFGBG` (`0;15` for light, `15;0` for dark)
unless the environment already sets it.

**Unicode width.** Widths follow the Unicode tables for East Asian
width, emoji presentation, combining marks, variation selectors and ZWJ
sequences. Wrapping and truncation never split a grapheme cluster, and
`…` never leaves a style open. Axio enables grapheme cluster mode
(mode 2027) where supported.

**Plain mode.** `--plain` or `TERM=dumb` turns off repainting. Each state
change prints as one new line, prompts are numbered questions, and
there are no counters or cursor movement. It suits screen readers,
braille displays and logs.

**Resize.** After a resize settles, Axio redraws only the live region.
Committed rows are left to the terminal's own reflow, so output from
before launch survives. Full-screen views reflow fully. Everything
works at 40 columns and 10 rows; below that the live region shrinks to
the editor and a one-word state.

**Slow links, SSH and tmux.** Output goes through one nonblocking writer
with a bounded queue, and input is applied while output waits. On a slow
terminal Axio sends only the newest live-region frame and never drops a
committed row. Frames carry only changed cells, inside synchronized
output (mode 2026) where supported. Under tmux Axio requests only modes
tmux passes on.

**Copying code.** Use `/copy` for the latest finished reply or `/copy N`
for its Nth fenced block. Use `/copy code` to browse first-line previews.
Empty and unfinished blocks are skipped without renumbering. Move with
↑/↓, Home, End or Page Up/Down. Esc cancels and Enter requests the
selected block without fences. Axio strips terminal controls and sends
one OSC 52 request for replies up to 48 KiB. The terminal decides
whether to allow it, including over SSH.

**Restoration.** One restore sequence, prepared before raw mode, is
written in a single write on exit, error, panic, SIGTERM, SIGHUP and
Ctrl+Z. It resets every mode Axio set, the title and progress. After
`fg`, Axio re-enters raw mode and redraws. SIGKILL allows no cleanup, so
Axio enables few modes and the next launch resets them first. On the
Windows console, Axio enables virtual terminal input and output where
available, uses plain mode otherwise, and restores console modes and
code pages on exit.

## Acceptance scenarios

Each scenario uses a deterministic fake provider, synthetic files and a
private temporary directory, and cleans up on every exit path. Timings
are p95 over at least 30 runs.

| Method | Meaning |
| --- | --- |
| Unit | Pure state machines (editor, keys, paste, width, pacing, layout) tested in process |
| Command | The built binary run with pipes, as in [the CLI tests](../tests/cli.rs) |
| Replay | Recorded input, output bytes and resizes replayed through an in-process terminal emulator against a golden screen and scrollback |
| PTY | The release binary scripted through a pseudo-terminal on hosted Linux, macOS and Windows runners |
| Manual | A release checklist on real terminals and screen readers |

1. **Launch and type-ahead** (PTY). Type `fix the build` and Enter
   before Axio reads input, 200 times warm. Pass: an editable prompt
   within budget, one unchanged send, and no socket before it.
2. **First run, interrupted and headless** (PTY, Command). Ctrl+C at the
   key question, then relaunch; run `axio ask` with no terminal. Pass:
   setup resumes at that question; headless prints one line and exits 2.
3. **Long streaming answer** (Replay, PTY). Stream 2,000 Markdown lines
   in 30-byte chunks every 5 ms while typing. Pass: no text later than
   100 ms, golden scrollback once and in order, echo within budget.
4. **Ctrl+C during a stalled network read** (PTY). An endpoint sends one
   delta and stalls 30 s. Pass: under 1% of a core and one write a second
   while stalled; stopped within 100 ms; no thread, socket or child left.
5. **Esc stops one command** (PTY). The model runs `sleep 30`; press
   Esc. Pass: the process group is gone within 3 s and the model receives
   `stopped by you`. Two presses 200 ms apart stop the turn.
6. **Steering mid-tool** (PTY, Unit). During a 2 s tool, send a steer,
   then queue a follow-up and press Up. Pass: the tool completes, the
   next request has the steer after the result, the follow-up is back.
7. **Rejecting a diff** (PTY). Press `n` on a proposed edit. Pass: the
   file's bytes, modification time and inode are unchanged, no temporary
   file or rule remains, and the model receives `declined`.
8. **Stale approval** (PTY, Unit). Another process appends to the file
   while the prompt waits; then press `y`. Pass: the stale notice shows,
   nothing is written and the appended line survives.
9. **Paste during an approval** (Replay, PTY). Paste `y` and a newline;
   then type `y` 100 ms after a second prompt appears. Pass: neither
   prompt is answered, both inputs are in the draft and nothing runs.
10. **Contained first** (PTY, Linux and macOS). A command writes in the
    repository, then fetches. Pass: no prompt until the network block,
    which alone is named; declining reruns nothing; approving reruns once.
11. **Resize during streaming** (Replay). After 30 lines of shell output,
    resize to 60, 200 and 40 columns mid-stream. Pass: shell lines intact,
    no erase-scrollback and every transcript line exactly once.
12. **Slow SSH output with continuous typing** (PTY). A relay reads
    2 KiB/s with 200 ms latency while 1 MiB streams; type 200 characters
    at 20 per second. Pass: each key applies within 10 ms of being read,
    the last frame shows all 200 and no committed row is lost.
13. **Resume after kill -9** (PTY, Command). SIGKILL Axio while a tool
    that increments a counter sleeps; continue. Pass: the step is named
    as interrupted, the counter stays at 1 and completed steps load.
14. **Undo refusing to overwrite a manual edit** (Unit, PTY). Axio edits
    `a.txt` and `b.txt`, you edit `b.txt`, then `/undo` and `r`. Pass:
    `/undo` alone changes nothing; `r` restores only `a.txt`, byte for byte.
15. **Branch from an earlier turn** (Unit, PTY). Branch at the second of
    three messages and send an edit. Pass: the request holds turn 1 and
    the edit only; the old branch resumes unchanged; no file changes.
16. **10,000-line session** (PTY). Resume, open the detail view, page to
    the top and back, search and close. Pass: an editable prompt within
    50 ms, only the summary in scrollback, frames within 16 ms, peak
    memory under 32 MiB and under 1 MiB growth after closing.
17. **NO_COLOR and plain mode** (Replay, Manual). Run an edit, a failed
    command and an approval with `NO_COLOR=1`, then `--plain`. Pass: no
    SGR colour, diff signs intact, states readable as words, and plain
    output one line per change that screen readers read once, in order.
18. **Narrow terminal with wide characters** (Unit, Replay). At 40
    columns, show CJK, ZWJ emoji, combining marks and a long path. Pass:
    no row over 40 cells, no split cluster, closed styles, correct cursor.
19. **Headless matches interactive** (PTY, Command). Run one scripted
    turn with a read, a rule-approved edit and a command, interactively
    with event capture and with `axio ask --json`. Pass: the event
    sequences match apart from timestamps; stdout holds only JSON Lines.
20. **Restoration on every exit path** (Replay, PTY). Exit by Ctrl+D,
    Ctrl+C twice, SIGTERM, SIGHUP, panic, a full-screen view and Ctrl+Z.
    Pass: modes, title and colours match their pre-launch state (DECRQM).
21. **Several agents need you** (PTY). Two agents request approval
    within 10 ms. Pass: the status line shows `2 need you`, prompts come
    one at a time with agent names, and Ctrl+C stops both.

## Open questions

1. **Replay emulator.** Settled: tests use `vt100` as a development-only
   dependency ([decision 17](decisions.md#17--terminal-text-tables-and-test-emulator)).
2. **Partial approval.** Can one approval accept some hunks of an edit?
3. **Warm-up.** Should typing the first prompt open the connection early?
4. **Guard window.** Is 300 ms right? Measure with real typing.
5. **Single Esc.** Revisit if stopping a turn by accident is common.
6. **Resize.** Offer a command that reprints history at the new width?
7. **Width.** Measure disputed emoji widths with a cursor report?
8. **Progress.** Should OSC 9;4 be on by default where advertised?
9. **Names.** `axio`, `axio ask`, `--json`, `axio rpc` and `axio acp`
   are settled ([decision 7](decisions.md#7--command-names)). Other
   flags, slash commands, keys, permission modes, the data-location
   variable and the project settings file keep working names until the
   first terminal release.
10. **Always rules.** Should `a` store a command exactly, as `s` does,
    or with any arguments, and how does Axio write user settings safely
    ([CFG-009](capabilities/configuration.md#cfg-009--safe-concurrent-settings-writes))?
