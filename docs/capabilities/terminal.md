# Terminal

How Axio looks and behaves in an interactive terminal: rendering, the
prompt editor, keys, commands, output, status, notifications, themes and
accessibility. The [terminal host](../target-architecture.md#terminal-host)
presents engine events, and [interaction design](../interaction.md) is
the authority for its behaviour and acceptance scenarios. Scenario
numbers below refer to its [acceptance scenarios](../interaction.md#acceptance-scenarios).

| ID | Capability | Core | Stage | Status |
| --- | --- | :---: | --- | --- |
| TUI-001 | Inline, scrollback-first interface | ✓ | 05 | Partially implemented |
| TUI-002 | Full-screen transcript mode |  | 13 | Deferred |
| TUI-003 | Differential rendering with synchronized output |  | 05 | Partially implemented |
| TUI-004 | Cached rendering of finished blocks |  | 05 | Partially implemented |
| TUI-005 | Event-driven frame pacing |  | 05 | Partially implemented |
| TUI-006 | Rendering never blocks on a slow terminal |  | 05 | Partially implemented |
| TUI-007 | Bounded in-memory transcript |  | 07 | Planned |
| TUI-008 | Paced streaming reveal |  | 05 | Planned |
| TUI-009 | Resize without touching scrollback | ✓ | 05 | Partially implemented |
| TUI-010 | Redraw and clear recovery |  | 13 | Research required |
| TUI-011 | Terminal restoration on every exit path | ✓ | 05 | Partially implemented |
| TUI-012 | Unicode width handling | ✓ | 05 | Partially implemented |
| TUI-013 | Enhanced keyboard protocols | ✓ | 05 | Partially implemented |
| TUI-014 | Input method support |  | 05 | Partially implemented |
| TUI-015 | Suspend and resume |  | 05 | Partially implemented |
| TUI-016 | Layered Ctrl+C, Esc and Ctrl+D | ✓ | 05 | Partially implemented |
| TUI-017 | Type-ahead is never lost | ✓ | 05 | Partially implemented |
| TUI-018 | Multiline prompt editor | ✓ | 05 | Partially implemented |
| TUI-019 | Kill ring and undo |  | 05 | Partially implemented |
| TUI-020 | Prompt history and search | ✓ | 05 | Partially implemented |
| TUI-021 | Bracketed paste with large-paste placeholders | ✓ | 05 | Partially implemented |
| TUI-022 | Compose in an external editor |  | 07 | Implemented |
| TUI-023 | User-configurable key bindings |  | 07 | Partially implemented |
| TUI-024 | Command list | ✓ | 05 | Partially implemented |
| TUI-025 | File mentions with a fuzzy picker | ✓ | 08 | Partially implemented |
| TUI-026 | Run your own shell command from the prompt |  | 13 | Planned |
| TUI-027 | Attach images to prompts |  | 08 | Planned |
| TUI-028 | Copy replies and code | ✓ | 07 | Partially implemented |
| TUI-029 | Markdown in replies | ✓ | 05 | Partially implemented |
| TUI-030 | Width-adaptive table layouts |  | 13 | Deferred |
| TUI-031 | Code highlighting in the terminal palette | ✓ | 05 | Partially implemented |
| TUI-032 | Diagrams in the terminal |  | 13 | Deferred |
| TUI-033 | Mathematical notation |  | 13 | Deferred |
| TUI-034 | Diffs for file changes | ✓ | 05 | Partially implemented |
| TUI-035 | Activity rows in plain sentences | ✓ | 05 | Partially implemented |
| TUI-036 | Grouped reads and searches |  | 05 | Partially implemented |
| TUI-037 | Detail view | ✓ | 07 | Partially implemented |
| TUI-038 | Styled prompt cards |  | 13 | Deferred |
| TUI-039 | Reasoning display control |  | 05 | Planned |
| TUI-040 | Search the session in the detail view |  | 07 | Partially implemented |
| TUI-041 | Mouse wheel in full-screen views |  | 13 | Implemented |
| TUI-042 | Jump between prompts |  | 13 | Partially implemented |
| TUI-043 | Terminal hyperlinks |  | 07 | Partially implemented |
| TUI-044 | Live activity with elapsed time | ✓ | 05 | Partially implemented |
| TUI-045 | Status line | ✓ | 05 | Partially implemented |
| TUI-046 | Startup header and hints |  | 13 | Deferred |
| TUI-047 | Session status summary |  | 13 | Partially implemented |
| TUI-048 | Settings picker | ✓ | 07 | Implemented |
| TUI-049 | Exit line with resume command | ✓ | 06 | Implemented |
| TUI-050 | Terminal title |  | 07 | Planned |
| TUI-051 | Terminal progress reports |  | 07 | Planned |
| TUI-052 | Agent state reports to the terminal |  | 13 | Deferred |
| TUI-053 | Resume command reports to the terminal |  | 13 | Deferred |
| TUI-054 | Notify when a turn ends or Axio waits |  | 07 | Implemented |
| TUI-055 | Integrations for specific terminals and multiplexers |  | 13 | Deferred |
| TUI-056 | Theme files and picker |  | 13 | Partially implemented |
| TUI-057 | Colours follow the terminal palette | ✓ | 05 | Implemented |
| TUI-058 | Colour capability handling | ✓ | 05 | Partially implemented |
| TUI-059 | Inline images in the transcript |  | 13 | Planned |
| TUI-060 | Terminal setup guidance |  | 12 | Planned |
| TUI-061 | Stray input never answers a prompt | ✓ | 05 | Partially implemented |
| TUI-062 | Plain mode for screen readers and logs |  | 05 | Partially implemented |
| TUI-063 | Activity rows for auxiliary model calls |  | 08 | Partially implemented |

## TUI-001 · Inline, scrollback-first interface

- **Need.** Developers want to keep using their terminal's own scrolling,
  search, selection and copy while Axio works.
- **Behaviour.** Axio starts below the shell prompt and writes finished
  blocks into normal scrollback once, in order. Only a live region at the
  bottom is repainted: running activity, queued messages, open pickers or
  prompts, the editor and one status line. The live region never takes
  more than half the window; the excess folds into a count such as
  `… 214 more lines`.
- **Scope.** Interactive mode when stdin and stdout are terminals. Not
  included: full-screen views, which are TUI-037 and TUI-034.
- **Depends on.** TUI-011
- **Acceptance.**
  1. Output printed before launch is still in scrollback, unchanged,
     after a session with streaming and tool calls.
  2. Every transcript line appears in scrollback exactly once and in
     order.
  3. Axio never writes an erase-scrollback sequence or rewrites a
     committed row.
  4. The live region never exceeds half the window height.
- **Verification.** Replay against golden screen and scrollback
  (interaction scenarios 3 and 11); PTY script.
- **Stage.** 05 · **Status.** Partially implemented: statements 1 to 4
  hold for the `axio-term` renderer under replay. `axio` with no
  arguments in a terminal draws its interactive session with it, and
  pseudo-terminal tests drive that session, but they check its
  transcript and exits rather than statements 1 to 4. Evidence:
  `tests/cli/interactive.rs`
  (`a_prompt_gets_the_scripted_answer_and_the_session_is_recorded`),
  `crates/axio-term/tests/replay.rs` (`streaming`, `tools`,
  `resize`, which check every fixture's earlier shell output and the
  sequences written), `crates/axio-term/src/inline/tests.rs`
  (`a_blank_line_separates_prompts_answers_and_activity`,
  `notices_commit_wrapped_between_words_in_a_narrow_window`,
  `finished_lines_are_committed_once_in_order`,
  `the_live_region_folds_to_half_the_window`,
  `resizing_redraws_only_the_live_region`). · **Docs.** [Surfaces](../interaction.md#surfaces),
  [Inline renderer](../architecture.md#inline-renderer)

## TUI-002 · Full-screen transcript mode

- **Need.** Some users prefer a fixed editor with the transcript scrolling
  inside the window.
- **Behaviour.** An optional mode would keep the whole session in the
  alternate screen with its own scrolling.
- **Scope.** Not included: the detail view and large-diff review, which
  can open separately on request (TUI-037, TUI-034).
- **Depends on.** TUI-001
- **Acceptance.**
  1. The mode is opt-in and inline remains the default.
  2. Leaving the mode restores every terminal mode it changed.
- **Verification.** Replay; PTY script.
- **Stage.** 13 · **Status.** Deferred. Interaction design makes inline
  the default and allows one full-screen view at a time only for views
  you open. Revisit if users ask for it after the inline renderer is
  proven; a full-screen default would also reopen the renderer choice in
  the target architecture. · **Docs.** [Terminal host](../target-architecture.md#terminal-host)

## TUI-003 · Differential rendering with synchronized output

- **Need.** Repainting the whole live region on every change wastes
  bandwidth and tears on slow or remote terminals.
- **Behaviour.** A cell-grid renderer sends only changed cells, wraps
  each frame in synchronized output (mode 2026) where supported and
  disables autowrap so Axio controls every line break.
- **Scope.** The live region and full-screen views.
- **Depends on.** TUI-001
- **Acceptance.**
  1. A frame where one cell changed writes only that cell plus cursor
     movement.
  2. Each frame is enclosed in synchronized-output sequences when the
     terminal reports support, and in none otherwise.
  3. Golden screens are identical with and without synchronized output.
- **Verification.** Unit test of the frame differ; replay.
- **Stage.** 05 · **Status.** Partially implemented: statements 1 to 3
  hold for the inline live region, where each frame also turns autowrap
  off and on. Full-screen views are not built, and the host's query for
  synchronized output comes with the interactive prompt. Evidence:
  `crates/axio-term/src/inline/tests.rs`
  (`one_changed_cell_writes_only_that_cell_and_cursor_movement`,
  `frames_are_synchronized_only_when_the_terminal_supports_it`) and
  `crates/axio-term/tests/replay.rs`, which replays every fixture with and without
  synchronized output. · **Docs.** [Slow links, SSH and tmux](../interaction.md#accessibility-and-terminal-compatibility)

## TUI-004 · Cached rendering of finished blocks

- **Need.** Long sessions must not get slower to draw as they grow.
- **Behaviour.** A finished block is rendered once and cached by width
  and theme. New frames reuse the cache and render only what changed.
- **Scope.** Inline transcript and the detail view.
- **Depends on.** TUI-003
- **Acceptance.**
  1. Rendering a fixed transcript allocates the same count on repeated
     frames at the same width.
  2. Frame time with 10,000 finished lines stays within 16 ms p95
     (interaction scenario 16).
- **Verification.** Unit test with allocation counts; hosted benchmark.
- **Stage.** 05 · **Status.** Partially implemented: statement 1 holds
  for the inline renderer, which writes a finished block into scrollback
  once and never renders it again. The detail view and the hosted
  benchmark for statement 2 do not exist. Evidence:
  `crates/axio-term/tests/allocations.rs`
  (`redrawing_an_unchanged_live_region_allocates_the_same_each_frame`,
  and the `inline-render-60` and `inline-render-1000` workloads). ·
  **Docs.** [Main risks as the product grows](../performance.md#main-risks-as-the-product-grows)

## TUI-005 · Event-driven frame pacing

- **Need.** An idle agent should cost nothing, and a busy one should stay
  responsive.
- **Behaviour.** Frames are drawn when something changes. While waiting,
  elapsed time and an optional pulse update at most once a second. Animation stops
  when nothing changes or the terminal reports loss of focus.
- **Scope.** All interactive states.
- **Depends on.** TUI-003
- **Acceptance.**
  1. With nothing animating, the process wakes at most once a second.
  2. While stalled on a network read, CPU stays under 1% of a core with
     at most one write a second (interaction scenario 4).
- **Verification.** PTY script; hosted benchmark of idle wakeups.
- **Stage.** 05 · **Status.** Partially implemented. The static
  editor checks for resize and resume once a second and skips unchanged
  layouts. After the first text frame, adjacent pieces of a streaming
  line share a fixed 16 ms frame budget. Newlines, input and other events
  end the wait. See `only_continuing_text_can_wait_for_the_next_frame`
  and `streaming_tiny_chunks_keeps_a_live_draft_and_records_the_exact_reply`.
  The idle inspector also skips unchanged positions. See
  `a_static_view_redraws_only_for_visible_changes`, `interactive::pacing` and
  `idle_resize_redraws_the_editor_without_a_keystroke`. Process-wide
  wakeups, CPU and write rates still need hosted measurements. · **Docs.** [Rules](../interaction.md#rules)

## TUI-006 · Rendering never blocks on a slow terminal

- **Need.** Over SSH or a slow link, typing must stay responsive while
  output drains.
- **Behaviour.** Output goes through one nonblocking writer with a
  bounded queue. When the terminal falls behind, Axio sends only the
  newest live-region frame and never drops a committed row. Input is
  applied while output waits.
- **Scope.** Local terminals, SSH and multiplexers.
- **Depends on.** TUI-003
- **Acceptance.**
  1. With a relay reading 2 KiB/s at 200 ms latency while 1 MiB streams,
     each key applies within 10 ms of being read (interaction scenario 12).
  2. The final frame shows every typed character.
  3. No committed row is lost.
- **Verification.** PTY script (interaction scenario 12).
- **Stage.** 05 · **Status.** Partially implemented: statement 3 holds
  for the renderer. It keeps at most one unsent frame, carrying at most
  64 KiB of committed lines, and coalesces changes while the writer is
  behind. Key input, and so statements 1 and 2, come with the
  interactive prompt. Evidence: `crates/axio-term/src/inline/tests.rs`
  (`a_slow_writer_coalesces_frames_and_keeps_every_committed_line`) and
  `crates/axio-term/tests/replay.rs`, which replays each fixture that does not resize
  through a writer that accepts 7 bytes per frame. · **Docs.** [Accessibility and terminal compatibility](../interaction.md#accessibility-and-terminal-compatibility)

## TUI-007 · Bounded in-memory transcript

- **Need.** Memory should not grow with the length of a session.
- **Behaviour.** Memory holds the live region and a bounded window of
  rendered rows. Older history stays in the session log and is paged from
  disk when the detail view needs it.
- **Scope.** Interactive sessions, including resumed ones.
- **Depends on.** SES-001, TUI-037
- **Acceptance.**
  1. Resident memory after 1,000 turns stays within 32 MiB.
  2. After opening and closing the detail view on a 10,000-line session,
     retained growth is under 1 MiB (interaction scenario 16).
- **Verification.** Hosted benchmark; PTY script (interaction scenario 16).
- **Stage.** 07 · **Status.** Planned · **Docs.** [Performance targets](../performance.md#targets-for-the-agent)

## TUI-008 · Paced streaming reveal

- **Need.** Bursty network delivery is hard to read, but users must never
  wait on text that has already arrived.
- **Behaviour.** Text is revealed in word steps. Nothing is held back
  more than 100 ms after it arrives, and a burst taller than the live
  region appears at once.
- **Scope.** Assistant text and reasoning summaries.
- **Depends on.** RUN-003
- **Acceptance.**
  1. No streamed text appears later than 100 ms after it was received
     (interaction scenario 3).
  2. A burst taller than the live region is written without pacing.
- **Verification.** Unit test of the pacer with a controlled clock;
  replay (interaction scenario 3).
- **Stage.** 05 · **Status.** Planned · **Docs.** [Showing work](../interaction.md#showing-work)

## TUI-009 · Resize without touching scrollback

- **Need.** Resizing a window must not lose or corrupt earlier output.
- **Behaviour.** After a resize settles, Axio redraws only the live
  region. Committed rows are left to the terminal's own reflow, and
  scrollback is never cleared. Full-screen views reflow fully. Below 40
  columns or 10 rows the live region shrinks to the editor and a one-word
  state.
- **Scope.** Inline mode and full-screen views. Not included: reprinting
  history at a new width, which is [open question](../interaction.md#open-questions) 6.
- **Depends on.** TUI-001
- **Acceptance.**
  1. Resizing to 60, 200 and 40 columns mid-stream leaves earlier shell
     lines intact and every transcript line present exactly once
     (interaction scenario 11).
  2. No erase-scrollback sequence is written.
  3. Everything works at 40 columns and 10 rows.
- **Verification.** Replay (interaction scenario 11).
- **Stage.** 05 · **Status.** Partially implemented: statements 1 to 3
  hold for the renderer under replay, down to 40 columns and 10 rows.
  The emulator truncates rows instead of reflowing them, so reflow on
  real terminals still needs a pseudo-terminal script. Resize events,
  settling and the smallest layout of the editor come with the
  interactive prompt. With the editor's cursor in the footer, the redraw
  after a resize never starts above the live region, but on a terminal
  that reflows, the start of rows wider than the new window can be left
  behind. Evidence: `crates/axio-term/tests/replay.rs` (`resize`) and
  `crates/axio-term/src/inline/tests.rs` (`resizing_redraws_only_the_live_region`,
  `a_resize_with_the_cursor_in_the_footer_never_moves_above_the_region`).
  · **Docs.** [Resize](../interaction.md#accessibility-and-terminal-compatibility)

## TUI-010 · Redraw and clear recovery

- **Need.** After another program writes over the screen, or the user
  clears it, the live region can be left damaged.
- **Behaviour.** A key would repaint the live region from retained state.
  Detecting a terminal-side clear is not yet settled.
- **Scope.** The live region only; scrollback is never rewritten.
- **Depends on.** TUI-003
- **Acceptance.**
  1. The repaint key restores the live region to the golden frame.
  2. The repaint never writes to committed rows.
- **Verification.** Replay.
- **Stage.** 13 · **Status.** Research required. Open question: can a
  clear be detected without waiting on a terminal reply on the input
  path, and does it overlap with reprinting history after a resize
  ([open question](../interaction.md#open-questions) 6)? · **Docs.** [Rules](../interaction.md#rules)

## TUI-011 · Terminal restoration on every exit path

- **Need.** However Axio ends, the user's shell must work as before.
- **Behaviour.** One restore sequence, prepared before raw mode, is
  written in a single write on exit, error, panic, SIGTERM, SIGHUP and
  Ctrl+Z. It resets every mode Axio set, the title and progress. Axio
  enables few modes, and the next launch resets them first in case of
  SIGKILL. On the Windows console, Axio enables virtual terminal input
  and output where available and restores console modes and code pages
  on exit.
- **Scope.** Interactive mode. The current headless CLI changes no
  terminal modes, as described under [Interruption](../architecture.md#interruption).
- **Depends on.** —
- **Acceptance.**
  1. After exit by Ctrl+D, Ctrl+C twice, SIGTERM, SIGHUP, panic, a
     full-screen view and Ctrl+Z, modes, title and colours match their
     pre-launch state when queried with DECRQM (interaction scenario 20).
  2. After SIGKILL, the next launch resets the modes Axio uses before
     drawing.
  3. On Windows, console modes and code pages match their pre-launch
     values after every exit path.
- **Verification.** Replay and PTY script (interaction scenario 20) on
  Linux, macOS and Windows.
- **Stage.** 05 · **Status.** Partially implemented: on Unix, statements 1 and 2
  hold for `axio-term` in pseudo-terminal tests, for the modes Axio sets
  so far (bracketed paste, the kitty keyboard flags, synchronized output,
  autowrap and SGR) and the terminal settings. A terminal model in the
  test tracks every mode written, in place of DECRQM queries. SIGINT
  restores too. SIGQUIT does, but is not tested, to avoid core dumps. Axio
  sets no title, progress or colours yet, and full-screen views do not
  exist. Windows console modes and code pages are saved and restored, but
  no Windows pseudo console test exists, so statement 3 is untested.
  A termination signal that arrives while a restore is under way
  restores again from its handler. The interactive session restores the
  terminal after Ctrl+D and Ctrl+C twice, checked after every exit in
  its own pseudo-terminal tests. Evidence: `crates/axio-term/tests/pty.rs`
  (`ctrl_d_and_ctrl_c_twice_exit_and_restore`,
  `termination_signals_restore_the_terminal_and_end_the_process`,
  `a_signal_while_the_terminal_restores_still_restores_it`,
  `a_panic_restores_the_terminal`,
  `ctrl_z_suspends_with_the_terminal_restored_and_fg_resumes_the_draft`,
  `after_sigkill_the_next_launch_resets_the_modes_left_behind`) and
  `crates/axio-term/src/terminal/tests.rs`
  (`the_restore_sequence_resets_every_mode_axio_sets`,
  `raw_mode_turns_off_echo_line_editing_and_key_signals_but_not_output`)
  and `tests/cli/interactive.rs`.
  · **Docs.** [Restoration](../interaction.md#accessibility-and-terminal-compatibility)

## TUI-012 · Unicode width handling

- **Need.** Wide characters, emoji and combining marks must not break
  layout.
- **Behaviour.** Widths follow the Unicode tables for East Asian width,
  emoji presentation, combining marks, variation selectors and ZWJ
  sequences. Wrapping and truncation never split a grapheme cluster, and
  `…` never leaves a style open. Grapheme cluster mode (mode 2027) is
  enabled where supported.
- **Scope.** Every rendered surface. Disputed emoji widths are
  [open question](../interaction.md#open-questions) 7.
- **Depends on.** —
- **Acceptance.**
  1. At 40 columns with CJK, ZWJ emoji, combining marks and a long path,
     no row exceeds 40 cells (interaction scenario 18).
  2. No grapheme cluster is split and every style is closed.
  3. The cursor sits at the expected cell.
- **Verification.** Unit test; replay (interaction scenario 18).
- **Stage.** 05 · **Status.** Partially implemented: statements 1 to 3
  hold for the renderer. The emulator measures each code point on its
  own, so ZWJ sequences in the live region are covered by unit tests
  only. Mode 2027 is the host's to request. Evidence:
  `crates/axio-term/src/text.rs` (`clusters_take_their_unicode_width`,
  `wide_clusters_never_split_at_the_edge`,
  `truncation_ends_in_an_ellipsis_on_a_cluster_boundary`,
  `the_ellipsis_keeps_the_style_it_cuts`), `crates/axio-term/src/inline/tests.rs`
  (`every_style_is_closed_at_line_ends_and_frame_ends`) and
  `crates/axio-term/tests/replay.rs` (`wide`, whose golden file records the cursor).
  · **Docs.** [Unicode width](../interaction.md#accessibility-and-terminal-compatibility)

## TUI-013 · Enhanced keyboard protocols

- **Need.** Modified keys such as Shift+Enter must be distinguishable
  from plain ones.
- **Behaviour.** Axio requests the kitty keyboard protocol and
  modifyOtherKeys where available, and only modifyOtherKeys under tmux.
  Without either, a short configurable timeout separates a lone Esc from
  an escape sequence. Every binding has a fallback that works everywhere,
  such as Ctrl+J or `\` then Enter for a new line.
- **Scope.** Input decoding for interactive mode.
- **Depends on.** TUI-011
- **Acceptance.**
  1. With the kitty protocol, Shift+Enter inserts a new line and Enter
     sends.
  2. Under tmux, Axio requests only modifyOtherKeys.
  3. In a terminal with no optional protocols, Ctrl+J and `\` then Enter
     insert a new line and a lone Esc is recognised after the timeout.
- **Verification.** Unit test of the decoder; replay of recorded key
  bytes.
- **Stage.** 05 · **Status.** Partially implemented: statements 1 and 3 hold
  for `axio-term`. Axio asks for the kitty keyboard flags and enables
  the protocol only when the terminal confirms it. It decodes
  modifyOtherKeys but does not request it yet, and does not detect tmux,
  so statement 2 is open. The Esc timeout is a fixed 50 ms, not yet
  configurable. Evidence: `crates/axio-term/tests/pty.rs`
  (`a_terminal_with_the_keyboard_protocol_gets_it_and_shift_enter_is_a_new_line`,
  `a_terminal_without_the_keyboard_protocol_is_never_sent_it`),
  `crates/axio-term/tests/keys.rs` (`kitty`, `legacy`,
  `modify_other_keys`, `stray`, synthetic key tapes replayed at every
  split point), `crates/axio-term/src/input/tests.rs`
  (`kitty_keys_are_unambiguous`,
  `escape_then_a_key_is_alt_and_a_lone_escape_waits_for_the_timeout`),
  `crates/axio-term/src/terminal/tests.rs`
  (`the_keyboard_protocol_is_enabled_only_when_the_terminal_confirms_it`)
  and `crates/axio-term/src/control/tests.rs`
  (`enter_sends_when_idle_and_new_line_keys_insert_a_line_break`).
  · **Docs.** [The prompt editor](../interaction.md#the-prompt-editor)

## TUI-014 · Input method support

- **Need.** Users typing through an input method need its candidate
  window next to the text they are editing.
- **Behaviour.** The terminal cursor is placed at the edit point in the
  editor after every frame, so input methods position their windows
  correctly.
- **Scope.** The prompt editor and inline prompts.
- **Depends on.** TUI-018
- **Acceptance.**
  1. After each frame, the cursor is at the editor's insertion point,
     including after wide characters.
  2. Composing text through an input method inserts it at that point.
- **Verification.** Replay; manual check with a CJK input method on each
  platform.
- **Stage.** 05 · **Status.** Partially implemented: statement 1 holds for the
  renderer and editor. When the host sets a cursor, each frame leaves it
  at that point in the footer, including after wide characters, and a
  resize never moves it above the live region. Statement 2 needs the
  manual input method check, which has not been done. Evidence:
  `crates/axio-term/src/inline/tests.rs`
  (`the_cursor_shows_only_at_an_edit_point_and_after_leaving`,
  `a_cursor_in_a_folded_footer_row_is_hidden`,
  `the_cursor_rests_at_the_edit_point_between_frames`,
  `a_cursor_in_a_folded_footer_row_rests_at_the_region_start`,
  `a_resize_with_the_cursor_in_the_footer_never_moves_above_the_region`)
  and `crates/axio-term/src/editor/tests.rs`
  (`the_view_wraps_words_and_places_the_cursor`,
  `up_and_down_move_between_rows_and_keep_the_column`).
  · **Docs.** [The prompt editor](../interaction.md#the-prompt-editor)

## TUI-015 · Suspend and resume

- **Need.** Users expect Ctrl+Z to return them to the shell for a moment.
- **Behaviour.** Ctrl+Z restores the terminal and suspends Axio. After
  `fg`, Axio re-enters raw mode and redraws the live region. Running work
  is unaffected.
- **Scope.** Unix job control. Not applicable on the Windows console.
- **Depends on.** TUI-011
- **Acceptance.**
  1. After Ctrl+Z, terminal modes match their pre-launch state
     (interaction scenario 20).
  2. After `fg`, the editor accepts input and the draft is unchanged.
- **Verification.** PTY script (interaction scenario 20).
- **Stage.** 05 · **Status.** Partially implemented: statements 1 and 2 hold
  for `axio-term` in a pseudo-terminal test, where Ctrl+Z restores the
  terminal before stopping, and `fg` enters raw mode again and redraws
  the draft. SIGTSTP from another process takes the same path, through
  the same handler. The interactive session suspends on Ctrl+Z through
  it; commands the session started keep running while it is stopped,
  and no test suspends the session itself. Evidence:
  `crates/axio-term/tests/pty.rs`
  (`ctrl_z_suspends_with_the_terminal_restored_and_fg_resumes_the_draft`).
  · **Docs.** [Restoration](../interaction.md#accessibility-and-terminal-compatibility)

## TUI-016 · Layered Ctrl+C, Esc and Ctrl+D

- **Need.** Users need one reliable way to stop work and one to back out,
  without exiting by accident.
- **Behaviour.** Ctrl+C means stop and Esc means back out one layer, as
  set out in the [control table](../interaction.md#control). Idle with a
  draft, Ctrl+C clears it and Up restores it. Idle with an empty draft,
  Ctrl+C warns and a second press within 2 s exits. Ctrl+D exits when the
  draft is empty.
- **Scope.** Every interactive state. Ctrl+C cannot be rebound.
- **Depends on.** RUN-026
- **Acceptance.**
  1. Ctrl+C stops the model, every tool and every delegated agent, with
     a ready editor within 100 ms p95 (interaction scenario 4).
  2. Esc during a running command stops only that command; two presses
     200 ms apart stop the turn (interaction scenario 5).
  3. A single Ctrl+C on an empty idle draft does not exit.
- **Verification.** Unit test of the control state machine; PTY script
  (interaction scenarios 4 and 5).
- **Stage.** 05 · **Status.** Partially implemented: the control state machine
  in `axio-term` gives each key its meaning in every state, and
  statement 3 holds for it. The interactive session acts on its
  commands: Esc stops a running command's process tree and the turn goes
  on, a second Esc within 1 s stops the turn, and Ctrl+C stops the turn
  and its command. Esc reaches a command from the moment its row shows,
  so Esc or a stopped turn during its preparation keeps it from
  starting. Input is handled before later worker updates. Stop keeps
  queued follow-ups in the draft even when completion races with it.
  See `stop_input_precedes_a_ready_completion_and_prevents_queue_dispatch`
  and `stopping_returns_the_queue_and_partial_draft_in_order`. Each
  Alt+Enter follow-up starts its own turn. Enter can steer between
  steps (RUN-022). See
  `stopping_the_first_follow_up_restores_only_the_unsent_tail`.
  Statement 2 holds with that 1 s window. For
  statement 1, Ctrl+C during a streamed Messages reply stops the turn,
  closes the connection and leaves a ready editor whose next prompt
  runs, but the 100 ms budget is not measured and there are no delegated
  agents yet. Evidence:
  `tests/cli/interactive.rs`
  (`ctrl_c_stops_a_streaming_messages_reply_and_the_session_goes_on`,
  `escape_stops_a_running_command_and_the_turn_goes_on`,
  `an_edit_waits_for_approval_with_its_diff_and_yes_applies_it`),
  `src/interactive/worker/tests.rs`
  (`escape_while_a_command_is_prepared_stops_it_before_it_starts`,
  `a_command_stopped_by_the_turn_before_launch_never_starts`,
  `escape_while_a_command_runs_stops_it_and_says_the_user_did`),
  `crates/axio-term/src/control/tests.rs`
  (`ctrl_c_stops_work_clears_the_draft_and_exits_on_a_second_press`,
  `escape_backs_out_one_layer`, `ctrl_d_exits_only_with_an_empty_draft`,
  `escape_and_ctrl_c_decline_a_prompt`, `a_picker_takes_keys_until_it_closes`)
  and `crates/axio-term/tests/pty.rs` (`ctrl_d_and_ctrl_c_twice_exit_and_restore`).
  · **Docs.** [Control](../interaction.md#control)

## TUI-017 · Type-ahead is never lost

- **Need.** Users start typing as soon as they launch a command.
- **Behaviour.** Keys typed while Axio starts or works are kept in order.
  An Enter typed during startup sends that prompt, which waits visibly
  until the session is ready.
- **Scope.** Startup and every busy state.
- **Depends on.** TUI-018
- **Acceptance.**
  1. Typing `fix the build` and Enter before Axio reads input sends that
     prompt once and unchanged, over 200 warm launches (interaction
     scenario 1).
  2. An editable prompt appears within 20 ms p95 on Linux and macOS and
     50 ms on Windows.
  3. No socket is opened before the prompt is sent.
- **Verification.** PTY script (interaction scenario 1).
- **Stage.** 05 · **Status.** Partially implemented: raw mode starts without
  flushing input, and keys typed while Axio works stay in the draft in
  order. The interactive session starts its worker, runtime and session
  log only at the first prompt, so statement 3 holds; no launch-timing
  or 200-launch script measures statements 1 and 2 yet. Evidence:
  `crates/axio-term/src/control/tests.rs`
  (`keys_typed_while_busy_stay_in_order_and_steer_or_queue`).
  · **Docs.** [Launch and first run](../interaction.md#launch-and-first-run)

## TUI-018 · Multiline prompt editor

- **Need.** Prompts are often several lines and need ordinary editing
  keys.
- **Behaviour.** The editor is multiline, wraps at the window width and
  has the usual line-editing and word-motion keys. The placeholder reads
  `Ask Axio · / for commands`. An unsent draft survives pickers, prompts,
  interrupts and restarts.
- **Scope.** Key bindings as in the [editor table](../interaction.md#the-prompt-editor).
- **Depends on.** —
- **Acceptance.**
  1. Each key in the editor table performs its stated action.
  2. A draft is unchanged after opening and closing a picker, answering
     an approval and interrupting a turn.
  3. A draft is restored after Axio restarts.
  4. Key to echo is within 8 ms idle and 16 ms while streaming, p95, on
     Linux and macOS.
- **Verification.** Unit test of the editor state machine; PTY script;
  hosted benchmark.
- **Stage.** 05 · **Status.** Partially implemented: the `axio-term` editor
  supports Ctrl+Home and Ctrl+End across the whole draft. It
  edits multiline drafts by grapheme cluster, word and line, wraps words
  at the window width and shows the placeholder. `/composer` selects
  bare, rules, box or band for this session. See
  `decorated_composer_keeps_the_draft_and_cursor_inside_the_frame`,
  `framing_a_paste_preserves_the_payload_across_resizes` and the PTY test
  `composer_styles_are_local_and_preserve_sent_text`. Of statement 1, Enter,
  Alt+Enter, the new line keys, Up and Down between lines and Ctrl+D
  work; history, pickers, Ctrl+O, Ctrl+T and the external editor do not
  exist yet. Statement 2 holds for pickers, prompts and interrupts in the
  control state machine. Statements 3 and 4 are open. Evidence:
  `crates/axio-term/src/editor/tests.rs`
  (`typing_inserts_at_the_cursor_and_moves_by_grapheme_cluster`,
  `words_and_lines_have_their_own_motions`,
  `up_and_down_move_between_rows_and_keep_the_column`,
  `the_view_wraps_words_and_places_the_cursor`,
  `the_view_scrolls_to_keep_the_cursor_visible`,
  `placeholders_and_the_hint_are_dim`), `crates/axio-term/src/control/tests.rs`
  (`enter_sends_when_idle_and_new_line_keys_insert_a_line_break`,
  `a_picker_takes_keys_until_it_closes`, `escape_and_ctrl_c_decline_a_prompt`)
  and `crates/axio-term/tests/pty.rs` (`typing_editing_and_sending_a_prompt`).
  · **Docs.** [The prompt editor](../interaction.md#the-prompt-editor)

## TUI-019 · Kill ring and undo

- **Need.** Users expect to cut, yank and undo while writing a prompt.
- **Behaviour.** The editor has a kill ring with yank and undo (Ctrl+_).
- **Scope.** Not included: shift-selection, since inline mode leaves
  selection to the terminal.
- **Depends on.** TUI-018
- **Acceptance.**
  1. Killed text can be yanked back in the order it was killed.
  2. Undo reverts each edit in turn back to an empty draft.
- **Verification.** Unit test.
- **Stage.** 05 · **Status.** Partially implemented: statements 1 and 2 hold
  for the `axio-term` editor, which nothing links yet. Evidence:
  `crates/axio-term/src/editor/tests.rs`
  (`kills_are_yanked_back_in_the_order_they_were_killed`,
  `undo_reverts_each_edit_back_to_an_empty_draft`).
  · **Docs.** [The prompt editor](../interaction.md#the-prompt-editor)

## TUI-020 · Prompt history and search

- **Need.** Users reuse and adjust earlier prompts.
- **Behaviour.** Up and Down move between lines, then through history.
  Ctrl+R searches it. History is kept per repository, locally, and can be
  deleted.
- **Scope.** Prompts sent from this repository.
- **Depends on.** TUI-018
- **Acceptance.**
  1. Up on the first line recalls the previous prompt from this
     repository.
  2. Ctrl+R finds an earlier prompt by substring.
  3. Deleting history removes it from disk and from the next session.
- **Verification.** Unit test; PTY script.
- **Stage.** 05 · **Status.** Partially implemented: Up past the
  draft's first row recalls the previous prompt of the active session's
  branch, resumed ones included, and Down returns to newer prompts and
  then to the draft, whose placeholders are kept. Ctrl+R finds an earlier
  prompt by substring, ignoring case; Esc cancels and leaves the draft.
  The result shows the matching line. Home, End and page keys move
  through results. After selection, Down past the newest prompt
  restores the draft, cursor and folded pastes. See
  `selecting_history_twice_preserves_the_initial_cursor_and_paste` and
  `search_shows_the_line_that_matched`.
  The list stays fixed as a turn finishes
  (`finishing_a_turn_does_not_move_an_open_search`). A recalled prompt
  only fills the draft. Menus, pickers and prompts keep
  their keys. History is not yet kept per repository or deletable, so
  statements 1 and 3 do not hold. Evidence: `src/interactive/history`
  tests and the `axio-term` control and editor tests.
  See `setup_history_search_only_fills_the_draft_and_cancel_preserves_it`
  in the interactive CLI tests for recall and cancellation. · **Docs.**
  [The prompt editor](../interaction.md#the-prompt-editor)

## TUI-021 · Bracketed paste with large-paste placeholders

- **Need.** Pasting must never send a prompt or inject control sequences,
  and large pastes must not flood the editor.
- **Behaviour.** Bracketed paste is always on and pasted text is literal:
  a newline never sends and control sequences are removed. A paste over
  1,000 characters or 20 lines becomes a placeholder such as
  `[Pasted text 1 · 312 lines]` that expands on send and deletes as one.
- **Scope.** The editor and every inline prompt.
- **Depends on.** TUI-018
- **Acceptance.**
  1. A pasted newline inserts a line break and sends nothing.
  2. Escape sequences in pasted text do not reach the terminal or the
     model.
  3. A 312-line paste shows one placeholder, deletes as one unit and is
     sent in full.
- **Verification.** Unit test of the paste decoder; replay.
- **Stage.** 05 · **Status.** Partially implemented: statements 1 to 3 hold
  for `axio-term`. Pastes also go to the draft while a prompt is open,
  which the interactive session's approvals rely on. A paste whose end
  never arrives keeps at most 1 MiB and gives way to Ctrl+C next to a
  500 ms pause. Completing a file mention replaces only its token, so a
  placeholder elsewhere in the draft keeps its paste. F6 beside a label
  expands its content for editing. See
  `expand_adjacent_paste_edit_and_undo_without_losing_other_blocks`. A draft that comes
  back after a refusal, a declined read or a stop gets its placeholders
  back, ahead of the draft being typed, which keeps its own. Evidence:
  `crates/axio-term/src/editor/tests.rs`
  (`a_pasted_newline_is_a_line_break`,
  `a_large_paste_is_one_placeholder_that_expands_on_take`,
  `replacing_a_range_keeps_large_pastes_around_it`,
  `a_sent_draft_comes_back_with_its_pastes_as_placeholders`),
  `crates/axio-term/src/input/tests.rs` (`bracketed_paste_is_literal_text`,
  `an_unterminated_paste_gives_way_to_ctrl_c_next_to_a_pause`,
  `a_paste_keeps_at_most_its_limit_and_still_finds_its_end`),
  `crates/axio-term/tests/keys.rs` (`legacy`) and
  `crates/axio-term/tests/pty.rs`
  (`pastes_never_send_and_large_pastes_are_placeholders`).
  · **Docs.** [Paste](../interaction.md#the-prompt-editor)

## TUI-022 · Compose in an external editor

- **Need.** Long prompts are easier to write in the user's own editor.
- **Behaviour.** Ctrl+X Ctrl+E opens the draft in `$VISUAL` or `$EDITOR`.
  Axio restores the terminal while the editor runs and loads the saved
  text back into the draft.
- **Scope.** Interactive mode.
- **Depends on.** TUI-011, TUI-018
- **Acceptance.**
  1. Text saved in the external editor becomes the draft.
  2. Quitting the editor without saving leaves the draft unchanged.
  3. Terminal modes are restored before the editor starts and re-entered
     afterwards.
- **Verification.** PTY tests in `tests/cli/interactive/commands.rs`:
  `external_editor_owns_input_and_returns_an_unsent_undoable_draft`,
  `external_editor_failure_or_no_save_preserves_draft_and_cursor`
  and `external_editor_sees_expanded_pastes_and_rejects_invalid_text`.
- **Stage.** 07 · **Status.** Implemented for idle interactive drafts.
  Scripted PTY coverage runs on Unix. Native Windows editor interaction
  still needs a manual check. · **Docs.** [The prompt editor](../interaction.md#the-prompt-editor)

## TUI-023 · User-configurable key bindings

- **Need.** Users have muscle memory and terminal conflicts.
- **Behaviour.** Every binding except Ctrl+C can be changed in the user
  configuration, with more than one key per action. A conflicting binding
  is reported with its line number, and the default stays.
- **Scope.** User configuration only. Not included: project-supplied
  bindings.
- **Depends on.** TUI-024, CFG-001
- **Acceptance.**
  1. A rebound action responds to its new key and no longer to the old
     one.
  2. A binding that conflicts with another is reported with its line
     number and the default remains active.
  3. Ctrl+C cannot be rebound.
- **Verification.** `exchanges_are_single_step_and_conflicts_fail_closed`,
  `custom_shortcuts_replace_defaults_and_leave_ctrl_c_available`,
  `conflicting_shortcuts_report_the_line_and_keep_defaults`,
  `project_shortcuts_cannot_change_the_draft_keys` and
  `rebound_enter_cannot_answer_an_approval`.
- **Stage.** 07 · **Status.** Partially implemented. User key replacements
  support alternatives and exchanges. A conflict rejects the entire
  file with a line number. Ctrl+C, approval prompts, hidden credential
  entry and literal characters stay fixed. Some inline reminders still
  name default keys. · **Docs.** [Commands and keys](../interaction.md#the-prompt-editor)

## TUI-024 · Command list

- **Need.** Users need to find commands without leaving the prompt.
- **Behaviour.** `/` at the start of the draft lists commands with a
  description, key and source: built in, user or project. The list
  filters as you type, and an unknown command suggests the closest match.
  One registry drives this list, `/keys`, help, completion and the
  reference documentation.
- **Scope.** Built-in commands, user commands and trusted project
  commands, including prompt templates and skills.
- **Depends on.** —
- **Acceptance.**
  1. `/` shows the first results within 16 ms p95.
  2. An unknown command names the closest valid one.
  3. A test fails if the command list, `/keys`, help and generated
     reference differ.
- **Verification.** Unit test of the registry; PTY script.
- **Stage.** 05 · **Status.** Partially implemented: one registry of the
  built-in commands drives the menu that `/` opens, which filters as you
  type, completes with Tab and runs with Enter, and `/help`, and decides
  what a sent draft is. `/palette` searches names and descriptions and
  inserts a command for review. Tab also completes unique appearance
  arguments. Page Up and Page Down move five choices at a time.
  Repeated Tab preserves undo. See
  `page_completion_keeps_the_choice_visible_and_tab_undoable` and
  `tab_completes_design_arguments_without_running_or_erasing_undo`. Short menus keep the selected command
  above the draft in preference to key hints. Narrow menus omit the
  argument column. See `short_windows_keep_the_choice_visible_above_the_draft`.
  The session picker filters the local listing by prompt and ID with
  `/resume [QUERY]` (SES-013). Model, session, activity and branch
  pickers share Home, End and five-row page navigation. See
  `palette_finds_actions_by_description_and_only_inserts_them` and
  `picker_navigation_is_bounded_even_for_an_empty_list`. Statement 2 holds: an unknown command stays in
  the editor, is never sent and names the closest known one
  (`src/interactive/commands/tests.rs`
  `an_unknown_command_names_the_closest_known_one`;
  `tests/cli/interactive/commands.rs`
  `unknown_commands_stay_local_and_name_the_closest` and
  `slash_opens_a_menu_that_filters_completes_and_runs_the_choice`).
  Statement 3 holds for help, the usage text and the
  [command reference](../commands.txt), checked against the registry
  (`the_usage_and_the_documentation_name_every_command`); `/keys` and a
  generated reference are not built. Statement 1 is not measured. The
  list shows a description but no key or source, and user and project
  commands are not built · **Docs.** [Commands and keys](../interaction.md#the-prompt-editor)

## TUI-025 · File mentions with a fuzzy picker

- **Need.** Users point Axio at files faster than they can describe them.
- **Behaviour.** `@` opens a fuzzy picker over an ignore-aware index built
  in the background without starting processes. Changed and recent files
  come first. `@path` or `@path:10-40` attaches a file or a line range on
  send.
- **Scope.** Files in the workspace, respecting ignore rules.
- **Depends on.** TUI-018
- **Acceptance.**
  1. In a synthetic tree of 100,000 files, `@` shows first results within
     16 ms p95 on Linux and macOS and 24 ms on Windows.
  2. Building the index starts no child process.
  3. `@path:10-40` sends exactly lines 10 to 40.
- **Verification.** Unit test; hosted benchmark; PTY script.
- **Stage.** 08 · **Status.** Partially implemented. `@` opens a picker
  over an index built by the same walker as `find_files`, in this
  process, leaving out ignored paths and paths a `read_file` deny rule
  covers. Changed files, by modification time, come first. Up and Down
  move by one, Page Up and Page Down by five. See
  `paging_preserves_the_file_range_and_repeated_tab_is_inert`.
  Tab completes and Enter inserts the path; Enter sends only when
  the draft already names that path. Narrow hints lead with what Enter
  will do. See `narrow_command_menu_preserves_descriptions_and_enter_actions`.
  On send, `@path` or `@path:10-40`
  is read through `read_file`, so an edit of a file that changed since
  is refused as stale. A prefix or a highlighted row that was not
  inserted is not read. Read-only file calls leave the index alone
  (`read_only_calls_do_not_trigger_a_workspace_walk`). After an edit,
  write, shell or process call, or an applied `/undo`, the
  index is refreshed after the turn or while the picker is visible.
  Changes during a scan wait for one follow-up scan. Opening the picker
  triggers one refresh for changes by external editors or background
  commands. See `refresh_only_when_the_file_list_opens_or_reopens` in
  `src/interactive/mentions/tests.rs`, plus
  `reopening_the_picker_finds_external_changes_and_keeps_read_rules` and
  `the_picker_follows_files_that_tools_commands_and_undo_create_or_delete`
  in `tests/cli/interactive/mentions.rs`.
  A path with whitespace, a leading quote or an
  ending that reads as a line range is inserted quoted, as
  `@"my notes/a.txt":2-3`, and a quoted path is only that exact file;
  unquoted mentions keep their earlier meaning. Queries match accented
  and non-Latin names
  (`a_quoted_mention_names_a_path_with_spaces_quotes_or_a_colon`,
  `the_cursor_token_can_be_quoted_and_unicode_queries_match`;
  `src/interactive/mentions/tests.rs`
  `a_path_that_needs_quotes_is_inserted_quoted_and_then_sends`;
  `tests/cli/interactive/mentions.rs`
  `a_spaced_unicode_path_is_quoted_and_a_large_paste_survives_completion`,
  which checks the request bytes). Statement 2 holds
  (`crates/axio-runtime/src/files/mention/tests.rs`
  `the_index_lists_the_walk_and_withholds_ignored_and_denied_paths`).
  Statement 3 holds
  (`a_range_reads_those_lines_and_a_changed_file_is_stale`;
  `tests/cli/interactive/mentions.rs`
  `a_typed_range_sends_those_lines_and_not_other_files` and
  `branching_after_resume_reattaches_the_current_file_once`). The same read
  guards a later edit
  (`an_unchanged_file_can_be_edited_after_it_was_attached`;
  `an_attached_file_is_stale_after_it_changes`). Statement 1 is the
  ignored release test `querying_one_hundred_thousand_paths`, which
  fails above 16 ms p95, or 24 ms on Windows. It is not part of routine
  CI · **Docs.** [Files and images](../interaction.md#the-prompt-editor)

## TUI-026 · Run your own shell command from the prompt

- **Need.** Users want to check something in the shell without leaving
  the session.
- **Behaviour.** A draft starting with `!` runs the rest as a command
  through the same process door and containment as tool commands. Its
  output is shown and is added to the model's context only when you ask.
  For full-terminal programs, Axio restores the terminal while they run.
- **Scope.** Commands you type yourself, which need no approval. Not
  included: anything the model proposes.
- **Depends on.** TOOL-014, TUI-011
- **Acceptance.**
  1. `!` followed by a command runs it and shows its output and exit
     status.
  2. The output is not sent to the model unless you choose to add it.
  3. A full-terminal program runs with the terminal restored and Axio
     redraws after it exits.
- **Verification.** PTY script.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## TUI-027 · Attach images to prompts

- **Need.** Screenshots and diagrams often explain a problem best.
- **Behaviour.** An image paste or path becomes a placeholder such as
  `[Image 1 · 1280×720 PNG]`. It is refused before sending if the model
  cannot take images. Over SSH, image paste needs a terminal clipboard
  protocol.
- **Scope.** Paste, path and `@` mention.
- **Depends on.** TUI-025, PRV-001
- **Acceptance.**
  1. A pasted image shows one placeholder with its size and format.
  2. Sending an image to a model without image input is refused before
     any request.
  3. Deleting the placeholder removes the attachment.
- **Verification.** Unit test; scripted provider fixture; PTY script.
- **Stage.** 08 · **Status.** Planned · **Docs.** [Files and images](../interaction.md#the-prompt-editor)

## TUI-028 · Copy replies and code

- **Need.** Users copy answers, commands and code blocks into other tools.
- **Behaviour.** `/copy` copies the latest reply or a chosen code block,
  table or command. It uses the local clipboard, or OSC 52 over SSH.
- **Scope.** Assistant replies and their blocks.
- **Depends on.** TUI-029
- **Acceptance.**
  1. `/copy` places the latest reply's text on the clipboard, without
     styling.
  2. Over SSH, the copy is sent as one OSC 52 sequence.
  3. Choosing a code block copies only that block.
- **Verification.** Unit test; replay of the OSC 52 sequence; manual
  check.
- **Stage.** 07 · **Status.** Partially implemented. The explicit `/copy` command requests OSC 52 for the latest finished
  step or one complete numbered code block up to 48 KiB. `/copy code`
  previews selectable blocks and requests a copy only on Enter. See
  `copy_picker_waits_for_enter_and_copies_only_the_selected_block`,
  `copy_uses_only_finished_replies_from_this_session` and the byte
  tests in `src/interactive/copy.rs`. Terminal acceptance, table
  selection and native clipboard access remain unverified or absent. · **Docs.** [Slow links, SSH and tmux](../interaction.md#accessibility-and-terminal-compatibility)

## TUI-029 · Markdown in replies

- **Need.** Replies use headings, lists, code and tables that should read
  well in a terminal.
- **Behaviour.** Markdown renders as it streams, with code highlighted
  and tables wrapped to the width. Model text is sanitised before display
  and links show their target.
- **Scope.** Headings, emphasis, lists, task lists, quotes, links, code
  blocks and tables.
- **Depends on.** RUN-003, SEC-018
- **Acceptance.**
  1. Streaming 2,000 Markdown lines in 30-byte chunks produces the golden
     scrollback once and in order (interaction scenario 3).
  2. A table wider than the window wraps without exceeding the width.
  3. Escape sequences inside model text are not passed to the terminal.
- **Verification.** Replay (interaction scenario 3); unit test.
- **Stage.** 05 · **Status.** Partially implemented: the interactive
  session renders assistant text as Markdown as it streams. Headings,
  emphasis, inline code, lists, task lists, quotes, rules, fenced code
  and tables render; a link shows its label, then its target. Prose
  wraps between words at up to 100 columns, including list and quote
  marks. See `crates/axio-term/src/inline/tests.rs`
  (`live_prose_matches_what_commits_at_every_width`,
  `wide_windows_keep_code_and_tables_at_full_width`). Code lines stay whole in scrollback, so the
  terminal wraps them and they copy intact. A table narrows its widest
  columns, keeping each column's longest word whole where the width
  allows, and wraps cells within them. As space shrinks, the grid
  drops padding and then stacks labelled fields. After the first 64
  rows, fixed columns reserve room for wide characters and stacked
  rows retain their labels. See `crowded_tables_compact_then_stack_without_losing_unicode`,
  `stacked_tables_keep_labels_after_the_streaming_cutoff` and
  `streamed_wide_values_survive_a_fixed_one_cell_column`.
  Statements 1 to 3 hold under
  replay and unit tests, though the timing of scenario 3 while typing is
  not measured. Highlighting by language is TUI-031 and not built, and
  setext headings, indented code blocks, reference links and HTML show
  as written. Plain mode renders the same structure without styles or
  wrapping, and session logs, `axio ask` and JSON keep the model's text
  as written. Evidence: `crates/axio-term/src/inline/tests.rs`
  (`two_thousand_markdown_lines_in_30_byte_chunks_commit_once_in_order`,
  `a_table_wider_than_the_window_wraps_within_it` and
  `escapes_in_markdown_never_reach_the_terminal`),
  `crates/axio-term/src/markdown/tests.rs`, the `markdown` replay
  fixture and `tests/cli/interactive/markdown.rs`
  (`an_answer_renders_its_markdown_as_it_streams_and_the_log_keeps_the_source`).
  · **Docs.** [Streaming](../interaction.md#showing-work)

## TUI-030 · Width-adaptive table layouts

- **Need.** Wide tables are hard to read in narrow windows.
- **Behaviour.** Tables would switch between a boxed grid, a borderless
  grid and a stacked layout depending on width.
- **Scope.** Assistant Markdown tables.
- **Depends on.** TUI-029
- **Acceptance.**
  1. The same table renders in the layout chosen for each width.
  2. No layout exceeds the window width.
- **Verification.** Unit test; replay.
- **Stage.** 13 · **Status.** Deferred. Wrapping tables to the width
  (TUI-029) covers the first release. Revisit if wrapped tables prove
  unreadable at narrow widths. · **Docs.** [Showing work](../interaction.md#showing-work)

## TUI-031 · Code highlighting in the terminal palette

- **Need.** Highlighted code is easier to read and should match the
  user's colour scheme.
- **Behaviour.** Code blocks and diffs are highlighted with the terminal's
  own palette colours, so they follow the user's theme.
- **Scope.** Common languages. The highlighter is a decision that
  [can wait](../target-architecture.md#decisions).
- **Depends on.** TUI-029, TUI-057
- **Acceptance.**
  1. Highlighted code uses only palette colours, never fixed RGB values,
     in the default theme.
  2. Highlighting a 1,000-line block on the CPU pool does not delay key
     echo beyond budget.
  3. With `NO_COLOR`, code is shown without colour.
- **Verification.** Unit test; replay; hosted benchmark.
- **Stage.** 05 · **Status.** Partially implemented. Fenced code uses bounded line-local styles for common language tags
  and diff signs. See `highlighted_code_is_lossless_for_copy_including_unicode`
  and the Markdown replay. Multiline tokens and hosted latency remain open. · **Docs.** [Streaming](../interaction.md#showing-work)

## TUI-032 · Diagrams in the terminal

- **Need.** Some replies include diagram source in code blocks.
- **Behaviour.** Diagram code blocks would render as text diagrams.
- **Scope.** Assistant code blocks.
- **Depends on.** TUI-029
- **Acceptance.**
  1. A supported diagram block renders within the window width.
  2. Unsupported input falls back to the code block.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Deferred. Rare in coding work and costly in
  size. Revisit with evidence of frequent use. · **Docs.** [Showing work](../interaction.md#showing-work)

## TUI-033 · Mathematical notation

- **Need.** Some replies contain LaTeX maths.
- **Behaviour.** Inline and display maths would render as Unicode.
- **Scope.** Assistant Markdown.
- **Depends on.** TUI-029
- **Acceptance.**
  1. Common expressions render as Unicode.
  2. Unsupported input is shown as source.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Deferred. Rare in coding work. Revisit with
  evidence of frequent use. · **Docs.** [Showing work](../interaction.md#showing-work)

## TUI-034 · Diffs for file changes

- **Need.** Users must see exactly what will change before approving it.
- **Behaviour.** An edit is a unified diff with the path, `+N −M` counts,
  line numbers, three lines of context and word-level highlights. Lines
  keep their `+` and `-` signs, whitespace changes are visible, and
  binary or very large files show size and hash. A diff taller than half
  the window shows its first hunk; `d` opens the full review. Applied
  diffs over 20 lines fold after one hunk.
- **Scope.** Proposed edits, applied edits and the full-screen review.
- **Depends on.** TOOL-009
- **Acceptance.**
  1. A proposed edit shows path, counts, line numbers and three lines of
     context.
  2. With `NO_COLOR`, diff signs remain and changes are readable
     (interaction scenario 17).
  3. `d` opens the full diff in the alternate screen and closing it
     restores every mode.
  4. A binary change shows size and hash instead of content.
- **Verification.** Unit test; replay; PTY script (interaction
  scenarios 7 and 17).
- **Stage.** 05 · **Status.** Partially implemented: in the interactive
  session a proposed edit or write shows its path, `+N −M` counts and
  numbered rows with their signs and three lines of context, so
  statement 1 holds. An applied change over 20 rows shows its first
  hunk, at most 20 rows of it, then how many lines Ctrl+O shows
  (TUI-037). File tools make one hunk per change, so that is the first
  20 rows. A tall preview goes to the transcript. Pressing `d` opens
  the complete proposed hunk from the same snapshot in a read-only
  alternate screen, including lines beyond the 80-change preview.
  Signs remain under `NO_COLOR`. Returning restores the inline prompt
  and restarts its input guard. The full review pairs removed and
  added lines by position and highlights changed words on visible
  pairs up to 4 KiB and 128 tokens per line. In this view `w` toggles
  spaces, tabs and line endings from the proposed change, including
  missing final newlines. Inline and applied diffs retain plain text.
  See `proposal_toggles_whitespace_without_approving`,
  `proposal_highlights_only_changed_words_without_colour`,
  `wrapped_words_follow_wide_line_numbers` and
  `changed_words_keep_shared_tokens_and_unicode_clusters_whole`.
  F3 review groups successful, nonempty file patches from the last
  32 activity details by path. Left and Right select files. `n` and
  `p` move between recorded hunks, newest first, within the preview
  and 64 KiB detail limits. See
  `review_navigates_files_and_hunks_without_rerunning_changes` and
  `review_stays_on_the_current_hunk_at_file_and_hunk_boundaries`.
  Size and hash for binary files (statement 4) are not built. The file
  tools refuse binary files before any diff. Evidence:
  `tests/cli/interactive.rs`
  (`an_edit_waits_for_approval_with_its_diff_and_yes_applies_it`),
  `tests/cli/interactive/markdown.rs`
  (`large_proposal_is_read_only_until_an_explicit_inline_answer` and
  `an_applied_diff_folds_after_twenty_rows_and_its_details_hold_the_rest`),
  `crates/axio-runtime/src/files/tests.rs`
  (`review_keeps_the_complete_hunk_and_the_original_preview`)
  and `src/interactive/wording/tests.rs`
  (`diff_rows_number_each_line_and_keep_its_sign` and
  `applied_diffs_over_twenty_lines_fold_after_their_first_hunk`).
  · **Docs.** [Review and permission](../interaction.md#review-and-permission)

## TUI-035 · Activity rows in plain sentences

- **Need.** Users should understand what Axio is doing at a glance.
- **Behaviour.** Each step is one plain sentence, present tense while it
  runs and past tense with counts when done, such as
  `Read 6 files · 1,240 lines`. One wording function writes these for
  every surface. A failure says what failed, why and what happens next;
  red is reserved for failures that need you, and raw details stay in a
  redacted local record that the row names.
- **Scope.** Tool calls, waits, retries and failures.
- **Depends on.** RUN-006
- **Acceptance.**
  1. Each tool kind has running and done wording covered by tests.
  2. A failure row names the failure, its reason and the next key.
  3. Stack traces and raw payloads never appear in the transcript.
- **Verification.** Unit test of the wording function; replay.
- **Stage.** 05 · **Status.** Partially implemented: the interactive
  session words every call row in one module, present tense while it
  runs and past tense with counts when done, such as `Edited notes.txt
  +1 −1` and `Ran cargo test · done in 4.2 s`, so statement 1 holds for
  the four tools. A failed call names the call and shows the tool's
  message below it. `axio ask` writes the same rows to stderr without
  `--json`, and running rows count their seconds (TUI-044). Grouping,
  the next key in failure rows and the redacted local record are not
  built. Evidence: `src/interactive/wording/tests.rs`
  (`each_tool_has_running_done_and_approval_wording`) and `tests/cli.rs`
  (`ask_runs_a_task_that_its_rules_allow`).
  · **Docs.** [Activity rows](../interaction.md#showing-work)

## TUI-036 · Grouped reads and searches

- **Need.** Many small reads clutter the transcript.
- **Behaviour.** Consecutive reads and searches group into one row with
  totals, which the detail view expands.
- **Scope.** Read-only tool calls.
- **Depends on.** TUI-035
- **Acceptance.**
  1. Six consecutive reads produce one row naming the file and line
     counts.
  2. A mutation between reads ends the group.
- **Verification.** Unit test; replay.
- **Stage.** 05 · **Status.** Partially implemented. With `/activity grouped`, successful reads and complete searches
  share one row. Ctrl+O lists the underlying calls. Failures, incomplete
  searches and edits remain separate. See `grouped_activity_keeps_details_and_splits_at_errors`
  and `grouped_search_reports_counts_and_returns_to_idle`. Counts measure
  reads and returned source lines, including repeat reads. · **Docs.** [Activity rows](../interaction.md#showing-work)

## TUI-037 · Detail view

- **Need.** Folded output must be fully inspectable when needed.
- **Behaviour.** Ctrl+O opens a full-screen view at the latest fold. It
  pages the session from disk, with every fold expandable and searchable,
  including complete command output and each model request. Closing it
  returns to the inline view and restores every mode it changed. A
  running command shows its last five lines inline and folds when it
  succeeds.
- **Scope.** The current session, including resumed history.
- **Depends on.** SES-001, TUI-011
- **Acceptance.**
  1. On a resumed 10,000-line session, the view pages to the top and back
     with frames within 16 ms and peak memory under 32 MiB (interaction
     scenario 16).
  2. Closing the view restores the inline screen and terminal modes.
  3. Every folded block can be expanded to its full content.
- **Verification.** PTY script (interaction scenario 16).
- **Stage.** 07 · **Status.** Partially implemented: a running command
  shows its last five lines inline and folds them when it succeeds.
  Ctrl+O lists the session's latest 32 finished call rows, newest
  first. In the F3 inspector, Enter expands or collapses a completed
  result in place. With Ctrl+O, Enter writes the chosen row's details to the transcript:
  the call, any diff it applied and the result exactly as the model
  received it, cut at 64 KiB. Starting or switching sessions clears
  the detail list (`tests/cli/interactive/resume.rs`,
  `activity_details_do_not_follow_the_user_into_a_new_session`).
  Statement 3 holds for those rows, not
  for compactions, resumed history or model requests. The full-screen
  viewer opens with F3 or `/inspect`, including during a turn. It shows
  the pending prompt, streaming reply, prompt history and bounded activity
  details. It returns inline for approval, completion or failure and when
  256 KiB of transcript text awaits rendering. See
  `inspect_follows_the_current_reply_and_returns_to_the_draft`,
  `inspect_yields_to_an_inline_review_and_preserves_the_draft` and
  `inspect_during_a_turn_can_close_or_stop_without_queuing_a_command`. Paging
  older answers from disk remains open. PTYs verify restoration and
  read-only review in `workspace_opens_a_separate_view_and_returns_to_a_live_draft`
  and `review_inspects_the_applied_patch_without_changing_files`. Evidence: `tests/cli/interactive.rs`
  (`a_running_command_shows_its_latest_lines_and_time_and_its_details_open_later`),
  `crates/axio-term/src/control/tests.rs`
  (`ctrl_o_asks_for_details_unless_a_picker_or_prompt_is_open`) and
  `src/interactive/wording/tests.rs`
  (`details_name_the_call_and_hold_what_the_model_received`).
  · **Docs.** [Surfaces](../interaction.md#surfaces)

## TUI-038 · Styled prompt cards

- **Need.** Users scanning scrollback want their own prompts to stand out.
- **Behaviour.** Sent and queued prompts would be drawn as distinct
  blocks.
- **Scope.** Inline transcript.
- **Depends on.** TUI-001
- **Acceptance.**
  1. Sent prompts are visually distinct without colour.
  2. Copying a prompt from scrollback yields its text without decoration.
- **Verification.** Replay.
- **Stage.** 13 · **Status.** Deferred. Quiet output is a rule, and
  prompt marks (TUI-042) may be enough. Revisit if users cannot find
  their prompts in scrollback. · **Docs.** [Rules](../interaction.md#rules)

## TUI-039 · Reasoning display control

- **Need.** Reasoning is useful sometimes and noise most of the time.
- **Behaviour.** Reasoning is one row, such as `Thinking · 12 s`. Ctrl+T
  shows readable summaries, dimmed, when the provider returns them.
- **Scope.** Reasoning summaries; raw reasoning is never displayed when
  the provider does not offer summaries.
- **Depends on.** TUI-035
- **Acceptance.**
  1. By default, reasoning occupies one row with elapsed time.
  2. Ctrl+T toggles dimmed summaries for current and later turns.
- **Verification.** Unit test; scripted provider fixture; replay.
- **Stage.** 05 · **Status.** Partially implemented. Responses shows
  elapsed time and Ctrl+T toggles the latest completed summary and
  recent activity. The dimmed preview reads at most 4 KiB of summary
  text and uses up to six rows. Other formats supply activity only.
  See `summary_fold_preserves_the_draft_and_only_shows_provider_summaries`,
  `activity_fold_excludes_unlabelled_reasoning` and
  `folded_summary_marks_the_cut_and_drops_discarded_content`.
  **Docs.** [Reasoning and folding](../interaction.md#showing-work)

## TUI-040 · Search the session in the detail view

- **Need.** Users look for an earlier error or file in a long session.
- **Behaviour.** The detail view searches the whole session, including
  folded content, with next and previous matches. Inline scrollback is
  searched with the terminal's own search.
- **Scope.** The detail view.
- **Depends on.** TUI-037
- **Acceptance.**
  1. A search finds matches inside folded command output.
  2. Next and previous move between matches in order.
- **Verification.** Unit test; PTY script (interaction scenario 16).
- **Stage.** 07 · **Status.** Partially implemented. In the workspace,
  / filters up to 100 recent prompts and their 48 KiB reply previews,
  including after resume. Left and Right navigate results. Each turn
  opens at its first match, with inverse video across wrapped rows.
  See `search_reveals_a_wrapped_match_and_respects_manual_scroll` and
  `search_highlights_whole_graphemes_after_expanding_lowercase`.
  In the idle inspector, / and Enter search the recorded branch across
  prompts, replies, call descriptions and folded results, including
  before compaction. Next and previous wrap between individual matches.
  External output files and reasoning are excluded. See
  `inspector_searches_folded_results_after_resume_and_respects_the_branch`,
  `inspector_tracks_running_output_then_expands_and_folds_the_result`,
  `a_scripted_summary_replaces_the_older_items_with_its_ledger`,
  `clearing_search_ignores_a_late_result`,
  `adjacent_search_results_are_individually_navigable`,
  `workspace_searches_resumed_answers_and_leaves_the_draft_alone`
  and `replies_drop_old_and_abandoned_turns`. · **Docs.** [Surfaces](../interaction.md#surfaces)

## TUI-041 · Mouse wheel in full-screen views

- **Need.** Users scroll long views with the mouse.
- **Behaviour.** Mouse reporting is on only inside full-screen views,
  where the wheel scrolls. Inline mode leaves scrolling and selection to
  the terminal.
- **Scope.** Not included: a draggable scrollbar or drag-selection inside
  views.
- **Depends on.** TUI-037
- **Acceptance.**
  1. The wheel scrolls the detail view and the diff review.
  2. Mouse reporting is off whenever no full-screen view is open.
- **Verification.** Decoder replay in
  `wheel_reports_survive_chunking_and_exclude_clicks_and_releases`,
  PTY tests `wheel_scrolls_the_workspace_without_editing_the_draft`
  and `large_proposal_is_read_only_until_an_explicit_inline_answer`.
- **Stage.** 13 · **Status.** Implemented. The workspace and diff
  review enable SGR mouse reporting only on the alternate screen.
  Every PTY exit checks that both mouse modes are off.
  · **Docs.** [Surfaces](../interaction.md#surfaces)

## TUI-042 · Jump between prompts

- **Need.** Users want to jump between their messages in long scrollback.
- **Behaviour.** Axio marks prompt boundaries with OSC 133 sequences as it
  appends them, so terminals that support the marks can jump between
  prompts.
- **Scope.** Inline transcript. Marks are appended, never written into
  earlier rows.
- **Depends on.** TUI-001
- **Acceptance.**
  1. Each sent prompt is preceded by one prompt mark.
  2. Terminals without support show no stray characters.
- **Verification.** Replay; manual check on terminals that support the
  marks.
- **Stage.** 13 · **Status.** Partially implemented. Styled output emits
  one OSC 133 A per committed prompt. Plain output emits none.
  `prompt_marks_follow_committed_prompts_once_and_never_enter_plain_text`
  and the terminal replay suite verify the count, partial writes and
  visible text. Native jump shortcuts still need a manual check.
  · **Docs.** [Rules](../interaction.md#rules)

## TUI-043 · Terminal hyperlinks

- **Need.** Paths and URLs should open with a click.
- **Behaviour.** Axio adds OSC 8 links to URLs and workspace paths. Links
  always show their target, and links supplied inside model or tool text
  are removed first.
- **Scope.** Not included: links to executable files.
- **Depends on.** SEC-018
- **Acceptance.**
  1. A workspace path in a reply becomes a link whose visible text is
     the target.
  2. An OSC 8 sequence inside model output is not passed through.
  3. A path to an executable file is not linked.
- **Verification.** Unit test; replay.
- **Stage.** 07 · **Status.** Partially implemented. Styled reply
  prose links intact ASCII HTTP(S) targets and relative workspace
  files with extensions, including optional line numbers. Local file
  links skip symlinks, executable files and SSH sessions. Windows limits
  targets to selected source and text extensions. Terminal click handling
  is unverified. See `only_visible_web_targets_and_regular_workspace_files_become_links`,
  `committed_links_keep_the_exact_visible_target_and_plain_mode_stays_plain`
  and `links_preserve_balanced_parentheses_and_ignore_invalid_authorities`.
  **Docs.** [Untrusted text](../interaction.md#showing-work)

## TUI-044 · Live activity with elapsed time

- **Need.** Users need to know whether Axio is working, waiting or stuck.
- **Behaviour.** The live region shows the current state in words, such
  as `Waiting for the model · 3 s` or
  `Rate limited by openai · retrying in 8 s (attempt 2 of 4)`. Elapsed
  time updates at most once a second. An optional pulse uses the same clock. A running
  command shows its last five lines.
- **Scope.** All waits and running tools.
- **Depends on.** TUI-035, RUN-033
- **Acceptance.**
  1. Each wait names its reason.
  2. While waiting, at most one update is written per second.
  3. A running command shows at most its last five lines.
- **Verification.** Unit test; PTY script (interaction scenario 4).
- **Stage.** 05 · **Status.** Partially implemented: a running command
  or search also appears in the inspector with a whole-second clock and
  up to 8 KiB of the live output tail. See
  `inspector_tracks_running_output_then_expands_and_folds_the_result`.
  Inline it counts its whole seconds in its row, such as `Running cargo
  test · 12 s`, rewritten only when the count changes, and a command
  shows at most its last five lines (statement 3). A retry wait names
  its reason and counts down once a second. Statements 1 and 2 hold for
  those. The footer times waiting for a reply, receiving a reply and
  compacting (`slow_turn_shows_elapsed_time_and_returns_to_idle`).
  The `/jobs` picker shows open background commands, elapsed time or
  exit status and up to five recent lines from the latest 8 KiB.
  See TOOL-016 and
  `a_pending_stop_tracks_the_handle_and_never_moves_to_its_replacement`.
  A model-supplied plan also shows the completed count and current task
  above the draft when space permits. See TOOL-027 and
  `task_progress_updates_in_place_and_follows_the_resumed_branch`.
  The default still setting shows time without a pulse. Reduced motion
  hides live timers and retry countdowns while preserving wait reasons,
  attempt counts and stop keys. See
  `reduced_motion_keeps_wait_reasons_and_stop_keys_after_restart` and
  `reduced_motion_retries_keep_the_cause_attempt_and_cancellation`.
  For pulse and layout coverage see
  `a_saved_motion_choice_and_shortcut_keep_multiline_drafts` and
  `each_layout_restores_a_draft_across_full_screen_and_resize`. Evidence: `tests/cli/interactive.rs`
  (`a_running_command_shows_its_latest_lines_and_time_and_its_details_open_later`
  and `a_retry_wait_counts_down_and_escape_stops_the_turn`),
  `src/interactive/wording/tests.rs`
  (`a_running_row_counts_whole_seconds_then_minutes`) and
  `crates/axio-term/src/inline/tests.rs`
  (`replaced_output_shows_its_last_lines_live_and_folds_when_cleared`).
  · **Docs.** [Activity rows](../interaction.md#showing-work)

## TUI-045 · Status line

- **Need.** Mode, pending requests, context, cost and model should be
  visible without asking.
- **Behaviour.** One row shows the permission mode, what needs you,
  context use, session cost and model, such as
  `read-only · 1 needs you · ctx 38% · $0.42 · example-model`. It changes
  only when a value changes. Narrow windows drop the model, then cost,
  then context. The user can hide optional fields; the mode and the
  needs-you count always stay.
- **Scope.** Interactive mode. Where no sandbox is available, the line
  says `no sandbox`.
- **Depends on.** SEC-002
- **Acceptance.**
  1. At 40 columns, the mode and needs-you count are shown.
  2. The row is rewritten only when one of its values changes.
  3. Hiding a field removes it; the mode and needs-you count cannot be
     hidden.
- **Verification.** Unit test of layout; replay.
- **Stage.** 05 · **Status.** Partially implemented. The editor fits
  the model, context, spend, folder, turn count and details hint. Before
  setup, the footer and `/status` point to `/provider` and distinguish a
  missing model from incomplete setup. See
  `unconfigured_status_gives_a_next_step_instead_of_naming_a_model` and
  `setup_recovers_a_missing_builtin_key_locally`. Reviews
  and pickers take focus. `/status fields` previews six optional fields.
  The policy shows default or custom rules, plus `no sandbox`. Reviews
  show one pending request at 40 columns when height permits. Named
  modes remain open. See `status_fields_preview_cancel_and_save_without_hiding_approval_state`,
  `minimal_status_keeps_configured_rules_and_sandbox_at_forty_columns`,
  `narrow_status_keeps_the_setup_command_next_to_the_policy`, `src/interactive/status.rs` and
  `tests/cli/interactive.rs` (`first_frame_shows_active_model_and_folder_without_a_request`,
  `focused_reviews_and_pickers_replace_the_empty_composer`,
  `daily_menus_keep_the_workspace_and_prompt_in_view`,
  `daily_home_workspace_is_explicit`).
  · **Docs.** [Status line](../interaction.md#showing-work)

## TUI-046 · Startup header and hints

- **Need.** New users want to see what loaded and which keys to try.
- **Behaviour.** A header would list version, key hints and loaded
  context, skills and extensions.
- **Scope.** Launch.
- **Depends on.** —
- **Acceptance.**
  1. The header fits the window width.
  2. It never delays an editable prompt.
- **Verification.** Replay.
- **Stage.** 13 · **Status.** Deferred. Interaction design rules out
  banners and tips; the placeholder names `/`, and loaded context is in
  the context view (CTX-019). Revisit if first-run testing shows users
  cannot find commands. · **Docs.** [Launch and first run](../interaction.md#launch-and-first-run)

## TUI-047 · Session status summary

- **Need.** Users sometimes need the session id, model, workspace, mode,
  rules and integrations in one place.
- **Behaviour.** A command prints a read-only inline summary of the
  current session. It reads only local state and makes no network
  request.
- **Scope.** Read-only. `/permissions` lists the rules and their origins.
- **Depends on.** TUI-024
- **Acceptance.**
  1. The summary lists session id, model, workspace, permission mode,
     active rules and connected tool servers.
  2. Producing it opens no connection.
- **Verification.** PTY script.
- **Stage.** 13 · **Status.** Partially implemented. `/status` reports the
  workspace, model, approval policy, sandbox availability, reasoning
  and resume command when available.
  `/permissions` lists active rules separately. Permission modes and
  connected servers remain open. `/usage` reports the latest available
  breakdown, including remaining context or overage for known windows
  and a priced subtotal for mixed sessions. See `tests/cli/interactive.rs`
  (`daily_status_usage_and_exit_are_local_and_leave_the_session_resumable`,
  `the_turn_line_shows_context_use_against_the_window`).
  · **Docs.** [Diagnostics](../target-architecture.md#diagnostics)

## TUI-048 · Settings picker

- **Need.** Common preferences should be changeable without editing files.
- **Behaviour.** An inline picker changes common preferences such as
  theme, reasoning display and notifications, and saves them to user
  settings. It never changes the permission mode, which only `/mode`
  changes.
- **Scope.** A small set of user preferences.
- **Depends on.** TUI-024, CFG-009
- **Acceptance.**
  1. A change applies immediately and persists after restart.
  2. No key or paste in the picker changes the permission mode.
  3. A settings file that does not parse is reported and not
     overwritten.
- **Verification.** Unit test; PTY script.
- **Stage.** 07 · **Status.** Implemented. `/settings` previews terminal
  preferences including reasoning display and notifications. Enter saves
  the displayed startup profile. `/settings workspace` saves a user-owned
  snapshot for the canonical folder. `/settings reset-workspace` removes
  it and restores the global profile. Esc and failed saves revert the
  preview. See `workspace_settings_follow_the_folder_and_reset_to_the_user_profile`,
  `workspace_settings_cancel_and_stale_save_leave_the_winning_snapshot_intact`
  and `damaged_workspace_settings_are_reported_and_preserved`.
  Pasted input stays in the draft. For a session preview, open
  `/appearance`, preview changes with arrow keys, apply with
  Enter or revert with Esc. `/appearance save NAME` writes a named
  user profile and makes it the startup default. Permission mode is
  independent. Short windows keep the selected field visible before
  headings and key hints. See `preview_always_fits_the_selected_field`.
  Compact, comfortable and detailed layouts preserve theme and status
  preferences. PTY evidence includes
  `density_preserves_custom_fields_and_detailed_reopens_after_restart`,
  `compact_and_comfortable_group_reads_with_distinct_composers`,
  `density_layouts_group_or_expand_activity_without_changing_approvals`,
  `a_saved_density_name_and_the_builtin_are_both_reachable`,
  `settings_save_to_the_active_profile_and_mute_approvals_after_restart`,
  `settings_cancel_and_failed_save_restore_the_previous_design`,
  `hidden_reasoning_keeps_activity_available`,
  `appearance_preview_rolls_back_and_explicit_save_survives_restart`,
  `corrupt_appearance_is_reported_and_never_replaced` and
  `a_stale_appearance_editor_cannot_replace_another_sessions_profile`. · **Docs.** [Configuration](../target-architecture.md#configuration)

## TUI-049 · Exit line with resume command

- **Need.** Users need a simple way back into a session.
- **Behaviour.** On exit, Axio prints one copyable line that resumes the
  session. A resumed session shows the last request, the folded answer
  and what changed since you left (SES-048).
- **Scope.** Interactive mode.
- **Depends on.** SES-013
- **Acceptance.**
  1. Running the printed line resumes the same session.
  2. A resumed session does not reprint its transcript.
- **Verification.** PTY script; Command test.
- **Stage.** 06 · **Status.** Implemented. After the terminal is
  restored, a session with a log prints
  `Resume this session with: axio --session <id>`. Running that command
  resumes the same session, which shows its last prompt and answer but
  not the earlier turns (`tests/cli/interactive/resume.rs`
  `the_exit_line_resumes_the_session_without_reprinting_it`). The
  summary of what changed since you left is partial (SES-048). Before
  it, a session whose replies reported usage prints its total, such as
  `This session used 854 tokens in (420 cached) · 61 out · ~$0.0018`
  (`tests/cli/interactive.rs`
  `compaction_keeps_prompts_and_answers_and_the_next_request_carries_it`). · **Docs.** [Sessions in the interface](../interaction.md#sessions-in-the-interface)

## TUI-050 · Terminal title

- **Need.** With many tabs, users want to see which session is which and
  whether it needs them.
- **Behaviour.** The title shows the session name and its state,
  sanitised and bounded in length. Exit restores the previous title.
- **Scope.** Terminals that support title sequences.
- **Depends on.** TUI-011
- **Acceptance.**
  1. The title changes with the session state.
  2. Control characters in a session name never reach the title
     sequence.
  3. After exit, the previous title is restored (interaction scenario 20).
- **Verification.** Unit test; replay.
- **Stage.** 07 · **Status.** Planned · **Docs.** [Notifications](../interaction.md#showing-work)

## TUI-051 · Terminal progress reports

- **Need.** A tab or taskbar should show when Axio is working, paused or
  failed.
- **Behaviour.** Where OSC 9;4 is supported, Axio reports working,
  paused, error and idle, coalesced. Reports are off inside multiplexers
  unless configured, and exit clears them.
- **Scope.** Whether reports are on by default is
  [open question](../interaction.md#open-questions) 8.
- **Depends on.** TUI-011
- **Acceptance.**
  1. With reports enabled, each state change writes at most one progress
     sequence.
  2. Inside tmux, nothing is written unless configured.
  3. Exit clears the progress state (interaction scenario 20).
- **Verification.** Unit test; replay.
- **Stage.** 07 · **Status.** Planned · **Docs.** [Notifications](../interaction.md#showing-work)

## TUI-052 · Agent state reports to the terminal

- **Need.** Some terminals can show an agent's state separately.
- **Behaviour.** Axio would tell the terminal whether it is idle,
  working, waiting on you, finished or failed.
- **Scope.** Terminals with a dedicated state sequence.
- **Depends on.** TUI-051
- **Acceptance.**
  1. Each state change sends one report.
  2. Unsupported terminals receive nothing.
- **Verification.** Replay.
- **Stage.** 13 · **Status.** Deferred. The title (TUI-050) and progress
  reports (TUI-051) cover these states with widely supported sequences.
  Revisit when a common sequence is supported by several terminals. ·
  **Docs.** [Notifications](../interaction.md#showing-work)

## TUI-053 · Resume command reports to the terminal

- **Need.** A terminal that restores tabs could reopen the session.
- **Behaviour.** Axio would tell the terminal the command that resumes
  the current session.
- **Scope.** Terminals that restore sessions.
- **Depends on.** TUI-049
- **Acceptance.**
  1. The reported command resumes the session.
  2. Unsupported terminals receive nothing.
- **Verification.** Replay; manual check.
- **Stage.** 13 · **Status.** Deferred. No common sequence exists, and
  the exit line (TUI-049) covers the need. Revisit when one is supported
  by several terminals. · **Docs.** [Sessions in the interface](../interaction.md#sessions-in-the-interface)

## TUI-054 · Notify when a turn ends or Axio waits

- **Need.** Users switch away during long turns and need to know when to
  come back.
- **Behaviour.** The bell rings when a turn over 10 seconds ends or Axio
  starts waiting for you, unless the terminal reports it has focus.
- **Scope.** Not included: desktop notifications outside the terminal.
- **Depends on.** —
- **Acceptance.**
  1. A turn of 11 s rings the bell once when unfocused.
  2. A turn of 5 s does not ring.
  3. No bell rings while the terminal reports focus.
- **Verification.** Unit test with a controlled clock; replay.
- **Stage.** 07 · **Status.** Implemented. The host sends BEL after
  drawing the approval or completed turn, unless focused. See
  `long_turns_ring_once_and_focus_suppresses_pending_alerts` and
  `an_approval_rings_once_unless_the_terminal_reports_focus`.
  · **Docs.** [Notifications](../interaction.md#showing-work)

## TUI-055 · Integrations for specific terminals and multiplexers

- **Need.** Some terminals and multiplexers offer extra tab and lifecycle
  features.
- **Behaviour.** Axio would use terminal-specific sequences for tab
  names and lifecycle reports.
- **Scope.** Named terminals and multiplexers.
- **Depends on.** TUI-050
- **Acceptance.**
  1. Each integration is off unless its terminal is detected.
  2. Each integration has a recorded byte tape.
- **Verification.** Replay; manual check.
- **Stage.** 13 · **Status.** Deferred. Axio relies on widely supported
  sequences first. Revisit for a terminal with a large share of users and
  a stable interface. · **Docs.** [Accessibility and terminal compatibility](../interaction.md#accessibility-and-terminal-compatibility)

## TUI-056 · Theme files and picker

- **Need.** Some users want specific colours beyond the palette default.
- **Behaviour.** Themes are declarative files from the user directory or
  an installed bundle, chosen with a picker. A theme that fails the
  contrast floor is reported and the default stays.
- **Scope.** Not included: project-supplied themes before trust.
- **Depends on.** TUI-057
- **Acceptance.**
  1. A valid theme file applies without restart.
  2. A theme below 4.5:1 text contrast against the real background is
     reported and not applied.
- **Verification.** Unit test; replay.
- **Stage.** 13 · **Status.** Partially implemented. `/theme import`
  reads the user catalogue on demand. Custom accents paint a paired
  surface with a 4.5:1 floor on true colour and the standard indexed
  cube. Basic terminals fall back to native colours. Installed bundles remain open. Evidence includes
  `theme_import_previews_user_colours_and_saves_an_independent_copy`,
  `custom_theme_rejects_low_contrast_and_cancel_keeps_the_current_theme`
  and `custom_colours_require_contrast_and_survive_quantisation`.
  · **Docs.** [Custom colours](../guides/first-task.md#custom-colours)

## TUI-057 · Colours follow the terminal palette

- **Need.** Text must be readable in any colour scheme, light or dark.
- **Behaviour.** Axio queries the foreground, background and palette
  (OSC 10, 11 and 4), fenced by a device-attributes request so a silent
  terminal adds no wait. The background selects light or dark, and
  colour-scheme notifications (mode 2031) are followed live. Colour never
  carries meaning alone. Child processes receive `COLORFGBG`.
- **Scope.** Light, dark and no-colour themes.
- **Depends on.** —
- **Acceptance.**
  1. Theme text reaches 4.5:1 and other marks 3:1 contrast against the
     reported background.
  2. A terminal that does not answer the queries adds no wait to launch.
  3. A colour-scheme notification switches between light and dark
     without restart.
- **Verification.** Unit test of contrast; replay.
- **Stage.** 05 · **Status.** Implemented. Reported colours and named accents
  use a 4.5:1 threshold. Unreported native colours retain their defaults.
  Evidence includes `colour_reports_refresh_a_live_draft_and_respect_no_color`,
  `contrast_tracks_each_reported_colour_and_preserves_attributes_and_surfaces`
  and `commands_follow_the_session_colour_scheme_unless_explicitly_set`. · **Docs.** [Colour](../interaction.md#accessibility-and-terminal-compatibility)

## TUI-058 · Colour capability handling

- **Need.** Axio must work on terminals with limited or no colour, and
  for users who turn colour off.
- **Behaviour.** A non-empty `NO_COLOR`, or unreadable colours, leave
  only bold, dim, italic, underline, reverse and crossed out.
  `TERM=dumb` selects plain mode (TUI-062). Truecolour degrades to the
  palette the terminal supports.
- **Scope.** All interactive output.
- **Depends on.** TUI-057
- **Acceptance.**
  1. With `NO_COLOR=1`, no SGR colour sequence is written and diff signs
     remain (interaction scenario 17).
  2. With `TERM=dumb`, no cursor movement is written.
  3. On a 256-colour terminal, no truecolour sequence is written.
- **Verification.** Replay (interaction scenario 17); manual check.
- **Stage.** 05 · **Status.** Partially implemented: for the renderer,
  statements 2 and 3 hold, and statement 1 holds; the interactive
  session's diff signs are text, so they remain without colour, though
  no test runs a diff with `NO_COLOR`. Native styles use the base palette.
  The renderer also supports themed
  spans with RGB and indexed colours. The host uses native styles by default and lets users select built-in themes.
  See `themed_footer_degrades_without_losing_text_or_attributes` and
  `theme_changes_preserve_scrollback_and_do_not_leak_styles` in the
  inline renderer tests. See TUI-057 for contrast checks. Evidence: `crates/axio-term/src/style.rs`
  (`environment_selects_colours_and_plain_mode`), `crates/axio-term/src/inline/tests.rs`
  (`without_colour_only_attributes_are_written` and
  `markdown_styles_its_text_and_keeps_marks_without_colour`) and `crates/axio-term/tests/replay.rs`
  (`no_colour`, `plain`). · **Docs.** [Colour](../interaction.md#accessibility-and-terminal-compatibility)

## TUI-059 · Inline images in the transcript

- **Need.** Seeing an attached or generated image helps confirm it is the
  right one.
- **Behaviour.** Images render in the transcript with the kitty graphics
  protocol or iTerm2 inline images where supported, and as a placeholder
  elsewhere.
- **Scope.** Committed images enter scrollback once and are never
  redrawn.
- **Depends on.** TUI-027
- **Acceptance.**
  1. On a supported terminal, an attached image appears once in
     scrollback.
  2. On an unsupported terminal, only the placeholder appears.
- **Verification.** Replay; manual check.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Files and images](../interaction.md#the-prompt-editor)

## TUI-060 · Terminal setup guidance

- **Need.** Users on multiplexers, Windows and remote shells need to know
  which settings give the best experience.
- **Behaviour.** Documentation covers the main terminals, tmux, the
  Windows console and SSH. `axio doctor` reports the terminal
  capabilities it detects and links the relevant guidance.
- **Scope.** User documentation and diagnostics.
- **Depends on.** CFG-016
- **Acceptance.**
  1. Each supported platform has a setup section.
  2. `axio doctor` names missing optional protocols with a fix.
- **Verification.** Manual check; Command test.
- **Stage.** 12 · **Status.** Planned · **Docs.** [Diagnostics](../target-architecture.md#diagnostics)

## TUI-061 · Stray input never answers a prompt

- **Need.** A pasted line or a key typed just as a prompt appears must
  not approve an action.
- **Behaviour.** Pasted text always goes to the draft. Keys typed in the
  300 ms before or after a prompt appears also go to the draft, and the
  prompt says so. Answers start on `Yes, once` only after the guard
  window.
- **Scope.** Approvals, questions and setup prompts. The window length is
  [open question](../interaction.md#open-questions) 4.
- **Depends on.** SEC-001, TUI-021
- **Acceptance.**
  1. Pasting `y` and a newline while an approval waits answers nothing
     and puts the text in the draft (interaction scenario 9).
  2. Typing `y` 100 ms after a prompt appears answers nothing.
  3. Nothing runs in either case.
- **Verification.** Unit test; replay and PTY script (interaction
  scenario 9).
- **Stage.** 05 · **Status.** Partially implemented: statements 1 to 3
  hold for the interactive session's approvals. A pasted `y` and Enter,
  and a key typed as the approval appears, go to the draft, the approval
  says so, and nothing runs until a key after the guard answers.
  Returning from the decline editor restarts the guard. See
  `escaping_a_reason_returns_to_review_without_approving` and
  `a_long_reason_never_sends_silently_and_ctrl_c_still_stops`. Keys
  sent with a draft do not count as typed before a prompt. Questions and
  setup prompts do not exist yet, and no replay script covers prompts.
  Evidence: `crates/axio-term/src/control/tests.rs`
  (`stray_input_never_answers_a_prompt`, `keys_sent_with_a_draft_are_not_stray`)
  and `tests/cli/interactive.rs` (`stray_input_never_answers_an_approval`).
  · **Docs.** [No accidental answers](../interaction.md#review-and-permission)

## TUI-062 · Plain mode for screen readers and logs

- **Need.** Screen readers, braille displays and log captures cannot
  follow a repainted live region.
- **Behaviour.** `--plain` or `TERM=dumb` turns off repainting. Each state
  change prints as one new line, prompts are numbered questions, and
  there are no counters or cursor movement.
- **Scope.** Interactive sessions.
- **Depends on.** TUI-035
- **Acceptance.**
  1. In plain mode, no cursor-movement or erase sequence is written.
  2. An edit, a failed command and an approval each print as lines that
     read once, in order (interaction scenario 17).
  3. Approvals can be answered by number.
- **Verification.** Replay (interaction scenario 17); manual check with
  a screen reader.
- **Stage.** 05 · **Status.** Partially implemented: statement 1 holds
  for the renderer, and statement 2 for a failed command and other
  activity rows. Edits, approvals and the `--plain` flag are not built,
  so the interactive session refuses `TERM=dumb` and points to `axio ask`.
  Evidence: `crates/axio-term/src/inline/tests.rs`
  (`plain_mode_prints_each_change_once_without_escape_sequences`) and
  `crates/axio-term/tests/replay.rs` (`plain`). · **Docs.** [Plain mode](../interaction.md#accessibility-and-terminal-compatibility)

## TUI-063 · Activity rows for auxiliary model calls

- **Need.** Users should see every model request they pay for, not only
  the main reply.
- **Behaviour.** Titles, compaction summaries, retries and other
  auxiliary requests appear as activity rows with their model, tokens,
  cost and time, and are counted in the session total.
- **Scope.** Every request Axio makes to a model.
- **Depends on.** RUN-040, CFG-014
- **Acceptance.**
  1. A scripted session that generates a title and a compaction shows one
     row for each, with tokens and cost.
  2. The status line cost equals the sum of all rows.
- **Verification.** Scripted provider fixture; replay.
- **Stage.** 08 · **Status.** Partially implemented: compaction, the
  only auxiliary request so far, ends in a row with its time, tokens and
  estimated cost, such as `Compacted 3 items · ~4,210 → ~1,050 tokens ·
  2.1 s · used 3,900 tokens · ~$0.0083`, and the session total counts
  it. The row does not name the model. Titles do not exist yet.
  The usage line and exit report show the total. The editor can
  also show estimated spend after a turn. Evidence: `tests/cli/interactive.rs`
  `compaction_keeps_prompts_and_answers_and_the_next_request_carries_it` · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline),
  [Interactive session](../architecture.md#interactive-session)
