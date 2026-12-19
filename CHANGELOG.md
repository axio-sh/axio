# Changelog

Notable changes to Axio, newest first. Each release lists breaking
changes first. A pull request that changes what users see or rely on
adds its entry under Unreleased.

## Unreleased

Changes in [#115](https://github.com/umbral-au/axio/pull/115).

### Breaking

- Rename any custom endpoint called `chatgpt` and update its model
  references. Axio reserves this name for ChatGPT plan access.

### Added

- [Review Desktop agent actions](desktop/README.md#ask-about-a-project)
  one at a time. Inspect each proposed edit or command, approve it once
  or decline it. Run two read-only turns in separate chats. Use Activity
  to find waiting reviews and jump to unread replies. ([#214](https://github.com/umbral-au/axio/pull/214))
- Create files, inspect staged, unstaged and untracked changes, and jump
  from a patch to the matching line. Add a patch or file selection to a
  draft with one-step undo. The local voice trial can also send a draft
  to an agent after a separate opt-in and manual confirmation.
  ([#214](https://github.com/umbral-au/axio/pull/214))
- Navigate projects and files by keyboard, resize text between 85% and
  150% and optionally [recover tabs and pane sizes](desktop/README.md#opt-in-to-project-recovery).
  The live terminal exposes visible text to accessibility clients.
  ([#214](https://github.com/umbral-au/axio/pull/214))
- [Reopen long chats](desktop/README.md#return-to-a-chat) beyond 4 MiB.
  Search saved questions, step through matches in earlier replies and
  recall recent prompts while browsing older pages. Optionally remember
  pinned chats, names and archive choices for seven days per project.
  ([#214](https://github.com/umbral-au/axio/pull/214))
- Page through `axio sessions` with `--offset`. Filter with `--search-stdin`
  or `--select-stdin`. Read redacted, role-tagged messages with
  `axio sessions export ID --json`. Use `--page latest` for one page
  and `--page all --snapshot TOKEN` to stream the same history.
  ([#214](https://github.com/umbral-au/axio/pull/214))
- Build [Axio Desktop](desktop/README.md) on Linux and Windows as well as
  macOS. Open a file at a line and column, search across unsaved edits,
  switch tabs and review disk changes. Find text in replies, reviews and
  terminal scrollback. Recall prompts and follow running turns in Activity.
  ([#213](https://github.com/umbral-au/axio/pull/213))
- Opt in to [project recovery](desktop/README.md#opt-in-to-project-recovery)
  to reopen unsent prompts and unsaved edits after a restart. Restoring
  a copy leaves the file on disk untouched.
  ([#213](https://github.com/umbral-au/axio/pull/213))
- Try [local voice](desktop/README.md#try-the-voice-demo-offline) in a
  separate desktop build. Dictate an editable draft, ask about running
  turns or start a hands-free conversation with spoken replies. With
  echo cancellation available, speak to interrupt a reply. Microphone
  input is off by default.
  ([#213](https://github.com/umbral-au/axio/pull/213))
- See what each tool step in Axio Desktop acted on and why a turn failed. A project file a step names is a link that opens beside the chat, **Show details** reveals the engine's error output with credentials and home folder paths removed, and **Check setup in the terminal** types `axio doctor` for you to run. Errors stay until dismissed, Changes is marked out of date only after a save, a submitted terminal command or a finished turn, and turns start and stop normally even when the app was started with interrupts ignored. ([#212](https://github.com/umbral-au/axio/pull/212))
- Read formatted replies in Axio Desktop. Headings, lists, quotes, tables and code render as Markdown, any part of the conversation can be selected and copied, and a reply that is still arriving keeps your place. Links to project files open beside the chat, web links ask first, and Tab and Return walk and follow links from the keyboard. Screen readers also hear which chat and file are selected, which projects and changes are expanded and which panes are open. ([#211](https://github.com/umbral-au/axio/pull/211))
- Use Axio Desktop without a pointer. Tab and Shift-Tab reach every control with a visible focus ring, Control-Tab moves between the sidebar, chat, side pane and terminal, and text and focus colours meet contrast minimums. ⌘N now starts a chat, ⌘L focuses the prompt, ⇧⌘E focuses the open file and ⌘W closes the open pane before the window. ([#210](https://github.com/umbral-au/axio/pull/210))
- Reopen saved chats in Axio Desktop, keep separate drafts and review tracked changes beside a conversation. Undo and redo apply only to the focused editor. ([#206](https://github.com/umbral-au/axio/pull/206))
- Build [Axio Desktop for macOS](desktop/README.md) from source to ask about saved project files, review manual edits and use a project terminal in one window. ([#204](https://github.com/umbral-au/axio/pull/204))
- Save terminal preferences for one folder with `/settings workspace` and restore global defaults with `/settings reset-workspace`. ([#202](https://github.com/umbral-au/axio/pull/202))
- Choose reduced motion to hide live timers and retry countdowns while keeping wait reasons and stop keys visible. ([#200](https://github.com/umbral-au/axio/pull/200))
- Follow light and dark terminal changes and drop hard-to-read accents without losing the draft. ([#198](https://github.com/umbral-au/axio/pull/198))
- Switch between compact, comfortable and detailed layouts while keeping theme and status preferences. ([#196](https://github.com/umbral-au/axio/pull/196))
- Choose footer fields with `/status fields` and see the approval policy during reviews. ([#194](https://github.com/umbral-au/axio/pull/194))
- Preview custom colour pairs and import named themes from the user’s `themes.json`. ([#192](https://github.com/umbral-au/axio/pull/192))
- Preview and save terminal preferences with `/settings`, including reasoning display and notifications. ([#190](https://github.com/umbral-au/axio/pull/190))
- Ring the terminal bell for approvals and long turns unless focused. ([#188](https://github.com/umbral-au/axio/pull/188))
- Show remaining context and partial session costs in `/usage`. ([#185](https://github.com/umbral-au/axio/pull/185))
- Filter `/resume` by session ID or first prompt while the list loads. ([#183](https://github.com/umbral-au/axio/pull/183))
- Inspect background commands with `/jobs` and stop one while a turn continues. ([#181](https://github.com/umbral-au/axio/pull/181))
- See why a tool needs approval and press `r` to decline with a reason while keeping your draft. ([#179](https://github.com/umbral-au/axio/pull/179))
- Follow the current task above the draft and use `/tasks` to see the full plan after resuming or branching. ([#177](https://github.com/umbral-au/axio/pull/177))
- Press Enter while a tool runs to steer the next step, or Alt+Enter to keep a separate follow-up. ([#175](https://github.com/umbral-au/axio/pull/175))
- Run queued follow-ups as separate turns and use `/queue edit N` or `/queue drop N` to manage individual prompts. ([#173](https://github.com/umbral-au/axio/pull/173))
- Click visible web addresses and workspace file locations in terminal replies. ([#171](https://github.com/umbral-au/axio/pull/171))
- Search recorded prompts, replies and folded tool results with `/` in the F3 inspector. ([#169](https://github.com/umbral-au/axio/pull/169))
- Toggle recent activity and available Responses summaries above the draft with Ctrl+T. ([#167](https://github.com/umbral-au/axio/pull/167))
- Read crowded Markdown tables with compact columns or stacked labels. ([#165](https://github.com/umbral-au/axio/pull/165))
- Preview and choose a fenced block with `/copy code`. ([#163](https://github.com/umbral-au/axio/pull/163))
- Navigate applied patches by file and hunk in F3 review. ([#161](https://github.com/umbral-au/axio/pull/161))
- Toggle spaces, tabs and line endings with `w` in the full proposed diff. ([#159](https://github.com/umbral-au/axio/pull/159))
- See which words changed in paired lines when reviewing a proposed diff with `d`, including with colour disabled. ([#157](https://github.com/umbral-au/axio/pull/157))

- Set multiple shortcuts in the user’s `keybindings.conf`. Conflicts report the line and keep the defaults. ([#153](https://github.com/umbral-au/axio/pull/153))

- Press Ctrl+X then Ctrl+E while idle to edit the draft in `VISUAL` or `EDITOR` and return to Axio for review. ([#151](https://github.com/umbral-au/axio/pull/151))

- Ctrl+R shows the matching line of multiline prompts. Down past the newest prompt restores your original draft after recall. ([#149](https://github.com/umbral-au/axio/pull/149))

- Page through command and file suggestions with Page Up and Page Down. Repeating Tab on a completed choice keeps undo intact. ([#147](https://github.com/umbral-au/axio/pull/147))

- Find matching text in the workspace with automatic scrolling and highlights across wrapped rows. ([#145](https://github.com/umbral-au/axio/pull/145))

- Jump between submitted prompts with your terminal’s OSC 133 navigation shortcuts. ([#142](https://github.com/umbral-au/axio/pull/142))

- Scroll the workspace, inspector and full diff with the mouse wheel. ([#140](https://github.com/umbral-au/axio/pull/140))

- Press `d` before approving an edit to read the complete proposed diff, including changes beyond the preview. ([#138](https://github.com/umbral-au/axio/pull/138))

- Follow running calls and press Enter to expand or collapse completed results in the inspector. ([#137](https://github.com/umbral-au/axio/pull/137))

- Search recent prompts and replies with `/` in the full-screen workspace, including after resume. ([#136](https://github.com/umbral-au/axio/pull/136))

- Complete design options with Tab, jump across drafts with Ctrl+Home and Ctrl+End, and edit folded pastes with F6. ([#135](https://github.com/umbral-au/axio/pull/135))

- Follow live replies and inspect activity with F3 or `/inspect` during a turn. ([#130](https://github.com/umbral-au/axio/pull/130))

- Opt into a one-second activity pulse in `/appearance`. Idle inspection skips unchanged frames. ([#124](https://github.com/umbral-au/axio/pull/124))
- Open full-screen session, activity and patch views with F3 or `/inspect`. ([#123](https://github.com/umbral-au/axio/pull/123))
- Preview and save terminal designs with `/appearance`. Choose a layout, theme and shortcut. ([#122](https://github.com/umbral-au/axio/pull/122))
- Search commands by description with `/palette`. Enter inserts a choice for review. ([#121](https://github.com/umbral-au/axio/pull/121))
- Fold successful reads and searches with `/activity grouped`. Ctrl+O opens individual calls. ([#120](https://github.com/umbral-au/axio/pull/120))
- Read highlighted code and use `/copy` or `/copy N` in terminals that allow OSC 52. ([#119](https://github.com/umbral-au/axio/pull/119))
- Choose a prompt frame with `/composer bare`, `rules`, `box` or `band`. ([#117](https://github.com/umbral-au/axio/pull/117))
- [Sign in with ChatGPT](README.md#sign-in-with-chatgpt) and choose a
  `chatgpt:` model to use your plan. Manage accounts with `axio auth`.
  Axio recognises streamed replies with generic headers and reports
  the HTTP status and format if it cannot read a stream. Progress updates,
  annotations and extra metadata can arrive after the answer text. Axio
  checks each item and waits for confirmation even when the final event
  omits a second copy of the reply. Axio rejects tool calls that name
  a different tool group or change groups mid-reply. If validation
  fails, the error names the check.
- On macOS, the first ChatGPT sign-in uses private files by default.
  Programs running as you can read both files. Choose Keychain with
  `axio auth storage chatgpt keychain`. Existing accounts keep their
  storage setting until you change it. API key storage is unchanged.
- Save or remove user defaults for the model, reasoning level and step
  limit with `axio config set --user` and `axio config unset --user`.
- Check queued prompts with `/queue`, bring them back with `/queue edit`
  or stop the turn and recover them with `/stop`.

### Fixed

- Exclude session IDs that need redaction from lists and paged exports.
  They no longer displace chats you can reopen.
  ([#214](https://github.com/umbral-au/axio/pull/214))
- Keep unchanged lines between separate edits in Desktop draft review.
  Change markers now sit in the margin, so they stay out of Find and Copy.
  ([#214](https://github.com/umbral-au/axio/pull/214))
- Keep headings inside saved replies from appearing as questions in
  Desktop. Opening a question from search skips earlier replies quoting it.
  ([#214](https://github.com/umbral-au/axio/pull/214))
- Keep undo and redo for each file and chat draft in Axio Desktop after reviewing edits, saving or switching files, chats and projects. ([#209](https://github.com/umbral-au/axio/pull/209))

- Keep the header and composer visible in Axio Desktop when the terminal is open, and stop edit review from tinting the whole file. ([#208](https://github.com/umbral-au/axio/pull/208))

- Keep queued prompts in the draft when stopping a turn just as it finishes. ([#155](https://github.com/umbral-au/axio/pull/155))

- Combine small updates to a streaming line into fewer redraws while keeping input responsive. ([#128](https://github.com/umbral-au/axio/pull/128))

- Keep menu choices visible in short windows and clarify what Enter does in narrow file pickers. ([#126](https://github.com/umbral-au/axio/pull/126))

- Point to `/provider` in the footer and `/status` when setup is incomplete. ([#125](https://github.com/umbral-au/axio/pull/125))

- On macOS, Axio reuses one successful ChatGPT Keychain unlock while
  it runs. Browsing models no longer requests stored API key values.
- Opening `@` refreshes files changed outside Axio, including renames.
- A retry notice identifies the incomplete reply even when no text from
  it reached scrollback.
- Polling a background command as it exits no longer loses its last
  output.

## 0.1.0-alpha.1 (16 December 2026)

This is the first candidate in a new version series. It does not
replace existing installations. Names marked as working names, such as
`AXIO_DIR`, may change before the first public release.

### Breaking

- Axio refuses an unknown provider in `NAME:ID`. For an OpenAI id
  containing a colon, use `openai:ft:…` in place of `ft:…`
  ([#81](https://github.com/axio-sh/axio/pull/81)).
- `axio ask --session ID` exits 2 for a session from another folder.
  Run it in the original folder or confirm the change interactively
  with `axio --session ID` ([#81](https://github.com/axio-sh/axio/pull/81)).

- This is a new codebase. It never reads, writes or migrates the data
  of earlier Axio releases in `~/.axio` or `AXIO_HOME`
  ([decision 8](docs/decisions.md#8--data-location-and-earlier-data)).
- `AXIO_OPENAI_ENDPOINT` and `AXIO_ANTHROPIC_ENDPOINT` are now the
  development-only `AXIO_DEV_OPENAI_ENDPOINT` and
  `AXIO_DEV_ANTHROPIC_ENDPOINT`. With either set, the key comes only
  from `AXIO_DEV_KEY`, never from `OPENAI_API_KEY` or
  `ANTHROPIC_API_KEY`, so a cloud key goes only to its official
  endpoint. Define a compatible server as an endpoint in
  `user-settings.json` instead
  ([decision 19](docs/decisions.md#19--local-model-servers), [#46](https://github.com/axio-sh/axio/pull/46)).

### Added

- Maintainers can give Axio bugs from its own history with
  `just live --task past-fixes`, on `opencode-go:deepseek-v4.1-flash`.
  Each of four past fixes runs in a project exported at the fix's
  parent, with no Git history and only the fix's tests added. The check
  passes a fix only when its regression tests pass in the check's own
  run, the tests are unchanged and only Rust source has changed. Each
  fix has its own token allowance, and the check reads the
  subscription's usage before each one. `--verify-tasks` checks the
  table without a model or key
  ([#102](https://github.com/umbral-au/axio/pull/102)). A fix that does
  not pass keeps Axio's events beside the record, keys redacted, so its
  run can be read afterwards
  ([#103](https://github.com/umbral-au/axio/pull/103)).
  `--provider anthropic` runs the same fixes on Anthropic,
  `claude-haiku-5-5` by default, charged to the US$10 monthly cap. Each
  fix stops at US$1.00 unless `--allowance` sets another, its requests
  are compacted below 128,000 tokens, and the check refuses to start
  when the fixes' worst cases, US$5.30 for all four by default, pass
  what the month has left
  ([#107](https://github.com/umbral-au/axio/pull/107)).
  `--provider openai` runs them on OpenAI the same way, `gpt-5.4-nano`
  by default ([#108](https://github.com/umbral-au/axio/pull/108)).

- The manual **Alpha release** workflow builds and tests the archives
  on all three platforms exactly as the rehearsal does, checks each
  archive's SHA-256 against its build record, writes `SHA256SUMS` and
  creates a draft GitHub prerelease of that commit, with notes from this
  changelog. The archives are unsigned. The owner reviews and publishes
  the draft by hand. [Install the alpha](README.md#install-the-alpha)
  as `axio-alpha`, beside any earlier `axio` and `ax`
  ([#101](https://github.com/umbral-au/axio/pull/101)).

- Maintainers can run the Stage 07 task against OpenCode Go with
  `just live --task first-usable`, which uses
  `opencode-go:deepseek-v4.1-flash`. Axio fixes a planted bug in an
  invented project, is stopped while its tests run and continues the
  session, and the check judges the result itself. These runs are
  bounded in tokens and by the subscription's usage, which the check
  reads before and after, and are never charged to the spending cap.
  OpenCode Go requests now ask for at most 32,768 output tokens, as the
  other built-in providers' requests do, which the token bound relies
  on. Endpoints you define still leave the limit to their server.
  `AXIO_DEV_OPENCODE_GO_ENDPOINT` names a compatible endpoint for
  development. The spending record moves to format 2, which older
  checkouts refuse ([#98](https://github.com/umbral-au/axio/pull/98)).

- Use `axio ask --strict` or `axio -p --strict` to exit 1 if a tool
  failed, was refused or did not finish, or command cleanup was
  incomplete. Completed edits stay in place. The JSON result includes
  `turn_outcome`, `strict` and `cleanup`
  ([#88](https://github.com/axio-sh/axio/pull/88)).

- Browse this branch's changes with `/undo list`, or use `/undo 1`
  to preview the latest set. The review lists files to restore or
  remove. Press `r` to confirm or Esc to cancel. An earlier set can
  be undone while newer, unrelated changes stay in place
  ([#87](https://github.com/axio-sh/axio/pull/87)).

- Open provider setup with Ctrl+G while keeping a draft. Recall prompts
  with ↑ and ↓ or search this branch with Ctrl+R. Inspect settings and
  their sources with `axio config`, `axio config get NAME` or `/config`
  ([#83](https://github.com/axio-sh/axio/pull/83)).

- Use `/status` to check the workspace, model and resume command,
  `/usage` to inspect turn and session totals and `/exit` to leave
  an idle session ([#82](https://github.com/axio-sh/axio/pull/82)).

- Browse providers and models side by side with `/provider` and `/model`.
  Add a missing built-in key without leaving the session. In the shell,
  try `axio providers`, `axio models --ready --provider NAME` and
  `axio help auth set` ([#80](https://github.com/axio-sh/axio/pull/80)).
- Command cleanup now waits for the process group to end after a kill,
  including tracked descendants on Windows
  ([#80](https://github.com/axio-sh/axio/pull/80)).
- See the active model, context and estimated spend beside the prompt.
  Waits show elapsed time. Reviews and pickers take focus, and blank
  lines separate prompts, activity and answers. The model list puts the
  current choice first, followed by ready models. Get examples with
  `axio COMMAND --help` ([#78](https://github.com/axio-sh/axio/pull/78)).

- Save, list and remove provider keys with `axio auth`. OpenCode Go
  joins OpenAI and Anthropic as a built-in provider. Environment keys
  take precedence over saved keys
  ([#77](https://github.com/axio-sh/axio/pull/77)).

- `axio models` lists the models `/model` offers, with their context
  windows, prices and reasoning levels where known and the variable a
  model's key still needs. Words after it narrow the list, and `--json`
  writes one object per model. `axio doctor` checks the folders,
  settings files, project trust, default model, its key and the
  endpoints, with a fix for each problem and `--json` output, and exits
  1 when a check fails. Neither makes a request or prints a key
  ([#77](https://github.com/axio-sh/axio/pull/77)).
- `axio sessions` lists the current folder's sessions, newest first,
  with `--search`, `--limit` and `--json`. `axio sessions export`
  writes a session as Markdown, chosen by id or `--latest`, to stdout
  or a new file with `--output`; `--full` adds tool inputs and outputs,
  and credentials are redacted. Neither opens a connection
  ([#77](https://github.com/axio-sh/axio/pull/77)).

- `axio -p` and `axio --print` run one task with the options of
  `axio ask`. Without a prompt argument, they read the whole pipe
  as one prompt, including line breaks
  ([#75](https://github.com/axio-sh/axio/pull/75)).

- `/undo` reverts the latest turn's `edit_file` and `write_file` changes
  using byte-exact prior data stored privately beside `sessions/`,
  preserving line endings, byte-order marks and file permissions, and
  removing files created in that turn. Every file is hash-checked before
  an atomic restore; if any file changed outside Axio, nothing is
  restored until you choose `r` to restore only the unchanged files, `d`
  to inspect the difference, or `Esc` to cancel. Files changed by shell
  commands are detected separately, listed as untracked and never
  restored automatically. Resuming a session (`--continue`, `--session`
  or `/resume`) summarises files changed in the session, files edited or
  removed outside Axio and untracked command changes, and `axio ask
  --continue` reports externally changed files on stderr and emits a
  `resume.files` JSON event
  ([#76](https://github.com/axio-sh/axio/pull/76)).

- `@` in the interactive prompt opens a file picker over the files in
  the working directory. It skips what `.gitignore` ignores and what a
  `read_file` deny rule covers, and it starts no process. ↑ and ↓
  choose, Tab completes and Enter inserts the path. Sending `@path` or
  `@path:10-40` reads that file or line range, so an edit of a file
  that changed since is refused as stale. A name that was not selected
  is not read
  ([#76](https://github.com/axio-sh/axio/pull/76)).
- `edit_file` can apply several replacements to one file in a single
  approval and write. Set `replace_all` on a replacement to change every
  occurrence. The model receives counts and the first changed line,
  while the approval still shows the diff
  ([#72](https://github.com/axio-sh/axio/pull/72)).

- `axio` with no arguments opens an interactive session: an inline
  transcript, a multi-line prompt editor, approvals that show an edit's
  diff, Esc to stop a running command, Ctrl+C to stop the turn, and
  Ctrl+D on an empty prompt to exit
  ([#25](https://github.com/axio-sh/axio/pull/25),
  [#28](https://github.com/axio-sh/axio/pull/28),
  [#31](https://github.com/axio-sh/axio/pull/31)).
- `axio ask` runs one task without a terminal, from an argument or the
  first line of stdin. `--allow`, `--ask` and `--deny` set approval
  rules, `--json` writes JSON Lines events, and the exit status says how
  the task ended ([#27](https://github.com/axio-sh/axio/pull/27)).
- Tools that read files, make exact edits that refuse stale reads, write
  files, and run shell commands whose timeouts stop the whole process
  tree ([#19](https://github.com/axio-sh/axio/pull/19),
  [#22](https://github.com/axio-sh/axio/pull/22),
  [#24](https://github.com/axio-sh/axio/pull/24)).
- `find_files` finds files by glob without running a command. It skips
  what `.gitignore` files and `.git/info/exclude` ignore, keeps hidden
  files, stays inside the working directory, lists at most 500 paths and
  says how many matched. It runs without approval, as a read does, and
  `find_files:PATTERN` rules match the folder it searches. It never
  names or counts a path that a `read_file` or `find_files` deny rule
  matches, and skips a folder such a rule covers whole
  ([#63](https://github.com/axio-sh/axio/pull/63)).
- `search_files` searches file contents for literal text or a regular
  expression without running a command, using the same walker as
  `find_files` or searching one named file. It can list matching lines with
  context, only file names or counts, pages with `limit` and `offset`,
  and cuts long lines around the match. Binary files are skipped and
  counted. It runs without approval, as a read does. A `read_file` or
  `search_files` deny rule excludes files from matches and match totals.
  Axio reports how many files and folders it withheld. A `read_file`
  ask rule keeps the matching files unread. Regular
  expressions use `regex-lite`, which adds about 50 KB
  ([#65](https://github.com/axio-sh/axio/pull/65)).
- A shell result whose output is too long to return whole still shows
  its start and end, and now names a handle such as `out-1` for the
  whole output, which the session saves. `read_output` reads it back
  by line range or lists the lines that match a pattern, in the same
  run, after `--continue` or `--session` and on every branch. It runs
  without approval, and `read_output` rules can ask for or deny it.
  Saved output is private to you, beside the session's log, and is
  capped at 128 MiB per command and 1 GiB per session; a cancelled
  command keeps what it printed
  ([#73](https://github.com/axio-sh/axio/pull/73)).
- `shell` can start a command in the background, such as a server or a
  watcher, and returns a handle such as `bg-1` at once. The new
  `process` tool polls it for the output since the last poll, waiting
  up to 60 seconds for more if asked, writes to its input and stops it
  with everything it started. A command that ends between calls is
  announced after the next result. Starting one follows the same rules
  as any command; polling and stopping run without approval, writing
  input needs approval by default, and `process` rules, which take no
  pattern, can allow, ask for or deny them. At most 16 are open at once,
  and every background command stops when the session ends or Axio
  exits. A continued session numbers its handles after those of its
  earlier runs and branches, so an old handle never names a new command
  ([#76](https://github.com/axio-sh/axio/pull/76)).
- OpenAI Responses models through `--model ID` or `AXIO_MODEL`, with the
  key from `OPENAI_API_KEY`
  ([#26](https://github.com/axio-sh/axio/pull/26),
  [#30](https://github.com/axio-sh/axio/pull/30)).
- Anthropic models through `--model anthropic:ID`, with the key from
  `ANTHROPIC_API_KEY` ([#34](https://github.com/axio-sh/axio/pull/34)).
- Every session is recorded as a checksummed, append-only log in Axio's
  data directory ([#20](https://github.com/axio-sh/axio/pull/20)).
- `--continue` resumes the latest session in the folder, `--session`
  opens one by id or path, `/branch` starts again before an earlier
  prompt, and the interactive session prints its resume command on
  exit. A command cut off before its result is reported as possibly
  partly run and never run again
  ([#35](https://github.com/axio-sh/axio/pull/35)).
- `/resume` in the interactive session lists this folder's other
  sessions, newest first, with when each was last active, its first
  prompt and its size in turns, and continues the one you choose.
  Sessions open in another Axio or written by a newer version are
  marked and cannot be chosen
  ([#44](https://github.com/axio-sh/axio/pull/44)).
- `AGENTS.md` files from the repository and a personal instruction file
  go with every request, within size and link limits
  ([#36](https://github.com/axio-sh/axio/pull/36)).
- `/compact` replaces older turns with a structured summary, while the
  session log keeps everything
  ([#36](https://github.com/axio-sh/axio/pull/36)).
- Each request tells the model where it is working: the folder,
  operating system, shell, date, model, what runs without approval, and
  the Git branch or commit, read from `HEAD` without running Git. In a
  project whose settings you trust, Git also summarises the working
  tree, with its configured hooks and filters switched off, as the trust
  question now says. The section is recorded when the session starts
  and sent unchanged after resume
  ([#66](https://github.com/axio-sh/axio/pull/66)).
- Settings files set the model, approval rules and instruction size
  limits: `user-settings.json` beside the personal instruction file,
  then a project's `.axio/project-settings.json` and
  `.axio/local-settings.json`, with `AXIO_MODEL` and flags above them.
  A mistake is reported with its file, line and the closest setting
  ([#39](https://github.com/axio-sh/axio/pull/39)).
- A project's settings apply only after you trust its folder, which
  `axio` asks about once. They can choose the model and add ask and deny
  rules, but never allow rules or instruction limits. `axio ask` never asks, and reports the settings it left
  off ([#39](https://github.com/axio-sh/axio/pull/39)).
- Model endpoints in `user-settings.json` that speak the Chat
  Completions API, chosen with `--model NAME:ID` for a model the
  endpoint lists. A hosted endpoint needs HTTPS. A model server on your
  machine, marked `"local": true`, may use plain HTTP, is reached only
  on loopback addresses, needs no key, and never receives
  `OPENAI_API_KEY`, `ANTHROPIC_API_KEY` or another endpoint's key. A
  project's settings can choose among these models but never define an
  endpoint ([#46](https://github.com/axio-sh/axio/pull/46)).
- Token usage and an estimated cost for each turn: a line after the
  turn in the interactive session and on `axio ask`'s stderr, and the
  interactive session's total on exit. JSON events gain `step.usage`
  for each reply and `cost`, `session_usage` and `session_cost` in the
  result, and `usage` gains `cache_write_tokens`. Estimates use a
  catalogue of OpenAI and Anthropic models bundled with Axio, with each
  model's context window, limits and prices and the official page and
  date each was checked. A cost Axio cannot estimate, such as for an endpoint's
  model, is unknown rather than zero. Session logs record each reply's
  usage, so totals survive resume and compaction
  ([#49](https://github.com/axio-sh/axio/pull/49)).
- Sessions compact on their own. Before a request whose context use is
  over the model's threshold, nine tenths of the room a known model
  leaves for input, Axio summarises older work first, including the
  turn's own, and says so: as a row in the interactive session, on
  `axio ask`'s stderr, or as `compaction.started` and
  `compaction.completed` JSON events. A tool call always stays with its
  result. `compaction.thresholds` in `user-settings.json` changes a
  model's threshold, or gives one to an endpoint's model
  ([#54](https://github.com/axio-sh/axio/pull/54)).
- `just build` makes a release build stamped with its commit, which
  `axio --version` then shows. The README explains how to keep such an
  evaluation build apart from development checkouts, with its own
  `AXIO_DIR`, to use Axio on real work
  ([#57](https://github.com/axio-sh/axio/pull/57)).
- `s` on a command's approval approves it for the rest of the
  interactive session: each command of the line that no rule decides,
  exactly as written, listed before you choose. Session rules stay in
  memory, never beat a deny or ask rule, and a new or resumed session
  starts with none. Edits are still approved one at a time. `/permissions`
  lists every rule that applies and where it comes from, and the
  project rules left off and why, without sending anything to the
  model ([#61](https://github.com/axio-sh/axio/pull/61)).
- A command line that starts with `cd` into a folder inside the
  workspace, then `&&`, needs no rule for the `cd`, in `axio ask` too;
  the commands after it are judged as usual
  ([#61](https://github.com/axio-sh/axio/pull/61)).
- Reasoning levels from off to max, chosen with `axio ask --reasoning
  LEVEL`, the `reasoning` setting, which a trusted project may set, or
  `/reasoning LEVEL` in a session, where `/reasoning` shows the
  model's levels and the one in effect. OpenAI models get
  `reasoning.effort`, Anthropic models adaptive thinking with an effort
  or a thinking budget, and endpoints that list their levels
  `reasoning_effort`. A level the model lacks becomes the nearest it
  has, with a notice, and none is sent where the bundled catalogue or
  the endpoint does not list the model's levels. xhigh and max raise
  the output limit, and automatic compaction starts earlier to leave
  room for it, while a summary request reasons at high at most. The
  JSON result gains `reasoning`, and session logs record each change
  ([#64](https://github.com/axio-sh/axio/pull/64)).
- A rate limit, an overload, a server or gateway error (500, 502 or 504)
  or a dropped connection before any of the reply arrives no longer ends
  the turn. Axio waits and sends the
  request again, up to four attempts, honouring the provider's
  `Retry-After` up to 60 seconds. Each wait counts down in the
  interactive session, is written to `axio ask`'s stderr and, with
  `--json`, is a `step.retrying` event. Esc or Ctrl+C stops it at once.
  A compaction's summary request is sent again the same way, and its
  waits show as the compaction's.
  When the attempts run out, the error says how many were made. Quota,
  key and rejected-request errors, including a server error that blames
  the request, still end the turn at once
  ([#67](https://github.com/axio-sh/axio/pull/67)).
- Type `/` at the start of a draft to filter local commands. Use ↑
  and ↓ to choose, Tab to complete, Enter to run and Esc to hide the
  menu. `/help` lists the commands. Unknown commands stay in the
  editor with a suggested correction. Paths such as `/usr/bin/env`
  still start ordinary prompts. `/new` starts fresh and leaves the
  previous session available through `/resume`.
  `/model` lists models from the catalogue and configured endpoints,
  with prices, windows and reasoning levels where known. Enter
  switches models for the session and keeps the conversation.
  Ctrl+S also saves the default in `user-settings.json`, preserving
  other settings but rewriting the formatting. Use `/model ID` to
  switch directly or `axio --model ID` to choose at launch
  ([#70](https://github.com/axio-sh/axio/pull/70)).
- If the provider rejects a request as too long before returning
  output, Axio tries to compact older work and resend the request
  once per turn. It keeps completed tool results. If there is no
  older work to summarise or the retry still overflows, the turn
  stops. Compaction events now name the trigger, and
  `step.retrying` reports `context_length`
  ([#71](https://github.com/axio-sh/axio/pull/71)).
- The usage line shows how much context the latest reply used, such
  as `context 529 of 2,000 tokens (26%)`. It marks estimates and
  unknown windows. `axio ask --json` includes `context` in turn
  `step.usage` events and the result. Set `context_windows` for
  models at a configured endpoint to show their sizes in `/model`
  and enable automatic compaction. Explicit `compaction.thresholds`
  still take precedence ([#71](https://github.com/axio-sh/axio/pull/71)).
- A running command shows its latest five lines below its row and how
  long it has run, such as `Running cargo test · 12 s`, and folds the
  lines away when it succeeds. Searches count their seconds too.
  Ctrl+O lists the session's finished call rows, newest first, and
  Enter shows the chosen row's details: the command or file, any diff
  it applied and the result the model received. Without `--json`,
  `axio ask` reports each call on stderr in the same words, such as
  `Read notes.txt` or `Ran cargo test · done in 4.2 s`, with the end
  of a failed command's output below it. JSON events are unchanged
  ([#74](https://github.com/axio-sh/axio/pull/74)).
- The interactive session renders answers as Markdown as they stream:
  headings, emphasis, inline code, lists and task lists, quotes, rules,
  fenced code and tables. Prose wraps between words, list and quote
  marks stay beside every row, tables fit the window, and a link shows
  its target after its label. Code lines stay whole in scrollback, so
  they copy intact. Session logs, `axio ask` and JSON keep the model's
  text as written. An applied diff over 20 lines shows its first hunk,
  at most 20 rows, and says that Ctrl+O shows the whole diff
  ([#76](https://github.com/axio-sh/axio/pull/76)).

### Changed

- A turn may send up to 200 requests instead of 50, so a broad change
  across many files no longer stops partway. `turn.max_steps` in
  `user-settings.json` changes the limit for `axio ask` and the
  interactive session, and `axio ask --max-steps N` changes it for one
  run, each from 1 to 1,000. The stop message names the limit that
  applied, and the `--json` result reports it as `max_steps`
  ([#109](https://github.com/umbral-au/axio/pull/109)).

- A long turn carries on after automatic compaction instead of starting
  over. On a large window it keeps up to a quarter of the threshold
  verbatim, so one step of large reads is no longer all summarised. The
  summary request carries the model's newest reasoning whole, including
  reasoning the model may not see again, and asks for the
  files read with the code facts found, the planned edits and the next
  step ([#105](https://github.com/umbral-au/axio/pull/105)).

- `just live --task past-fixes` now gives each fix the command tests
  its pull request changed, so no test in the project still expects
  the behaviour the report calls a bug. Axio may also create files
  with `write_file`, so a fix can add a Rust source file, as two of the
  original fixes did. Only Rust source outside the tests may still
  change ([#104](https://github.com/umbral-au/axio/pull/104)).

- Axio now lives at [umbral-au/axio](https://github.com/umbral-au/axio).
  Existing clones can update their remote with
  `git remote set-url origin https://github.com/umbral-au/axio.git`
  ([#96](https://github.com/umbral-au/axio/pull/96)).

- The optional terminal rehearsal breaks down the p95 launch into
  process creation, time to terminal setup and time to the first editable
  frame. It excludes test environment preparation
  ([#91](https://github.com/axio-sh/axio/pull/91)).

- The provider picker shows where a key comes from. It saves a default
  with Ctrl+S only when a model has focus. The picker, `axio providers`
  and `axio doctor` clarify that local checks cannot confirm account
  access ([#90](https://github.com/axio-sh/axio/pull/90)).

- Linux and Windows checks are required for code changes. macOS remains
  visible on pull requests and required in release rehearsal. Size,
  allocations and resume timing run nightly and on demand
  ([#89](https://github.com/axio-sh/axio/pull/89)).

- Choosing undo from a partial slash command opens the list. Typing
  `/undo` in full still restores the latest set when every file matches.
  Shell changes stay in the list after undoing file edits from the
  same turn, including after resume
  ([#87](https://github.com/axio-sh/axio/pull/87)).

- The private alpha rehearsal checks session recovery after renaming
  and reinstalling the executable. Each job records the executable
  and archive sizes and SHA-256 digests
  ([#85](https://github.com/axio-sh/axio/pull/85)).

- The file picker refreshes after edits, commands and undo. Idle terminal
  sessions skip unchanged layouts and check for resize once a second.
  Ctrl+R keeps the selected prompt when a turn finishes
  ([#84](https://github.com/axio-sh/axio/pull/84)).

- The model picker shows where typing goes and which pane has focus.
  Command and file menus keep the workspace visible when space allows.
  Starting at home or the filesystem root explains the scope of reads
  ([#82](https://github.com/axio-sh/axio/pull/82)).
- Replies wrap prose at up to 100 columns and keep code lines intact.
  Interactive turn summaries omit unknown prices and window sizes.
  `/usage` gives the full breakdown. Headless output is unchanged
  ([#82](https://github.com/axio-sh/axio/pull/82)).

### Removed

- The temporary `axio demo` command, which counted the bytes and words
  of one line of stdin offline. `axio ask` reads a prompt from stdin
  with the same limits and refusals ([#41](https://github.com/axio-sh/axio/pull/41)).

### Fixed

- A reply that breaks off part-way, because it ended early, the
  connection failed or stalled, or the stream reported an overload or
  server error, is discarded and its step sent again, at most twice,
  instead of ending the turn. The session, the next request and
  compaction never see the partial reply. The terminal marks its text
  as discarded, and `axio ask` with stdout redirected writes only the
  reply that completed. With `--json`, `step.retrying` has `broken`
  and the `discarded` item ids, and `ended_early` is a new reason. A
  silent body now waits 120 s rather than 30 s, since Anthropic models
  send nothing while they think
  ([#110](https://github.com/umbral-au/axio/pull/110)).

- OpenCode Go models keep their reasoning across the steps of a task.
  Requests that offer tools send each earlier reply's reasoning back as
  `reasoning_content`, as the DeepSeek and Kimi models require, including
  in a continued session. Without it, `deepseek-v4.1-flash` planned each
  step again from the start. Endpoints you define are never sent the
  field ([#106](https://github.com/umbral-au/axio/pull/106)).

- Setup, help and recovery commands use the launcher you started, such as
  `axio-alpha`, so you can keep two installations side by side. Switching
  models or resuming with a different model tells the new model about
  the change on the next prompt without editing your draft
  ([#86](https://github.com/axio-sh/axio/pull/86)).

- File completion keeps large pastes intact. Quote paths with spaces
  and Unicode as in `@"my notes/café.md":2-3`
  ([#81](https://github.com/axio-sh/axio/pull/81)).
- Esc during command preparation prevents launch. A failed branch
  leaves the current history intact, and activity details stay in
  their session. Resume hints keep recognised launcher names and
  shell-safe temporary model ids
  ([#81](https://github.com/axio-sh/axio/pull/81)).

- A trusted folder's decision now covers what its
  `.axio/project-settings.json` and `.axio/local-settings.json` would
  apply, whether or not Git tracks them. When either changes what it
  would apply, `axio` asks again and `axio ask` leaves both off until you
  do. A decision recorded before this change is asked about once more.
  No trust is used, with a notice saying why, from a trust record that
  cannot be read, or on Unix from a record or data folder that other
  users can change, or when `HOME` is unset. Sessions are refused from
  such a data folder too ([#43](https://github.com/axio-sh/axio/pull/43)).
- A continued session keeps what the model read and wrote, so it can
  edit a file that has not changed since without reading it again; a
  file changed since is still refused as stale. A branch keeps what the
  model had seen where it starts. Session logs record each such file's
  path and content hash, never its contents, and older logs continue as
  before ([#45](https://github.com/axio-sh/axio/pull/45)).
- Without a model, the interactive session named only `OPENAI_API_KEY`.
  It now says how to choose a model, names both providers' key
  variables and points to endpoints in user settings
  ([#44](https://github.com/axio-sh/axio/pull/44)).
- On Linux and macOS, commands Axio started no longer keep running after
  Axio is killed, crashes or exits without stopping them. A watcher
  ends them as Axio would: it asks them to stop, then kills any still
  running 3 seconds later. While a command runs, the watcher shows as a
  second `axio` process (`axio-watcher` on Linux). Windows already
  ended them ([#47](https://github.com/axio-sh/axio/pull/47)).
- `axio ask` wrote model text to a terminal unchanged, so a model could
  set the clipboard or the window title, or clear the screen, through
  escape sequences in its answer. Answer text bound for a terminal and
  every stderr line now lose control characters and escape sequences,
  and show bidirectional overrides as escapes, as the interactive
  session does. An answer redirected to a file or a pipe keeps the
  model's bytes. `--json` now also escapes C1 and bidirectional control
  characters, which changes no decoded value
  ([#60](https://github.com/axio-sh/axio/pull/60)).
