# Security

What Axio may do without asking, what it must ask for, and how it limits
the damage of a mistake: approvals, rules and modes, operating-system
containment, repository trust, secrets, privacy, network policy and
undo. The model has three independent axes, set out under
[Permissions and containment](../target-architecture.md#permissions-and-containment)
in the target architecture. The user-facing behaviour is in
[Review and permission](../interaction.md#review-and-permission).

| ID | Capability | Core | Stage | Status |
| --- | --- | :---: | --- | --- |
| SEC-001 | Approval prompts before sensitive actions | ✓ | 05 | Partially implemented |
| SEC-002 | Named permission modes | ✓ | 05 | Planned |
| SEC-003 | Read-only mode |  | 05 | Planned |
| SEC-004 | Persistent allow, deny and ask rules | ✓ | 04 | Partially implemented |
| SEC-005 | Chaining-aware command rules | ✓ | 04 | Partially implemented |
| SEC-006 | Remembered approvals with explicit scope | ✓ | 05 | Partially implemented |
| SEC-007 | Exact host allowlist for web fetch |  | 09 | Planned |
| SEC-008 | Protected path write refusal |  | 04 | Partially implemented |
| SEC-009 | Routine commands without asking, inside containment |  | 09 | Planned |
| SEC-010 | Model-based action review |  | 13 | Planned |
| SEC-011 | Fail-closed safety reviews |  | 13 | Planned |
| SEC-012 | Review audit records |  | 13 | Planned |
| SEC-013 | Operating-system sandbox for commands |  | 09 | Planned |
| SEC-014 | Run tools in a local virtual machine or container |  | 14 | Deferred |
| SEC-015 | Destructive session action guards |  | 06 | Planned |
| SEC-016 | Workspace trust for repository-supplied configuration | ✓ | 07 | Partially implemented |
| SEC-017 | Headless trust defaults |  | 09 | Planned |
| SEC-018 | Terminal-safe rendering of untrusted text | ✓ | 03 | Partially implemented |
| SEC-019 | Redact credentials from outputs | ✓ | 06 | Partially implemented |
| SEC-020 | Secrets wiped from memory |  | 13 | Planned |
| SEC-021 | Encrypted secrets vault |  | 13 | Deferred |
| SEC-022 | Credential transport safety |  | 03 | Partially implemented |
| SEC-023 | Child environment control |  | 04 | Partially implemented |
| SEC-024 | Safe web fetch against internal addresses |  | 09 | Planned |
| SEC-025 | No telemetry |  | 03 | Planned |
| SEC-026 | Undo file changes | ✓ | 06 | Implemented |
| SEC-027 | Review a turn's file changes |  | 14 | Planned |
| SEC-028 | Git checkpoints per turn |  | 14 | Deferred |
| SEC-029 | Rules with checked examples |  | 09 | Planned |
| SEC-030 | Escalation on denial |  | 09 | Planned |
| SEC-031 | One policy for commands and file tools |  | 09 | Planned |
| SEC-032 | Network access per command |  | 09 | Planned |
| SEC-033 | Pending approvals survive a restart |  | 06 | Planned |
| SEC-034 | Undo for command changes in writable roots |  | 14 | Research required |
| SEC-035 | Intent-scoped least privilege |  | 14 | Research required |

## SEC-001 · Approval prompts before sensitive actions

- **Need.** The user must see and decide on an action before it changes
  files or runs a command.
- **Behaviour.** Before a gated action runs, Axio shows exactly what it
  will do: a diff for an edit, or the full command line, working
  directory, environment changes and sandbox for a command. Single keys
  choose yes once, yes for the session, always in this project, or no.
  The approval is bound to a hash of the action, the policy that judged
  it and the current content of the files it touches. If any of them
  changes before it runs, the prompt is withdrawn and nothing is written.
- **Scope.** Terminal prompts and protocol requests. Declining writes no
  file, runs no command and saves no rule.
- **Depends on.** TUI-034, TOOL-009, TOOL-010
- **Acceptance.**
  1. Pressing `n` on a proposed edit leaves the file's bytes,
     modification time and inode unchanged, and the model receives
     `declined` with any reason given.
  2. When another process appends to the file while the prompt waits,
     pressing `y` shows the stale notice, writes nothing and the appended
     line survives.
  3. Pasted text and keys typed within 300 ms before or after a prompt
     appears go to the draft and answer nothing.
  4. A command prompt shows the command line, working directory and
     sandbox before any choice is accepted.
- **Verification.** Unit test; PTY script
- **Stage.** 05 · **Status.** Partially implemented: the interactive
  session asks before every call the default rules do not allow, and
  statements 2 to 4 hold there. Statement 1 holds except for a reason:
  the model receives a refusal that starts with `Declined`, and no
  reason can be typed yet. The approval is bound to the change it shows,
  which is worked out again before the call runs, but not yet to a hash
  of the policy. A command's prompt offers `Yes, once`, `Yes for this
  session` ([SEC-006](#sec-006--remembered-approvals-with-explicit-scope))
  and `No`; an edit's offers `Yes, once` and `No`. The project scope,
  environment changes and protocol requests are not built, and no
  sandbox exists, which the prompt says. Evidence:
  `tests/cli/interactive.rs`
  (`declining_an_edit_changes_nothing_and_tells_the_model`,
  `a_file_that_changes_while_its_edit_waits_withdraws_the_approval`,
  `stray_input_never_answers_an_approval`,
  `escape_stops_a_running_command_and_the_turn_goes_on`).
  · **Docs.** [Review and permission](../interaction.md#review-and-permission)

## SEC-002 · Named permission modes

- **Need.** Users need a simple switch between careful and fast ways of
  working.
- **Behaviour.** A small set of named modes decides what runs without
  asking. The current mode always shows in the status line, and only
  `/mode`, a flag or a setting changes it. Automatic modes are offered
  only where containment works; elsewhere they fall back to asking.
- **Scope.** The default is set by
  [decision 6](../decisions.md#6--default-approval-mode): reads inside
  the workspace run without asking, and edits and commands ask until
  containment ships. The names and number of modes are working names
  until the first terminal release.
- **Depends on.** SEC-001, SEC-004
- **Acceptance.**
  1. With no setting or flag, reads inside the workspace run without a
     prompt, and every edit and command asks first.
  2. The status line shows the mode at every width.
  3. On a platform with no working containment, automatic modes are not
     offered, selecting one by flag or setting is refused with a notice,
     every command asks first and the status line says `no sandbox`.
  4. No key, paste or model output changes the mode.
- **Verification.** Unit test; PTY script
- **Stage.** 05 · **Status.** Planned · **Docs.** [Default approval mode](../decisions.md#6--default-approval-mode)

## SEC-003 · Read-only mode

- **Need.** Some users want the agent to explore and propose before it
  changes anything.
- **Behaviour.** A read-only mode refuses edits, writes and commands that
  are not declared read-only. The model is told the mode, explores and
  proposes a plan.
- **Scope.** All tools, including tool-server and extension tools that
  are not declared read-only.
- **Depends on.** SEC-002
- **Acceptance.**
  1. An edit in read-only mode is refused, the file is unchanged and the
     model receives the reason.
  2. File reads and searches run without asking.
  3. Leaving the mode needs an explicit user action.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 05 · **Status.** Planned · **Docs.** [Showing work](../interaction.md#showing-work)

## SEC-004 · Persistent allow, deny and ask rules

- **Need.** Users should not have to approve the same safe action again
  and again, and must be able to forbid dangerous ones.
- **Behaviour.** Rules allow, ask or deny by tool and argument pattern.
  Deny wins over ask, and ask wins over allow, whatever the order or
  specificity. Rules live in user settings, never in the repository. A
  project's settings can narrow permissions but never widen them.
  `/permissions` lists and removes rules.
- **Scope.** Built-in, tool-server and extension tools.
- **Depends on.** CFG-001
- **Acceptance.**
  1. With an allow rule and a deny rule that both match, the action is
     denied.
  2. An allow rule in a project's settings is ignored and reported.
  3. Removing a rule in `/permissions` takes effect for the next action.
  4. A rule that does not parse is reported with its file and line, and
     the other rules still load.
- **Verification.** Unit test
- **Stage.** 04 · **Status.** Partially implemented: statements 1, 2
  and 4 hold, and 3 in part. Core's pure evaluator,
  `crates/axio-core/src/permission.rs`, decides allow, ask and deny rules
  by tool and argument pattern. Rules come from the `permissions`
  settings of every layer, and `axio ask` also takes them from `--allow`,
  `--ask` and `--deny` for one run; a flag whose rule does not parse
  stops the run with exit code 2. A project's allow rules are ignored
  with a notice naming the file (2), and a rule that does not parse is
  reported with its file and line while the others load (4). In the
  interactive session, `/permissions` lists every rule that applies,
  deny first, with its source (a flag, the user's settings, a trusted
  project's settings or this session), and the project's rules that do
  not apply and why. It is handled locally and never sent to the model.
  Removing a rule there (3) is later work: Axio writes no settings file
  yet ([CFG-009](configuration.md#cfg-009--safe-concurrent-settings-writes)).
  Evidence: `crates/axio-core/src/tests/permission.rs`
  `deny_wins_over_ask_and_ask_over_allow_in_any_order`, `tests/cli.rs`
  `deny_rules_win_and_a_chain_needs_every_command_allowed`,
  `crates/axio-runtime/src/settings/tests.rs`
  `a_project_cannot_set_user_only_keys_and_one_notice_names_them` and
  `invalid_values_are_reported_and_the_layer_below_applies`,
  `tests/cli/settings.rs`
  `an_untrusted_folder_lists_its_settings_and_a_trusted_one_only_narrows`
  and `a_mistake_in_a_settings_file_is_reported_and_the_run_goes_on`,
  `src/interactive/permissions/tests.rs`
  `the_listing_names_each_rule_and_where_it_comes_from` and
  `tests/cli/interactive/permissions.rs`
  `permissions_lists_each_rule_and_its_source_and_never_reaches_the_model`
  · **Docs.** [Headless tasks](../architecture.md#headless-tasks),
  [Interactive session](../architecture.md#interactive-session)

## SEC-005 · Chaining-aware command rules

- **Need.** An allow rule for one command must not approve a different
  command hidden behind `&&`, a pipe, a substitution or a wrapper.
- **Behaviour.** Allow rules match only simple commands with no chaining,
  substitution or redirection. Deny rules also match inside chains,
  substitutions and common wrappers. Anything the parser cannot
  understand asks.
- **Scope.** POSIX shell syntax first; Windows shells follow with their
  own parser.
- **Depends on.** SEC-004
- **Acceptance.**
  1. An allow rule for `cargo test` does not allow
     `cargo test && rm -rf target`.
  2. A deny rule for `rm` matches `sh -c "rm x"` and `$(rm x)`.
  3. A randomised test compares the parser's command split with a real
     shell's on generated inputs and finds no command the parser missed.
  4. An unparseable command line is asked about, never allowed.
- **Verification.** Unit test; randomised test against a real shell
- **Stage.** 04 · **Status.** Partially implemented: statements 1 and 4
  hold for POSIX command lines. A line is allowed only when each command
  in its chain matches an allow rule, and substitutions, subshells,
  groups, compound commands and redirections to files, including `>`,
  `>>`, `>|`, `&>` and `2>file`, always ask. Duplicating or closing a
  descriptor, such as `2>&1`, `1>&2` or `2>&-`, is not a redirection to
  a file and does not ask by itself. A line that starts with `cd` and one
  plain folder, then `&&`, needs no approval for the `cd` when the
  folder, through any links, is inside the workspace; the commands
  after it are judged as usual. A folder with an expansion, `..`, a
  leading `-` or `~`, or a relative one while `CDPATH` is set, asks.
  Pipes into filters, such as `| tail`, and variables set before a
  command, such as `FOO=1 cmd`, need their own rule as before, pending
  an owner decision. Deny rules judge each command of a chain and the
  whole of a line that cannot be checked, but do not yet look inside
  `sh -c` or a substitution (statement 2). The randomised comparison
  with a real shell (3) and a parser for the Windows command
  interpreter, where any special character asks, are later work.
  Evidence: `crates/axio-core/src/tests/permission.rs`
  `an_allow_rule_covers_a_chain_only_when_every_command_matches`,
  `syntax_the_rules_cannot_check_is_never_allowed`,
  `duplicating_a_descriptor_is_not_a_redirection_to_a_file`,
  `a_leading_cd_into_the_workspace_needs_no_approval`,
  `pipes_into_filters_and_variable_prefixes_await_a_decision` and
  `the_windows_command_interpreter_allows_only_plain_command_lines`, and
  `tests/cli.rs` `deny_rules_win_and_a_chain_needs_every_command_allowed`
  and `a_leading_cd_into_the_workspace_needs_no_rule_of_its_own`
  · **Docs.** [Headless tasks](../architecture.md#headless-tasks)

## SEC-006 · Remembered approvals with explicit scope

- **Need.** Approving with one key should not silently grant more than
  the user meant.
- **Behaviour.** Before the user chooses, the prompt shows what each
  choice covers: this action, a rule for the session, or a rule stored
  in user settings for this project. Remembered rules can be listed and
  revoked by id.
- **Scope.** The default highlighted choice is yes, once.
- **Depends on.** SEC-001, SEC-004
- **Acceptance.**
  1. Choosing yes once creates no rule.
  2. A session rule is gone after the session ends.
  3. A project rule is written to user settings, and no file in the
     repository changes.
  4. Revoking a rule by id makes the next matching action ask again.
- **Verification.** Unit test; PTY script
- **Stage.** 05 · **Status.** Partially implemented: statements 1 and 2
  hold for commands in the interactive session. A command's prompt
  offers `Yes for this session`, by `s` or the arrows, and lists what it
  covers before any choice: each command of the line that no rule
  decides, exactly as written, such as `cargo test`. The rules live in
  memory, are never written to a file and never beat a deny or ask
  rule. They last until the session exits or `/resume` leaves it, and a
  new or resumed session, `axio --continue` included, starts with none.
  `/permissions` lists them as this session's. A line that cannot be
  checked, or that a rule asks about, offers no session choice, and
  neither does an edit, which is approved once as shown. Project rules
  stored in user settings (3) and revoking a rule by id (4) are later
  work. Evidence: `tests/cli/interactive/permissions.rs`
  (`a_command_approved_for_the_session_runs_again_without_asking`,
  `only_the_session_choice_keeps_a_rule_and_only_for_commands`),
  `src/interactive/permissions/tests.rs`
  `approved_rules_are_exact_kept_once_and_never_beat_the_settings` and
  `crates/axio-core/src/tests/permission.rs`
  (`an_exact_rule_matches_only_the_command_as_written`,
  `exact_rules_cover_each_command_that_no_rule_decides`) · **Docs.**
  [Review and permission](../interaction.md#review-and-permission)

## SEC-007 · Exact host allowlist for web fetch

- **Need.** Fetching from the web is a way to leak data and to pull in
  hostile text.
- **Behaviour.** A web fetch runs without asking only when an exact host
  rule allows it. Wildcard host rules allow nothing on their own and are
  reported when loaded. Other hosts ask.
- **Scope.** Axio's own fetch and search tools. Commands are governed by
  SEC-032.
- **Depends on.** TOOL-025, SEC-004
- **Acceptance.**
  1. A rule for `docs.example.org` allows that host and not
     `api.docs.example.org`.
  2. A rule of `*.example.org` allows nothing and produces a warning.
  3. A redirect to another host is checked against the rules again.
- **Verification.** Unit test against a loopback server
- **Stage.** 09 · **Status.** Planned · **Docs.** [09 · Containment](../roadmap.md#09--containment)

## SEC-008 · Protected path write refusal

- **Need.** A mistaken or manipulated write to version-control metadata,
  Axio's own settings or credentials can do lasting harm.
- **Behaviour.** Writes to protected locations are refused: version-
  control internals, Axio's configuration and credential folders, and
  common secret files. Symbolic links are judged by their target, and a
  file with more than one hard link is refused.
- **Scope.** Axio's file tools from Stage 04. Commands inherit the same
  protection when containment lands (SEC-031).
- **Depends on.** TOOL-005
- **Acceptance.**
  1. An edit of a file under `.git/` is refused and nothing changes.
  2. A symbolic link inside the workspace that points at a protected
     file is refused.
  3. A hard-linked file is refused even when its path is not protected.
- **Verification.** Unit test
- **Stage.** 04 · **Status.** Partially implemented: statements 1 to 3
  hold for the file tools, with hard links detected on Linux and macOS
  only. Writes into `.git`, `.hg`, `.jj` and `.svn` are refused, as is
  any symbolic link or a folder link that resolves into them. Axio's own
  configuration and credential folders and common secret files wait for
  their names to be settled ([decision
  8](../decisions.md#8--data-location-and-earlier-data)). Under `axio
  ask`, an allow rule never widens these refusals, and approval checks
  judge a link by its target. Evidence:
  `crates/axio-runtime/src/files/tests.rs`
  `version_control_internals_are_protected`,
  `a_symbolic_link_into_version_control_internals_is_refused`,
  `symbolic_and_hard_links_are_refused_for_changes` and
  `locate_names_the_file_a_call_would_reach`, and `tests/cli.rs`
  `reads_outside_ask_and_version_control_internals_stay_protected` ·
  **Docs.**
  [Permissions and
  containment](../target-architecture.md#permissions-and-containment)

## SEC-009 · Routine commands without asking, inside containment

- **Need.** In an automatic mode, asking about every build and test
  command removes the benefit.
- **Behaviour.** A parsed list of routine development commands runs
  without asking, but only inside containment. Repository scripts such
  as build files and test runners run code from the repository, so they
  are never treated as safe outside the sandbox.
- **Scope.** Automatic modes on platforms with working containment.
- **Depends on.** SEC-002, SEC-005, SEC-013
- **Acceptance.**
  1. A listed command runs without a prompt when contained.
  2. Where containment is missing, the same command asks.
  3. A listed command chained to an unlisted one asks.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 09 · **Status.** Planned · **Docs.** [Permissions and containment](../target-architecture.md#permissions-and-containment)

## SEC-010 · Model-based action review

- **Need.** Prompt injection can lead the agent to take harmful steps
  that rules alone do not catch.
- **Behaviour.** An optional reviewer model checks risky actions in
  automatic modes for signs of injection or system harm, quoting the
  untrusted text it relied on. It is an extra check and never replaces
  containment. Its cost shows like any model call.
- **Scope.** Opt-in. Off by default.
- **Depends on.** SEC-002, SEC-013
- **Acceptance.**
  1. With review off, no reviewer request is made.
  2. A scripted action that follows an instruction found in a fetched
     page is held with the quoted evidence.
  3. Review never lets an action run that containment or a deny rule
     would block.
- **Verification.** Scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Permissions and containment](../target-architecture.md#permissions-and-containment)

## SEC-011 · Fail-closed safety reviews

- **Need.** A broken reviewer must not become a silent approval.
- **Behaviour.** An unavailable, failed or incomplete review never
  approves. Axio retries within a budget, then asks the user, or refuses
  in a headless run.
- **Scope.** Every model-based review.
- **Depends on.** SEC-010
- **Acceptance.**
  1. A reviewer that times out leads to a prompt, not to the action
     running.
  2. A malformed review answer is treated as a failure.
  3. In a headless run, a failed review refuses the action and reports
     why.
- **Verification.** Scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Permissions and containment](../target-architecture.md#permissions-and-containment)

## SEC-012 · Review audit records

- **Need.** Users must be able to see why an action was allowed or held.
- **Behaviour.** Each review request and answer is recorded in the
  session log with the approval decision, so it can be read and exported
  like the rest of the session.
- **Scope.** Model-based reviews and rule decisions. Credentials are
  redacted.
- **Depends on.** SEC-010, SES-001
- **Acceptance.**
  1. After a held action, the session log contains the review request,
     answer and decision.
  2. The record contains no credential that the redaction matcher
     detects.
- **Verification.** Unit test
- **Stage.** 13 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## SEC-013 · Operating-system sandbox for commands

- **Need.** Rules and approvals cannot see what a command does once it
  runs. The operating system can.
- **Behaviour.** Each command runs in a sandbox that limits writes to the
  workspace and temporary folders and blocks network access unless
  allowed. macOS uses the system sandbox profile tool by absolute path.
  Linux uses Landlock and seccomp in the child, with bubblewrap as an
  optional stronger mode. Windows starts with job objects and approvals;
  a restricted-token sandbox is separate work. Where containment is
  unavailable, automatic modes fall back to asking.
- **Scope.** Each child process, not the Axio process itself.
- **Depends on.** TOOL-014, SEC-031
- **Acceptance.**
  1. On macOS and Linux, a contained command that writes outside the
     workspace fails, and a write inside it succeeds.
  2. On macOS and Linux, a contained command cannot open a network
     connection unless network access is granted.
  3. Where the sandbox cannot start, the status line says `no sandbox`
     and every command asks first.
  4. Added overhead per contained command is at most 60 ms median.
- **Verification.** Scripted provider fixture on hosted runners; hosted
  benchmark
- **Stage.** 09 · **Status.** Planned · **Docs.** [09 · Containment](../roadmap.md#09--containment)

## SEC-014 · Run tools in a local virtual machine or container

- **Need.** Some users want stronger isolation than a process sandbox.
- **Behaviour.** Not planned now. Process containment (SEC-013) comes
  first.
- **Scope.** —
- **Depends on.** TOOL-035
- **Acceptance.**
  1. Reconsider when remote tool backends (TOOL-035) exist, since a
     virtual machine is one such backend.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Permissions and containment](../target-architecture.md#permissions-and-containment)

## SEC-015 · Destructive session action guards

- **Need.** Deleting a session or branching away from work should never
  lose files by surprise.
- **Behaviour.** Branching and switching sessions never change files
  unless the user also chooses to restore them under the undo rules.
  Deleting a session asks first and names any unreviewed changes.
- **Scope.** Session commands in the terminal and protocol hosts.
- **Depends on.** SEC-026, SES-019
- **Acceptance.**
  1. Branching from an earlier message changes no file.
  2. Deleting a session with unreviewed changes asks and lists them.
  3. Declining the deletion leaves the session intact.
- **Verification.** Unit test; PTY script
- **Stage.** 06 · **Status.** Implemented. Statements 1 to 3 hold. Every
  `edit_file` and `write_file` call stores its prior and written bytes
  atomically as private content-addressed blobs beside `sessions/` and
  records `file_change` hashes in the session log; shell commands snapshot
  the workspace (skipping ignored files, protected folders and files
  guarded by `read_file` rules) and record `command_changes`. `/undo`
  collapses the latest un-undone turn's file-tool edits, checks every
  file's current hash against Axio's recorded write hash, restores
  atomically while preserving exact bytes and permissions when nothing
  changed, or holds all restores on any conflict until the user chooses
  `r` (restore only unchanged files), `d` (show the diff) or `Esc`
  (cancel). Files changed by commands are listed separately as untracked
  and never restored automatically. Completed edits from interrupted turns
  and prior sessions survive resume. Evidence:
  `crates/axio-runtime/src/session/tests/undo.rs`
  (`blobs_are_content_addressed_private_link_safe_and_verified`,
  `turn_changes_collapse_edits_and_undo_restores_byte_exact_and_permissions`,
  `undo_refuses_to_overwrite_manual_edit_and_selective_restore_keeps_it`,
  `snapshot_detects_created_modified_same_length_and_deleted_files_skipping_ignored`,
  `undo_refuses_symlinks_hardlinks_and_corrupt_or_missing_blobs`,
  `conflict_diff_shows_unified_diff_and_handles_removed_and_binary_files`,
  `undo_history_survives_compaction_and_branches_keep_their_own_changes`,
  `undo_records_forget_restored_files_from_seen_on_resume`) and
  `tests/cli/interactive/undo.rs`
  (`undo_restores_edited_and_created_files_byte_exact_and_sequentially`,
  `undo_refuses_to_overwrite_a_manual_edit_and_r_restores_only_the_other_file`,
  `undo_lists_files_changed_by_commands_as_untracked_and_never_restores_them`,
  `undo_survives_resume_and_resume_summarises_changed_and_externally_edited_files`,
  `undo_reverts_completed_edit_from_an_interrupted_turn`,
  `undo_with_no_clean_files_offers_diff_and_cancel_only`) · **Docs.** [Sessions in the interface](../interaction.md#sessions-in-the-interface), [Session log](../architecture.md#session-log)

## SEC-016 · Workspace trust for repository-supplied configuration

- **Need.** Cloning a repository must not let it run code or widen
  permissions on the user's machine.
- **Behaviour.** Settings beyond a small safe set, commands, hooks, tool
  servers and extensions supplied by a repository stay off until the
  user trusts the folder. Axio asks once, lists what would run and
  records the answer per path outside the repository.
- **Scope.** Until this ships, Axio loads no executable or setting from a
  repository other than instruction files.
- **Depends on.** CFG-002
- **Acceptance.**
  1. In an untrusted folder, a repository hook does not run and a
     repository tool server does not start.
  2. The trust prompt lists each item that would run.
  3. The trust decision is stored outside the repository and applies
     only to that path.
  4. Trusting a folder never widens permissions beyond user settings.
- **Verification.** Unit test; PTY script
- **Stage.** 07 · **Status.** Partially implemented: statements 2, 3
  and 4 hold for project settings, the only configuration a repository
  can supply so far besides instruction files. The interactive session
  asks once per folder, listing every setting each file would apply,
  and records `y` or `n` in the data folder under the folder's
  canonical path, with a SHA-256 digest of what
  `.axio/project-settings.json` and `.axio/local-settings.json` would
  apply, whether or not version control tracks them. A decision covers
  only that content: when it changes, or a decision has no digest, the
  session asks again and says why, and `axio ask` leaves both files'
  settings off with a notice saying to run `axio` there. `axio ask` never asks: it treats
  a folder without a decision that covers its settings as untrusted and
  reports the settings not applied on stderr and in a `settings` event.
  No decision is used, with a notice, when the record cannot be read,
  when on Unix it or the data folder can be changed by another user,
  or when `HOME` is unset. Outstanding for Windows parity: access
  control lists on the trust record, data folder, sessions folder and
  settings files are not checked; Unix permission checks cover them.
  The environment section (CTX-002) runs Git only in a trusted folder,
  with no optional locks and with the fsmonitor and every configured
  filter switched off, so a repository's Git configuration starts no
  program in either case, and the trust question says that trusting
  lets Git run. Hooks and tool servers do not exist yet (statement 1).
  Evidence: `crates/axio-runtime/src/environment/tests.rs`
  `the_branch_comes_from_head_and_an_untrusted_project_runs_no_git`,
  `a_configured_fsmonitor_never_runs` and
  `configured_filter_drivers_never_run`; `tests/cli/interactive/trust.rs`
  `trusting_a_folder_lists_what_would_apply_and_applies_only_what_narrows`,
  `declining_keeps_the_settings_off_and_is_not_asked_again`,
  `escape_leaves_the_question_for_the_next_session`,
  `a_trusted_folder_is_asked_about_again_when_its_shared_settings_change`,
  `a_trusted_folder_is_asked_about_again_when_only_its_local_overrides_change`,
  `a_decision_recorded_without_its_settings_is_asked_about_once` and
  `an_unusable_trust_record_is_reported_and_not_asked_about`;
  `crates/axio-runtime/src/settings/tests.rs`
  `trust_is_recorded_per_folder_in_the_data_folder`,
  `the_digest_covers_what_the_shared_file_would_apply`,
  `the_digest_covers_what_the_local_file_would_apply_too`,
  `trust_is_refused_from_a_record_or_folder_that_others_can_write` and
  `project_rules_can_narrow_permissions_but_never_widen_them`;
  `tests/cli/settings.rs`
  `an_untrusted_folder_lists_its_settings_and_a_trusted_one_only_narrows`,
  `changed_shared_settings_are_left_off_until_the_folder_is_trusted_again`,
  `committed_local_overrides_are_covered_by_the_trust_decision`,
  `untracked_local_overrides_are_covered_by_the_trust_decision`,
  `a_decision_recorded_without_its_settings_is_not_honoured`,
  `a_trust_record_others_can_write_is_not_honoured` and
  `without_a_home_folder_no_trust_is_honoured` ·
  **Docs.** [Settings and trust](../architecture.md#settings-and-trust)

## SEC-017 · Headless trust defaults

- **Need.** Headless runs cannot ask, and must still not run untrusted
  repository code.
- **Behaviour.** Headless and protocol runs never ask about trust. They
  skip untrusted repository items unless a saved decision or an explicit
  flag allows them, and report what was skipped in one line.
- **Scope.** `axio ask`, `axio rpc` and the Agent Client Protocol.
- **Depends on.** SEC-016, AUT-006
- **Acceptance.**
  1. A headless run in an untrusted folder starts none of its tool
     servers and prints one stderr line naming what was skipped.
  2. With the explicit flag, those items load.
  3. The run never waits for input.
- **Verification.** Scripted provider fixture
- **Stage.** 09 · **Status.** Planned · **Docs.** [Launch and first run](../interaction.md#launch-and-first-run)

## SEC-018 · Terminal-safe rendering of untrusted text

- **Need.** Text from a model, a tool or a file can carry escape
  sequences that change the clipboard, the title or what a link shows.
- **Behaviour.** Model output, tool output, file contents, tool-server
  text and stored sessions lose control characters, escape sequences and
  bidirectional overrides before they reach the terminal or the editor.
  Axio adds OSC 8 links itself, and they always show their target.
- **Scope.** Headless output to a terminal from Stage 03, and every
  interactive surface from Stage 05.
- **Depends on.** —
- **Acceptance.**
  1. A model answer containing an OSC 52 clipboard sequence writes no
     escape byte to a terminal.
  2. A bidirectional override in a file name is shown escaped.
  3. A link shows its real target next to its text.
- **Verification.** Unit test; PTY script
- **Stage.** 03 · **Status.** Partially implemented: statements 1 and 2
  hold for text the interactive session draws with the `axio-term`
  renderer, and for `axio ask`, which passes answer text bound for a
  terminal and every stderr line through the same sanitiser. It removes
  escape sequences even when a delta splits them. An answer redirected
  to a file or a pipe keeps the model's bytes, so a saved answer is what
  the model wrote. The `--json` stream escapes C1 and bidirectional
  controls as JSON escapes C0 controls, so no line carries one raw. Axio
  adds no links of its own, so statement 3 waits. Evidence:
  `crates/axio-term/src/sanitize.rs`
  (`clipboard_title_and_link_sequences_leave_no_escape_byte`,
  `a_sequence_split_across_pieces_is_removed_whole`,
  `bidirectional_controls_are_shown_escaped`),
  `crates/axio-term/tests/replay.rs` (`hostile`, where the emulator
  sees no title, clipboard or link), `tests/cli/controls.rs`
  (`an_answer_on_a_terminal_loses_escape_sequences_and_controls`,
  `a_sequence_left_open_on_a_terminal_ends_with_its_message`,
  `diagnostics_lose_escape_sequences_from_model_text`,
  `json_escapes_every_control_and_keeps_the_text` and
  `a_redirected_answer_keeps_the_model_bytes`) and `src/ask/json.rs`
  (`a_line_escapes_c1_and_bidirectional_controls_and_keeps_every_value`).
  · **Docs.** [Showing work](../interaction.md#showing-work),
  [Inline renderer](../architecture.md#inline-renderer),
  [Headless tasks](../architecture.md#headless-tasks)

## SEC-019 · Redact credentials from outputs

- **Need.** A key that reaches a log, session or export can leak.
- **Behaviour.** Credentials never reach logs, traces, errors, sessions or
  exports. Known credentials are removed by value. A matcher also catches
  common key, token and private-key shapes in stored text.
- **Scope.** Every path that writes text to disk or to stderr.
- **Depends on.** SES-001
- **Acceptance.**
  1. A provider error that echoes the request's key prints and stores the
     error without the key.
  2. A tool output containing a private key block is stored with that
     block redacted.
  3. An exported session contains no value from the credential store.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 06 · **Status.** Partially implemented: statement 1 holds
  for the Responses provider, which classifies an error by its status
  and structured code and never keeps or prints its body. Evidence:
  `classifies_failures_without_bodies_or_the_key` in
  `crates/axio-runtime/src/provider/tests.rs` answers with a body that
  echoes the key. A session export removes the values of credential
  environment variables, private-key blocks and common key and token
  shapes; evidence: `a_full_export_shows_calls_with_credentials_redacted`
  in `tests/cli/sessions.rs` and `src/redact/tests.rs`. Logs and other
  outputs do not use that matcher yet, and statement 3 is covered by
  `session_output_omits_saved_keys_and_custom_endpoint_values` in
  `tests/cli/sessions.rs` ·
  **Docs.** [Diagnostics](../target-architecture.md#diagnostics),
  [Responses provider](../architecture.md#responses-provider)

## SEC-020 · Secrets wiped from memory

- **Need.** Credentials that stay in memory or in error text are easier
  to leak.
- **Behaviour.** Credential buffers are zeroed when freed. Provider error
  text is scrubbed of the request's credentials. A stalled secret paste
  is wiped from the editor.
- **Scope.** Credentials Axio holds. Not included: memory of child
  processes.
- **Depends on.** SEC-019
- **Acceptance.**
  1. A test allocator shows a credential buffer zeroed after drop.
  2. A secret paste that stalls is cleared and never shown.
- **Verification.** Unit test; PTY script
- **Stage.** 13 · **Status.** Planned · **Docs.** [Launch and first run](../interaction.md#launch-and-first-run)

## SEC-021 · Encrypted secrets vault

- **Need.** Credentials at rest must be protected.
- **Behaviour.** Not planned. Axio stores credentials in the operating
  system keychain, with a private file as fallback.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider if a supported platform has no keychain and private file
     permissions are shown to be insufficient.
- **Verification.** Manual check
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## SEC-022 · Credential transport safety

- **Need.** A credential must reach only the service it belongs to.
- **Behaviour.** Requests that carry credentials never follow redirects.
  Custom endpoints require HTTPS. The one exception is a local model
  server the user configured explicitly, which may use plain HTTP only
  when the address actually connected is loopback. A cloud provider's
  credential is never sent to a local server
  ([decision 19](../decisions.md#19--local-model-servers)). Addresses
  opened during sign-in must be normalised web addresses.
- **Scope.** The network door.
- **Depends on.** —
- **Acceptance.**
  1. A redirect in answer to a credentialed request is reported as an
     error and not followed.
  2. A custom endpoint using plain HTTP on a non-loopback address is
     refused.
  3. A sign-in address with a non-web scheme is refused.
  4. A name that resolves beyond loopback is refused for plain HTTP,
     and a local server never receives a cloud provider's credential.
- **Verification.** Unit test against a loopback server
- **Stage.** 03 · **Status.** Partially implemented: statements 1, 2
  and 4 hold for the Responses, Messages and Chat Completions
  providers, the only senders of credentials so far. Plain HTTP is
  allowed only to a loopback address or `localhost`, or to an endpoint
  the user marked local, and the transport then connects only when the
  resolved addresses and the connection's peer are loopback. A local
  endpoint never takes its key from `OPENAI_API_KEY`,
  `ANTHROPIC_API_KEY` or a remote endpoint's variable, and the
  development endpoints that replace the built-in ones take theirs only
  from `AXIO_DEV_KEY`, so a cloud key goes only to its official
  endpoint. There is no shared network door yet, and no sign-in
  (statement 3). Evidence: `never_follows_a_redirect_with_the_key`,
  `refuses_plain_http_beyond_loopback` and
  `a_plain_http_endpoint_must_connect_to_loopback` in
  `crates/axio-runtime/src/provider/tests.rs`;
  `never_follows_a_redirect_with_or_without_a_key`,
  `a_local_server_must_be_reached_on_a_loopback_address` and
  `only_a_local_endpoint_may_use_plain_http` in
  `crates/axio-runtime/src/provider/tests/chat.rs`;
  `a_loopback_request_connects_only_to_loopback_addresses` in
  `crates/axio-runtime/src/tests.rs`;
  `an_endpoint_with_a_mistake_is_reported_and_still_claims_its_name` in
  `crates/axio-runtime/src/settings/tests.rs`; and
  `a_local_endpoint_never_takes_a_cloud_key`,
  `an_endpoint_not_marked_local_needs_https` and
  `a_development_endpoint_gets_the_development_key_and_never_a_cloud_key`
  in `tests/cli/endpoints.rs` ·
  **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation),
  [HTTPS transport](../architecture.md#https-transport),
  [Responses provider](../architecture.md#responses-provider),
  [Chat Completions provider](../architecture.md#chat-completions-provider)

## SEC-023 · Child environment control

- **Need.** Child processes should not inherit credentials meant for
  Axio.
- **Behaviour.** The process door decides which variables a child
  receives. Axio's provider credentials and internal tokens are removed
  from inherited environments.
- **Scope.** Every child process: commands, hooks, tool servers and
  extensions.
- **Depends on.** —
- **Acceptance.**
  1. A provider key set in Axio's environment is absent from a command's
     environment.
  2. A variable the user allows by name is passed through.
  3. The environment changes for a command are listed in its approval
     prompt.
- **Verification.** Unit test
- **Stage.** 04 · **Status.** Partially implemented: statements 1 and 2
  hold for shell commands. The process door passes a child only the
  variables its caller lists. The shell tool lists Axio's environment
  without `OPENAI_API_KEY` and `ANTHROPIC_API_KEY`, the variables of
  the first two providers, unless the host allows one by name. The CLI
  also withholds `AXIO_DEV_KEY` and every endpoint's key variable from
  the user's settings.
  Statement 3 waits for approvals. Evidence:
  `crates/axio-runtime/tests/children/door.rs`
  `a_child_runs_in_its_directory_with_only_the_variables_given`;
  `crates/axio-runtime/tests/children/shell.rs`
  `commands_see_the_marker_but_not_withheld_credentials` ·
  **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation)

## SEC-024 · Safe web fetch against internal addresses

- **Need.** A fetched URL must not reach services on the user's machine
  or network.
- **Behaviour.** Web fetch resolves the host, pins the resolved address
  and refuses private, loopback and link-local targets in every
  encoding. Each redirect is checked again.
- **Scope.** Axio's fetch and search tools.
- **Depends on.** TOOL-025
- **Acceptance.**
  1. URLs for `127.0.0.1`, `[::1]`, `0x7f.1` and a name that resolves to
     a private address are refused.
  2. A redirect from a public address to a private one is refused.
  3. The connection uses the address that was checked.
- **Verification.** Unit test
- **Stage.** 09 · **Status.** Planned · **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation)

## SEC-025 · No telemetry

- **Need.** Users must know nothing leaves their machine without their
  knowledge.
- **Behaviour.** Axio sends no telemetry. The only network requests are
  those the user's configuration causes, such as provider calls. Any
  future opt-in reporting needs its own design and a visible control.
- **Scope.** All modes.
- **Depends on.** —
- **Acceptance.**
  1. A headless run against a loopback provider opens connections only to
     that provider.
  2. Local commands open no connection.
- **Verification.** Scripted provider fixture
- **Stage.** 03 · **Status.** Planned · **Docs.** [Deliberately later](../vision.md#deliberately-later)

## SEC-026 · Undo file changes

- **Need.** A wrong change must be easy to reverse without losing edits
  the user made since.
- **Behaviour.** The change ledger records hashes before and after each
  file tool change, and the prior bytes. `/undo` lists the files in the
  latest change set and restores each only if it still matches the hash
  Axio recorded after its own write. If any file has changed, nothing is
  restored until the user chooses. Restores are atomic.
- **Scope.** Changes made by Axio's file tools. Files changed by commands
  are listed as untracked and never restored automatically.
- **Depends on.** TOOL-005, TOOL-010, SES-001
- **Acceptance.**
  1. After Axio edits `a.txt` and `b.txt` and the user edits `b.txt`,
     `/undo` alone changes nothing.
  2. Choosing to restore the others restores only `a.txt`, byte for
     byte.
  3. A file changed by a command is listed as untracked and not
     restored.
- **Verification.** Unit test; PTY script
- **Stage.** 06 · **Status.** Implemented. Statements 1 to 3 hold. Every
  `edit_file` and `write_file` call stores its prior and written bytes
  atomically as private content-addressed blobs beside `sessions/` and
  records `file_change` hashes in the session log; shell commands snapshot
  the workspace (skipping ignored files, protected folders and files
  guarded by `read_file` rules) and record `command_changes`. `/undo`
  collapses the latest un-undone turn's file-tool edits, checks every
  file's current hash against Axio's recorded write hash, restores
  atomically while preserving exact bytes and permissions when nothing
  changed, or holds all restores on any conflict until the user chooses
  `r` (restore only unchanged files), `d` (show the diff) or `Esc`
  (cancel). Files changed by commands are listed separately as untracked
  and never restored automatically. Completed edits from interrupted turns
  and prior sessions survive resume. Evidence:
  `crates/axio-runtime/src/session/tests/undo.rs`
  (`blobs_are_content_addressed_private_link_safe_and_verified`,
  `turn_changes_collapse_edits_and_undo_restores_byte_exact_and_permissions`,
  `undo_refuses_to_overwrite_manual_edit_and_selective_restore_keeps_it`,
  `snapshot_detects_created_modified_same_length_and_deleted_files_skipping_ignored`,
  `undo_refuses_symlinks_hardlinks_and_corrupt_or_missing_blobs`,
  `conflict_diff_shows_unified_diff_and_handles_removed_and_binary_files`,
  `undo_history_survives_compaction_and_branches_keep_their_own_changes`,
  `undo_records_forget_restored_files_from_seen_on_resume`) and
  `tests/cli/interactive/undo.rs`
  (`undo_restores_edited_and_created_files_byte_exact_and_sequentially`,
  `undo_refuses_to_overwrite_a_manual_edit_and_r_restores_only_the_other_file`,
  `undo_lists_files_changed_by_commands_as_untracked_and_never_restores_them`,
  `undo_survives_resume_and_resume_summarises_changed_and_externally_edited_files`,
  `undo_reverts_completed_edit_from_an_interrupted_turn`,
  `undo_with_no_clean_files_offers_diff_and_cancel_only`) · **Docs.** [Sessions in the interface](../interaction.md#sessions-in-the-interface), [Session log](../architecture.md#session-log)

## SEC-027 · Review a turn's file changes

- **Need.** Users want to review, keep or revert changes per file or
  hunk, across sessions and clients.
- **Behaviour.** The change ledger becomes a review surface. Any host can
  list a turn's changes with their turn, tool call and agent, read each
  file's before state, and keep or revert per file or hunk through one
  checked command that refuses to overwrite later edits.
- **Scope.** Terminal and protocol hosts.
- **Depends on.** SEC-026
- **Acceptance.**
  1. Listing a turn's changes gives each file with its turn, tool call
     and agent.
  2. Reverting one hunk leaves the other hunks of that file unchanged.
  3. A revert of a file changed since is refused and names it.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 14 · **Status.** Planned · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## SEC-028 · Git checkpoints per turn

- **Need.** Restoring files when branching a session.
- **Behaviour.** Not planned. The change ledger restores files without
  writing to the user's repository.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider if the research in SEC-034 shows the ledger cannot cover
     changes made by commands.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Sessions in the interface](../interaction.md#sessions-in-the-interface)

## SEC-029 · Rules with checked examples

- **Need.** A permission rule that does not match what its author meant
  is worse than no rule.
- **Behaviour.** A rule can carry examples that it must match and must
  not match. Axio checks them when the rules load and reports a failing
  rule with its file and line, without loading it.
- **Scope.** Allow, ask and deny rules.
- **Depends on.** SEC-004
- **Acceptance.**
  1. A rule whose must-match example fails is not loaded and is
     reported.
  2. A rule whose examples pass loads and behaves as before.
- **Verification.** Unit test
- **Stage.** 09 · **Status.** Planned · **Docs.** [Permissions and containment](../target-architecture.md#permissions-and-containment)

## SEC-030 · Escalation on denial

- **Need.** Asking before every command is slow; running everything
  uncontained is unsafe.
- **Behaviour.** Commands run contained first. When containment blocks
  one, Axio names the blocked authority, such as a network host, and
  asks to rerun the command with only that authority. Effects of the
  contained attempt stay and are shown.
- **Scope.** Platforms with working containment.
- **Depends on.** SEC-013, SEC-001
- **Acceptance.**
  1. A command that writes in the repository and then fetches asks
     nothing until the network block, and the prompt names only the
     network target.
  2. Declining reruns nothing.
  3. Approving reruns the command once with only the named authority.
- **Verification.** PTY script on Linux and macOS
- **Stage.** 09 · **Status.** Planned · **Docs.** [Review and permission](../interaction.md#review-and-permission)

## SEC-031 · One policy for commands and file tools

- **Need.** A sandbox that limits commands but not Axio's own file tools
  leaves a gap.
- **Behaviour.** The same containment policy, including writable roots
  and protected paths, applies to Axio's file tools and to commands.
  Protected paths stay read-only or hidden inside writable roots.
- **Scope.** All built-in file tools.
- **Depends on.** SEC-008, SEC-013
- **Acceptance.**
  1. A file tool write outside the writable roots is refused under the
     same policy that blocks a command.
  2. A file hidden by the policy cannot be read by the read tool.
- **Verification.** Unit test
- **Stage.** 09 · **Status.** Planned · **Docs.** [Permissions and containment](../target-architecture.md#permissions-and-containment)

## SEC-032 · Network access per command

- **Need.** Network access is the main way data leaves the machine.
- **Behaviour.** Network access is on or off per command, enforced by the
  operating system rather than by proxy variables. Host allowlists for
  commands go through a proxy later and are documented as advisory,
  because many programs ignore proxy settings.
- **Scope.** Commands on platforms with containment. Axio's own fetch
  tools follow SEC-007.
- **Depends on.** SEC-013
- **Acceptance.**
  1. With network off, a contained command that ignores proxy variables
     still cannot connect.
  2. The approval prompt shows the network setting for the command.
- **Verification.** Scripted provider fixture on Linux and macOS
- **Stage.** 09 · **Status.** Planned · **Docs.** [09 · Containment](../roadmap.md#09--containment)

## SEC-033 · Pending approvals survive a restart

- **Need.** An approval left waiting when Axio stops should not be lost
  or answered by mistake later.
- **Behaviour.** Pending approvals and questions are saved with the
  session. On resume they are checked again: a request whose action or
  files changed is withdrawn; the rest are offered again.
- **Scope.** Terminal and protocol hosts.
- **Depends on.** SEC-001, SES-001
- **Acceptance.**
  1. After a kill while an approval waits, resuming shows the same
     request.
  2. If the file changed in between, the request is withdrawn with the
     stale notice.
  3. Nothing runs on resume without a new answer.
- **Verification.** Unit test; PTY script
- **Stage.** 06 · **Status.** Planned · **Docs.** [Review and permission](../interaction.md#review-and-permission)

## SEC-034 · Undo for command changes in writable roots

- **Need.** Changes made by commands cannot be undone today.
- **Behaviour.** To be decided. Axio could snapshot the writable roots
  before each contained command and offer to restore them. Open
  question: can this stay within the per-command overhead budget on
  large repositories, for example with copy-on-write file systems?
- **Scope.** Contained commands in writable roots.
- **Depends on.** SEC-013, SEC-026
- **Acceptance.**
  1. A measurement reports the snapshot cost per command for small and
     large repositories on each platform.
  2. A decision is recorded with that measurement.
- **Verification.** Hosted benchmark
- **Stage.** 14 · **Status.** Research required · **Docs.** [Sessions in the interface](../interaction.md#sessions-in-the-interface)

## SEC-035 · Intent-scoped least privilege

- **Need.** Fixed profiles grant more than most tasks need.
- **Behaviour.** To be decided. A task or delegated agent would declare
  the paths, hosts and commands it needs. Axio would compile that into a
  containment profile and a network allowlist for the step or agent, and
  turn violations into structured approval requests. Open question: can
  a model declare its needs accurately enough that this asks less often
  than a fixed profile?
- **Scope.** Platforms with containment.
- **Depends on.** SEC-013, SEC-030, ORC-010
- **Acceptance.**
  1. A declared scope produces a profile that blocks a write outside the
     declared paths.
  2. A measurement on a fixed task set compares prompts per task with a
     fixed workspace profile.
- **Verification.** Scripted provider fixture; live run
- **Stage.** 14 · **Status.** Research required · **Docs.** [14 · Beyond](../roadmap.md#14--beyond)
