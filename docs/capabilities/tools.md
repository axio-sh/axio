# Tools

The built-in actions the model can take: reading, writing and editing
files, searching, running commands, fetching from the web, asking the
user and keeping a task list. Every tool sits in one registry and passes
through the same validation, permission gate, output budget and event
reporting, as set out under [Tools](../target-architecture.md#tools) in
the target architecture.

| ID | Capability | Core | Stage | Status |
| --- | --- | :---: | --- | --- |
| TOOL-001 | Read files with line ranges | ✓ | 04 | Implemented |
| TOOL-002 | Read image files for vision |  | 08 | Planned |
| TOOL-003 | Image normalisation for models |  | 08 | Planned |
| TOOL-004 | List directory contents |  | 13 | Deferred |
| TOOL-005 | Write whole files | ✓ | 04 | Partially implemented |
| TOOL-006 | Exact text replacement edit | ✓ | 04 | Implemented |
| TOOL-007 | Tolerant edit matching |  | 13 | Planned |
| TOOL-008 | Line-ending and byte-order mark preservation | ✓ | 04 | Implemented |
| TOOL-009 | Edit results with diffs | ✓ | 04 | Partially implemented |
| TOOL-010 | Read-before-write freshness check |  | 04 | Implemented |
| TOOL-011 | File search by glob | ✓ | 04 | Implemented |
| TOOL-012 | Search file contents | ✓ | 04 | Implemented |
| TOOL-013 | Automatic search-binary provisioning |  | 13 | Deferred |
| TOOL-014 | Shell command execution | ✓ | 04 | Implemented |
| TOOL-015 | Shell timeouts and process-group kill | ✓ | 04 | Implemented |
| TOOL-016 | Background and long-running processes | ✓ | 07 | Partially implemented |
| TOOL-017 | Notices for silent long commands |  | 13 | Planned |
| TOOL-018 | Steering backgrounds a running command |  | 13 | Deferred |
| TOOL-019 | Agent-driven interactive terminals |  | 13 | Planned |
| TOOL-020 | Shell profile handling |  | 04 | Planned |
| TOOL-021 | Agent markers in the child environment |  | 04 | Partially implemented |
| TOOL-022 | PowerShell tool for Windows |  | 13 | Planned |
| TOOL-023 | Command rewrite before spawn |  | 10 | Planned |
| TOOL-024 | Search the web |  | 09 | Planned |
| TOOL-025 | Fetch a URL as Markdown |  | 09 | Planned |
| TOOL-026 | Questions to the user |  | 07 | Planned |
| TOOL-027 | Task list |  | 13 | Implemented |
| TOOL-028 | Choose enabled tools |  | 13 | Planned |
| TOOL-029 | On-demand tool discovery |  | 10 | Planned |
| TOOL-030 | Strict schema tool calls |  | 13 | Deferred |
| TOOL-031 | Grammar-constrained tool arguments |  | 13 | Deferred |
| TOOL-032 | Stable tool names for hooks |  | 10 | Planned |
| TOOL-033 | Scripted tool orchestration |  | 14 | Deferred |
| TOOL-034 | Replayable tool scripts |  | 14 | Deferred |
| TOOL-035 | Tools on a remote machine or sandbox |  | 14 | Deferred |
| TOOL-036 | Monitor and scheduled commands |  | 14 | Deferred |
| TOOL-037 | Hardened read-only git calls |  | 06 | Planned |
| TOOL-038 | Draft pull requests and issues |  | 14 | Deferred |
| TOOL-039 | Symbol-anchored edits |  | 13 | Research required |
| TOOL-040 | Edit format chosen per model |  | 13 | Planned |
| TOOL-041 | Diagnostics after edits |  | 13 | Planned |
| TOOL-042 | Parse-regression check after edits |  | 13 | Planned |
| TOOL-043 | Ranked repository map |  | 14 | Research required |
| TOOL-044 | Bounded check loop after edits |  | 14 | Planned |
| TOOL-045 | Typed edit failures |  | 04 | Partially implemented |
| TOOL-046 | Edit-format selection from local evidence |  | 14 | Research required |
| TOOL-047 | Pre-checked diffs |  | 14 | Research required |

## TOOL-001 · Read files with line ranges

- **Need.** The model must read source files without flooding its
  context or the user's terminal.
- **Behaviour.** Reads a text file from a given line, numbers each line
  and stops at a line and byte budget. A truncated result says how many
  lines remain and how to read the next range. Binary files are refused
  with their size and type.
- **Scope.** Text files inside the containment policy. Not included:
  images (TOOL-002) and directory listings.
- **Depends on.** RUN-001, RUN-018, SEC-004
- **Acceptance.**
  1. Reading lines 10 to 40 of a 100-line file returns exactly those
     lines, numbered from 10.
  2. A file over the line or byte cap returns the head within the cap,
     the count of remaining lines and the offset to continue from.
  3. A file with NUL bytes or an invalid encoding is refused as binary
     and no content reaches the model.
  4. A read outside the workspace passes the permission gate before
     the file is opened.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Implemented at `b5c325a`. Both hosts
  check permissions before opening a file. An outside read needs
  approval by default. See `tests/cli.rs`
  (`reads_outside_ask_and_version_control_internals_stay_protected`)
  and `crates/axio-core/src/tests/permission.rs`
  (`defaults_allow_reads_inside_the_workspace_and_ask_for_the_rest`).
  Reads stop at 2,000 lines or 64 KiB and give a continuation hint.
  Evidence for statements 1 to 3 in
  `crates/axio-runtime/src/files/tests.rs`
  `a_read_returns_exactly_the_requested_lines_numbered_from_the_offset`,
  `a_long_file_stops_at_the_line_cap_with_a_hint_to_continue`,
  `wide_lines_stop_at_the_byte_cap_and_a_huge_line_is_shortened`,
  `binary_and_invalid_text_are_refused_without_content` and
  `a_scripted_turn_reads_then_edits_a_file` · **Docs.**
  [Tools](../target-architecture.md#tools)

## TOOL-002 · Read image files for vision

- **Need.** Screenshots and diagrams in a repository are part of some
  tasks.
- **Behaviour.** Reading a PNG, JPEG, GIF or WebP file returns the image
  to a model that accepts image input. For a model without image input,
  the call fails with a message naming the limitation.
- **Scope.** Common raster formats. Not included: PDF or vector
  rendering.
- **Depends on.** TOOL-001, TOOL-003, PRV-001
- **Acceptance.**
  1. A PNG read with an image-capable model produces an image content
     block in the next request.
  2. The same read with a text-only model returns an error that names
     the model and sends no image bytes.
  3. A file whose content does not match its extension is refused.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Planned · **Docs.** [08 · Providers and context](../roadmap.md#08--providers-and-context)

## TOOL-003 · Image normalisation for models

- **Need.** Large images waste tokens and some providers reject them.
- **Behaviour.** Images from files, attachments and tool results are
  resized and re-encoded to fit the model's pixel and byte limits. A
  setting blocks images from reaching any model.
- **Scope.** Downscaling and re-encoding only. Not included: cropping or
  image editing.
- **Depends on.** TOOL-002, PRV-001
- **Acceptance.**
  1. An image above the model's pixel limit is downscaled with its
     aspect ratio kept, and the result is within the limit.
  2. An image above the byte limit after resizing is refused with its
     size, and nothing is sent.
  3. With images blocked, no request contains image bytes and the tool
     result says why.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## TOOL-004 · List directory contents

- **Need.** The model sometimes needs to see what a folder holds.
- **Behaviour.** Not planned as a separate tool. Glob search (TOOL-011)
  and read-only shell commands already list folders within budgets.
- **Scope.** —
- **Depends on.** TOOL-011
- **Acceptance.**
  1. Reconsider when scripted fixtures or edit benchmarks show models
     failing tasks for lack of a bounded listing tool.
- **Verification.** Manual check
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Tools](../target-architecture.md#tools)

## TOOL-005 · Write whole files

- **Need.** New files and small rewrites are simplest as complete
  content.
- **Behaviour.** Creates or replaces a file with complete content,
  creating parent folders. The write goes to a temporary file in the
  same folder and is renamed into place. Writes to the same canonical
  path run one at a time. The change ledger records hashes before and
  after.
- **Scope.** Files inside writable roots. Not included: following
  symbolic links, or writing through a hard-linked file.
- **Depends on.** RUN-009, SEC-008, TOOL-010
- **Acceptance.**
  1. A write interrupted at any point leaves either the old content or
     the new content, never a mix, and no temporary file.
  2. A write whose target is a symbolic link or a file with more than
     one hard link is refused and nothing changes.
  3. Content above the size limit is refused before any byte is
     written.
  4. Two concurrent writes to the same path apply in call order.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Partially implemented: statements 2 to 4
  hold for the `write_file` tool, with hard links detected on Linux,
  macOS and Windows. Statement 1 holds for every failure the tool sees, which removes its
  temporary file, but a killed process can leave one behind. Evidence:
  `crates/axio-runtime/src/files/tests.rs`
  `symbolic_and_hard_links_are_refused_for_changes`,
  `hard_links_are_refused_for_changes_on_every_platform`,
  `content_over_the_limit_is_refused_before_anything_is_written`,
  `a_failure_after_the_temporary_file_is_written_removes_it`,
  `a_write_creates_a_file_and_its_folders_without_a_read` and
  `a_scripted_reply_writes_the_same_file_twice_in_call_order` ·
  **Docs.** [Tools](../target-architecture.md#tools)

## TOOL-006 · Exact text replacement edit

- **Need.** Most edits change a few lines, and the model must be able to
  change exactly those lines.
- **Behaviour.** An edit carries one or more replacements. Each old text
  must match exactly once unless it requests all occurrences with
  `replace_all`. Matches must not overlap. All apply
  together or none do. On a miss, the result gives the closest current
  text and its line numbers.
- **Scope.** Exact matching is the baseline edit format. Not included:
  tolerant matching (TOOL-007) and other formats (TOOL-039, TOOL-040).
- **Depends on.** TOOL-005, TOOL-010, TOOL-045
- **Acceptance.**
  1. Three non-overlapping unique replacements apply in one atomic
     write.
  2. If a replacement misses or has several matches without
     `replace_all`, the file is
     unchanged and the result names that replacement and the reason.
  3. A miss returns the closest current text with its line range.
  4. Overlapping replacements are refused before the file is read for
     writing.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Implemented. Evidence in
  `tests/cli/resume.rs` covers
  `batch_edit_applies_three_replacements_in_one_call`. See also
  `crates/axio-runtime/src/files/tests.rs` for
  `batch_edit_matches_original_bytes_and_previews_one_atomic_change`,
  `batch_edit_refuses_overlap_misses_ambiguity_and_omissions_before_writing`,
  `a_missing_old_text_fails_with_the_closest_current_text` and
  `several_matches_fail_and_name_their_lines` · **Docs.**
  [Tools](../target-architecture.md#tools)

## TOOL-007 · Tolerant edit matching

- **Need.** Models often get whitespace, quotes or Unicode forms
  slightly wrong, and a bare failure wastes a step.
- **Behaviour.** When exact matching fails, Axio searches a normalised
  view (trailing whitespace, line endings, typographic quotes, Unicode
  normal form). A tolerant match is only a suggestion: Axio returns the
  exact current text, its location and which normalisation matched, and
  writes nothing. The model resubmits an exact edit.
- **Scope.** Suggestions on a miss. Not included: applying an edit from
  a tolerant match.
- **Depends on.** TOOL-006
- **Acceptance.**
  1. An old text that differs from the file only by trailing spaces
     returns a suggestion naming that normalisation, and the file's
     bytes are unchanged.
  2. Resubmitting the suggested text as an exact edit changes only the
     replaced range; every other byte is identical.
  3. Two tolerant candidates produce no suggestion and say the match
     was ambiguous.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## TOOL-008 · Line-ending and byte-order mark preservation

- **Need.** An edit must not rewrite a whole file's line endings or
  encoding marker.
- **Behaviour.** Edits and writes keep a file's byte-order mark and its
  CRLF or LF line endings. Replacement text is converted to the file's
  line ending.
- **Scope.** UTF-8 files with or without a byte-order mark, LF and CRLF.
- **Depends on.** TOOL-006
- **Acceptance.**
  1. Editing one line of a CRLF file leaves every other line's bytes
     unchanged and the new line ends in CRLF.
  2. A file that starts with a UTF-8 byte-order mark keeps it after an
     edit.
  3. Mixed line endings outside the replaced range are left as they
     were.
- **Verification.** Unit test
- **Stage.** 04 · **Status.** Implemented for `edit_file` and
  `write_file`. Evidence: `crates/axio-runtime/src/files/tests.rs`
  `an_edit_keeps_crlf_endings_and_the_byte_order_mark`,
  `mixed_endings_outside_the_replaced_text_are_left_alone` and
  `a_whole_file_write_keeps_endings_and_reports_a_diff` · **Docs.**
  [Tools](../target-architecture.md#tools)

## TOOL-009 · Edit results with diffs

- **Need.** The user and the model must both see what an edit changed.
- **Behaviour.** Each proposed or applied edit produces a unified diff
  with path, counts and line numbers, and the first changed line. The
  diff is computed before writing, so an approval prompt can show it.
- **Scope.** Text files. Binary and very large files show size and hash.
- **Depends on.** TOOL-006
- **Acceptance.**
  1. The diff for a proposed edit equals the difference between the
     file before and after the edit is applied.
  2. The result carries `+N −M` counts and the first changed line
     number.
  3. A binary target shows size and content hash instead of a diff.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Partially implemented: statements 1 and 2
  hold for previews. The result of `edit_file` gives counts and the first
  changed line. A whole-file replacement also gives one hunk with at
  most 80 changed lines. Interactive approval shows the proposed diff as
  numbered rows with its `+N −M` counts before anything is written, and
  applies the edit only if the file still gives the same diff when the
  user approves it. A binary file is refused instead of shown by size and
  hash. Evidence: `crates/axio-runtime/src/files/tests.rs`
  `an_exact_unique_edit_applies_and_reports_a_diff` and
  `a_whole_file_write_keeps_endings_and_reports_a_diff`;
  `src/interactive/wording/tests.rs`
  `diff_rows_number_each_line_and_keep_its_sign`; on Linux and macOS,
  `tests/cli/interactive.rs`
  `an_edit_waits_for_approval_with_its_diff_and_yes_applies_it` and
  `a_file_that_changes_while_its_edit_waits_withdraws_the_approval`,
  and `tests/cli/interactive/scenario.rs`
  `a_bug_is_fixed_with_approvals_across_ctrl_c_and_continue` · **Docs.**
  [Review and permission](../interaction.md#review-and-permission)

## TOOL-010 · Read-before-write freshness check

- **Need.** An edit based on an old read can silently undo someone
  else's change.
- **Behaviour.** The change ledger records the content hash of each file
  the model reads or writes. An edit or write applies only if the file
  still has the content the model last saw. Otherwise it fails with a
  stale-read error and writes nothing.
- **Scope.** File tools. Changes made by shell commands are detected by
  hash on the next edit.
- **Depends on.** —
- **Acceptance.**
  1. A file changed by another process after the model read it is not
     edited, and the result names it as stale.
  2. Writing to a file the model never read is refused unless the file
     does not exist.
  3. After a successful edit, a second edit based on the new content
     applies without another read.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Implemented in the change ledger that
  `read_file`, `edit_file` and `write_file` share. The session log
  records the path and content hash each completed call left in the
  ledger, never the contents, and a continued session restores the
  ledger from it, in `axio ask` and the interactive session alike. An
  unchanged file the model read or wrote before the interruption is
  changed without another read, and one changed since fails as stale
  and writes nothing. A branch restores the ledger as it was at its
  fork point. A log written before these hashes were recorded resumes
  with an empty ledger, so its files must be read again. Evidence:
  `crates/axio-runtime/src/files/tests.rs`
  `a_stale_edit_or_write_leaves_the_file_untouched`,
  `a_change_to_a_file_the_model_has_not_read_is_refused`,
  `a_second_change_applies_without_another_read`,
  `a_change_made_while_writing_is_kept_and_the_temporary_file_removed`,
  `a_scripted_edit_after_the_file_changed_leaves_it_untouched` and
  `a_restored_ledger_guards_changes_as_the_reads_it_holds`;
  `crates/axio-runtime/src/session/tests/reads.rs`
  `an_unchanged_file_is_changed_after_a_resume_without_another_read`,
  `a_file_changed_since_is_stale_after_a_resume_and_left_alone`,
  `a_branch_holds_what_the_model_saw_at_its_fork_point`,
  `an_older_log_resumes_with_nothing_read` and
  `a_call_that_failed_or_was_interrupted_records_no_read`;
  `tests/cli/resume.rs`
  `a_continued_session_edits_what_the_model_saw_unless_it_changed` and
  `an_older_log_continues_with_nothing_read`; `tests/cli/scenario.rs`
  `a_bug_is_found_fixed_and_tested_across_an_interruption`; on Linux
  and macOS, `tests/cli/interactive/scenario.rs`
  `a_bug_is_fixed_with_approvals_across_ctrl_c_and_continue` and
  `tests/cli/interactive/resume.rs`
  `a_branch_keeps_what_the_model_saw_at_its_fork_point` ·
  **Docs.** [Tools](../target-architecture.md#tools),
  [File tools](../architecture.md#file-tools)

## TOOL-011 · File search by glob

- **Need.** The model must find files by name across a repository.
- **Behaviour.** Finds paths by glob, respecting ignore files and
  including hidden files unless ignored. Results are capped and a count
  mode returns only the number of matches. A path that a `read_file` or
  `find_files` deny rule covers is left out, name included.
- **Scope.** Paths inside the readable roots.
- **Depends on.** RUN-018, SEC-004
- **Acceptance.**
  1. A path matched by `.gitignore` is not returned.
  2. A hidden file that is not ignored is returned.
  3. Above the result cap, the result says how many paths were omitted.
  4. The search runs without starting a child process.
  5. With a deny rule for `secret/**`, no search names a file under
     `secret/` or counts it, and the folder is not read.
- **Verification.** Unit test; hosted benchmark
- **Stage.** 04 · **Status.** Implemented, without the hosted
  benchmark: the `find_files` tool in
  `crates/axio-runtime/src/files/find.rs` walks with the shared walker
  in `crates/axio-runtime/src/files/walk.rs`, which applies
  `.gitignore` files and `.git/info/exclude` as Git does and keeps
  hidden files, and both hosts offer it and run it without approval
  inside the workspace. Statements 1 and 2:
  `a_search_skips_what_git_ignores_and_keeps_hidden_files` in
  `crates/axio-runtime/src/files/tests.rs`,
  `the_gitignore_cases_agree_with_git` in
  `crates/axio-runtime/src/files/walk/tests.rs`, whose cases were
  checked with `git check-ignore`, and
  `ask_finds_files_without_approval_or_a_process_and_skips_ignored_ones`
  in `tests/cli/find.rs`. Statement 3:
  `above_the_cap_the_result_says_how_many_were_not_listed` and
  `long_paths_stop_the_list_at_the_byte_cap`. Statement 4: the search is
  in-process code, and the `axio ask` test runs it with an empty `PATH`.
  Statement 5, for `read_file` and `find_files` deny rules from flags and
  settings: `deny_rules_keep_the_paths_they_cover_out_of_every_search`
  in `tests/cli/find.rs`,
  `a_search_never_names_what_a_deny_rule_covers` in
  `tests/cli/interactive/withheld.rs`, and
  `deny_rules_withhold_what_they_cover_and_skip_a_folder_they_cover_whole`,
  `a_link_is_withheld_when_a_read_of_it_would_be_denied` and
  `each_search_honours_its_own_deny_rules_and_those_for_reads` in
  `crates/axio-runtime/src/files/tests.rs`.
  The interactive row is checked by
  `a_search_runs_without_asking_and_says_what_it_found` in
  `tests/cli/interactive/find.rs`. A local measurement is in the pull
  request; no hosted benchmark runs it yet · **Docs.**
  [Tools](../target-architecture.md#tools)

## TOOL-012 · Search file contents

- **Need.** The model must find code by content.
- **Behaviour.** Searches file contents by regular expression or literal
  text, with path and glob filters, case options, context lines and
  match limits. It can return matches, file names or counts. Ignore files
  are respected. A file that a `read_file` or `search_files` deny rule
  covers is never searched or included in match totals. The summary
  reports how many files and folders were withheld without listing
  their names. A deny rule for one search tool does not affect the other.
- **Scope.** Text files inside the readable roots. Runs off the I/O
  thread and stops on cancellation.
- **Depends on.** RUN-018, SEC-004, TOOL-011
- **Acceptance.**
  1. A literal search for a string containing regular-expression
     characters matches it literally.
  2. Results stop at the match limit and report that more exist.
  3. Cancelling a search over 100,000 files stops it within the
     interrupt budget.
  4. Binary files are skipped and counted.
  5. With a `read_file` or `search_files` deny rule for `secret/**`, no
     content search shows a line of a file under `secret/`, names the
     file or counts it as a match. A `search_files` deny rule leaves what
     `find_files` lists unchanged.
- **Verification.** Unit test; hosted benchmark
- **Stage.** 04 · **Status.** Implemented, without the hosted
  benchmark: the `search_files` tool in
  `crates/axio-runtime/src/files/search.rs` reads the files that the
  `find_files` walker (TOOL-011) lists, so it skips what Git ignores,
  and matches them with the
  [content search backend](../decisions.md#25--content-search-backend):
  a literal search uses the standard library and compiles nothing, and
  a regular expression uses `regex-lite`, whose limits the tool's
  description states. Both hosts offer it and run it without approval
  inside the workspace. It runs in the thread that executes tools,
  never the I/O thread; there is no CPU pool yet. Text that is not
  valid UTF-8 is searched with each invalid sequence read as U+FFFD,
  and the result says which matching files `read_file` cannot open. A
  `read_file` ask rule keeps a file's lines unread and counted, while a
  `search_files` ask rule asks before the search runs. Statement 1:
  `a_literal_search_matches_regular_expression_characters_as_written`
  in `crates/axio-runtime/src/files/search/tests.rs` and
  `ask_searches_file_contents_without_approval_or_a_process` in
  `tests/cli/search.rs`, which also runs the search with an empty
  `PATH`. Statement 2:
  `results_stop_at_the_limit_and_say_how_many_more_exist` and
  `long_lists_stop_at_the_byte_cap`. Statement 3:
  `a_cancelled_search_stops_and_says_so` and
  `a_scan_checks_for_cancellation_between_matches_and_blocks_of_text`;
  the ignored `searching_a_hundred_thousand_files` measured a median of
  0.02 ms from cancelling to return on one macOS machine, against the
  100 ms budget. Statement 4: `binary_files_are_skipped_and_counted`.
  Statement 5: `deny_rules_keep_what_they_cover_out_of_matches_counts_and_totals`
  and `a_link_is_withheld_when_a_read_of_its_target_would_be_denied`,
  `each_search_honours_its_own_deny_rules_and_those_for_reads` in
  `crates/axio-runtime/src/files/tests.rs`, and
  `deny_rules_keep_the_files_they_cover_out_of_every_search` in
  `tests/cli/search.rs` and
  `deny_rules_keep_the_paths_they_cover_out_of_every_search` in
  `tests/cli/find.rs`, which check each rule from the command line. Case, context, cut lines and encodings:
  `ignore_case_folds_ascii_letters_in_both_modes`,
  `context_lines_surround_matches_without_repeating_or_hiding_one`,
  `long_lines_are_cut_around_the_match` and
  `text_that_is_not_utf8_is_searched_with_replacement_characters`.
  The interactive row is checked by
  `a_content_search_runs_without_asking_and_says_what_it_found` in
  `tests/cli/interactive/search.rs`. A local measurement is in the pull
  request; no hosted benchmark runs it yet · **Docs.**
  [Execution model](../target-architecture.md#execution-model),
  [Content search](../architecture.md#content-search)

## TOOL-013 · Automatic search-binary provisioning

- **Need.** Some tools depend on external search programs.
- **Behaviour.** Not planned. Axio's search is built in and starts no
  process, so nothing needs downloading. Downloading executables at run
  time would bypass signed distribution.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider only if a required capability cannot be built in and
     the download can be verified against a signature.
- **Verification.** Manual check
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Distribution](../target-architecture.md#distribution)

## TOOL-014 · Shell command execution

- **Need.** Builds, tests and other project commands are part of most
  tasks.
- **Behaviour.** Runs a command through the process door in the session
  directory. Combined output returns with a head and tail within the
  output budget. The full output is stored as a session blob with a
  handle the model can read in ranges.
- **Scope.** One command at a time unless policy declares it read-only.
  On Unix the command runs with `/bin/bash -c` where bash is installed,
  because models write bash syntax, and `/bin/sh -c` elsewhere. On
  Windows it runs with the default command interpreter that `ComSpec`
  names, as `cmd.exe /d /s /c "…"`, until TOOL-022 adds PowerShell.
  Neither reads startup files; TOOL-020 adds the login environment.
- **Depends on.** RUN-001, RUN-018, SEC-023
- **Acceptance.**
  1. A command's exit status, duration and output are in the result.
  2. Output over the budget returns its head and tail and a handle that
     reads the omitted middle.
  3. Added overhead per command is at most 60 ms median, measured
     without containment.
  4. The command starts in the session's working directory.
- **Verification.** Unit test; scripted provider fixture; hosted
  benchmark
- **Stage.** 04 · **Status.** Implemented: statements 1, 2 and 4
  hold, and statement 3 holds in a test on each CI platform. The tool in
  `crates/axio-runtime/src/shell` runs through `Turn::run_steps` and
  returns the exit code, signal, timeout or cancellation, the elapsed
  time and the output's head and tail with a hint on what was cut. When
  the host gives it the session's saved output, as both hosts do, a cut
  result names a handle to the whole output, which `read_output` reads
  by line range or searches (RUN-018). The saved copy is a file of the
  session, not yet a content-addressed blob (SES-005). `axio ask`
  offers the tool behind its approval rules (`tests/cli.rs`
  `ask_runs_a_task_that_its_rules_allow`). Evidence:
  `crates/axio-runtime/tests/children/shell.rs`
  `a_turn_sees_the_exit_status_duration_and_output`,
  `commands_start_in_the_session_directory`,
  `long_output_keeps_its_start_and_end_with_a_hint`,
  `cut_output_is_saved_whole_behind_a_handle` and
  `shell_overhead_stays_within_budget`; `tests/cli/outputs.rs`
  `cut_output_is_read_back_by_range_and_search_and_after_a_resume` ·
  **Docs.** [Targets for the agent](../performance.md#targets-for-the-agent),
  [Process door and shell tool](../architecture.md#process-door-and-shell-tool)

## TOOL-015 · Shell timeouts and process-group kill

- **Need.** A hung command must not hold the agent or leave processes
  behind.
- **Behaviour.** Commands have a default timeout that a call can change
  within limits. On timeout or cancellation, the whole process group
  is signalled, then killed if it has not exited after 3 seconds. On
  Windows the job object is terminated at once, because a process tree
  without a shared console cannot receive a request to stop. The result
  says what happened. If Axio dies first, however it dies, its commands
  still end: on Unix a watcher process ends each group the same way,
  and on Windows the system closes the job, which kills the tree.
- **Scope.** Every process started through the process door.
- **Depends on.** TOOL-014, RUN-026
- **Acceptance.**
  1. A command that exceeds its timeout is stopped, and the result says
     `timed out` with its elapsed time and output so far.
  2. After cancelling `sleep 30` that started two children, no process
     from its group is alive 3 seconds later.
  3. Every cooperating child is reaped within 500 ms of the interrupt.
  4. After Axio is killed with SIGKILL while `sleep 30` and a child it
     started run, no process from its group is alive 3 seconds later.
- **Verification.** Unit test; scripted provider fixture; PTY script
- **Stage.** 04 · **Status.** Implemented, without the PTY script: the
  process door in `crates/axio-runtime/src/process` gives every child a
  process group (a job object on Windows) and ends it after a timeout,
  a cancellation, a normal exit and shutdown. On Unix a watcher ends
  the groups when the process that started them is killed or exits
  without shutting down; statement 4 holds there, and on Windows
  through the job object, which no test kills Axio to show. The tests
  build each tree from a shell, a background process and a foreground
  one, and check that every process is gone. Evidence:
  `crates/axio-runtime/tests/children/door.rs`
  `a_timeout_stops_the_whole_tree_and_says_so`,
  `cancelling_returns_at_once_and_ends_the_whole_tree`,
  `a_tree_that_ignores_the_request_to_stop_is_killed_after_the_grace`
  (Unix), `a_killed_tree_is_gone_once_its_cleanup_is_done`,
  `processes_left_in_the_background_end_with_the_command` and
  `shutdown_ends_what_a_cancelled_call_left_running`;
  `crates/axio-runtime/tests/children/shell.rs`
  `a_timeout_out_of_bounds_is_refused_and_one_within_applies` and
  `cancelling_the_turn_stops_the_command_and_its_tree`;
  `crates/axio-runtime/tests/children/watcher.rs` (Unix)
  `killing_the_host_ends_the_commands_it_started`,
  `a_tree_that_ignores_the_request_to_stop_is_killed_after_the_grace`,
  `the_watcher_outlasts_the_signals_that_end_its_host`,
  `a_host_that_exits_without_shutting_down_leaves_nothing_running` and
  `the_watcher_leaves_once_the_commands_end`; `tests/cli.rs`
  `killing_ask_ends_the_command_tree_it_started` (Unix) ·
  **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation),
  [Process door and shell tool](../architecture.md#process-door-and-shell-tool)

## TOOL-016 · Background and long-running processes

- **Need.** Development servers and watchers must keep running while the
  agent continues.
- **Behaviour.** A command can start as a background session. The model
  can read its new output, write to its input, stop it and is told when
  it exits. Background sessions belong to the session scope and stop
  when it closes.
- **Scope.** Background sessions owned by the current session. Not
  included: processes that outlive Axio. Through the process door,
  background sessions end even when Axio is killed (TOOL-015).
- **Depends on.** TOOL-014, TOOL-015
- **Acceptance.**
  1. A background command's new output since the last poll is returned
     without repeating earlier output.
  2. Writing a line to a background command's input reaches the
     process.
  3. The model receives a notice with the exit status when the process
     exits.
  4. Closing the session leaves no background process running.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 07 · **Status.** Partially implemented: `shell` with
  `background` starts a command through the process door and names a
  handle such as `bg-1`, and the `process` tool polls, writes to and
  stops it by handle, under the shell's rules; writing input needs
  approval by default, and a `process` rule takes no pattern. A session
  numbers handles across its runs and branches, so a continued session
  never names a new command by a handle it gave before. Statements 1,
  2 and 4 hold. Statement 3 holds
  once the model makes another call: the notice follows the next result
  of any tool, and a command that ends after the turn's last call is
  announced only at the next call, not before the model's next request.
  The terminal's `/jobs` view previews recent output and stops a
  selected command without collecting the model's result. See
  `jobs_previews_output_without_consuming_it_and_stops_only_the_selected_handle`
  and `jobs_can_interrupt_a_busy_poll_without_stopping_the_turn`.
  Through the process door, background commands also end when Axio is
  killed (Unix watcher, Windows job). Evidence:
  `crates/axio-runtime/tests/children/background.rs`
  `polls_return_only_new_output_and_input_reaches_the_command`,
  `an_exit_is_announced_once_after_the_next_result`,
  `end_input_closes_the_input_and_later_writes_are_refused`,
  `stopping_ends_the_whole_tree_and_closes_the_handle`,
  `closing_the_session_ends_every_background_tree`,
  `dropping_the_handles_stops_their_commands`,
  `cancelling_a_wait_returns_at_once_and_leaves_the_command_running`
  and `a_cut_poll_says_so_and_the_end_names_the_saved_output`.
  `crates/axio-runtime/src/process/tests.rs` forces an exit during a poll
  and verifies the last bytes remain available exactly once in
  `an_exit_just_after_a_poll_leaves_the_final_bytes_for_the_next_poll`.
  Other checks include `crates/axio-runtime/tests/children/watcher.rs` (Unix)
  `killing_the_host_ends_its_background_commands` and `tests/cli/background.rs`
  `a_background_command_is_polled_fed_and_stopped_by_handle`,
  `writing_input_needs_approval_but_polling_and_stopping_do_not` and
  `a_continued_session_numbers_its_handles_after_earlier_runs`;
  `tests/cli/interactive/background.rs` (Unix)
  `input_for_a_background_command_waits_for_approval` and
  `escape_ends_a_poll_wait_but_not_the_command`;
  `crates/axio-runtime/src/session/tests/history.rs`
  `a_resumed_branch_counts_background_handles_from_every_branch`;
  `crates/axio-runtime/src/settings/tests.rs`
  `process_rules_do_not_accept_patterns_they_could_never_match`;
  `crates/axio-core/src/tests/permission.rs`
  `own_processes_are_polled_by_default_and_rules_without_a_pattern_decide_it` ·
  **Docs.** [Tools](../target-architecture.md#tools),
  [Background commands](../architecture.md#background-commands)

## TOOL-017 · Notices for silent long commands

- **Need.** A command that stops producing output may be waiting for
  input or hung.
- **Behaviour.** Results include run time and the time since the last
  output. After a configurable silence, the model gets a notice to check
  whether the command is stuck.
- **Scope.** Foreground and background commands.
- **Depends on.** TOOL-016
- **Acceptance.**
  1. A command silent for longer than the threshold produces one notice,
     not one per poll.
  2. Results report total and silent time in seconds.
- **Verification.** Unit test with a controlled clock
- **Stage.** 13 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## TOOL-018 · Steering backgrounds a running command

- **Need.** Steering during a long command waits until the command ends.
- **Behaviour.** Not planned. Steering is delivered after the running
  tool call and never changes it; Esc stops a tool. Moving a command to
  the background on steer would break that rule.
- **Scope.** —
- **Depends on.** TOOL-016, RUN-022
- **Acceptance.**
  1. Reconsider if use shows steering is often held up by long commands
     and stopping them with Esc is not enough.
- **Verification.** Manual check
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Control](../interaction.md#control)

## TOOL-019 · Agent-driven interactive terminals

- **Need.** Some programs only work on a terminal, such as interactive
  installers and full-screen tools.
- **Behaviour.** The model can start a program on a pseudo-terminal, read
  its rendered screen as text and send keys. The screen text is
  sanitised like any tool output.
- **Scope.** Pseudo-terminals owned by the session. Not included:
  keeping them alive across reconnects.
- **Depends on.** TOOL-016, SEC-018
- **Acceptance.**
  1. A program that draws a prompt on a pseudo-terminal shows that
     prompt in the screen text.
  2. Keys sent by the model reach the program in order.
  3. Closing the session closes the pseudo-terminal and reaps the
     program.
- **Verification.** Unit test; PTY script
- **Stage.** 13 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## TOOL-020 · Shell profile handling

- **Need.** Commands must see the user's normal environment, and loading
  shell startup files for every command is slow.
- **Behaviour.** Axio captures the login-shell environment once per
  session and reuses it until a startup file changes. A setting runs
  commands without startup files.
- **Scope.** Environment variables. Not included: aliases and shell
  functions.
- **Depends on.** TOOL-014, SEC-023
- **Acceptance.**
  1. A variable exported in a startup file is visible to commands.
  2. Changing that startup file causes one new capture before the next
     command.
  3. With startup files disabled, the variable is absent.
- **Verification.** Unit test; hosted benchmark
- **Stage.** 04 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## TOOL-021 · Agent markers in the child environment

- **Need.** Scripts and hooks may need to know that Axio started them.
- **Behaviour.** Child processes receive variables that name Axio, the
  session and the parent session for a delegated agent.
- **Scope.** Every process started through the process door.
- **Depends on.** SEC-023
- **Acceptance.**
  1. A command started by Axio sees the Axio marker and the session id.
  2. A command started by a delegated agent also sees the parent session
     id.
  3. No credential appears in the variables Axio adds.
- **Verification.** Unit test
- **Stage.** 04 · **Status.** Partially implemented: statement 3 holds,
  and the shell tool sets `AXIO=1` in each command's environment.
  It does not pass a session id or a parent session id. Evidence:
  `crates/axio-runtime/tests/children/shell.rs`
  `commands_see_the_marker_but_not_withheld_credentials` ·
  **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation)

## TOOL-022 · PowerShell tool for Windows

- **Need.** Windows users work in PowerShell, and its syntax differs
  from POSIX shells.
- **Behaviour.** On Windows, an optional tool runs commands in
  PowerShell with the same timeout, output budget and cleanup as the
  shell tool.
- **Scope.** Windows. Until this lands, the shell tool uses the
  platform's default command interpreter on Windows.
- **Depends on.** TOOL-014, TOOL-015
- **Acceptance.**
  1. A PowerShell pipeline runs and returns its output and exit status.
  2. Cancelling it ends every process in its job object.
- **Verification.** Scripted provider fixture on Windows runners
- **Stage.** 13 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## TOOL-023 · Command rewrite before spawn

- **Need.** Teams may wrap commands, for example to add a toolchain or a
  cache.
- **Behaviour.** A hook can rewrite a command, its working directory and
  environment before it starts. The rewrite happens before the
  permission gate, so the user approves and the session records the
  command that actually runs.
- **Scope.** Trusted hooks only.
- **Depends on.** EXT-025, SEC-001, SEC-016
- **Acceptance.**
  1. A rewritten command is shown in the approval prompt in its
     rewritten form.
  2. The session records both the requested and the rewritten command.
  3. A hook from an untrusted project never runs.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 10 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## TOOL-024 · Search the web

- **Need.** Some tasks need current documentation or error reports.
- **Behaviour.** Searches the web through a configured search provider or
  a model provider's search tool, with allowed and blocked domains.
  Results are marked untrusted and carry their source address.
- **Scope.** Under the network policy. Not included: a built-in search
  index.
- **Depends on.** SEC-007, SEC-018
- **Acceptance.**
  1. A result from a blocked domain is never returned.
  2. Every result carries its address and is marked as untrusted text.
  3. With network access off, the tool is unavailable and says why.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 09 · **Status.** Planned · **Docs.** [09 · Containment](../roadmap.md#09--containment)

## TOOL-025 · Fetch a URL as Markdown

- **Need.** The model must read a page the user or a search result
  points to.
- **Behaviour.** Fetches a public URL through the network door, converts
  HTML to Markdown or text and returns it marked untrusted, within the
  output budget.
- **Scope.** HTTP and HTTPS. Not included: private addresses and URLs
  with credentials (SEC-024).
- **Depends on.** SEC-007, SEC-018, SEC-024
- **Acceptance.**
  1. An HTML page returns Markdown with headings, links and code blocks
     kept.
  2. A URL with a user name or password is refused before any request.
  3. Output over the budget is truncated with a handle to the rest.
- **Verification.** Unit test against a loopback server
- **Stage.** 09 · **Status.** Planned · **Docs.** [09 · Containment](../roadmap.md#09--containment)

## TOOL-026 · Questions to the user

- **Need.** When a choice is the user's to make, the model should ask
  rather than guess.
- **Behaviour.** The model can ask a question with several described
  choices and an optional free-text answer. The question is an item with
  an id and waits in the same queue as approvals. Headless runs answer it
  as unavailable.
- **Scope.** Terminal and protocol hosts.
- **Depends on.** RUN-001, AUT-006
- **Acceptance.**
  1. The question shows inline with its choices and accepts one answer.
  2. A free-text answer reaches the model verbatim.
  3. In a headless run, the model receives `no user available` and the
     run does not wait.
  4. Keys typed in the guard window go to the draft, not the question.
- **Verification.** Unit test; scripted provider fixture; PTY script
- **Stage.** 07 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## TOOL-027 · Task list

- **Need.** Long tasks are easier to follow with a visible list of steps.
- **Behaviour.** The model keeps a short task list with states. The list
  shows in the live region, updates as items change and is stored with
  the session.
- **Scope.** One list per session.
- **Depends on.** SES-001
- **Acceptance.**
  1. Updating an item's state updates the visible list in place.
  2. A resumed session shows the list as it was.
  3. The list never exceeds its item cap.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 13 · **Status.** Implemented in the terminal by
  [#177](https://github.com/umbral-au/axio/pull/177). The model replaces
  the list with `update_tasks`. The live count, Ctrl+T preview and
  `/tasks` follow successful updates on the selected branch. See
  `task_progress_updates_in_place_and_follows_the_resumed_branch`,
  `denied_task_updates_never_appear_in_the_session` and
  `task_lists_are_bounded_and_can_be_cleared` for the twelve-item cap.
  **Docs.** [Showing work](../interaction.md#showing-work)

## TOOL-028 · Choose enabled tools

- **Need.** Scripts, CI jobs and cautious users want a smaller tool set.
- **Behaviour.** Flags and settings enable or disable tools by name or
  pattern, or disable all tools. The declared tool list is fixed when the
  session starts.
- **Scope.** Built-in, tool-server and extension tools.
- **Depends on.** CFG-001
- **Acceptance.**
  1. A disabled tool is absent from the request's tool declarations.
  2. A call to a disabled tool is refused without running.
  3. A pattern that matches no tool produces a warning with the closest
     name.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Configuration](../target-architecture.md#configuration)

## TOOL-029 · On-demand tool discovery

- **Need.** Many tool-server tools enlarge every request and break the
  prompt cache when they change.
- **Behaviour.** Rarely used tools, skills and tool-server tools sit
  behind a search tool. The model searches, then loads a tool's schema
  on use. The declared tool list never changes mid-session.
- **Scope.** Tool-server and extension tools, and optionally built-ins.
- **Depends on.** EXT-008, CTX-013
- **Acceptance.**
  1. With 200 deferred tools, the request prefix is byte-identical
     before and after the model loads one of them.
  2. A search for a tool's purpose returns that tool's name and short
     description.
  3. A loaded tool can be called in the next step.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 10 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## TOOL-030 · Strict schema tool calls

- **Need.** Invalid tool arguments waste steps.
- **Behaviour.** Not planned now. Argument validation (RUN-011) already
  rejects invalid calls before they run.
- **Scope.** —
- **Depends on.** RUN-011
- **Acceptance.**
  1. Reconsider when a supported provider's strict mode measurably
     reduces invalid calls in the scripted or live edit benchmark.
- **Verification.** Manual check
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Tools](../target-architecture.md#tools)

## TOOL-031 · Grammar-constrained tool arguments

- **Need.** Large code bodies inside JSON arguments can lower quality.
- **Behaviour.** Not planned now.
- **Scope.** —
- **Depends on.** TOOL-040
- **Acceptance.**
  1. Reconsider when the per-model edit format work (TOOL-040) shows a
     constrained format beats exact replacement for a supported model.
- **Verification.** Manual check
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Tools](../target-architecture.md#tools)

## TOOL-032 · Stable tool names for hooks

- **Need.** Hook scripts match on tool names and argument fields, so
  those names must not change under them.
- **Behaviour.** Built-in tools have documented, stable names and
  argument fields. Renaming one is a breaking change with a deprecation
  period.
- **Scope.** Built-in tool names and argument fields as seen by hooks and
  protocol clients.
- **Depends on.** EXT-025
- **Acceptance.**
  1. Tool names and argument fields appear in the generated reference.
  2. A sample hook that matches on a file path receives it in the same
     field for every file tool.
  3. A test fails when a published name or field changes without a
     deprecation entry.
- **Verification.** Unit test
- **Stage.** 10 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## TOOL-033 · Scripted tool orchestration

- **Need.** Some tasks call many tools and only need a filtered result.
- **Behaviour.** Not planned now. In-process scripting waits for a
  demonstrated need, as the target architecture sets out.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider after the core tools ship, if measured tasks spend most
     of their tokens on intermediate tool output.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Extensions](../target-architecture.md#extensions)

## TOOL-034 · Replayable tool scripts

- **Need.** A long script should resume after a restart without
  repeating calls.
- **Behaviour.** Not planned now. It depends on TOOL-033.
- **Scope.** —
- **Depends on.** TOOL-033
- **Acceptance.**
  1. Reconsider together with TOOL-033.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Extensions](../target-architecture.md#extensions)

## TOOL-035 · Tools on a remote machine or sandbox

- **Need.** Some users want file and shell tools to act on a remote
  machine or virtual machine.
- **Behaviour.** Not planned now. File tools and the process door are
  designed as interfaces so a remote backend can be added later.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider when the background service exists and a user need for
     remote execution is recorded.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Background service and remote clients](../target-architecture.md#background-service-and-remote-clients)

## TOOL-036 · Monitor and scheduled commands

- **Need.** Some work waits for an external change or a time.
- **Behaviour.** Not planned now. Nothing runs in the background by
  default, and scheduled work needs the optional background service.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider when the background service ships.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Orchestration](../target-architecture.md#orchestration)

## TOOL-037 · Hardened read-only git calls

- **Need.** Reading a repository's status must not run code that the
  repository configures.
- **Behaviour.** Axio's own git queries, such as status, diff and new
  commits on resume, disable repository-configured hooks, file system
  monitors, pagers and external diff programs.
- **Scope.** Git calls Axio makes for itself. Not included: git commands
  the model runs through the shell tool.
- **Depends on.** SEC-023
- **Acceptance.**
  1. A repository whose configuration names a file system monitor
     program does not start that program when Axio reads its status.
  2. A configured pager or external diff program is not run.
  3. Git output is read without a terminal and within an output cap.
- **Verification.** Unit test
- **Stage.** 06 · **Status.** Planned · **Docs.** [Sessions in the interface](../interaction.md#sessions-in-the-interface)

## TOOL-038 · Draft pull requests and issues

- **Need.** Finished work often ends in a pull request.
- **Behaviour.** Not planned now. Publishing is an outward action, and
  the shell tool can run a hosting command under approval.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider when change records (AUT-043) exist, since a pull
     request description could be drafted from one.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## TOOL-039 · Symbol-anchored edits

- **Need.** Rewriting a whole function is the edit most likely to fail
  with exact matching.
- **Behaviour.** To be decided. A second edit form would replace a whole
  function, type or block named by its symbol, found by a syntax parser
  or a language server. Open question: does it raise edit success over
  exact replacement enough, for the models Axio supports, to justify a
  parser in the executable?
- **Scope.** Whole-symbol replacement. Not included: renames across
  files.
- **Depends on.** TOOL-006, TOOL-040
- **Acceptance.**
  1. The edit benchmark reports success with and without this form for
     each supported model.
  2. Replacing a named function changes only that function's bytes.
- **Verification.** Unit test; live run
- **Stage.** 13 · **Status.** Research required · **Docs.** [Tools](../target-architecture.md#tools)

## TOOL-040 · Edit format chosen per model

- **Need.** Which edit format works best depends on the model and changes
  with model releases.
- **Behaviour.** The model registry records the edit format to offer each
  model. Exact replacement is the default. Another format is assigned to a
  model only when the edit benchmark shows it does better.
- **Scope.** Exact replacement, plus any format that passes the
  benchmark.
- **Depends on.** TOOL-006, PRV-001
- **Acceptance.**
  1. A model with no entry is offered exact replacement.
  2. Changing a model's entry changes the declared edit tool for new
     sessions only.
  3. Each non-default entry cites a benchmark result in the registry
     data.
- **Verification.** Unit test; live run
- **Stage.** 13 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## TOOL-041 · Diagnostics after edits

- **Need.** An edit that breaks the build should be noticed in the same
  step, not after a full test run.
- **Behaviour.** When a trusted language server is available, an edit or
  write result includes the new diagnostics for the changed file. Axio
  waits a short, fixed time and delivers later diagnostics with the next
  result.
- **Scope.** Optional and trust-gated. Language servers run as contained
  children.
- **Depends on.** TOOL-006, SEC-016
- **Acceptance.**
  1. An edit that introduces a type error returns that error in the
     result when the server answers within the wait.
  2. A late answer is attached to the next result, not dropped.
  3. Without a language server, results are unchanged and no process
     starts.
- **Verification.** Unit test with a scripted language server
- **Stage.** 13 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## TOOL-042 · Parse-regression check after edits

- **Need.** An edit can leave a file that no longer parses.
- **Behaviour.** For languages Axio can parse, it compares parse errors
  before and after an edit. New errors are reported in the result with
  their location. The edit stays applied and can be undone.
- **Scope.** Languages with a bundled parser.
- **Depends on.** TOOL-006, SEC-026
- **Acceptance.**
  1. An edit that removes a closing brace reports a new parse error at
     its line.
  2. A file that already had parse errors reports only new ones.
- **Verification.** Unit test
- **Stage.** 13 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## TOOL-043 · Ranked repository map

- **Need.** In a large repository, the model spends steps finding the
  right files.
- **Behaviour.** To be decided. An index of definitions and references,
  updated as files change, would back a tool that returns the most
  relevant symbols for a query within a token budget. Open questions:
  whether it pays for its size and memory, and whether it should be a
  tool or a context block.
- **Scope.** Read-only. Not included: semantic search through a model.
- **Depends on.** TOOL-012
- **Acceptance.**
  1. A measurement on a fixed task set reports steps and tokens with and
     without the map.
  2. Updating one file updates the index without a full rebuild.
- **Verification.** Unit test; hosted benchmark
- **Stage.** 14 · **Status.** Research required · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## TOOL-044 · Bounded check loop after edits

- **Need.** The agent should run the project's checks after changing code
  and fix what they report, without looping forever.
- **Behaviour.** A project declares its check commands in shareable
  settings. After a change set, Axio runs them as ordinary commands under
  the same permissions. Failures return to the model with their location,
  and the loop stops after a set number of attempts.
- **Scope.** Declared checks only, after trust.
- **Depends on.** TOOL-014, SEC-016
- **Acceptance.**
  1. A failing check returns its output and exit status to the model.
  2. After the attempt limit, the turn ends and reports the checks still
     failing.
  3. Checks never run in a project that is not trusted.
- **Verification.** Scripted provider fixture
- **Stage.** 14 · **Status.** Planned · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## TOOL-045 · Typed edit failures

- **Need.** A model fixes a failed edit faster when it knows exactly why
  it failed.
- **Behaviour.** Every failed edit returns a class (not found, several
  matches, overlapping, stale, protected, too large, binary), the closest
  current text and its location where there is one, and a short reason.
  Classes are recorded in the session.
- **Scope.** All file tools.
- **Depends on.** TOOL-006, TOOL-010
- **Acceptance.**
  1. Each failure class is produced by a fixture that triggers it.
  2. A not-found failure includes the closest current text and its line
     range.
  3. The session log records the class for each failed edit.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Partially implemented: statement 2 holds,
  and statement 1 holds for every class except overlapping, which needs
  several replacements per edit. Each failure starts with its class,
  such as `not-found` or `stale`. Session logs preserve the
  failure text as tool output. A test that checks the recorded class for each
  failure remains open for statement 3.
  Evidence: `crates/axio-runtime/src/files/tests.rs`
  `a_missing_old_text_fails_with_the_closest_current_text`,
  `several_matches_fail_and_name_their_lines`,
  `a_stale_edit_or_write_leaves_the_file_untouched`,
  `version_control_internals_are_protected`,
  `content_over_the_limit_is_refused_before_anything_is_written` and
  `binary_and_invalid_text_are_refused_without_content` · **Docs.**
  [Tools](../target-architecture.md#tools)

## TOOL-046 · Edit-format selection from local evidence

- **Need.** Public benchmarks may not reflect a user's languages and
  code.
- **Behaviour.** To be decided. Axio would record edit outcomes per model
  and language, and offer an offline benchmark that mutates the user's
  own repository to compare formats. Open question: can the local
  evidence choose a format reliably with the sample sizes one user
  produces?
- **Scope.** Local records only. Nothing leaves the machine.
- **Depends on.** TOOL-040, TOOL-045
- **Acceptance.**
  1. Edit outcomes are counted per model, language and failure class
     from the session logs.
  2. The benchmark restores every file it mutates.
- **Verification.** Unit test; live run
- **Stage.** 14 · **Status.** Research required · **Docs.** [14 · Beyond](../roadmap.md#14--beyond)

## TOOL-047 · Pre-checked diffs

- **Need.** A diff that does not compile wastes the user's review.
- **Behaviour.** To be decided. Axio would type-check a proposed edit
  through a language server on a scratch copy before showing it for
  approval. Open question: can this stay within the review latency
  budget on real projects?
- **Scope.** Projects with a trusted language server.
- **Depends on.** TOOL-041
- **Acceptance.**
  1. A measurement reports added time before the approval prompt for a
     fixed set of projects.
  2. The scratch copy is removed on every exit path.
- **Verification.** Hosted benchmark
- **Stage.** 14 · **Status.** Research required · **Docs.** [Review and permission](../interaction.md#review-and-permission)
