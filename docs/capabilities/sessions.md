# Sessions

How Axio records, resumes, branches, lists, compacts and exports
conversations. The checksummed append-only log described under
[sessions and persistence](../target-architecture.md#sessions-and-persistence)
is the source of truth. The terminal behaviour is set out in
[sessions in the interface](../interaction.md#sessions-in-the-interface).
Compaction content and the model's view of history are shared with
[context](context.md).

| ID | Capability | Core | Stage | Status |
| --- | --- | :---: | --- | --- |
| SES-001 | Automatic append-only session log | ✓ | 06 | Implemented |
| SES-002 | Crash-safe session opening | ✓ | 06 | Partially implemented |
| SES-003 | One writer per session | ✓ | 06 | Partially implemented |
| SES-004 | Private, link-safe storage | ✓ | 06 | Partially implemented |
| SES-005 | Large bodies stored as blobs |  | 06 | Planned |
| SES-006 | Forward-compatible session format |  | 06 | Implemented |
| SES-007 | Session format upgrades |  | 13 | Planned |
| SES-008 | Session storage location |  | 06 | Partially implemented |
| SES-009 | One persistence path for every host |  | 06 | Planned |
| SES-010 | Pluggable storage backends |  | 13 | Deferred |
| SES-011 | Synced document store |  | 13 | Deferred |
| SES-012 | Continue the latest session | ✓ | 06 | Partially implemented |
| SES-013 | Session picker and resume | ✓ | 06 | Partially implemented |
| SES-014 | Open a session by id or path |  | 06 | Implemented |
| SES-015 | Session bound to its working directory |  | 13 | Partially implemented |
| SES-016 | Resume a group of independent sessions |  | 13 | Deferred |
| SES-017 | Run without saving a session |  | 06 | Planned |
| SES-018 | Start a fresh session in place | ✓ | 06 | Implemented |
| SES-019 | Branch from an earlier prompt | ✓ | 06 | Partially implemented |
| SES-020 | Duplicate the current session |  | 13 | Deferred |
| SES-021 | Session tree navigation |  | 13 | Planned |
| SES-022 | Summaries of abandoned branches |  | 13 | Deferred |
| SES-023 | Labels on session entries |  | 13 | Planned |
| SES-024 | Hand off to a focused session |  | 13 | Deferred |
| SES-025 | Session titles |  | 06 | Partially implemented |
| SES-026 | List and search sessions | ✓ | 06 | Partially implemented |
| SES-027 | List live sessions |  | 13 | Deferred |
| SES-028 | Print a session transcript |  | 06 | Planned |
| SES-029 | Session statistics |  | 13 | Planned |
| SES-030 | Recover a damaged session |  | 13 | Planned |
| SES-031 | Session integrity checks |  | 12 | Planned |
| SES-032 | Structured compaction summary | ✓ | 07 | Implemented |
| SES-033 | Compact on request | ✓ | 07 | Implemented |
| SES-034 | Recent turns kept at safe cut points | ✓ | 07 | Implemented |
| SES-035 | Compaction that keeps history |  | 07 | Implemented |
| SES-036 | Retrievable compacted records |  | 08 | Planned |
| SES-037 | Summary claim checks |  | 14 | Research required |
| SES-038 | Compaction model choice |  | 13 | Planned |
| SES-039 | Provider-native compaction |  | 13 | Deferred |
| SES-040 | Compaction progress |  | 07 | Partially implemented |
| SES-041 | Append-only context edits |  | 08 | Planned |
| SES-042 | Prompt and tools recorded in the session |  | 06 | Partially implemented |
| SES-043 | Stable provider session identity |  | 08 | Planned |
| SES-044 | Readable transcript export |  | 06 | Partially implemented |
| SES-045 | Raw export and import |  | 13 | Planned |
| SES-046 | Share a session by link |  | 13 | Deferred |
| SES-047 | Read sessions written by other tools |  | 13 | Deferred |
| SES-048 | What changed since you left |  | 06 | Partially implemented |
| SES-049 | Pending requests survive a restart |  | 07 | Planned |
| SES-050 | Branch a running session at a clean cut |  | 06 | Planned |
| SES-051 | Rebuildable session index |  | 06 | Planned |
| SES-052 | Compress inactive session logs |  | 13 | Research required |
| SES-053 | Replay a recorded session as a regression test |  | 14 | Planned |
| SES-054 | Sync sessions between machines |  | 14 | Research required |

## SES-001 · Automatic append-only session log

- **Need.** Work must survive exits, crashes and machine sleep without
  the user saving anything.
- **Behaviour.** Every session is written to one append-only log as it
  runs. Each record has a sequence number, a parent link and a checksum.
  Each completed step is committed before the next one starts. A tool
  call with no recorded result is reported on resume as possibly partly
  run and is never rerun automatically.
- **Scope.** Interactive, headless and protocol sessions. The format is
  versioned from its first release and readable as line-delimited JSON
  with a documented schema.
- **Depends on.** RUN-006, RUN-030
- **Acceptance.**
  1. Killing Axio with SIGKILL during a tool that increments a counter,
     then continuing, names the step as interrupted, leaves the counter at
     1 and loads every completed step (interaction scenario 13).
  2. Fault injection at every write leaves a log that opens and loses at
     most the step in progress.
  3. Each record's checksum verifies and its parent link names an
     earlier record.
  4. A standard JSON Lines reader parses every record.
- **Verification.** Unit test; fault injection; PTY script and Command
  test (interaction scenario 13).
- **Stage.** 06 · **Status.** Implemented. Statement 1 holds on Unix:
  `axio ask` killed with SIGKILL while its command increments a
  counter, then continued, names the call as possibly partly run,
  leaves the counter at 1 and keeps the completed read (`tests/cli/resume.rs`
  `continuing_after_a_kill_never_runs_the_interrupted_command_again`),
  and the interactive session names it on resume (`tests/cli/interactive/resume.rs`
  `a_resumed_session_names_a_call_that_may_have_partly_run`). The first
  usable fixture does the same for `axio ask` on Linux, macOS and
  Windows: killed while its tests run, then continued, the run is named
  as possibly partly run, the tests' log of runs shows it ran once, and
  every completed step, including an edit, is kept and not repeated
  (`tests/cli/scenario.rs`
  `a_bug_is_found_fixed_and_tested_across_an_interruption`).
  Statements 2 to 4 hold for the runtime's session store. Evidence: `crates/axio-runtime/src/session/tests.rs`
  (`a_fault_at_every_write_and_byte_leaves_exactly_the_written_records`,
  `every_line_is_json_with_a_checksum_a_reader_can_verify`,
  `records_of_every_kind_survive_a_reopen`,
  `damage_before_the_tail_is_reported_and_changes_nothing`,
  `each_step_is_committed_before_the_next_starts_and_before_tools_run`).
  `axio ask` and the interactive session record every turn (`tests/cli.rs`
  `the_run_is_recorded_as_a_session_in_the_data_folder`).
  · **Docs.** [Session log](../architecture.md#session-log)

## SES-002 · Crash-safe session opening

- **Need.** A hard kill at any moment must still leave a session that
  resumes.
- **Behaviour.** Opening a session repairs a torn final record. A
  checksum failure before the final record is reported by position; the
  session opens read-only up to that point and nothing is skipped
  silently.
- **Scope.** Every session open, including listing and export.
- **Depends on.** SES-001
- **Acceptance.**
  1. A log truncated at every byte offset of its final record opens with
     all earlier records.
  2. A corrupted middle record is named, and the session opens read-only
     with the records before it.
  3. Repair never changes a record before the torn one.
- **Verification.** Unit test; fault injection.
- **Stage.** 06 · **Status.** Partially implemented: statements 1 to 3
  hold for the session store's open and read. Listing reports damage
  and reads a bounded prefix (`a_newer_format_and_damage_are_reported`
  and `each_log_is_read_only_up_to_a_bound` in
  `crates/axio-runtime/src/session/tests/listing.rs`). Export remains
  open. Evidence: `crates/axio-runtime/src/session/tests.rs`
  (`a_torn_final_record_is_removed_at_every_byte_offset`,
  `damage_before_the_tail_is_reported_and_changes_nothing`,
  `a_fault_at_every_write_and_byte_leaves_exactly_the_written_records`).
  · **Docs.** [Session log](../architecture.md#session-log)

## SES-003 · One writer per session

- **Need.** Two processes appending to one log would corrupt it.
- **Behaviour.** One writer holds a lock on a session. A second process
  that opens it is told which process owns it and is offered a read-only
  view or a branch.
- **Scope.** Local processes on one machine.
- **Depends on.** SES-001
- **Acceptance.**
  1. A second writer cannot append while the first holds the lock.
  2. The second process can read the session and start a branch.
  3. A lock left by a killed process is recovered without user action.
- **Verification.** Unit test; Command test with two processes.
- **Stage.** 06 · **Status.** Partially implemented: statement 1, and
  reading the session from statement 2, hold. The lock is the operating
  system's and ends when its owner dies. Statement 3 is exercised by
  `continuing_after_a_kill_never_runs_the_interrupted_command_again`
  in `tests/cli/resume.rs`. The picker marks busy sessions. The writer
  can branch its own session (`branching_sends_the_earlier_turns_and_the_revised_prompt`
  in `tests/cli/interactive/resume.rs`). Showing the lock owner's
  process id and branching from a second process remain open.
  Evidence: `crates/axio-runtime/src/session/tests.rs` (`a_second_writer_is_refused_until_the_first_is_dropped`).
  · **Docs.** [Session log](../architecture.md#session-log)

## SES-004 · Private, link-safe storage

- **Need.** Sessions contain code, prompts and command output that are
  private to the user.
- **Behaviour.** Session directories are created 0700 and files 0600,
  exclusively. Symbolic links are never followed when reading or writing
  session data.
- **Scope.** Logs, blobs, index and locks. Windows uses equivalent
  owner-only access.
- **Depends on.** SES-001
- **Acceptance.**
  1. New directories are 0700 and files 0600 on Unix.
  2. A symbolic link planted in place of a session file is refused, and
     its target is unchanged.
  3. On Windows, session files are readable only by the owner.
- **Verification.** Unit test on each platform.
- **Stage.** 06 · **Status.** Partially implemented: statements 1 and 2
  hold on Unix. On Windows, symbolic links and other reparse points are
  refused, and files inherit the owner-only access of the local
  application data directory; statement 3 is not yet tested. On Unix,
  the default store is also refused when its data folder or sessions
  folder belongs to another user or is writable by group or others.
  Outstanding for Windows parity: access control lists on the trust
  record, data folder, sessions folder and settings files are not
  checked; Unix permission checks cover them.
  Evidence: `crates/axio-runtime/src/session/tests.rs`
  (`storage_is_private_and_refuses_symbolic_links`,
  `the_store_is_refused_in_a_data_folder_that_others_can_write`).
  · **Docs.** [Session log](../architecture.md#session-log)

## SES-005 · Large bodies stored as blobs

- **Need.** Large tool output and attachments would make logs slow to
  read and resume.
- **Behaviour.** Tool outputs, attachments and kept file contents above
  64 KiB are stored once as content-addressed files and referenced by
  handle. Resuming never loads them. Tools can read them in ranges or
  search them.
- **Scope.** Every session record kind with a body.
- **Depends on.** SES-001, RUN-018
- **Acceptance.**
  1. A 100 MB tool output is stored as one blob and the log record holds
     only its handle.
  2. Two identical outputs share one blob.
  3. Resuming a session with blobs reads none of them.
- **Verification.** Unit test; hosted benchmark of resume.
- **Stage.** 06 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-006 · Forward-compatible session format

- **Need.** Users run different Axio versions on the same data.
- **Behaviour.** Unknown record kinds are ignored with a visible
  placeholder. A session written in a newer format opens read-only.
- **Scope.** All session readers.
- **Depends on.** SES-001
- **Acceptance.**
  1. A log with an unknown record kind opens and shows a placeholder.
  2. A log with a newer format version opens read-only and cannot be
     appended to.
- **Verification.** Unit test with synthetic logs.
- **Stage.** 06 · **Status.** Implemented. The reader returns a
  placeholder record for each kind it does not know, and a resumed
  interactive session says how many records it cannot show. A log in a
  newer format opens read-only: the interactive session shows it and
  keeps any prompt in the editor, and `axio ask` refuses to continue it
  without changing it. Evidence: `crates/axio-runtime/src/session/tests.rs`
  (`a_newer_format_opens_read_only_and_unchanged`,
  `unknown_kinds_open_as_placeholders_and_the_log_stays_writable`),
  `crates/axio-runtime/src/session/tests/history.rs`
  (`unknown_records_on_the_branch_are_counted`),
  `tests/cli/interactive/resume.rs` (`a_session_in_a_newer_format_opens_read_only`)
  and `tests/cli/resume.rs`
  (`a_session_in_a_newer_format_is_not_continued_or_changed`). The
  `seen` field a file call's result gained within format 1 is ignored
  by an earlier reader, which resumes with an empty change ledger as
  before. A log written without it resumes the same way, and a file
  result an earlier Axio appends without it makes the ledger forget
  the reads before it (`crates/axio-runtime/src/session/tests/reads.rs`
  `an_older_log_resumes_with_nothing_read`,
  `a_file_call_an_older_axio_recorded_forgets_the_reads_before_it`).
  · **Docs.** [Session log](../architecture.md#session-log)

## SES-007 · Session format upgrades

- **Need.** Sessions written by an older Axio format must stay usable.
- **Behaviour.** An older-format session is converted into a new log on
  first write. The original file is kept unchanged until the new log is
  fully written.
- **Scope.** Axio's own versioned format. Not included: data from earlier
  Axio releases, which depends on SES-008.
- **Depends on.** SES-006
- **Acceptance.**
  1. A session from each earlier format version opens and continues.
  2. Interrupting a conversion leaves the original intact.
- **Verification.** Unit test; fault injection.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-008 · Session storage location

- **Need.** Users need to know where their sessions are and move them if
  required.
- **Behaviour.** Sessions live in the platform's data directory, and
  the environment variable from CFG-003 can move them. Each session
  records its workspace. Axio never reads sessions from earlier releases
  and never modifies files it did not write.
- **Scope.** Sessions, blobs and the index.
- **Depends on.** CFG-003, CFG-004
- **Acceptance.**
  1. Setting the environment variable stores new sessions under the
     chosen directory.
  2. Each session records the workspace it was created in.
- **Verification.** Command test.
- **Stage.** 06 · **Status.** Partially implemented: statement 2 holds,
  as each log's header records its workspace. The store resolves its
  directory from `AXIO_DIR` (a working name), then the platform data
  directory, and never from an earlier release's variable; no command
  uses it yet. Evidence: `crates/axio-runtime/src/session/tests.rs`
  (`records_of_every_kind_survive_a_reopen`,
  `the_location_follows_the_override_then_the_platform_data_directory`).
  · **Docs.** [Data location](../decisions.md#8--data-location-and-earlier-data)

## SES-009 · One persistence path for every host

- **Need.** A session started in the terminal, headless or from an editor
  must record the same facts.
- **Behaviour.** Every host persists through the engine's one event
  stream. Hosts do not write session data themselves.
- **Scope.** Terminal, headless, RPC and Agent Client Protocol hosts.
- **Depends on.** SES-001, RUN-006
- **Acceptance.**
  1. One scripted turn run interactively and with `axio ask --json`
     produces logs that match apart from timestamps and ids (interaction
     scenario 19).
  2. No host module writes to the session directory directly.
- **Verification.** Scripted provider fixture; PTY script and Command
  test (interaction scenario 19).
- **Stage.** 06 · **Status.** Planned. The session writer records a
  turn from Core's event stream, the path every host is to share
  (`each_step_is_committed_before_the_next_starts_and_before_tools_run`
  in `crates/axio-runtime/src/session/tests.rs`); no host uses it yet.
  · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## SES-010 · Pluggable storage backends

- **Need.** Embedders may want sessions in a database or object store.
- **Behaviour.** Session storage would sit behind an interface with
  alternative backends verified by one conformance suite.
- **Scope.** Embedding.
- **Depends on.** SES-001
- **Acceptance.**
  1. Every backend passes the same conformance suite.
  2. The file log remains the default.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Deferred. The file log is the source of
  truth and must stay readable without Axio. Revisit when an embedding
  consumer needs another backend. · **Docs.** [Packages](../target-architecture.md#packages)

## SES-011 · Synced document store

- **Need.** Documents next to a session could sync to a remote store.
- **Behaviour.** A store for session-adjacent documents would sync with
  snapshots.
- **Scope.** Remote storage.
- **Depends on.** —
- **Acceptance.**
  1. Nothing syncs without an explicit destination.
  2. Snapshots restore byte for byte.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Deferred. Hosted services are
  [deliberately later](../vision.md#deliberately-later). Revisit with a
  concrete need and its own privacy design. · **Docs.** [Deliberately later](../vision.md#deliberately-later)

## SES-012 · Continue the latest session

- **Need.** Most of the time, users want to pick up where they left off.
- **Behaviour.** `axio --continue` resumes the latest session for the
  current directory, optionally with a first prompt. On launch, a recent
  or interrupted session is offered in a non-blocking notice; Enter on
  the empty draft continues it.
- **Scope.** Interactive and headless.
- **Depends on.** SES-001
- **Acceptance.**
  1. `axio --continue` opens the newest session for this directory.
  2. Resuming a 1,000-turn session reaches an editable prompt within
     50 ms p95.
  3. Typing in the notice's draft starts a new session instead.
- **Verification.** PTY script; Command test; hosted benchmark.
- **Stage.** 06 · **Status.** Partially implemented: statement 1 holds
  for `axio --continue` and `axio ask --continue`, which continue the
  session of this folder written last (`tests/cli/interactive/resume.rs`
  `the_exit_line_resumes_the_session_without_reprinting_it`,
  `tests/cli/interactive/commands.rs`
  `the_model_flag_chooses_the_interactive_model` for the launcher and
  temporary model in the resume hint,
  `tests/cli/resume.rs`
  `continue_resumes_the_latest_session_in_this_folder_with_its_turns`,
  `crates/axio-runtime/src/session/tests/history.rs`
  `the_latest_session_is_the_last_written_in_its_workspace`). A
  compacted session continues from its summary, in both commands
  (`tests/cli/interactive/resume.rs`
  `a_compacted_session_continues_from_its_summary`). For statement 2,
  opening a 1,000-turn log and rebuilding its branch took a median of
  36 ms in a local debug build and 5.2 ms in a local release build
  (`resuming_a_thousand_turns`). The Performance reports workflow
  (`.github/workflows/resume.yml`) runs that test in a release build on
  all three platforms nightly and when started by hand. It reports the median in the
  job summary and fails past 50 ms. Time from launch to an
  editable prompt is not measured yet. The launch notice of
  statement 3 is not built, and `axio --continue` takes no first
  prompt yet. A continued session keeps what the model read and wrote:
  each completed file call records its file's path and content hash,
  and both commands restore the change ledger from the active branch,
  so an unchanged file is edited without another read and one changed
  since is refused as stale (`tests/cli/resume.rs`
  `a_continued_session_edits_what_the_model_saw_unless_it_changed`,
  `tests/cli/scenario.rs`
  `a_bug_is_found_fixed_and_tested_across_an_interruption`,
  `tests/cli/interactive/scenario.rs`
  `a_bug_is_fixed_with_approvals_across_ctrl_c_and_continue`). A log
  written before these records existed continues with nothing read
  (`tests/cli/resume.rs` `an_older_log_continues_with_nothing_read`). ·
  **Docs.** [Resume on launch](../interaction.md#sessions-in-the-interface),
  [Resuming and branching](../architecture.md#resuming-and-branching)

## SES-013 · Session picker and resume

- **Need.** Users return to sessions other than the latest.
- **Behaviour.** `/resume` lists saved sessions for this workspace or
  all, by title, id, text and folder, and resumes the chosen one.
- **Scope.** Local sessions.
- **Depends on.** SES-001, SES-051
- **Acceptance.**
  1. The picker lists sessions newest first and filters as you type.
  2. Choosing a session resumes it without reprinting its transcript.
  3. Listing opens no connection.
- **Verification.** PTY script; unit test.
- **Stage.** 06 · **Status.** Partially implemented: `/resume` lists
  this folder's other sessions, newest first, with when each was last
  written, its size in turns and its first prompt on one line with
  control characters escaped, and continues the chosen one without
  reprinting its transcript. All three statements hold for this folder.
  The picker filters by first prompt and ID as the user types or pastes,
  including during loading. A session in use by another Axio, in a newer format
  or damaged is marked and cannot be chosen, and Esc changes nothing.
  The list is read on its own thread, from every header and at most
  128 KiB of each of the 100 newest logs. The selected ID is visible.
  Other folders, titles and search beyond the first prompt remain open.
  See `resume_filters_typeahead_and_paste_by_prompt_and_id_before_switching`
  and `closing_a_loading_picker_isolates_its_result_from_the_next_search`.
  Evidence: `crates/axio-runtime/src/session/tests/listing.rs`
  (`sessions_of_a_workspace_are_listed_newest_first`,
  `a_session_open_elsewhere_is_marked_and_listing_leaves_it_open`,
  `a_newer_format_and_damage_are_reported`,
  `each_log_is_read_only_up_to_a_bound`),
  `src/interactive/sessions/tests.rs` and
  `tests/cli/interactive/resume.rs`
  (`resume_lists_this_folders_sessions_and_continues_the_chosen_one`,
  `the_picker_shows_no_sessions_one_in_use_and_a_newer_format_and_esc_keeps_the_session`,
  `the_picker_keeps_to_narrow_windows_and_lists_the_newest_hundred`,
  which also shows that listing and choosing open no connection, and
  `a_full_list_without_older_sessions_keeps_the_heading_on_screen`).
  · **Docs.** [Sessions in the interface](../interaction.md#sessions-in-the-interface)

## SES-014 · Open a session by id or path

- **Need.** Scripts and editors need to address a specific session.
- **Behaviour.** A flag opens a session by path or unique id prefix. A
  caller can create a session with a chosen id for automation.
- **Scope.** Interactive and headless.
- **Depends on.** SES-001
- **Acceptance.**
  1. A unique id prefix opens that session; an ambiguous prefix lists
     the matches and exits with status 2.
  2. A caller-chosen id is used when it is unused, and refused otherwise.
- **Verification.** Command test.
- **Stage.** 06 · **Status.** Implemented. `--session` takes an id, a
  unique start of one or the path of a log, and an ambiguous start
  lists the matches and exits 2. `--new-session` uses a chosen id and
  refuses one in use with exit code 2, for `axio` and `axio ask`.
  Evidence: `tests/cli/resume.rs`
  (`a_session_is_named_by_id_unique_prefix_or_path`) and
  `crates/axio-runtime/src/session/tests/history.rs`
  (`an_id_prefix_names_its_sessions`,
  `a_chosen_id_is_used_only_when_it_is_free`). · **Docs.** [Resuming and branching](../architecture.md#resuming-and-branching)

## SES-015 · Session bound to its working directory

- **Need.** Resuming in the wrong folder could apply work to the wrong
  repository.
- **Behaviour.** A session runs in the folder it was created in.
  Resuming from another folder asks first. If the folder is gone, Axio
  offers to continue here or branch.
- **Scope.** Interactive; headless runs fail with a clear message.
- **Depends on.** SES-008
- **Acceptance.**
  1. Resuming from another folder asks before any tool runs.
  2. A headless resume from another folder exits with status 2 and one
     stderr line.
- **Verification.** PTY script; Command test.
- **Stage.** 13 · **Status.** Partially implemented. Both acceptance
  statements hold. `--session` by id, unique prefix or log path reads
  only the log's header before opening it. A session recorded in
  another folder is not locked, repaired, settled or run until the
  user agrees. The question names both folders, says when the recorded
  one no longer exists, and No or Esc leaves the session closed and
  its log byte for byte as it was. `axio ask` exits 2 with one stderr
  line naming both folders. A session continued in another folder
  keeps its recorded folder, so `--continue` there does not find it.
  Branching instead of continuing, when the folder is gone, is not
  offered yet. Evidence: `tests/cli/resume.rs`
  (`a_session_from_another_folder_is_refused_without_changing_anything`)
  and `tests/cli/interactive/resume.rs`
  (`a_session_from_another_folder_asks_before_it_is_opened`). · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-016 · Resume a group of independent sessions

- **Need.** Users running several top-level sessions together may want to
  restore them together.
- **Behaviour.** Resuming one session in a group would restore the rest.
- **Scope.** Independent top-level sessions.
- **Depends on.** SES-013
- **Acceptance.**
  1. Every session in the group resumes in saved order.
  2. A missing member is reported, not skipped silently.
- **Verification.** PTY script.
- **Stage.** 13 · **Status.** Deferred. Delegated agents are sessions that
  resume with their parent (ORC-013); grouping independent sessions has
  no demonstrated need. Revisit with user requests. · **Docs.** [Orchestration](../target-architecture.md#orchestration)

## SES-017 · Run without saving a session

- **Need.** Some runs should leave nothing on disk.
- **Behaviour.** A flag runs a session entirely in memory. Nothing is
  written to the session directory, and the session cannot be resumed.
- **Scope.** Interactive and headless.
- **Depends on.** SES-001
- **Acceptance.**
  1. A run with the flag leaves the session directory byte-for-byte
     unchanged.
  2. The exit line says the session was not saved.
- **Verification.** Command test.
- **Stage.** 06 · **Status.** Planned. The session store writes
  nothing until a session is created
  (`ids_are_checked_and_reading_creates_nothing` in `crates/axio-runtime/src/session/tests.rs`); the flag is a
  later pull request.
  · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-018 · Start a fresh session in place

- **Need.** Users switch tasks without restarting Axio.
- **Behaviour.** A command closes the current session and starts a new
  one in the same process. Earlier output stays in scrollback.
- **Scope.** Interactive mode.
- **Depends on.** SES-001
- **Acceptance.**
  1. The new session has a new id and an empty history.
  2. The previous session remains resumable.
  3. No scrollback is cleared.
- **Verification.** PTY script.
- **Stage.** 06 · **Status.** Implemented. `/new` closes the current
  session as on exit and names how to continue it; the next prompt
  creates a session with a new id and only its own prompts, and the
  earlier turns stay in scrollback. A session that has recorded nothing
  yet is kept (`tests/cli/interactive/commands.rs`
  `new_starts_a_fresh_session_and_the_previous_one_stays_resumable`) ·
  **Docs.** [Sessions in the interface](../interaction.md#sessions-in-the-interface)

## SES-019 · Branch from an earlier prompt

- **Need.** Users want to retry from an earlier point with a different
  instruction.
- **Behaviour.** `/branch` lists earlier messages. Choosing one starts a
  branch just before it, with the message ready to revise. The old branch
  stays resumable. Files change only if you also choose to restore them,
  under the undo rules.
- **Scope.** User messages in the active branch.
- **Depends on.** SES-001, SEC-026
- **Acceptance.**
  1. Branching at the second of three messages and sending an edit sends
     a request with turn 1 and the edit only (interaction scenario 15).
  2. The old branch resumes unchanged.
  3. No file changes unless restoring is chosen.
- **Verification.** Unit test; PTY script (interaction scenario 15).
- **Stage.** 06 · **Status.** Partially implemented: statements 1 and 3
  hold. `/branch` lists the active branch's prompts, and branching at
  the second of three and sending an edit sends turn 1 and the edit
  only, with no file changed (`tests/cli/interactive/resume.rs`
  `branching_sends_the_earlier_turns_and_the_revised_prompt`). The host
  waits for the worker before changing history or accepting another
  submission. A failed read preserves the original branch for retry
  (`a_failed_branch_keeps_the_original_history_and_can_be_retried`).
  On success the editor separates the restored prompt from new input
  and retains both paste bodies and labels
  (`a_confirmed_branch_keeps_both_pastes_and_separates_typeahead`). A branch
  that starts before a compaction is rebuilt from the full log, without
  the summary (`branching_before_a_compaction_rebuilds_the_conversation_from_the_log`;
  `crates/axio-runtime/src/session/tests/history.rs`
  `a_compaction_belongs_to_the_branch_it_was_written_on`). For
  statement 2, the old branch's records stay unchanged and rebuild the
  same history (`crates/axio-runtime/src/session/tests/history.rs`
  `a_branch_follows_an_earlier_record_and_keeps_the_old_one`), but
  resuming continues the newest branch and choosing the old one waits
  for SES-021. A branch keeps what the model had seen of each file at
  its fork point, so an edit that assumes a change made on the old
  branch fails as stale and writes nothing (`tests/cli/interactive/resume.rs`
  `a_branch_keeps_what_the_model_saw_at_its_fork_point`;
  `crates/axio-runtime/src/session/tests/reads.rs`
  `a_branch_holds_what_the_model_saw_at_its_fork_point`). Restoring
  files waits for undo. · **Docs.** [Branching](../interaction.md#sessions-in-the-interface)

## SES-020 · Duplicate the current session

- **Need.** A user may want a separate copy of a session to try another
  approach.
- **Behaviour.** A command would copy the active branch into a new
  session.
- **Scope.** The active branch.
- **Depends on.** SES-019
- **Acceptance.**
  1. The copy has a new id and the same model input.
  2. The original is unchanged.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Deferred. A branch at the latest point
  (SES-050) gives the same result inside one session. Revisit if users
  need separate sessions, for example to export one path. · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-021 · Session tree navigation

- **Need.** After several branches, users need to see and switch between
  them.
- **Behaviour.** A navigator shows the session as a tree of branches,
  with folding, filtering and switching. Switching never deletes a
  branch.
- **Scope.** Branches within one session.
- **Depends on.** SES-019
- **Acceptance.**
  1. Every branch in the log appears in the tree.
  2. Switching to a branch rebuilds the model input from that branch
     only.
  3. Switching changes no file unless restoring is chosen.
- **Verification.** Unit test; PTY script.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-022 · Summaries of abandoned branches

- **Need.** When leaving a branch, what was learnt there could help the
  new one.
- **Behaviour.** Leaving a branch would attach a summary of the abandoned
  path, with files read and changed, at the new position.
- **Scope.** Branch switches.
- **Depends on.** SES-021
- **Acceptance.**
  1. The summary is a visible, removable item.
  2. Its model call is shown and counted.
- **Verification.** Scripted provider fixture.
- **Stage.** 13 · **Status.** Deferred. It adds a model call to every
  switch. Revisit if users repeat lost findings after branching. ·
  **Docs.** [Context](../target-architecture.md#context)

## SES-023 · Labels on session entries

- **Need.** Users want to mark important points in a long session.
- **Behaviour.** Entries can be labelled. Labels are stored as records
  and filter the tree and picker.
- **Scope.** Any entry in the log.
- **Depends on.** SES-021
- **Acceptance.**
  1. A label persists after resume.
  2. Filtering by label shows only labelled entries.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-024 · Hand off to a focused session

- **Need.** A long session may be better continued as a new one that
  carries only what a goal needs.
- **Behaviour.** A command would distil context for a stated goal into a
  new session.
- **Scope.** User-initiated.
- **Depends on.** SES-032
- **Acceptance.**
  1. The new session links to its source.
  2. The distilled context is shown before the first request.
- **Verification.** Scripted provider fixture.
- **Stage.** 13 · **Status.** Deferred. Compaction (SES-032) and context
  edits (CTX-023) cover the need first. Revisit once compaction quality is
  measured. · **Docs.** [Context](../target-architecture.md#context)

## SES-025 · Session titles

- **Need.** Lists of sessions need recognisable names.
- **Behaviour.** A session is titled from its first prompt locally,
  without a model call. It can be renamed by command or flag. An optional
  model-written title is a visible, counted request.
- **Scope.** All sessions.
- **Depends on.** SES-001
- **Acceptance.**
  1. A new session has a title before any model call.
  2. Renaming persists after resume.
  3. A model-written title appears as an activity row with its cost.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 06 · **Status.** Partially implemented. Desktop shows a
  local first-prompt title and optionally remembers a custom name for
  seven days in this project. The [restart trial](../../desktop/tests/window/history.rs)
  checks the name after reopening and reverting to the original.
  CLI renaming, shared session titles and model-written titles remain
  open. · **Docs.** [Sessions in the interface](../interaction.md#sessions-in-the-interface)

## SES-026 · List and search sessions

- **Need.** Users and scripts need to find past sessions.
- **Behaviour.** A command lists sessions for the workspace or all,
  newest first, with text search, paging and JSON output. It reads the
  index and opens no connection.
- **Scope.** Local sessions.
- **Depends on.** SES-051
- **Acceptance.**
  1. Listing reaches first output within the local-command budget of
     20 ms p95 on Linux and macOS.
  2. Search finds a session by a phrase in its prompts.
  3. JSON output is one object per session with documented fields.
- **Verification.** Command test; hosted benchmark.
- **Stage.** 06 · **Status.** Partially implemented: `axio sessions`
  lists the current folder's sessions newest first, with `--search`,
  `--search-stdin`, `--select-stdin`, `--offset`, `--limit` and `--json`.
  It reads the logs offline, omits IDs that need redaction and applies
  the remaining filters before paging. Statements 2 and 3 hold. Statement 1
  has no benchmark yet. Listing every workspace and indexing wait for
  SES-051. Evidence: `tests/cli/sessions.rs`
  (`sessions_lists_this_folders_sessions_newest_first`,
  `sessions_finds_a_phrase_in_any_prompt_of_this_folder`,
  `searches_saved_prompts_by_pipe_without_putting_text_in_process_arguments`,
  `session_pages_skip_only_matching_sessions_in_this_workspace`,
  `session_ids_that_need_redaction_are_omitted_before_paging`,
  `select_saved_sessions_by_fingerprint_is_exact_bounded_and_folder_scoped`,
  `sessions_json_is_one_object_per_session`,
  `sessions_says_when_this_folder_has_none_and_refuses_bad_options`) ·
  **Docs.** [Listing and export](../architecture.md#listing-and-export),
  [Performance targets](../performance.md#targets-for-the-agent)

## SES-027 · List live sessions

- **Need.** Users with several Axio processes want to see which sessions
  are active.
- **Behaviour.** A command would list sessions open in other processes
  with their state and delegated agents.
- **Scope.** Local processes.
- **Depends on.** SES-003
- **Acceptance.**
  1. A session open in another process is listed as live.
  2. A stale lock is not listed as live.
- **Verification.** Command test.
- **Stage.** 13 · **Status.** Deferred. Reporting live state needs the
  optional background service. Revisit with
  [`axio serve`](../target-architecture.md#background-service-and-remote-clients). ·
  **Docs.** [Background service and remote clients](../target-architecture.md#background-service-and-remote-clients)

## SES-028 · Print a session transcript

- **Need.** Users read or pipe a session without resuming it.
- **Behaviour.** A command prints a session's history with control
  characters escaped, as raw records, or only the last turns. A live
  session can be printed read-only.
- **Scope.** Any local session.
- **Depends on.** SES-001, SEC-018
- **Acceptance.**
  1. Control characters in stored text are escaped in the output.
  2. Raw output is valid JSON Lines.
  3. Printing a live session takes no write lock.
- **Verification.** Command test.
- **Stage.** 06 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-029 · Session statistics

- **Need.** Users want to know how large and costly a session was.
- **Behaviour.** A command shows the session file, id, message count,
  tokens and cost from recorded usage.
- **Scope.** Any local session.
- **Depends on.** RUN-040
- **Acceptance.**
  1. Totals equal the sum of recorded usage records.
  2. The command opens no connection.
- **Verification.** Command test.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-030 · Recover a damaged session

- **Need.** A session damaged in the middle should still be usable up to
  the damage.
- **Behaviour.** A command copies a session up to the first bad record
  into a new session and leaves the original unchanged.
- **Scope.** Sessions that SES-002 opens read-only.
- **Depends on.** SES-002
- **Acceptance.**
  1. The new session holds every record before the damage and can be
     resumed.
  2. The original file is byte-for-byte unchanged.
- **Verification.** Unit test with corrupted logs.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-031 · Session integrity checks

- **Need.** Users want to know their stored sessions are sound.
- **Behaviour.** `axio doctor` verifies checksums of recent or all
  sessions and reports orphaned blobs, which it removes only when asked.
- **Scope.** Local session data.
- **Depends on.** SES-002, CFG-016
- **Acceptance.**
  1. A corrupted record is reported with its session and position.
  2. Orphaned blobs are listed and removed only with confirmation.
- **Verification.** Command test.
- **Stage.** 12 · **Status.** Planned · **Docs.** [Diagnostics](../target-architecture.md#diagnostics)

## SES-032 · Structured compaction summary

- **Need.** Long tasks exceed the context window without losing their
  goal and decisions.
- **Behaviour.** Compaction keeps user messages and final answers
  verbatim and replaces other older items with a structured summary of
  goal, constraints, progress and next steps. An append-only ledger of
  rules, facts and decisions carries forward across compactions. The
  summary records the files read with the code facts found, the plan
  and the next step, so a long turn carries on instead of starting
  over.
- **Scope.** Automatic and requested compaction.
- **Depends on.** RUN-039
- **Acceptance.**
  1. After compaction, every user message and final answer is present
     byte for byte in the next request.
  2. Every ledger entry from a previous compaction is present after the
     next one.
  3. The summary has the documented sections.
  4. The summary request carries the newest reasoning whole, within a
     bound, including reasoning kept after the cut.
- **Verification.** Unit test of the projection; scripted provider
  fixture.
- **Stage.** 07 · **Status.** Implemented: statements 1 to 4 hold for
  compaction on request and for automatic compaction, which shares its
  planner and summary. Whether a model carries on from the summary
  rather than exploring again is judged only by live runs. Evidence:
  `crates/axio-core/src/tests/context.rs`
  `compaction_keeps_every_prompt_and_final_answer_verbatim`,
  `ledger_entries_carry_forward_across_compactions`,
  `a_summary_has_the_documented_sections` and
  `the_summary_request_keeps_the_newest_reasoning_whole`; `tests/cli/interactive.rs`
  `compaction_keeps_prompts_and_answers_and_the_next_request_carries_it`,
  `a_scripted_summary_replaces_the_older_items_with_its_ledger` and
  `a_turn_over_the_threshold_compacts_automatically_and_the_session_goes_on`;
  `tests/cli/compaction.rs`
  `crossing_the_threshold_compacts_before_the_next_request_and_reports_it`
  and `a_long_turn_keeps_its_latest_reads_and_its_plan_across_compaction`.
  Statement 1 also holds after the session is resumed
  (`tests/cli/interactive/resume.rs`
  `a_compacted_session_continues_from_its_summary`) ·
  **Docs.** [Instructions and compaction](../architecture.md#instructions-and-compaction)

## SES-033 · Compact on request

- **Need.** Users sometimes want to compact before a new phase of work.
- **Behaviour.** A command compacts between prompts, with optional
  instructions about what to keep.
- **Scope.** Interactive and protocol hosts.
- **Depends on.** SES-032
- **Acceptance.**
  1. The command produces one compaction record.
  2. Instructions given with the command appear in the summary request.
  3. It is refused while a turn is running, with a reason.
- **Verification.** Scripted provider fixture; PTY script.
- **Stage.** 07 · **Status.** Implemented: `/compact` in the interactive
  session, including a resumed one. A compaction that would not shorten
  the conversation is refused with a reason and records nothing: when
  nothing is older than the entries kept, no summary is requested, and
  a summary no smaller than what it replaces is dropped. Protocol hosts
  gain the command with the protocol. Evidence:
  `tests/cli/interactive.rs`
  `compaction_keeps_prompts_and_answers_and_the_next_request_carries_it`,
  `compact_waits_for_something_to_compact_and_is_refused_mid_turn`,
  `compact_refuses_when_nothing_older_than_the_recent_work_could_go` and
  `compact_refuses_a_summary_no_smaller_than_what_it_replaces`;
  `tests/cli/interactive/resume.rs`
  `a_resumed_session_compacts_before_its_next_prompt` ·
  **Docs.** [Instructions and compaction](../architecture.md#instructions-and-compaction)

## SES-034 · Recent turns kept at safe cut points

- **Need.** The model needs its latest work in full, and a tool call is
  meaningless without its result.
- **Behaviour.** Compaction keeps the newest turns verbatim within a
  budget and never separates a tool call from its result. A single long
  turn is summarised in parts. Automatic compaction's budget grows with
  its threshold, to a quarter of it, so a step of several large reads
  on a large window stays whole.
- **Scope.** All compaction.
- **Depends on.** SES-032
- **Acceptance.**
  1. No compacted request contains a tool call without its result or a
     result without its call.
  2. The newest turns within the budget are unchanged.
  3. A single turn larger than the budget is compacted in parts.
  4. On a large window, automatic compaction keeps the latest step of
     several large reads verbatim.
- **Verification.** Unit test of the cut planner; scripted provider
  fixture.
- **Stage.** 07 · **Status.** Implemented. Evidence:
  `crates/axio-core/src/tests/context.rs`
  `no_cut_separates_a_call_from_its_result`,
  `the_newest_turns_within_the_budget_stay_unchanged`,
  `nothing_older_than_the_kept_window_means_nothing_to_compact` and
  `a_turn_larger_than_the_budget_is_compacted_in_parts`;
  `tests/cli/compaction.rs`
  `a_long_turn_keeps_its_latest_reads_and_its_plan_across_compaction` ·
  **Docs.** [Instructions and compaction](../architecture.md#instructions-and-compaction)

## SES-035 · Compaction that keeps history

- **Need.** Compaction must not destroy the record of what happened.
- **Behaviour.** Compaction appends a checkpoint record with its boundary
  and token counts. Earlier records stay in the log for export, branching
  and accounting.
- **Scope.** All compaction.
- **Depends on.** SES-032
- **Acceptance.**
  1. Every record before a compaction is still in the log afterwards.
  2. The checkpoint names its boundary and token counts before and after.
- **Verification.** Unit test.
- **Stage.** 07 · **Status.** Implemented. A checkpoint applies only to
  the branch it was written on, so a branch that starts before it is
  rebuilt from the earlier records in full. Evidence:
  `crates/axio-runtime/src/session/tests.rs`
  `a_compaction_checkpoint_keeps_every_earlier_record`;
  `crates/axio-runtime/src/session/tests/history.rs`
  `a_compaction_belongs_to_the_branch_it_was_written_on`;
  `tests/cli/interactive.rs`
  `compaction_keeps_prompts_and_answers_and_the_next_request_carries_it`;
  `tests/cli/interactive/resume.rs`
  `branching_before_a_compaction_rebuilds_the_conversation_from_the_log` ·
  **Docs.** [Instructions and compaction](../architecture.md#instructions-and-compaction)

## SES-036 · Retrievable compacted records

- **Need.** After compaction, the model sometimes needs an exact detail
  that the summary dropped.
- **Behaviour.** Every compacted turn, tool call and earlier summary
  stays addressable. The model can open one by handle or search them by
  phrase.
- **Scope.** The active branch.
- **Depends on.** SES-035
- **Acceptance.**
  1. A tool result compacted away can be read back in full by handle.
  2. A phrase search returns the compacted records that contain it.
- **Verification.** Scripted provider fixture.
- **Stage.** 08 · **Status.** Planned · **Docs.** [Context](../target-architecture.md#context)

## SES-037 · Summary claim checks

- **Need.** A summary can state things that never happened.
- **Behaviour.** Each claim in a summary would be checked against
  recorded turns and tool calls, and claims without support marked for
  re-checking.
- **Scope.** Compaction summaries.
- **Depends on.** SES-032
- **Acceptance.**
  1. A planted unsupported claim is marked.
  2. Supported claims link to their records.
- **Verification.** Scripted provider fixture.
- **Stage.** 14 · **Status.** Research required. Open question: can
  claims be linked to records cheaply and reliably, without a second
  model call per compaction? · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## SES-038 · Compaction model choice

- **Need.** A cheaper or larger-context model may write summaries better.
- **Behaviour.** The model that writes summaries is configurable. If it
  fails, Axio retries with another model only when the user configured
  one, and shows that it did.
- **Scope.** All compaction. No silent fallback.
- **Depends on.** SES-032, PRV-015
- **Acceptance.**
  1. A configured summary model is used for compaction requests.
  2. Without a configured second model, a failed summary is reported and
     nothing else is tried.
- **Verification.** Scripted provider fixture.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## SES-039 · Provider-native compaction

- **Need.** Some providers can compact on their side.
- **Behaviour.** An opaque compaction block from the provider would be
  stored and replayed only to that model, with a local summary as
  fallback.
- **Scope.** Providers that offer it.
- **Depends on.** SES-032
- **Acceptance.**
  1. The opaque block is sent only to the model that produced it.
  2. Switching model uses the local summary.
- **Verification.** Scripted provider fixture.
- **Stage.** 13 · **Status.** Deferred. Opaque blocks cannot be inspected
  or retrieved, which works against readable sessions. Revisit if local
  compaction proves much worse on a provider Axio supports. ·
  **Docs.** [Context](../target-architecture.md#context)

## SES-040 · Compaction progress

- **Need.** Users should know why Axio is busy during compaction.
- **Behaviour.** Compaction shows as an activity row with elapsed time
  and its cost. Turn timers exclude compaction time.
- **Scope.** Automatic and requested compaction.
- **Depends on.** SES-032, TUI-044
- **Acceptance.**
  1. A compaction shows one running row and one done row with tokens and
     cost.
  2. A turn's reported time excludes the compaction.
- **Verification.** Scripted provider fixture; replay.
- **Stage.** 07 · **Status.** Partially implemented: requested and
  automatic compaction each show one running row and one done row with
  the items replaced, estimated tokens before and after, the tokens the
  summary request used, their estimated cost and the elapsed time, or
  why nothing was compacted (statement 1). Turns have no timer yet
  (statement 2). Evidence: `tests/cli/interactive.rs`
  `compaction_keeps_prompts_and_answers_and_the_next_request_carries_it`,
  `compact_refuses_a_summary_no_smaller_than_what_it_replaces` and
  `a_turn_over_the_threshold_compacts_automatically_and_the_session_goes_on` ·
  **Docs.** [Activity rows](../interaction.md#showing-work)

## SES-041 · Append-only context edits

- **Need.** A failed attempt or a huge output should be removable from
  the model's view without rewriting history.
- **Behaviour.** A later record can omit or replace an earlier item's
  model-visible content. The projection applies these edits; the
  original records stay in the log.
- **Scope.** User and engine edits.
- **Depends on.** SES-001
- **Acceptance.**
  1. After an omit edit, the next request does not contain the item.
  2. The original item is still in the log and in exports.
  3. Branching before the edit restores the item.
- **Verification.** Unit test of the projection.
- **Stage.** 08 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-042 · Prompt and tools recorded in the session

- **Need.** Replays and audits must show exactly what the model received.
- **Behaviour.** System prompt sections, tool declarations, model and
  effort are recorded at start, and later changes are recorded as
  records. The model input is rebuilt from the log.
- **Scope.** All sessions.
- **Depends on.** SES-001, CTX-013
- **Acceptance.**
  1. The request rebuilt from the log is byte-identical to the request
     that was sent.
  2. A mid-session tool change is recorded as one record.
- **Verification.** Scripted provider fixture.
- **Stage.** 06 · **Status.** Partially implemented. The first prompt
  and changes record the qualified model. The prompt suffix records the
  exact change note for replay. See
  `a_model_change_belongs_to_the_prompt_on_its_branch`. Replay of all
  system instructions and tool declarations remains planned. · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-043 · Stable provider session identity

- **Need.** Some providers route repeated requests to the same cache when
  they share an identifier.
- **Behaviour.** Each session keeps a random identifier, sent only to
  providers that use it for caching, across retries, compaction and model
  changes within that provider.
- **Scope.** Providers with session affinity. The identifier carries no
  user or machine information.
- **Depends on.** CTX-015
- **Acceptance.**
  1. Every request in a session to such a provider carries the same
     identifier.
  2. Providers that do not use it receive none.
- **Verification.** Scripted provider fixture.
- **Stage.** 08 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## SES-044 · Readable transcript export

- **Need.** Users share or archive what happened in a session.
- **Behaviour.** A session exports as Markdown, optionally with full tool
  inputs and outputs. Credentials are redacted.
- **Scope.** Markdown. Not included yet: a self-contained HTML page.
- **Depends on.** SES-001, SEC-019
- **Acceptance.**
  1. The export contains every user message and reply in order.
  2. A synthetic credential in tool output is redacted.
  3. Exporting opens no connection.
- **Verification.** Command test.
- **Stage.** 06 · **Status.** Partially implemented:
  `axio sessions export` writes a session's active branch as Markdown,
  chosen by id or `--latest`, to stdout or a new file, with `--full`
  for tool inputs and outputs. The `--json` form writes redacted parts
  with explicit message roles to stdout for the current folder only.
  With an exact ID, `--page N` bounds the response, `--snapshot` checks
  continuity and `--with-recall` includes recent whole questions.
  With a snapshot, `--page all` streams ordered pages as JSON lines.
  Statements 1 to 3 hold. Evidence: `tests/cli/sessions.rs`
  (`export_writes_the_active_branch_as_markdown_without_internals`,
  `structured_export_preserves_roles_and_excludes_private_records`,
  `transcript_pages_are_bounded_searchable_and_bound_to_an_exact_snapshot`,
  `transcript_pages_split_oversize_replies_after_redaction_on_character_boundaries`,
  `paged_recall_is_explicit_bounded_and_omits_replies_and_hidden_records`,
  `session_output_omits_saved_keys_and_custom_endpoint_values`,
  `a_full_export_shows_calls_with_credentials_redacted`,
  `export_chooses_the_latest_session_here_or_refuses`,
  `export_to_a_file_never_replaces_one`) and `src/redact/tests.rs` ·
  **Docs.** [Listing and export](../architecture.md#listing-and-export),
  [Roadmap 06](../roadmap.md#06--sessions)

## SES-045 · Raw export and import

- **Need.** Users move sessions between machines or keep backups.
- **Behaviour.** A session exports as its raw log with its blobs, and an
  import keeps its id and records its original working directory.
- **Scope.** Axio's own format.
- **Depends on.** SES-005, SES-006
- **Acceptance.**
  1. Export then import reproduces the same records and blobs.
  2. Importing a session whose id exists is refused unless renamed.
- **Verification.** Command test.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-046 · Share a session by link

- **Need.** Users sometimes want to show a session to someone else.
- **Behaviour.** A command would upload a session to a chosen service and
  return a link, after a preview and redaction.
- **Scope.** Explicit, user-chosen destinations.
- **Depends on.** SES-044
- **Acceptance.**
  1. Nothing is uploaded without a preview and confirmation.
  2. The destination is named before upload.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred. Axio has no hosted services by
  default, and they are [deliberately later](../vision.md#deliberately-later).
  Export (SES-044) covers sharing for now. Revisit with its own privacy
  design and a concrete need. · **Docs.** [Deliberately later](../vision.md#deliberately-later)

## SES-047 · Read sessions written by other tools

- **Need.** Users moving to Axio may want to browse old sessions.
- **Behaviour.** Axio would read session files written by other agents.
- **Scope.** Browsing only.
- **Depends on.** —
- **Acceptance.**
  1. Imported sessions open read-only.
  2. Source files are never modified.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Deferred. The [sessions stage](../roadmap.md#06--sessions)
  excludes import from other tools, whose formats change without notice.
  Revisit with user demand. · **Docs.** [Roadmap 06](../roadmap.md#06--sessions)

## SES-048 · What changed since you left

- **Need.** Coming back to a session, users need to know its state
  without rereading it.
- **Behaviour.** A resumed session shows the last request, the folded
  answer and a summary: how the session ended, naming any interrupted
  step that will not rerun; unreviewed changes; files changed outside
  Axio, found by comparing hashes in the change ledger; new commits;
  checks and whether files changed after them; and pending approvals.
- **Scope.** Interactive resume; headless resume reports the same facts
  as events.
- **Depends on.** SES-001, TOOL-010
- **Acceptance.**
  1. After a kill during a tool, the summary names that step as
     interrupted and not rerun (interaction scenario 13).
  2. A file edited outside Axio since its last write is listed.
  3. A new commit since the session ended is listed.
- **Verification.** PTY script; Command test; unit test.
- **Stage.** 06 · **Status.** Partially implemented: statements 1 and 2 hold.
  A resumed interactive session shows the last request, the folded
  answer, how the session ended and each call that may have partly run,
  saying it was not run again (`tests/cli/interactive/resume.rs`
  `a_resumed_session_names_a_call_that_may_have_partly_run`), even when
  a compaction has since replaced the call
  (`crates/axio-runtime/src/session/tests/history.rs`
  `calls_that_may_have_partly_run_are_reported_after_a_compaction`). It
  also summarises active file-tool changes from the session, files edited
  or removed outside Axio since Axio wrote them, and untracked files
  changed by shell commands (`crates/axio-runtime/src/session/tests/undo.rs`
  `resume_file_summary_reports_intact_external_and_command_changes`,
  `tests/cli/interactive/undo.rs`
  `undo_survives_resume_and_resume_summarises_changed_and_externally_edited_files`).
  `axio ask` writes one stderr line per interrupted call and for files
  changed outside Axio, and emits a `resume.files` JSON event when the
  resumed branch has recorded changes (`tests/cli/resume.rs`
  `continuing_after_a_kill_never_runs_the_interrupted_command_again`,
  `ask_records_file_and_command_changes_and_continue_summarises_external_edits`),
  on Windows too (`tests/cli/scenario.rs`
  `a_bug_is_found_fixed_and_tested_across_an_interruption`). After
  Ctrl+C stopped a turn during a command, the resumed session says the
  last turn was stopped and names the command
  (`tests/cli/interactive/scenario.rs`
  `a_bug_is_fixed_with_approvals_across_ctrl_c_and_continue`).
  New commits (statement 3), checks and pending approvals are not
  summarised yet. · **Docs.** [What changed since you left](../interaction.md#sessions-in-the-interface)

## SES-049 · Pending requests survive a restart

- **Need.** An approval or question left open when Axio exits should not
  be lost or answered by accident.
- **Behaviour.** Pending approvals and questions are saved with the
  session. On resume they are checked again: one whose action or files
  changed is withdrawn with a reason; the rest are shown again.
- **Scope.** Approvals and questions from every agent.
- **Depends on.** SES-001, SEC-001, TOOL-026
- **Acceptance.**
  1. An approval pending at exit is shown again after resume.
  2. If its file changed meanwhile, it is withdrawn and nothing is
     written.
  3. No pending request is answered during resume.
- **Verification.** Unit test; PTY script.
- **Stage.** 07 · **Status.** Planned · **Docs.** [No accidental answers](../interaction.md#review-and-permission)

## SES-050 · Branch a running session at a clean cut

- **Need.** Branching a session that is mid-turn must not leave a
  half-finished turn in the new branch.
- **Behaviour.** A branch starts either at a user-message boundary, or at
  the current point as if interrupted now, with an interruption marker.
  A branch never contains a tool call without a result or a marker.
- **Scope.** Interactive and protocol hosts.
- **Depends on.** SES-019
- **Acceptance.**
  1. Branching during a running tool produces a branch whose last record
     is an interruption marker.
  2. The branch's first request contains no unpaired tool call.
  3. The running turn in the original branch is unaffected.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 06 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-051 · Rebuildable session index

- **Need.** Listing and search must be fast, and an index must never be
  the only copy of anything.
- **Behaviour.** Session lists and search use a cache built from the
  logs. Deleting it loses nothing; Axio rebuilds it on next use.
- **Scope.** Titles, workspaces, times, labels and search text.
- **Depends on.** SES-001
- **Acceptance.**
  1. Deleting the index and listing again gives the same result.
  2. A session written while the index was missing appears after
     rebuild.
  3. A corrupt index is discarded and rebuilt, not trusted.
- **Verification.** Unit test; Command test.
- **Stage.** 06 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-052 · Compress inactive session logs

- **Need.** Old sessions take disk space.
- **Behaviour.** Logs not opened for a while would be compressed and
  decompressed transparently on open.
- **Scope.** Closed sessions only.
- **Depends on.** SES-001
- **Acceptance.**
  1. A compressed session opens with the same records.
  2. Compression never touches a session with a live writer.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Research required. Open question: is the
  saving worth a compression dependency in the size ledger, and does a
  standard format keep logs readable without Axio? · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SES-053 · Replay a recorded session as a regression test

- **Need.** Changes to prompts, edit formats or compaction can make past
  tasks fail, and synthetic tests miss real cases.
- **Behaviour.** A recorded session, with its provider stream and tool
  input and output, replays a chosen turn deterministically against the
  current build. Personal content can be anonymised before a session
  becomes a test.
- **Scope.** Sessions the user chooses to convert. Nothing is uploaded.
- **Depends on.** SES-042, OPS-007
- **Acceptance.**
  1. Replaying an unchanged build reproduces the recorded requests byte
     for byte.
  2. A changed system prompt shows as a difference in the first request.
  3. Anonymisation removes synthetic names, paths and credentials from
     the fixture.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 14 · **Status.** Planned · **Docs.** [Roadmap 14](../roadmap.md#14--beyond)

## SES-054 · Sync sessions between machines

- **Need.** A task started on one machine could continue on another.
- **Behaviour.** Sessions would sync between the user's own machines,
  end-to-end encrypted and content-addressed, without a hosted Axio
  service.
- **Scope.** The user's own devices.
- **Depends on.** SES-045
- **Acceptance.**
  1. A synced session resumes on the second machine with the same
     records.
  2. Nothing readable leaves either machine.
- **Verification.** Unit test; manual check.
- **Stage.** 14 · **Status.** Research required. Open question: can sync
  work without a hosted relay, and how do two writers on different
  machines respect the single-writer rule? · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)
