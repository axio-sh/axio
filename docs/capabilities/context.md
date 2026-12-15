# Context

What the model receives with each request and how users can see it: the
system prompt, environment, `AGENTS.md` instructions, prompt caching and
context use. [Context](../target-architecture.md#context) and
[prompt caching](../target-architecture.md#providers-and-models) in the
target architecture set the design. Skills follow the Agent Skills
format and are specified under [extensions](extensions.md). Compaction
and the session records behind the model input are in
[sessions](sessions.md).

| ID | Capability | Core | Stage | Status |
| --- | --- | :---: | --- | --- |
| CTX-001 | Compact built-in system prompt | ✓ | 04 | Partially implemented |
| CTX-002 | Environment context | ✓ | 04 | Implemented |
| CTX-003 | Point the model at Axio's documentation |  | 13 | Deferred |
| CTX-004 | Replace or extend the system prompt |  | 08 | Planned |
| CTX-005 | `AGENTS.md` instruction files | ✓ | 07 | Partially implemented |
| CTX-006 | Nested instructions loaded on first use |  | 07 | Planned |
| CTX-007 | Instruction and context size limits |  | 07 | Partially implemented |
| CTX-008 | Link policy for instruction files |  | 07 | Implemented |
| CTX-009 | Instruction change detection |  | 13 | Planned |
| CTX-010 | Instructions in linked worktrees |  | 11 | Planned |
| CTX-011 | Rules folders |  | 13 | Deferred |
| CTX-012 | Draft a project instruction file |  | 13 | Planned |
| CTX-013 | Byte-stable prompt prefix | ✓ | 04 | Planned |
| CTX-014 | Context changes appended as notes |  | 07 | Partially implemented |
| CTX-015 | Provider prompt-cache controls | ✓ | 08 | Planned |
| CTX-016 | Prompt cache warming |  | 13 | Planned |
| CTX-017 | Server-side conversation continuation |  | 13 | Deferred |
| CTX-018 | Context use reporting | ✓ | 07 | Partially implemented |
| CTX-019 | Context view |  | 08 | Planned |
| CTX-020 | Reviewable persistent memory |  | 13 | Deferred |
| CTX-021 | Ranked repository map |  | 13 | Research required |
| CTX-022 | Flag instructions from untrusted folders |  | 09 | Planned |
| CTX-023 | Edit the context deliberately |  | 14 | Planned |
| CTX-024 | Notes on code changed since it was read |  | 14 | Research required |
| CTX-025 | Cache effectiveness per request |  | 08 | Planned |
| CTX-026 | Learned context selection |  | 14 | Research required |

## CTX-001 · Compact built-in system prompt

- **Need.** Every request pays for the system prompt, so it must be short
  and say only what changes behaviour.
- **Behaviour.** A short, sectioned prompt covers identity, workspace
  behaviour, tool use, safety and verification. Its fixed token overhead
  is measured by a test.
- **Scope.** The built-in prompt. Replacing it is CTX-004.
- **Depends on.** —
- **Acceptance.**
  1. A test records the prompt's size and fails when it grows without an
     updated budget and a reason in the pull request.
  2. Each section can be identified in the session record (SES-042).
  3. The prompt is identical across runs with the same version and
     settings.
- **Verification.** Unit test.
- **Stage.** 04 · **Status.** Partially implemented: statements 1 and 3
  hold. The prompt is a constant of four sections, held to a 1,024-byte
  budget, and is the same on every run. The Responses provider sends it
  as the request's `instructions` and the Messages provider as the
  system prompt, which ends the cached prefix. Identifying its sections
  in the session record waits for SES-042. Evidence: `src/context.rs`
  `the_built_in_prompt_is_sectioned_and_within_its_budget`;
  `tests/cli.rs`
  `an_anthropic_model_edits_a_file_through_the_messages_provider` ·
  **Docs.** [Instructions and compaction](../architecture.md#instructions-and-compaction)

## CTX-002 · Environment context

- **Need.** The model needs to know where it is working and with what
  authority.
- **Behaviour.** The model receives the working directory, operating
  system, shell, date, model identity, permission mode and a bounded git
  summary. Values that can change during a session are sent after the
  stable prefix.
- **Scope.** Not included: environment variable values, which could hold
  secrets.
- **Depends on.** CTX-013
- **Acceptance.**
  1. A scripted request contains each listed field.
  2. The git summary stays within its documented byte cap in a
     repository with 10,000 changed files.
  3. No environment variable value appears in the request.
- **Verification.** Scripted provider fixture.
- **Stage.** 04 · **Status.** Implemented, in `axio ask` and the
  interactive session alike. The section is gathered once when a session
  is created, recorded in its header and sent unchanged as the last
  section of the instructions, including after resume, automatic
  compaction and `/compact`, which replace only the conversation. The
  summary request has its own instructions, so the section never enters
  a summary. The model here is the starting model. CTX-014 records later
  model choices with the prompts they affect. The branch comes from reading `HEAD` without running
  Git. Git reads the working tree only in a project whose settings the
  user trusted, with its configured fsmonitor hook and filters switched
  off, and elsewhere the section says it was not read. The fsmonitor,
  filter and slow-Git tests run on Unix only. Evidence:
  `src/context.rs`
  `the_environment_section_names_each_field_and_ends_the_instructions`,
  `the_environment_section_stays_within_its_budget` and
  `ten_thousand_changes_keep_the_git_summary_within_its_cap`;
  `crates/axio-runtime/src/environment/tests.rs`
  `a_configured_fsmonitor_never_runs`,
  `configured_filter_drivers_never_run` and
  `the_branch_comes_from_head_and_an_untrusted_project_runs_no_git`;
  `tests/cli/environment.rs`
  `the_environment_reaches_the_model_and_keeps_its_bytes_across_steps_and_resume`,
  `automatic_compaction_keeps_the_environment_once_in_the_instructions`
  and `a_trusted_repository_shows_its_working_tree`;
  `tests/cli/interactive/environment.rs`
  `the_environment_is_gathered_once_and_kept_through_compaction_and_resume` ·
  **Docs.** [Instructions and compaction](../architecture.md#instructions-and-compaction)

## CTX-003 · Point the model at Axio's documentation

- **Need.** Users ask Axio how to configure or extend itself.
- **Behaviour.** The prompt would point at installed documentation and
  examples.
- **Scope.** Installed documentation.
- **Depends on.** CTX-001
- **Acceptance.**
  1. The pointer adds a fixed, measured number of tokens.
  2. The model can read the documentation with the file tools.
- **Verification.** Scripted provider fixture.
- **Stage.** 13 · **Status.** Deferred. Installed documentation does not
  exist yet. Revisit when it ships with the binary. · **Docs.** [Distribution](../target-architecture.md#distribution)

## CTX-004 · Replace or extend the system prompt

- **Need.** Some users and teams need different standing instructions.
- **Behaviour.** A flag, a user setting or a prompt file can replace or
  extend the built-in prompt. Environment and instruction context still
  apply. A replacement supplied by a repository needs a recorded trust
  decision.
- **Scope.** User and trusted project sources.
- **Depends on.** CTX-001, SEC-016
- **Acceptance.**
  1. An extension appears after the built-in prompt; a replacement
     removes it.
  2. Environment context and `AGENTS.md` instructions are present either
     way.
  3. A project-supplied replacement in an untrusted folder is ignored and
     reported.
- **Verification.** Scripted provider fixture.
- **Stage.** 08 · **Status.** Planned · **Docs.** [Configuration](../target-architecture.md#configuration)

## CTX-005 · `AGENTS.md` instruction files

- **Need.** Repositories describe their conventions in `AGENTS.md`, and
  Axio must follow them.
- **Behaviour.** At start, Axio loads a personal instruction file from
  the user directory and `AGENTS.md` files from the repository root to
  the working directory, closer files taking precedence. Outside a
  repository the walk stops at the home directory. Axio shows which files
  loaded.
- **Scope.** The `AGENTS.md` format, which Axio reads for
  interoperability.
- **Depends on.** —
- **Acceptance.**
  1. In a synthetic repository with root and nested `AGENTS.md` files,
     the files from the root to the working directory are loaded in
     order.
  2. No file above the repository root is loaded.
  3. The loaded files are listed in the context view and the session.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 07 · **Status.** Partially implemented: statements 1 and 2
  hold, and statement 3 for the session: an `instructions` record, an
  `instructions` JSON event and, in the interactive session, a notice
  list the files. The context view is CTX-019. Evidence:
  `crates/axio-runtime/src/instructions/tests.rs`
  `files_load_from_the_repository_root_to_the_working_directory` and
  `outside_a_repository_the_walk_stops_at_home`; `tests/cli.rs`
  `instruction_files_reach_the_model_and_are_listed`;
  `tests/cli/interactive.rs`
  `compaction_keeps_prompts_and_answers_and_the_next_request_carries_it`;
  `crates/axio-runtime/src/provider/tests/anthropic.rs`
  `sends_the_instructions_and_a_compacted_conversation` ·
  **Docs.** [Instructions and compaction](../architecture.md#instructions-and-compaction)

## CTX-006 · Nested instructions loaded on first use

- **Need.** Large repositories keep folder-specific instructions that
  matter only when work reaches that folder.
- **Behaviour.** A nested `AGENTS.md` loads when a tool first touches its
  folder. It is appended as a note, so the prompt prefix stays stable,
  and later turns are reminded that it still applies.
- **Scope.** Folders inside the repository.
- **Depends on.** CTX-005, CTX-014
- **Acceptance.**
  1. Reading a file in a folder with its own `AGENTS.md` adds that file
     to the next request once.
  2. The prompt prefix is byte-identical before and after.
  3. A folder never touched contributes nothing.
- **Verification.** Scripted provider fixture.
- **Stage.** 07 · **Status.** Planned · **Docs.** [Context](../target-architecture.md#context)

## CTX-007 · Instruction and context size limits

- **Need.** A huge instruction file or skill list must not crowd out the
  task.
- **Behaviour.** Instruction files, skill descriptions and tool
  declarations have caps per file and in total, applied in a documented
  priority order. Truncation is reported in the context view. Caps can
  be changed in settings or by flag.
- **Scope.** Everything Axio adds to the request on its own.
- **Depends on.** CTX-005
- **Acceptance.**
  1. A file over its cap is truncated with a visible notice.
  2. When the total cap is reached, lower-priority items are dropped
     first and listed.
  3. A changed cap takes effect in the next session.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 07 · **Status.** Partially implemented: every statement
  holds for instruction files, with 32 KiB per file and 64 KiB in total
  by default. A cut file is marked for the model and reported on stderr
  or as a notice, and files left out at the total are listed. The caps
  are the settings `instructions.max_file_bytes` and
  `instructions.max_total_bytes`, read from the user's settings when a
  session or run starts; a project cannot set them, and there is no flag
  for them. Skills and tool declarations have no caps
  yet. Evidence:
  `crates/axio-runtime/src/instructions/tests.rs`
  `a_file_over_its_limit_is_cut_and_marked` and
  `the_total_limit_drops_files_farthest_from_the_work_first`;
  `tests/cli.rs` `instruction_files_reach_the_model_and_are_listed`;
  `tests/cli/settings.rs` `instruction_limits_come_from_settings` ·
  **Docs.** [Instructions and compaction](../architecture.md#instructions-and-compaction)

## CTX-008 · Link policy for instruction files

- **Need.** A symbolic link could make a repository load instructions
  from anywhere on the machine.
- **Behaviour.** A project instruction file may link only to a file
  inside its own folder. A personal instruction file may link within the
  home directory. Other links are refused and reported.
- **Scope.** All instruction files.
- **Depends on.** CTX-005
- **Acceptance.**
  1. A project `AGENTS.md` linking outside its folder is not loaded and
     is reported.
  2. A link within the folder loads normally.
- **Verification.** Unit test.
- **Stage.** 07 · **Status.** Implemented: links are tested on Unix;
  Windows runs the same check without a link test. Evidence:
  `crates/axio-runtime/src/instructions/tests.rs`
  `a_link_may_lead_only_inside_its_own_folder` and
  `a_personal_file_may_link_within_home`; `tests/cli.rs`
  `an_instruction_file_linking_outside_its_folder_is_not_loaded` ·
  **Docs.** [Instructions and compaction](../architecture.md#instructions-and-compaction)

## CTX-009 · Instruction change detection

- **Need.** Instructions edited during a session should take effect.
- **Behaviour.** Before each turn, Axio checks loaded instruction files
  for changes and appends an update note when one changed.
- **Scope.** Files already loaded.
- **Depends on.** CTX-014
- **Acceptance.**
  1. Editing a loaded `AGENTS.md` between turns adds one update note.
  2. The prompt prefix is unchanged.
- **Verification.** Scripted provider fixture.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Context](../target-architecture.md#context)

## CTX-010 · Instructions in linked worktrees

- **Need.** A worktree nested inside the main checkout would otherwise
  load the same instructions twice.
- **Behaviour.** In a linked worktree inside the main repository,
  instruction files from the main checkout that duplicate the worktree's
  own are skipped.
- **Scope.** Git worktrees, including those created for delegated agents.
- **Depends on.** CTX-005, ORC-001
- **Acceptance.**
  1. A worktree nested in its main checkout loads each instruction file
     once.
  2. The skipped files are listed.
- **Verification.** Unit test.
- **Stage.** 11 · **Status.** Planned · **Docs.** [Orchestration](../target-architecture.md#orchestration)

## CTX-011 · Rules folders

- **Need.** Some projects keep instruction fragments in a dedicated
  folder.
- **Behaviour.** Rule files from a conventional folder would be listed in
  the prompt.
- **Scope.** Project folders.
- **Depends on.** CTX-005
- **Acceptance.**
  1. Listed rules are capped like instructions.
  2. Untrusted folders contribute nothing.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Deferred. No open format exists for rules
  folders, and `AGENTS.md` and skills cover the need. Revisit if an open
  convention emerges. · **Docs.** [Context](../target-architecture.md#context)

## CTX-012 · Draft a project instruction file

- **Need.** Repositories without `AGENTS.md` would benefit from one.
- **Behaviour.** A command asks the model to draft or improve the
  project's `AGENTS.md`. The result is a normal edit shown as a diff for
  approval.
- **Scope.** The repository root file.
- **Depends on.** CTX-005, TUI-034
- **Acceptance.**
  1. The command produces a proposed edit, not a direct write.
  2. Declining leaves the repository unchanged.
- **Verification.** Scripted provider fixture.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Review and permission](../interaction.md#review-and-permission)

## CTX-013 · Byte-stable prompt prefix

- **Need.** Provider caches only help when the start of each request is
  identical.
- **Behaviour.** The system prompt, instructions and tool declarations
  form a byte-stable prefix shared across steps. Per-step context sits
  after it. Rarely used tools sit behind a search tool so the declaration
  list does not change mid-session. Stored messages keep their encoded
  bytes so a request is assembled, not re-serialised.
- **Scope.** Every wire format.
- **Depends on.** CTX-001
- **Acceptance.**
  1. In a scripted ten-step turn, the prefix bytes are identical in every
     request.
  2. Enabling a tool from search does not change the prefix.
  3. Building a request with 1,000 messages re-encodes none of the stored
     messages.
- **Verification.** Scripted provider fixture; unit test with allocation
  counts.
- **Stage.** 04 · **Status.** Planned. The environment section of
  CTX-002 ends the instructions and is recorded with the session, so it
  sends the same bytes in every request of a session, including after
  resume, and leaves the built-in prompt and instruction files before it
  unchanged from one session to the next. · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## CTX-014 · Context changes appended as notes

- **Need.** Changes during a session must reach the model without
  breaking the cache.
- **Behaviour.** Changes to model or provider, working directory, git state, permission
  mode, prompt sections, tools or reasoning effort are appended as update
  notes and recorded in the session, instead of rewriting the prefix.
- **Scope.** All mid-session changes Axio knows about.
- **Depends on.** CTX-013, SES-042
- **Acceptance.**
  1. Changing the permission mode mid-session adds one note and leaves
     the prefix byte-identical.
  2. Each note is recorded so replay reproduces it.
  3. Switching models or resuming with a different provider or model adds
     one note to the next prompt and leaves the original instructions intact.
- **Verification.** Scripted provider fixture.
- **Stage.** 07 · **Status.** Partially implemented. Model changes meet
  statements 2 and 3. Other context updates remain planned. See
  `model_changes_are_replayed_once_without_rewriting_the_environment`
  and `the_model_picker_changes_the_next_request_and_keeps_the_conversation`.
  `switching_providers_with_the_same_model_id_updates_the_conversation`
  covers changing only the provider. An old log without model metadata
  gets one note even if the model may be unchanged. See
  `branching_before_an_old_logs_first_prompt_supplies_the_current_model`. · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## CTX-015 · Provider prompt-cache controls

- **Need.** Some providers bill cached prefixes at a lower rate only when
  the request asks for it.
- **Behaviour.** Cache breakpoints, retention and session-affinity keys
  are set per provider from the model registry, so repeated prefixes are
  billed at cache rates.
- **Scope.** Providers that support explicit caching.
- **Depends on.** CTX-013, PRV-001
- **Acceptance.**
  1. A scripted Anthropic Messages request carries breakpoints at the
     documented positions.
  2. Providers without explicit caching receive no cache fields.
  3. Cache reads and writes from the response are recorded as usage.
- **Verification.** Scripted provider fixture.
- **Stage.** 08 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## CTX-016 · Prompt cache warming

- **Need.** A cache that expires during a pause makes the next request
  slower and dearer.
- **Behaviour.** When enabled, Axio sends a minimal request while idle to
  keep the cache warm, only when the estimated saving exceeds its cost
  and within a time limit. Each such request is shown and counted.
- **Scope.** Opt-in, off by default, with a cost ceiling.
- **Depends on.** CTX-015
- **Acceptance.**
  1. With the setting off, an idle session makes no request.
  2. With it on, no warming request is sent after the time limit or
     above the cost ceiling.
  3. Each warming request appears as an activity row with its cost.
- **Verification.** Scripted provider fixture with a controlled clock.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## CTX-017 · Server-side conversation continuation

- **Need.** Some providers keep conversation state and accept only the
  new messages.
- **Behaviour.** When the prefix is unchanged, Axio would send only new
  messages to such providers.
- **Scope.** Providers with server-side threads.
- **Depends on.** CTX-013
- **Acceptance.**
  1. The full request can still be rebuilt from the session log.
  2. A changed prefix falls back to a full request.
- **Verification.** Scripted provider fixture.
- **Stage.** 13 · **Status.** Deferred. Full requests keep the log the
  exact record of what the model saw and keep data off provider storage.
  Revisit if measurements show large savings with exact replay intact. ·
  **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## CTX-018 · Context use reporting

- **Need.** Users and integrators need to know how close a session is to
  the model's limit.
- **Behaviour.** Context use against the model's window is shown in the
  status line and reported in events, from provider-confirmed counts
  where available and a character estimate otherwise, marked as such.
- **Scope.** Every host.
- **Depends on.** PRV-001, RUN-040
- **Acceptance.**
  1. After each response, the status line shows the confirmed use as a
     percentage of the window.
  2. Before the first response, the estimate is marked as estimated.
  3. The same value appears in the JSON event stream.
- **Verification.** Scripted provider fixture; replay.
- **Stage.** 07 · **Status.** Partially implemented. Context use is
  the latest reply's reported input and output, not the turn's sum,
  against the model's window from the registry or an endpoint's
  `context_windows`. Each turn's usage line, in the interactive session
  and on `axio ask`'s stderr, ends with it, such as `context 529 of
  2,000 tokens (26%)`. The editor also shows context after a turn when space
  permits (TUI-045, `src/interactive/status.rs`). An estimate has `~`,
  with `estimated` in `/usage` and headless text. Axio estimates before
  any reply, after a reply without usage and once tool results follow
  the latest count (statement 2). `axio ask --json` reports the same
  value as `context` in each turn reply's `step.usage` and in the
  result, with `estimated`, and a null window and share where the
  window is unknown (statement 3). Evidence: `tests/cli/context_use.rs`
  `context_use_is_the_latest_reply_against_the_window_in_the_line_and_the_events`
  and
  `context_use_is_estimated_before_any_reply_or_without_a_count_and_an_unknown_window_says_so`;
  `tests/cli/interactive.rs`
  `the_turn_line_shows_context_use_against_the_window` and
  `switching_to_an_endpoint_uses_its_window_and_reestimates_the_conversation`;
  `crates/axio-core/src/tests/context.rs`
  `context_use_is_reported_only_while_nothing_after_the_count_is_estimated` ·
  **Docs.** [Status line](../interaction.md#showing-work),
  [Instructions and compaction](../architecture.md#instructions-and-compaction)

## CTX-019 · Context view

- **Need.** Users need to see what the model will receive, what it costs
  and why each item is there.
- **Behaviour.** A command shows the next request's parts: system prompt,
  instructions, skills, tool declarations per source, each tool server
  and messages. Each part shows its size, estimated cost and the reason
  it is present, such as the rule or tool call that loaded it.
- **Scope.** The active branch. Reads local state only.
- **Depends on.** CTX-018, SES-042
- **Acceptance.**
  1. The parts sum to the reported context use.
  2. Each loaded instruction file and its reason are listed.
  3. Opening the view sends no request.
- **Verification.** Unit test; PTY script.
- **Stage.** 08 · **Status.** Planned · **Docs.** [Context](../target-architecture.md#context)

## CTX-020 · Reviewable persistent memory

- **Need.** Facts learnt in one session could help later ones.
- **Behaviour.** A private store would accept candidate facts, refuse
  secrets and require the user's review before use.
- **Scope.** User-reviewed facts only.
- **Depends on.** —
- **Acceptance.**
  1. No fact is used before the user approves it.
  2. A candidate containing a synthetic credential is refused.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Deferred. `AGENTS.md` and the compaction
  ledger cover durable instructions under the user's control. Revisit with
  evidence that users want model-proposed facts across sessions. ·
  **Docs.** [Context](../target-architecture.md#context)

## CTX-021 · Ranked repository map

- **Need.** The model wastes steps finding where things are in an
  unfamiliar repository.
- **Behaviour.** An incremental index of definitions and references would
  give the model a ranked map of the repository's most relevant
  signatures, as a tool or as a note after the stable prefix.
- **Scope.** Local parsing only; no language server required.
- **Depends on.** CTX-013
- **Acceptance.**
  1. The map fits a configurable token budget.
  2. Updating the map does not change the prompt prefix.
  3. On a fixed task set, steps to the first relevant read fall.
- **Verification.** Unit test; live run on a fixed task set when
  authorised.
- **Stage.** 13 · **Status.** Research required. Open question: does a
  map improve task outcomes enough to justify its tokens and parser size,
  measured on Axio's own task set? · **Docs.** [Context](../target-architecture.md#context)

## CTX-022 · Flag instructions from untrusted folders

- **Need.** A cloned repository's instructions steer the model and could
  be hostile.
- **Behaviour.** Instruction files from a folder without a trust decision
  are marked in the context view and on first load, with their path and
  size.
- **Scope.** Project instruction files.
- **Depends on.** CTX-005, SEC-016
- **Acceptance.**
  1. In an untrusted folder, each loaded instruction file is flagged once.
  2. After trusting the folder, the flag disappears.
- **Verification.** Unit test; PTY script.
- **Stage.** 09 · **Status.** Planned · **Docs.** [Permissions and containment](../target-architecture.md#permissions-and-containment)

## CTX-023 · Edit the context deliberately

- **Need.** Users know which parts of a long session matter and should be
  able to say so.
- **Behaviour.** From the context view, a user can pin an item so
  compaction keeps it, drop an item from the model's view, or summarise a
  range. Each edit is an append-only record, so the original stays in the
  log.
- **Scope.** The active branch.
- **Depends on.** CTX-019, SES-041
- **Acceptance.**
  1. A pinned item survives compaction verbatim.
  2. A dropped item is absent from the next request and present in the
     log.
  3. Each edit shows its effect on size and cost before it applies.
- **Verification.** Unit test of the projection; PTY script.
- **Stage.** 14 · **Status.** Planned · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## CTX-024 · Notes on code changed since it was read

- **Need.** When code an agent relied on changes, including by a sibling
  agent in another workspace, its plan may be wrong.
- **Behaviour.** At each turn, the agent would receive a note naming
  symbols it read that have changed since, and who changed them.
- **Scope.** Files and symbols the agent read in this session.
- **Depends on.** CTX-014, ORC-003
- **Acceptance.**
  1. A file changed by another agent after this agent read it is named
     in the next request.
  2. Unchanged files produce no note.
- **Verification.** Scripted provider fixture.
- **Stage.** 14 · **Status.** Research required. Open question: can
  symbol-level changes be detected cheaply without a language server, and
  shared across worktrees? · **Docs.** [Orchestration](../target-architecture.md#orchestration)

## CTX-025 · Cache effectiveness per request

- **Need.** Users cannot tell whether caching works or why a session is
  expensive.
- **Behaviour.** Each request records cached, written and uncached input
  tokens. The context view and statistics show the cache hit rate and
  what it saved.
- **Scope.** Providers that report cache usage.
- **Depends on.** CTX-015, RUN-040
- **Acceptance.**
  1. A scripted session reports hit rate equal to cached over total
     input tokens.
  2. A prefix change shows as a drop in hit rate on the next request.
- **Verification.** Scripted provider fixture.
- **Stage.** 08 · **Status.** Planned · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## CTX-026 · Learned context selection

- **Need.** Choosing which files and records to include is guesswork.
- **Behaviour.** Axio would learn from local past sessions which
  retrieved context led to accepted changes, and rank future context
  with it.
- **Scope.** Local data only; nothing leaves the machine.
- **Depends on.** CTX-019
- **Acceptance.**
  1. Rankings use only local session data.
  2. The user can see and reset what was learnt.
- **Verification.** Unit test; live run when authorised.
- **Stage.** 14 · **Status.** Research required. Open question: is there
  enough signal in one user's sessions to improve selection measurably? ·
  **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)
