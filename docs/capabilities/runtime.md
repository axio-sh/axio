# Agent runtime

The agent runtime runs turns: it sends model requests, streams replies,
schedules tool calls, retries, cancels and accounts for usage. The
engine's step machine and planners make each decision, and the runtime's
I/O thread carries it out. See the
[execution model](../target-architecture.md#execution-model) and
[ownership and cancellation](../target-architecture.md#ownership-and-cancellation).

| ID | Capability | Core | Stage | Status |
| --- | --- | :---: | --- | --- |
| RUN-001 | Run a turn with tool calls | ✓ | 04 | Partially implemented |
| RUN-002 | Turn step limit |  | 04 | Implemented |
| RUN-003 | Streaming assistant output | ✓ | 03 | Partially implemented |
| RUN-004 | Incremental tool-argument parsing |  | 13 | Deferred |
| RUN-005 | Normalised stop reasons and terminal errors | ✓ | 03 | Partially implemented |
| RUN-006 | Typed lifecycle events |  | 04 | Partially implemented |
| RUN-007 | Separate turn-ended and settled signals |  | 04 | Planned |
| RUN-008 | Parallel tool calls within a reply |  | 04 | Planned |
| RUN-009 | Safe ordering of mutating tool calls | ✓ | 04 | Partially implemented |
| RUN-010 | Truncated tool calls are never run | ✓ | 04 | Implemented |
| RUN-011 | Tool argument validation | ✓ | 04 | Partially implemented |
| RUN-012 | Repair of near-miss tool arguments |  | 08 | Planned |
| RUN-013 | Structured tool results |  | 13 | Deferred |
| RUN-014 | Tools that end the turn |  | 13 | Deferred |
| RUN-015 | Nested tool calls |  | 14 | Deferred |
| RUN-016 | Live tool progress | ✓ | 04 | Partially implemented |
| RUN-017 | Tool set changes during a session |  | 10 | Planned |
| RUN-018 | Bounded tool output with full-result retrieval | ✓ | 04 | Partially implemented |
| RUN-019 | Image budget per request |  | 08 | Planned |
| RUN-020 | Output limit fitted to remaining context |  | 08 | Planned |
| RUN-021 | Images and text-only models |  | 08 | Planned |
| RUN-022 | Steer the agent mid-turn | ✓ | 05 | Partially implemented |
| RUN-023 | Follow-up queue | ✓ | 05 | Partially implemented |
| RUN-024 | Take back and clear queued messages |  | 05 | Partially implemented |
| RUN-025 | Undelivered messages survive a crash |  | 06 | Planned |
| RUN-026 | Cancel a running turn | ✓ | 03 | Partially implemented |
| RUN-027 | Orderly close on termination signals | ✓ | 06 | Planned |
| RUN-028 | Valid transcript after interruption | ✓ | 04 | Partially implemented |
| RUN-029 | Continue an interrupted turn | ✓ | 06 | Partially implemented |
| RUN-030 | No blind rerun of tools with unknown outcome | ✓ | 06 | Partially implemented |
| RUN-031 | Guard against crash loops |  | 06 | Planned |
| RUN-032 | Ask when automatic recovery stops |  | 05 | Planned |
| RUN-033 | Retry transient provider errors | ✓ | 03 | Implemented |
| RUN-034 | Request deadlines and stall detection | ✓ | 03 | Partially implemented |
| RUN-035 | Resend after a content-filter block |  | 13 | Deferred |
| RUN-036 | Nudge after an empty reply |  | 13 | Deferred |
| RUN-037 | Continue after an output-limit cut |  | 08 | Planned |
| RUN-038 | Recover from context overflow | ✓ | 07 | Implemented |
| RUN-039 | Automatic compaction threshold | ✓ | 07 | Implemented |
| RUN-040 | Token usage accounting | ✓ | 04 | Implemented |
| RUN-041 | Spend estimates from model prices | ✓ | 08 | Partially implemented |
| RUN-042 | Turn timing and throughput |  | 04 | Planned |
| RUN-043 | Pause at a safe point |  | 14 | Deferred |
| RUN-044 | Exactly resumable runs |  | 14 | Deferred |
| RUN-045 | Long waits without a running process |  | 14 | Deferred |
| RUN-046 | Request hooks for embedders |  | 14 | Deferred |
| RUN-047 | Custom message kinds |  | 14 | Deferred |
| RUN-048 | Single-threaded host mode |  | 14 | Deferred |
| RUN-049 | Run budgets for tokens, cost and time |  | 11 | Planned |
| RUN-050 | Bounded check-and-fix loop |  | 14 | Planned |
| RUN-051 | Evidence review before a goal is reported done |  | 14 | Research required |
| RUN-052 | Opt-in advisor review |  | 13 | Planned |
| RUN-053 | Every model call is disclosed |  | 08 | Planned |
| RUN-054 | Local overhead separated from model latency |  | 08 | Planned |
| RUN-055 | Deterministic simulation of the engine |  | 14 | Research required |

## RUN-001 · Run a turn with tool calls

- **Need.** Most tasks take several model requests, with tool results
  between them.
- **Behaviour.** Each prompt starts a turn. Axio sends a request, runs
  the tool calls in the reply, appends their results and sends the next
  request. The turn ends when the model replies without tool calls, or
  stops earlier for a stated reason.
- **Scope.** The step machine in Core and the runtime that executes its
  requests. (Not included: individual tools, retries in RUN-033.)
- **Depends on.** RUN-003, PRV-001
- **Acceptance.**
  1. A scripted provider that calls a tool twice and then answers
     receives three requests, each holding every earlier result in order.
  2. A reply without tool calls ends the turn with no further request.
  3. Each turn reports exactly one outcome: completed, interrupted,
     failed with a class, or refused.
  4. The step machine is tested without I/O, threads or a real clock.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Partially implemented: statements 1, 2
  and 4 hold for Core's step machine, `Turn::run_steps`, driven by a
  scripted provider and a scripted executor. Statement 3 holds for
  completed, interrupted and failed turns. A refused call is answered
  as not run and the turn continues, so no turn ends as refused yet.
  `axio ask` runs these turns with the runtime's file and shell tools,
  and the Responses provider carries their requests over the transport.
  Evidence: `crates/axio-core/src/tests/steps.rs`
  `each_request_holds_every_earlier_result_in_order`,
  `a_reply_without_tool_calls_ends_the_turn_after_one_request` and
  `a_stop_during_a_reply_answers_its_calls_without_running_them` ·
  **Docs.** [Execution model](../target-architecture.md#execution-model)

## RUN-002 · Turn step limit

- **Need.** A model that keeps calling tools must not loop or spend
  without end.
- **Behaviour.** Each turn has a finite step limit with a documented
  default, changeable in settings or for one run. Reaching it ends the
  turn with a step-limit reason and the count. The user can continue the
  turn with a new allowance; nothing continues on its own.
- **Scope.** Model steps per turn. (Not included: cost and time budgets,
  RUN-049.)
- **Depends on.** RUN-001
- **Acceptance.**
  1. With a limit of 3 and a provider that always calls a tool, exactly
     3 requests are sent and the turn ends with a step-limit reason.
  2. The default limit is finite and documented.
  3. A headless run that reaches the limit reports it in its events and
     exits with a failure status.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Implemented. A turn that reaches its
  limit ends with `Stop::StepLimit`, reports the number of requests
  sent, and answers the last reply's calls with a step-limit result
  instead of running them. Core's default, `STEP_LIMIT`, is 200
  requests. The user's `turn.max_steps` setting changes it from 1 to
  1,000 for `axio ask` and the interactive session, and
  `axio ask --max-steps N` for one run; a value outside that range is
  refused, from a file with a notice and from the flag with exit code 2.
  The stop message names the limit that applied. A headless run that
  reaches it reports `step_limit`, the step count and `max_steps` in
  its JSON result and exits 1. Continuing with a new allowance is later
  work. Evidence:
  `crates/axio-core/src/tests/steps.rs`
  `the_step_limit_ends_a_turn_that_keeps_calling_tools` and
  `a_zero_step_limit_sends_no_request`;
  `crates/axio-runtime/src/settings/tests.rs`
  `the_step_limit_defaults_to_200_and_the_highest_layer_sets_it`,
  `a_step_limit_outside_its_range_is_reported_and_the_layer_below_applies`
  and `a_project_cannot_set_the_step_limit`; `tests/cli.rs`
  `reaching_the_step_limit_is_reported_and_fails`,
  `a_turn_allows_200_requests_by_default`,
  `the_step_limit_comes_from_settings_and_the_flag_overrides_it` and
  `an_invalid_step_limit_is_refused`; and `tests/cli/interactive.rs`
  `the_step_limit_setting_ends_an_interactive_turn_too` ·
  **Docs.** [Execution model](../target-architecture.md#execution-model)

## RUN-003 · Streaming assistant output

- **Need.** Users and scripts should see the answer as it is produced,
  not after the whole reply arrives.
- **Behaviour.** Text, reasoning and tool-call deltas reach every host as
  they arrive. When the reply completes, the completed item replaces the
  partial one. Text that has been written is never written again.
- **Scope.** Delivery from the wire format to hosts with bounded
  buffering. (Not included: rendering, which belongs to the terminal.)
- **Depends on.** —
- **Acceptance.**
  1. Text deltas reach the output in arrival order, and the next delta is
     not accepted until the previous one is fully written.
  2. Text already written is never repeated or withdrawn after a failure.
  3. Reasoning and tool-call deltas stream as separate items keyed by
     item id.
  4. The completed item replaces the partial one in the session and in
     events, and the terminal shows no duplicate text.
- **Verification.** Unit test; scripted provider fixture; PTY script
- **Stage.** 03 · **Status.** Partially implemented: statements 1, 2
  and 3 hold for the offline turn. Evidence: `crates/axio-core/src/tests.rs`
  `blocked_output_holds_up_the_provider_but_allows_cancellation` and
  `a_script_returns_text_reasoning_and_tool_calls_as_separate_items`;
  `src/tests.rs` `provider_failure_preserves_only_the_flushed_prefix`;
  `tests/cli.rs` `ask_streams_one_message_across_a_pause`;
  `crates/axio-openai/src/tests.rs`
  `streams_before_completion_and_stops_reading_at_the_terminal_event`.
  A reply that breaks off and is sent again (RUN-033) is the one case
  where written text is superseded: a terminal keeps it, marked as
  discarded, and redirected `axio ask` output holds each reply until it
  completes so it never repeats ·
  **Docs.** [Data flow](../architecture.md#data-flow)

## RUN-004 · Incremental tool-argument parsing

- **Need.** A long tool call, such as a large edit, can take seconds to
  arrive, and the user may want to see its target early.
- **Behaviour.** Partial arguments are parsed tolerantly while they
  stream, so a path can be shown before the call completes.
- **Scope.** Display only. Execution always waits for complete,
  validated arguments.
- **Depends on.** RUN-003
- **Acceptance.**
  1. A path field streamed in fragments is shown before the call ends.
  2. Malformed partial arguments never affect the executed call.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 13 · **Status.** Deferred: activity rows name a call once
  its arguments are complete, which is enough for the first releases.
  Revisit if long arguments leave the user without visible progress for
  more than a second. · **Docs.** [Showing work](../interaction.md#showing-work)

## RUN-005 · Normalised stop reasons and terminal errors

- **Need.** Hosts, retries and recovery need one vocabulary for how a
  request ended, whatever the provider.
- **Behaviour.** Every request ends with one normalised reason: stop,
  output limit, tool use, refusal, cancelled or a failure class. A
  failure arrives as a terminal event that keeps partial content and
  usage instead of ending the process.
- **Scope.** All wire formats. Failure classes are authentication, rate
  limit, overload, context length, network, provider failure and
  invalid data.
- **Depends on.** —
- **Acceptance.**
  1. The Responses decoder reports completion, refusal, incomplete
     output, provider failure, invalid data and early end of stream as
     distinct results that contain no raw payload.
  2. Text delivered before a failure stays delivered and is not repeated.
  3. Every supported wire format maps its endings to the same normalised
     reasons, checked by one table-driven fixture per format.
  4. A failed or cancelled request keeps partial text and any usage
     reported before the end.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 03 · **Status.** Partially implemented: statements 1 and 2
  hold for the offline Responses codec. Statement 4 holds for partial
  text: Core completes an open item with the text accepted before the
  stop. Completed replies record usage when available, as covered by
  `each_reply_records_its_usage_after_its_items_and_every_branch_counts`
  in `crates/axio-runtime/src/session/tests.rs`. Retaining usage on
  failed or cancelled replies and a shared set of ending cases across
  all formats remain open. Evidence for partial text:
  `crates/axio-openai/src/tests.rs`
  `preserves_a_flushed_prefix_on_unsuccessful_endings` and
  `refuses_early_completion_and_malformed_content`;
  `crates/axio-core/src/tests.rs`
  `a_scripted_failure_keeps_the_partial_message` and
  `cancellation_completes_open_items_with_their_partial_content` ·
  **Docs.** [Offline Responses codec](../architecture.md#offline-responses-codec)

## RUN-006 · Typed lifecycle events

- **Need.** Hosts and integrators must observe turns, steps, items and
  tool runs without knowing engine internals.
- **Behaviour.** The engine emits started, delta and completed events
  for turns, steps, items and tool executions, in a documented order.
  Events are upserts keyed by item id.
- **Scope.** The in-process event stream that every host uses. (Not
  included: blocking barriers for embedders, which come with AUT-024.)
- **Depends on.** RUN-001
- **Acceptance.**
  1. In a scripted turn, every item is started before any delta and
     completed exactly once.
  2. A turn's outcome event follows every event of its items.
  3. A consumer that ignores unknown item kinds still receives every
     other event unchanged.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Partially implemented: statements 1 and 2
  hold for items and the turn outcome in Core's in-process events, and
  for steps, items, tool results and the outcome in the JSON event
  stream of `axio ask`. Statement 3 waits for a decoder of the stream
  and an item kind Core does not have yet. Evidence: `tests/cli.rs`
  `json_events_are_keyed_by_item_and_end_with_a_result` and
  `crates/axio-core/src/tests.rs`
  `items_start_before_deltas_and_complete_once_before_the_outcome`,
  `cancellation_completes_open_items_with_their_partial_content`,
  `output_failure_still_offers_each_completion_and_the_outcome_once` and
  `misuse_of_item_ids_fails_the_turn_as_a_provider_error` ·
  **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## RUN-007 · Separate turn-ended and settled signals

- **Need.** A client must tell the end of one turn from the session
  having no automatic work left.
- **Behaviour.** Each turn reports its outcome. The session separately
  reports that it has settled: no retry, compaction or queued message is
  pending.
- **Scope.** Both signals in the event stream and protocol.
- **Depends on.** RUN-006
- **Acceptance.**
  1. With one queued follow-up, the first turn's outcome arrives, the
     second turn starts, and the settled signal arrives only after the
     second turn ends.
  2. No settled signal is sent while a retry or compaction is scheduled.
  3. A headless run exits only after the settled signal.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## RUN-008 · Parallel tool calls within a reply

- **Need.** Several independent reads in one reply should not wait for
  each other.
- **Behaviour.** Calls are validated and gated in reply order. Read-only
  calls then run concurrently, up to a bounded number. Results go back to
  the model in the order the model issued them.
- **Scope.** Built-in, tool-server and extension tools alike.
- **Depends on.** RUN-001, RUN-009
- **Acceptance.**
  1. Three read-only scripted calls of 200 ms each finish in under
     400 ms in total.
  2. Results reach the next request in reply order, whatever order they
     finished in.
  3. No call starts before every earlier call in the reply has passed
     validation and its permission decision.
  4. Concurrency never exceeds the configured bound.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## RUN-009 · Safe ordering of mutating tool calls

- **Need.** Two changes to the same file, or two commands, must never
  race.
- **Behaviour.** Mutations are serialised per canonical path. Shell
  commands run one at a time unless policy declares them read-only.
  Stopping one call stops only that call. Cancelling the turn reports
  every call that has not started as cancelled, and none of them runs.
- **Scope.** File tools and shell commands. (Not included: conflicts
  between separate agents, covered by orchestration.)
- **Depends on.** RUN-001
- **Acceptance.**
  1. Two edits to one file named by different spellings (relative,
     absolute, through a symbolic link) run one after the other.
  2. Two shell commands in one reply never overlap unless both are
     declared read-only by policy.
  3. After the turn is cancelled, unstarted calls receive cancelled
     results and never start.
  4. Stopping one running call lets the remaining calls run.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Partially implemented: statement 3 holds
  in Core. Core's planner gives each call declared as mutating a batch
  of its own, in reply order, and lets adjacent read-only calls share
  one; the executor decides how to run a batch. Statement 2 holds: the
  shell tool is declared mutating, so its calls run one at a time.
  Serialising by canonical path (statement 1) and stopping one call
  (statement 4) are not done yet.
  Evidence: `crates/axio-core/src/tests/steps.rs`
  `mutating_calls_run_alone_in_reply_order_and_reads_share_a_batch` and
  `cancelling_during_a_batch_answers_every_call_and_starts_no_other`;
  `crates/axio-core/src/tests/tools.rs`
  `planning_batches_adjacent_reads_and_isolates_each_mutation`;
  `crates/axio-runtime/tests/children/shell.rs`
  `two_commands_in_one_reply_run_one_at_a_time` ·
  **Docs.** [Tools](../target-architecture.md#tools)

## RUN-010 · Truncated tool calls are never run

- **Need.** A reply cut at its output limit can carry a tool call with
  incomplete arguments, such as half a file.
- **Behaviour.** A call whose arguments were not complete when the reply
  was cut receives a failure result and does not run. The result tells
  the model the call was cut and to send a shorter one.
- **Scope.** Every wire format's output-limit ending.
- **Depends on.** RUN-005
- **Acceptance.**
  1. A scripted reply cut inside a call's arguments produces a failure
     result for that call, and the tool is never invoked.
  2. The failure result names the cut and suggests a smaller call.
  3. The session records the cut call and its failure result.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Implemented at `b5c325a`. Core answers
  an unfinished call without invoking it and suggests a smaller call.
  The session log preserves the call and its `not_run` result with
  reason `truncated` (`records_of_every_kind_survive_a_reopen` in
  `crates/axio-runtime/src/session/tests.rs`). Responses and Messages
  each exercise `a_reply_cut_off_mid_call_never_runs_the_call` in
  `crates/axio-runtime/src/provider/tests.rs` and
  `crates/axio-runtime/src/provider/tests/anthropic.rs`. Chat's
  `classifies_failures_without_bodies_or_the_key` checks the length
  ending with text only. A mid-call Chat fixture would extend that
  coverage. Core evidence:
  `crates/axio-core/src/tests/steps.rs`
  `a_call_cut_off_with_its_reply_is_answered_without_running`;
  `crates/axio-core/src/tests/tools.rs`
  `planning_batches_adjacent_reads_and_isolates_each_mutation` ·
  **Docs.** [Tools](../target-architecture.md#tools)

## RUN-011 · Tool argument validation

- **Need.** Invalid arguments must not reach a tool, and the model needs
  enough detail to correct them.
- **Behaviour.** Arguments are validated against the tool's schema
  before any permission decision. A failure returns an error that names
  the path of each invalid field and includes the raw text the model
  sent.
- **Scope.** Every tool in the registry.
- **Depends on.** RUN-001
- **Acceptance.**
  1. A call missing a required field returns an error naming that field's
     path, and the tool does not run.
  2. Valid arguments reach the tool unchanged.
  3. The user is never asked to approve a call that fails validation.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Partially implemented: statements 1 and 2
  hold in Core. A declaration's parameters use a small subset of JSON
  Schema: an object, its properties with basic JSON types, required
  names and an optional ban on other properties. A declaration that
  asks for more is refused rather than partly checked. Every call in a
  reply is validated before any is handed to the executor; statement 3
  follows when approvals are added after validation. Evidence:
  `crates/axio-core/src/tests/tools.rs`
  `validation_names_each_invalid_field_by_its_pointer`,
  `declarations_outside_the_checked_subset_are_refused` and
  `an_invalid_call_echoes_a_bounded_copy_of_its_arguments`;
  `crates/axio-core/src/tests/steps.rs`
  `invalid_and_unknown_calls_are_explained_to_the_model_without_running`
  and `valid_arguments_reach_the_executor_unchanged` ·
  **Docs.** [Tools](../target-architecture.md#tools)

## RUN-012 · Repair of near-miss tool arguments

- **Need.** Models often send arrays as strings or numbers as text, and a
  failed call costs a step.
- **Behaviour.** Only after validation fails, Axio applies a fixed set of
  repairs, such as parsing a stringified array or a numeric string, and
  validates again. A repaired call runs with a note in its event and in
  the session.
- **Scope.** Type and shape repairs. (Not included: guessing missing
  values.)
- **Depends on.** RUN-011
- **Acceptance.**
  1. A stringified array for an array field is repaired, the call runs,
     and its event records the repair.
  2. A call that still fails after repair returns the original
     validation error.
  3. Valid calls are never altered.
- **Verification.** Unit test
- **Stage.** 08 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## RUN-013 · Structured tool results

- **Need.** Programs that drive Axio may want typed results, such as an
  exit code, next to the text the model reads.
- **Behaviour.** A tool can declare an output schema and return
  structured content alongside its model-visible text.
- **Scope.** Extension and tool-server tools.
- **Depends on.** RUN-006
- **Acceptance.**
  1. Structured content is validated against the declared schema.
  2. The model receives only the text part unless the tool says
     otherwise.
- **Verification.** Unit test
- **Stage.** 13 · **Status.** Deferred: built-in tools already report
  typed fields such as exit code and duration in their events. Revisit
  when an extension or protocol client needs declared output schemas. ·
  **Docs.** [Tools](../target-architecture.md#tools)

## RUN-014 · Tools that end the turn

- **Need.** Some tools finish a task by themselves, so a further model
  request would be wasted.
- **Behaviour.** A tool result can ask to end the turn. The turn ends
  without another request only when every result in the batch asks for
  it.
- **Scope.** Extension tools.
- **Depends on.** RUN-001
- **Acceptance.**
  1. When every result in a batch asks to end, no further request is
     sent.
  2. When one result does not, the turn continues.
- **Verification.** Unit test
- **Stage.** 13 · **Status.** Deferred: no built-in tool needs it, and
  ending a turn stays with the model or the user. Revisit when an
  extension tool has a concrete need. · **Docs.** [Extensions](../target-architecture.md#extensions)

## RUN-015 · Nested tool calls

- **Need.** A tool that composes others could save model steps.
- **Behaviour.** A tool may call other tools. Each nested call passes
  the same validation and permission gate and records its parent call.
- **Scope.** Built-in and extension tools.
- **Depends on.** SEC-001, RUN-011
- **Acceptance.**
  1. A nested call that needs approval asks exactly as a direct call
     would.
  2. The change ledger attributes nested changes to the nested call and
     its parent.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 14 · **Status.** Deferred: each nested call needs its own
  approval and attribution, which adds risk before any tool needs it.
  Revisit with scripted tool orchestration (TOOL-033). ·
  **Docs.** [Tools](../target-architecture.md#tools)

## RUN-016 · Live tool progress

- **Need.** A long command or search should show what it is doing while
  it runs.
- **Behaviour.** A running tool emits progress deltas on its item, such
  as the latest output lines or counts. The terminal shows a running
  command's last five lines. Progress never enters the model request;
  only the final result does.
- **Scope.** Every tool that produces output over time.
- **Depends on.** RUN-006
- **Acceptance.**
  1. A scripted command that prints a line every 100 ms produces delta
     events on its item before it completes.
  2. Event volume is bounded by a coalescing interval, not by the tool's
     output rate.
  3. The next model request contains only the final, bounded result.
- **Verification.** Unit test; scripted provider fixture; PTY script
- **Stage.** 04 · **Status.** Partially implemented for the shell tool:
  the runtime's process door reports a running command's latest output
  to its host at most once an interval, and the shell tool turns it into
  at most five lines, which the interactive session shows below the
  command's row. Statement 1 holds for that progress, which reaches the
  host before the command completes but is not yet an event on its item,
  so JSON events and other hosts do not see it; statement 2 holds, since
  each report comes at least an interval after the one before however
  fast the command writes; statement 3 holds, since the result the
  model receives is unchanged. Searches report no counts while they run.
  Evidence: `crates/axio-runtime/tests/children/door.rs`
  (`a_watched_child_shows_its_latest_output_while_it_runs`),
  `crates/axio-runtime/tests/children/shell.rs`
  (`a_watched_command_shows_its_latest_lines_and_the_model_gets_only_its_result`),
  `crates/axio-runtime/src/shell/tests.rs` and `tests/cli/interactive.rs`
  (`a_running_command_shows_its_latest_lines_and_time_and_its_details_open_later`).
  · **Docs.** [Showing work](../interaction.md#showing-work)

## RUN-017 · Tool set changes during a session

- **Need.** Tools appear and disappear when tool servers connect or are
  disabled, and the model must know without the cached prompt prefix
  being rewritten.
- **Behaviour.** When the available tools change between turns, Axio
  appends a note naming the tools added and removed. New tools are
  reached through tool search, so the declared tool list in the request
  prefix stays byte-stable.
- **Scope.** Tool-server, extension and user-enabled tools.
- **Depends on.** CTX-013, TOOL-029
- **Acceptance.**
  1. Connecting a tool server mid-session leaves the request prefix bytes
     unchanged and adds one note naming the new tools.
  2. A call to a removed tool returns an unavailable result and runs
     nothing.
  3. Each change is recorded in the session log.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 10 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## RUN-018 · Bounded tool output with full-result retrieval

- **Need.** Huge outputs waste context and memory, but the model may
  still need parts of them.
- **Behaviour.** Each result has line and byte caps. The model receives
  the head and tail with a hint on how to continue. The full output is
  kept behind a handle the model can read in ranges or search: in a
  file owned by the turn until session storage exists, then as a session
  blob (SES-005).
- **Scope.** Every tool result.
- **Depends on.** —
- **Acceptance.**
  1. A tool that writes 100 MB returns a head and tail within the caps
     and a continuation hint.
  2. The full output can be read back by handle, in ranges, byte for
     byte.
  3. Peak memory during the 100 MB case stays within the 16 MiB headless
     budget.
  4. Output captured before an interruption is kept.
- **Verification.** Unit test; scripted provider fixture; hosted benchmark
- **Stage.** 04 · **Status.** Partially implemented for shell commands:
  statements 1 and 2 hold, statement 4 holds when the host stops the
  command, and statement 3 is bounded by construction but not measured.
  The process door keeps the first and last half of a byte cap and a
  line cap in memory. When the output is cut, the door hands every byte
  to a keeper as it arrives, which saves it in the session's private
  folder of saved output. Memory stays within the caps, a copy of the
  output's start held until it passes the byte cap and a 64 KiB write
  buffer, however much a child writes. The shell result names the
  handle, and `read_output` reads the saved copy by line range or
  searches it, in later runs of the session and on every branch. Each
  output saves at most 128 MiB and each session 1 GiB; past either the
  result says what was kept. File tools page their own sources, so
  only shell output is saved. Not yet done: a measured 100 MB run, and
  the output of a call interrupted by turn cancellation, which is saved
  but which Core records as interrupted without naming the handle.
  Evidence: `crates/axio-runtime/src/process/tests.rs`
  `the_byte_cap_bounds_memory_however_much_is_written`,
  `cut_output_is_kept_whole_while_memory_stays_bounded`,
  `output_cut_by_the_line_cap_alone_is_kept_too` and
  `a_cut_never_splits_a_character`;
  `crates/axio-runtime/src/outputs/tests.rs`
  `a_saved_output_is_kept_byte_for_byte_and_read_by_range`,
  `a_search_lists_matching_lines_from_an_offset`,
  `the_session_budget_refuses_output_past_it` and
  `saved_output_is_private_and_links_are_refused`;
  `crates/axio-runtime/src/session/tests.rs`
  `saved_output_survives_a_resume_and_a_branch`;
  `crates/axio-runtime/tests/children/door.rs`
  `output_past_the_limits_keeps_its_start_and_its_end`;
  `crates/axio-runtime/tests/children/shell.rs`
  `cut_output_is_saved_whole_behind_a_handle`,
  `a_cancelled_command_keeps_the_output_saved_so_far` and
  `cancelling_the_scope_reports_the_output_so_far`; `tests/cli/outputs.rs`
  `cut_output_is_read_back_by_range_and_search_and_after_a_resume` ·
  **Docs.** [Saved output](../architecture.md#saved-output),
  [Tools](../target-architecture.md#tools)

## RUN-019 · Image budget per request

- **Need.** Sessions with many screenshots can exceed provider request
  limits.
- **Behaviour.** When images exceed the model's budget, the oldest are
  left out of the request and replaced by a note that names them. The
  session keeps the originals.
- **Scope.** Requests only. Stored history is unchanged.
- **Depends on.** PRV-001
- **Acceptance.**
  1. With a budget of N images, the request holds the newest N and a
     note for each older one.
  2. The session log still holds every original image.
  3. The request body stays under the limit recorded in the registry.
- **Verification.** Unit test
- **Stage.** 08 · **Status.** Planned · **Docs.** [Context](../target-architecture.md#context)

## RUN-020 · Output limit fitted to remaining context

- **Need.** Asking for more output than the context window can hold
  causes avoidable provider errors.
- **Behaviour.** Before each request, Axio lowers the requested output
  limit to what fits in the remaining context, with a safety margin. If
  too little room remains, it compacts first.
- **Scope.** Models with known limits in the registry.
- **Depends on.** PRV-001, RUN-039
- **Acceptance.**
  1. When the window minus input and margin is below the model's output
     limit, the request asks for the smaller value.
  2. Below a documented minimum, Axio compacts instead of sending.
- **Verification.** Unit test
- **Stage.** 08 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## RUN-021 · Images and text-only models

- **Need.** A session that switches to a model without image input must
  not fail on its earlier images.
- **Behaviour.** A new image is refused before sending when the model
  cannot take images. When a session switches to such a model, each
  earlier image is replaced in the request by a placeholder that names
  it.
- **Scope.** Placeholders only. (Not included: describing images with
  another model, which would send them to a second provider.)
- **Depends on.** PRV-001, PRV-009
- **Acceptance.**
  1. Attaching an image with a text-only model shows the refusal and
     sends nothing.
  2. After a switch to a text-only model, the request holds a placeholder
     per image and a scripted text-only provider accepts it.
  3. Switching back sends the original images again.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Planned · **Docs.** [The prompt editor](../interaction.md#the-prompt-editor)

## RUN-022 · Steer the agent mid-turn

- **Need.** Users want to correct the agent while it works without
  stopping it.
- **Behaviour.** A message sent while Axio works is acknowledged as a
  steer and delivered after the running tool call or model response,
  before the next request. It never interrupts a tool. If the current
  request has produced no output yet, Axio may cancel and resend it with
  the steer, and that attempt does not count as a step.
- **Scope.** Terminal and protocol clients.
- **Depends on.** RUN-001, RUN-007
- **Acceptance.**
  1. During a 2 s scripted tool, a steer appears in the next request
     after that tool's result, and the tool completes.
  2. A steer sent before the current request returns any output is
     included in a resent request, and the abandoned attempt does not
     count toward the step limit.
  3. The steer appears once in the transcript and stays sent.
- **Verification.** Unit test; PTY script
- **Stage.** 05 · **Status.** Partially implemented. Terminal Enter
  delivers plain text after the step's tool results as user input.
  Accepted steers persist as items in the turn. Pending prompts can be
  recalled or withdrawn, and become follow-ups if no step follows.
  See `steering_follows_the_running_tool_and_survives_into_the_next_turn`
  and `cancellation_after_one_steer_leaves_the_rest_withdrawable`.
  Resending before output, steering with attachments and protocol
  support remain open. · **Docs.** [Control](../interaction.md#control)

## RUN-023 · Follow-up queue

- **Need.** Users want to line up the next task while the current one
  runs.
- **Behaviour.** A follow-up sent while Axio works waits in an ordered
  queue and starts a new turn when the current one ends. By default one
  follow-up is delivered per turn; a setting delivers all waiting
  follow-ups together.
- **Scope.** Terminal and protocol clients.
- **Depends on.** RUN-007
- **Acceptance.**
  1. Two queued follow-ups run as two later turns, in order.
  2. Each is acknowledged as queued in the event stream.
  3. With delivery of all at once, both arrive in one turn as separate
     user messages.
- **Verification.** Unit test; PTY script
- **Stage.** 05 · **Status.** Partially implemented. The terminal
  starts the oldest queued prompt after each successful turn and keeps
  unfinished input in the editor. See
  `queued_follow_ups_start_separate_turns_and_preserve_the_live_draft`.
  Combined delivery as separate messages and protocol events remain open. · **Docs.** [Control](../interaction.md#control)

## RUN-024 · Take back and clear queued messages

- **Need.** A queued message may become wrong before it is sent.
- **Behaviour.** Queued messages can be listed, taken back into the
  editor or withdrawn. Stopping a turn returns every queued message to
  the editor in order instead of discarding it.
- **Scope.** Messages not yet delivered.
- **Depends on.** RUN-023
- **Acceptance.**
  1. Up on an empty draft moves the latest queued message into the
     editor and removes it from the queue.
  2. Ctrl+C returns every queued message to the editor, in order.
  3. A protocol client can withdraw a queued message by id. Withdrawing a
     delivered one fails with an error stating it was already delivered.
- **Verification.** Unit test and PTY script
- **Stage.** 05 · **Status.** Partially implemented. Up recalls the most
  recent queued draft. `/queue` lists stable numbers, `/queue edit N`
  takes a prompt back and `/queue drop N` withdraws it. See
  `numbered_queue_edits_and_withdrawals_never_reach_the_provider`.
  `/queue edit` brings all waiting prompts back in order. Cancelling a turn with Ctrl+C or `/stop`
  also restores the queue. Protocol withdrawal remains open. See
  `tests/cli/interactive/commands.rs`,
  `queued_prompts_can_be_recalled_together_and_a_turn_stopped_locally`
  and `stop_restores_queued_work_instead_of_submitting_it`. · **Docs.** [Control](../interaction.md#control)

## RUN-025 · Undelivered messages survive a crash

- **Need.** Messages accepted but not yet delivered should not vanish
  when Axio stops unexpectedly.
- **Behaviour.** Queued follow-ups and undelivered steers are recorded.
  On resume they are restored with a notice and never sent
  automatically.
- **Scope.** Follow-ups and steers.
- **Depends on.** SES-001, RUN-023
- **Acceptance.**
  1. After SIGKILL with two queued messages, resume shows both, in order,
     with a notice, and sends nothing.
  2. An accepted but undelivered steer is restored the same way.
- **Verification.** PTY script; unit test
- **Stage.** 06 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## RUN-026 · Cancel a running turn

- **Need.** Ctrl+C must stop everything the turn started, quickly, and
  keep what already happened.
- **Behaviour.** One key or signal cancels the turn, its in-flight
  request, its tools and the child processes it owns. Cancelled tool
  calls are recorded as interrupted results with their output so far.
  The first terminal result wins, and cancellation is sticky.
- **Scope.** Every phase of a turn: input, provider wait, transport,
  tools and output.
- **Depends on.** —
- **Acceptance.**
  1. Cancellation is sticky: the first terminal result wins, and a later
     completion, failure or second cancellation cannot replace it.
  2. Ctrl+C during a provider wait or blocked standard input or output
     stops the turn and exits with status 130, without a second key.
  3. Cancelling stops the HTTPS request at every connection phase, and
     every child the turn owns is reaped within 500 ms or killed after
     3 s.
  4. Cancelled tool calls are recorded as interrupted results with their
     output so far.
  5. Ctrl+C to stopped work and a ready editor takes at most 100 ms at
     p95.
- **Verification.** Unit test; scripted provider fixture; PTY script;
  hosted benchmark
- **Stage.** 03 · **Status.** Partially implemented: statements 1 and 2
  hold on main. Evidence: `crates/axio-core/src/tests.rs`
  `cancellation_before_wait_is_sticky_and_beats_either_provider_result`,
  `late_cancellation_cannot_replace_a_completed_result`,
  `cancellation_interrupts_a_provider_wait` and
  `cancellation_completes_open_items_with_their_partial_content`;
  `src/interrupt.rs`
  `interrupt_after_first_fragment`; `src/interrupt/stdio.rs`
  `partial_input`, `full_stdout` and
  `interrupt_terminal_without_another_key_or_mode_change`. The CLI cancels
  a streaming loopback reply in
  `tests/cli.rs` (`interrupting_a_streaming_reply_exits_130_with_a_result`)
  and the transport tests cover the HTTPS phases of statement 3 in
  `crates/axio-runtime/src/tests.rs`
  `cancellation_during_lookup_leaves_only_the_resolver_call`,
  `cancellation_during_connect`, `cancellation_during_the_tls_handshake`,
  `cancellation_while_waiting_for_the_response_head`,
  `cancellation_after_a_partial_frame` and
  `cancellation_while_the_reader_stops_reading`. The child process part
  of statement 3 is covered by `tests/cli.rs`
  (`interrupting_a_command_stops_its_process_tree_and_still_reports`
  and `killing_ask_ends_the_command_tree_it_started`) and
  `crates/axio-runtime/tests/children/shell.rs`
  `cancelling_the_turn_stops_the_command_and_its_tree` ·
  **Docs.** [Interruption](../architecture.md#interruption)

## RUN-027 · Orderly close on termination signals

- **Need.** A terminal closing or a system shutdown should not lose work
  or leave it unrecorded.
- **Behaviour.** On a termination or hang-up signal, Axio stops admitting
  work, records the in-flight request and tools as interrupted, closes
  every scope, flushes the session and restores the terminal.
- **Scope.** SIGTERM and SIGHUP on Unix; console close and shutdown
  events on Windows.
- **Depends on.** SES-001, RUN-026
- **Acceptance.**
  1. SIGTERM during a streaming reply records the partial text and an
     interruption marker, and the next launch offers to continue.
  2. No request or tool starts after the signal.
  3. Children are reaped within 500 ms or killed after 3 s.
- **Verification.** PTY script
- **Stage.** 06 · **Status.** Planned · **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation)

## RUN-028 · Valid transcript after interruption

- **Need.** Providers reject a history with tool calls that have no
  results, which would break the next prompt.
- **Behaviour.** Interrupted or orphaned tool calls receive synthetic
  results that say they were interrupted, so the next prompt or a resume
  continues without provider errors.
- **Scope.** Live interruption and calls found unanswered on resume.
- **Depends on.** RUN-026
- **Acceptance.**
  1. After cancelling two running calls, the next request holds an
     interrupted result for each, and a scripted provider that rejects
     unanswered calls accepts it.
  2. Unanswered calls found on resume get the same marker.
  3. The synthetic results are recorded as Axio's, not the tool's.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Partially implemented: statement 3 holds
  in Core, whose result status separates the tool's output from
  results Axio writes. Statement 1 holds within a turn: however a turn
  ends, each call in its transcript is followed by exactly one result,
  marked interrupted if it was running and not run otherwise, and a
  scripted check that rejects unanswered calls accepts it, and the
  next turn's requests carry that transcript
  (`every_request_of_a_later_turn_carries_the_earlier_turns`); a check
  of two cancelled calls followed by a new prompt is still to add.
  Statement 2 holds: calls a resumed log has no result for are answered
  as interrupted (`crates/axio-runtime/src/session/tests/history.rs`
  `a_call_without_a_result_may_have_partly_run_and_is_settled_once`).
  Evidence: `crates/axio-core/src/tests/steps.rs`
  `cancelling_during_a_batch_answers_every_call_and_starts_no_other`,
  `cancellation_wakes_an_executor_through_the_stop_token`,
  `an_output_failure_still_answers_every_call_once` and
  `an_executor_that_leaves_a_call_unanswered_fails_the_turn` · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## RUN-029 · Continue an interrupted turn

- **Need.** After a crash or close, the user wants to pick up the turn
  where it stopped.
- **Behaviour.** On resume, Axio rebuilds the interrupted request from
  the log. Tools that were running are answered with their recorded
  result or a "may have partly run" note. The request is sent only when
  the user continues, or when a headless resume asks for it.
- **Scope.** Model requests. Tools are never rerun (RUN-030).
- **Depends on.** SES-001, RUN-030
- **Acceptance.**
  1. After SIGKILL during a model request, continuing sends a request
     whose history matches the interrupted one.
  2. After SIGKILL while a counter-incrementing tool sleeps, continuing
     names the step as interrupted and the counter stays at 1.
  3. Nothing is sent until the user continues.
- **Verification.** PTY script; scripted provider fixture
- **Stage.** 06 · **Status.** Partially implemented: statement 2 holds.
  Continuing a run killed while its command incremented a counter names
  the call as possibly partly run and leaves the counter at 1
  (`tests/cli/resume.rs`
  `continuing_after_a_kill_never_runs_the_interrupted_command_again`).
  Resuming sends a request only with a new prompt, but no test shows
  statement 3 yet, and resending an interrupted request, statement 1,
  is not built. · **Docs.** [Sessions in the interface](../interaction.md#sessions-in-the-interface)

## RUN-030 · No blind rerun of tools with unknown outcome

- **Need.** Rerunning a command that may have partly run can repeat side
  effects.
- **Behaviour.** A tool call without a recorded result is never executed
  again by a retry or a resume. Only a tool that declares itself safe to
  replay, such as a file read, may run again automatically.
- **Scope.** All tools and all recovery paths.
- **Depends on.** SES-001
- **Acceptance.**
  1. A call with no recorded result is reported as possibly partly run
     and is not executed on resume.
  2. A provider retry never re-executes a tool call.
  3. A replay-safe read reruns; a command does not.
- **Verification.** Unit test; PTY script
- **Stage.** 06 · **Status.** Partially implemented: statements 1 and 2
  hold. A call without a recorded result is answered as interrupted on
  resume, reported as possibly partly run and never executed
  (`crates/axio-runtime/src/session/tests/history.rs`
  `a_call_without_a_result_may_have_partly_run_and_is_settled_once`,
  `tests/cli/resume.rs`
  `continuing_after_a_kill_never_runs_the_interrupted_command_again`).
  A provider sends a request again only within its step (RUN-033).
  Calls run only once their reply completes, so a reply discarded after
  it broke off had none running, and no tool call is run again
  (`tests/cli/retry.rs`
  `a_request_sent_again_after_tool_calls_runs_no_tool_again`). There
  are no tool reruns, not even a replay-safe read. · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## RUN-031 · Guard against crash loops

- **Need.** A request that crashes Axio would crash it again on every
  resume.
- **Behaviour.** If the process ended abnormally during the same request
  twice in a row, the next resume shows a notice and waits for
  confirmation before sending it.
- **Scope.** Requests resumed by RUN-029.
- **Depends on.** RUN-029
- **Acceptance.**
  1. After two abnormal exits during one request, the third resume sends
     nothing until confirmed.
  2. The count resets once a request completes.
- **Verification.** Unit test; PTY script
- **Stage.** 06 · **Status.** Planned · **Docs.** [Sessions in the interface](../interaction.md#sessions-in-the-interface)

## RUN-032 · Ask when automatic recovery stops

- **Need.** When retries cannot help, the turn should not fail silently
  or retry forever.
- **Behaviour.** When recovery stops, for example on exhausted credits, a
  usage limit, a repeated crash or a stale interruption, the turn waits
  with one sentence naming the cause and what Enter and Esc do. Headless
  runs never wait; they end with the failure class.
- **Scope.** Every recovery path that gives up.
- **Depends on.** RUN-033
- **Acceptance.**
  1. A scripted quota error shows the cause and the Enter and Esc
     choices, and sends nothing until answered.
  2. The same error in a headless run ends it with the class in its
     events and no prompt.
- **Verification.** PTY script; scripted provider fixture
- **Stage.** 05 · **Status.** Planned · **Docs.** [Showing work](../interaction.md#showing-work)

## RUN-033 · Retry transient provider errors

- **Need.** Overloads, rate limits, server and gateway errors and dropped
  connections are common and usually pass.
- **Behaviour.** Transient failures before any output are retried with
  capped exponential backoff and jitter, honouring server retry hints up
  to the cap. A reply that breaks off after output began, by ending
  early, stalling or a transient error in the stream, is discarded and
  its step sent again, at most twice. Quota, plan, authentication and
  invalid-request errors are not retried. Each wait is visible and the
  retry window is finite in every mode.
- **Scope.** Model requests. Tool calls are never retried (RUN-030).
- **Depends on.** RUN-005
- **Acceptance.**
  1. Scripted 429, 500, 502, 503, 504 and dropped-connection failures
     are retried; 401, 400, quota failures and a 500 whose error blames
     the request are not.
  2. A retry hint is honoured up to the cap.
  3. Each wait is shown, such as `Rate limited by openai · retrying in
     8 s (attempt 2 of 4)` or `openai had a server error (status 502) ·
     retrying in 3 s (attempt 2 of 4)`, and Ctrl+C ends it at once.
  4. When the window is exhausted, the turn ends with the last error
     class.
  5. The retry planner is pure and tested with a controllable clock.
  6. A reply that breaks off is sent again, and no host, session log,
     later request or compaction keeps its partial text or calls.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 03 · **Status.** Implemented. One policy in the runtime's
  provider layer sends a request again for every provider: status 408,
  a 429 that is not a used-up quota, 503 and 529, a server or gateway
  error with status 500, 502 or 504, a rate limit or overload the
  stream reports before any output, and a connection that fails or
  times out before the response head. Once part of the reply has
  reached Core, a step is sent again, at most twice, only if its body
  ends early, fails or stalls past the idle deadline, or its stream
  reports an overload or server error. Core then discards the partial
  reply: hosts get `ReplyDiscarded` with its item ids, the session log
  drops its items, and no later request or compaction sees them. A
  rate limit the stream reports after output began, a refusal, a
  protocol break, a size or context limit and a cancellation end the
  turn. Nothing is sent again after an authentication,
  quota, context-length or other 4xx failure, a 5xx whose error code or
  type blames the request, such as `invalid_request_error`, or another
  5xx such as 501. A
  `Retry-After` hint, in seconds or as an HTTP date, is waited for as
  given up to 60 s, and a longer one ends the turn at once. Otherwise
  the wait is exponential backoff with full jitter from 2 s up to 30 s.
  A request is sent at most four times with at most 120 s of waiting.
  `axio ask` writes each wait to stderr and, with `--json`, as a
  `step.retrying` event; the interactive session counts it down in the
  footer. A compaction's summary request is sent again the same way,
  and its event's `purpose` is `compaction`. A step sent again after its
  reply broke off has `broken` true and lists the abandoned item ids in
  `discarded`; the stderr line says the partial reply is discarded, and
  with stdout redirected `axio ask` holds each reply's text until it
  completes, so the saved answer has no partial or repeated text. The
  interactive session drops the abandoned reply's unfinished line and
  identifies the discarded reply even if none of it reached scrollback.
  Ctrl+C, and Esc in the interactive session, ends a wait at
  once with the usual interrupted outcome. When the attempts or the
  window run out, the turn fails with the last failure's class and the
  number of attempts. Evidence: in
  `crates/axio-runtime/src/provider/retry/tests.rs`,
  `every_failure_has_one_decision`,
  `server_and_gateway_errors_are_transient`,
  `a_hint_is_waited_for_exactly_up_to_its_cap`,
  `backoff_doubles_from_the_first_wait_up_to_the_most`,
  `the_attempts_are_bounded`, `the_waits_are_bounded_in_all`,
  `the_same_inputs_give_the_same_plan` and
  `retry_after_reads_an_http_date_against_the_clock` (statements 2 and
  5); in `crates/axio-runtime/src/provider/tests/retry.rs`, against
  each wire format, `a_rate_limit_is_sent_again_after_its_hint_and_completes`,
  `overloads_are_sent_again_after_a_backoff`,
  `server_and_gateway_errors_are_sent_again_after_a_backoff`,
  `a_dropped_connection_is_sent_again_and_may_have_been_sent`,
  `a_stream_that_reports_a_limit_before_any_output_is_sent_again`,
  `rejections_quotas_and_keys_are_never_sent_again`,
  `the_last_attempt_ends_the_turn_with_its_failure_and_the_count` and
  `stopping_the_turn_during_a_wait_ends_it_at_once` (1, 3 and 4),
  and `a_reply_that_breaks_off_is_discarded_and_sent_again`,
  `a_transient_error_reported_after_output_began_is_sent_again`,
  `a_body_that_stalls_past_the_idle_deadline_is_sent_again`,
  `three_breaks_in_a_row_end_the_turn_with_the_last_reply`,
  `stopping_the_turn_while_a_reply_streams_is_not_sent_again` and
  `a_failure_after_output_that_is_not_transient_is_never_sent_again`
  (6); in `crates/axio-core/src/tests/steps.rs`,
  `a_discarded_reply_leaves_nothing_and_its_ids_are_not_reused`; in
  `tests/cli/retry.rs`,
  `a_rate_limited_request_is_sent_again_and_the_turn_is_recorded_once`,
  `server_and_gateway_errors_are_sent_again`,
  `when_the_attempts_run_out_the_failure_says_how_many`,
  `a_rejected_request_is_not_sent_again`,
  `a_reply_that_breaks_off_is_discarded_everywhere_and_sent_again`,
  `text_mode_prints_only_the_reply_that_completed` and, on Unix,
  `ctrl_c_during_a_wait_ends_the_run_at_once`; in
  `tests/cli/compaction.rs`,
  `a_limited_summary_request_is_sent_again_and_its_wait_is_the_compactions`;
  in `tests/cli/interactive.rs`,
  `a_retry_wait_counts_down_and_escape_stops_the_turn` and
  `a_retry_wait_in_an_automatic_compaction_counts_down_and_escape_stops_the_turn`
  (3) and `a_reply_that_breaks_off_is_marked_discarded_and_its_open_line_dropped`
  (6) ·
  **Docs.** [Responses provider](../architecture.md#responses-provider),
  [Headless tasks](../architecture.md#headless-tasks)

## RUN-034 · Request deadlines and stall detection

- **Need.** A dead connection should be noticed in seconds, not after a
  long system timeout.
- **Behaviour.** Each request has separate deadlines for connecting, the
  first response and silence between events. A missed deadline ends the
  request with the network class, which RUN-033 may retry.
- **Scope.** Every request through the network door.
- **Depends on.** RUN-005
- **Acceptance.**
  1. Against a loopback provider that stalls at connect, before headers
     or mid-stream, each deadline ends the request with the network
     class.
  2. While a stream is silent, Axio shows the wait once per second and
     uses under 1% of a core.
  3. Defaults are documented and can be changed in settings.
- **Verification.** Scripted provider fixture; hosted benchmark
- **Stage.** 03 · **Status.** Partially implemented: statement 1 holds
  for the standalone transport. Its connect, response and idle
  deadlines, 10, 30 and 120 s by default, end a stalled request with a
  timeout in the network class: `crates/axio-runtime/src/tests.rs`
  `each_deadline_ends_the_request_as_a_network_failure` · **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation)

## RUN-035 · Resend after a content-filter block

- **Need.** Some provider filters block harmless replies.
- **Behaviour.** A reply blocked by a provider filter would be resent a
  bounded number of times before asking the user.
- **Scope.** Provider content filters.
- **Depends on.** RUN-005
- **Acceptance.**
  1. Resends are bounded and each is visible.
  2. Headless runs fail after the bound.
- **Verification.** Scripted provider fixture
- **Stage.** 13 · **Status.** Deferred: resending blocked content spends
  money without the user's choice and can look like evasion. Axio reports
  the refusal instead (RUN-005). Revisit if a provider documents that its
  filter is nondeterministic and recommends a resend. ·
  **Docs.** [Showing work](../interaction.md#showing-work)

## RUN-036 · Nudge after an empty reply

- **Need.** A model occasionally returns nothing mid-task.
- **Behaviour.** A step with no content would get one request to
  continue, if steps remain.
- **Scope.** Empty replies only.
- **Depends on.** RUN-002
- **Acceptance.**
  1. At most one nudge per empty reply.
  2. The nudge is visible and counted as a step.
- **Verification.** Scripted provider fixture
- **Stage.** 13 · **Status.** Deferred: an empty reply is reported as
  such, and an automatic extra request is spend the user did not ask for.
  Revisit if measured empty-reply rates for a supported model justify it.
  · **Docs.** [Execution model](../target-architecture.md#execution-model)

## RUN-037 · Continue after an output-limit cut

- **Need.** A reply cut at its output limit often contains useful work.
- **Behaviour.** Finished text and complete tool calls are kept. The next
  request tells the model where it was cut. After three cuts in a row,
  the turn fails with the output-limit class.
- **Scope.** Model replies. Incomplete calls follow RUN-010.
- **Depends on.** RUN-010
- **Acceptance.**
  1. After a cut, finished text stays and the next request carries a note
     on the cut.
  2. The third consecutive cut ends the turn with the output-limit class.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Planned · **Docs.** [Execution model](../target-architecture.md#execution-model)

## RUN-038 · Recover from context overflow

- **Need.** A long session can exceed the context window without warning.
- **Behaviour.** A context-length error before any output triggers one
  compaction and one resend. The failed attempt is left out of later
  context. A second overflow ends the turn with the context-length class.
- **Scope.** Every supported wire format.
- **Depends on.** SES-032, RUN-005
- **Acceptance.**
  1. A scripted context-length error before output leads to one
     compaction and one resend.
  2. The failed attempt is absent from later requests.
  3. A second overflow after compaction ends the turn with the
     context-length class.
  4. Overflow is detected from status codes and structured error fields
     before message text, for each supported wire format.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 07 · **Status.** Implemented: in the interactive session
  and `axio ask`, a request refused as too long before any of its reply
  compacts the conversation once, whatever the threshold, and is sent
  once more, reported as a compaction with `trigger` `overflow` and a
  `step.retrying` with reason `context_length` (statement 1). The
  refused attempt reached nothing in Core, so it has no items, usage or
  record, is never sent again and runs no tool again (statement 2). A
  second refusal, a refusal with nothing to compact and a compaction
  that does not happen each end the turn with the context-length
  failure, without a loop (statement 3). Responses and Chat Completions
  are known by the code `context_length_exceeded`, or a local server's
  type `exceed_context_size_error`, by status or in the stream before
  output; Messages, which has no such field, and servers with only a
  generic type are known by their message, read only when no
  structured field says more (statement 4). Evidence: `tests/cli/overflow.rs`
  `an_overflow_before_output_compacts_once_and_sends_the_request_again`
  (each wire format),
  `a_second_overflow_after_compaction_ends_the_turn_with_the_context_length_class`,
  `an_overflow_with_nothing_to_compact_ends_the_turn_at_once`,
  `a_failed_summary_after_an_overflow_ends_the_turn_with_the_overflow`
  and `an_overflow_after_output_began_is_never_sent_again`;
  `tests/cli/interactive.rs`
  `an_overflow_compacts_and_the_request_is_sent_once_more_and_context_use_shows`;
  `crates/axio-runtime/src/provider/tests/retry.rs`
  `an_overflow_is_known_from_status_and_fields_before_text_in_each_wire_format`
  and `an_overflow_reported_after_output_began_is_a_failure`;
  `scripts/test_live.py`
  `test_a_request_sent_again_after_an_overflow_counts_its_summary_and_not_the_refusal` ·
  **Docs.** [Context](../target-architecture.md#context),
  [Instructions and compaction](../architecture.md#instructions-and-compaction)

## RUN-039 · Automatic compaction threshold

- **Need.** Long sessions should continue without the user managing
  context by hand.
- **Behaviour.** Before each request, if context use crosses the model's
  threshold, Axio compacts first and says so. Thresholds come from the
  registry and can be overridden.
- **Scope.** The trigger only. What compaction keeps is described under
  context and sessions.
- **Depends on.** SES-032, CTX-018
- **Acceptance.**
  1. Crossing the threshold compacts before the next request, and the
     compaction is reported as its own item.
  2. Compaction never separates a tool call from its result.
  3. A per-model override changes the threshold.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 07 · **Status.** Implemented: before each request, in the
  interactive session and `axio ask`, a turn whose context use is over
  the model's threshold compacts first and says so, as its own row or
  as `compaction.started` and `compaction.completed` events (statement
  1). Context use is the latest reply's reported input and output plus
  an estimate for what followed, and the default threshold is nine
  tenths of the registry's input room, less the output limit of the
  turn's reasoning level (PRV-012). The planner never cuts between a
  call and its result, and a request compacted inside a turn keeps each
  call with its result (statement 2). The user's
  `compaction.thresholds` changes a model's threshold, and gives one to
  a model the registry lacks (statement 3). An endpoint's
  `context_windows` gives its model a window, and with it a threshold of
  nine tenths of the window less a quarter of it, at most 32,768
  tokens, for the reply; the user's threshold still wins. Context use
  is shown as CTX-018 describes. Evidence: `tests/cli/context_use.rs`
  `an_endpoint_window_gives_its_model_a_threshold_and_a_share_and_an_override_still_wins`,
  `crates/axio-runtime/src/settings/tests.rs`
  `an_endpoint_may_give_each_of_its_models_a_context_window`,
  `tests/cli/compaction.rs`
  `crossing_the_threshold_compacts_before_the_next_request_and_reports_it`,
  `a_per_model_override_changes_the_threshold`,
  `a_model_without_a_window_compacts_only_with_an_override`,
  `a_project_cannot_set_a_threshold`,
  `a_compaction_that_leaves_the_context_over_the_threshold_is_not_repeated`,
  `a_failed_compaction_still_sends_the_request_and_says_why` and
  `interrupting_a_compaction_ends_the_run_and_the_session_continues`;
  `tests/cli/reasoning.rs`
  `the_compaction_threshold_leaves_room_for_the_reply_the_level_allows`;
  `tests/cli/interactive.rs`
  `a_turn_over_the_threshold_compacts_automatically_and_the_session_goes_on`
  and `a_level_chosen_mid_session_moves_the_compaction_threshold`;
  `crates/axio-core/src/tests/context.rs`
  `a_turn_compacted_in_progress_keeps_each_call_with_its_result`,
  `context_use_is_the_last_reported_count_plus_an_estimate_for_what_followed`
  and `the_estimate_is_a_token_for_every_three_bytes_within_stated_bounds`;
  `crates/axio-runtime/src/models/tests.rs`
  `the_compaction_threshold_leaves_room_for_a_reply_and_a_tenth_for_error`;
  `crates/axio-runtime/src/settings/tests.rs`
  `only_the_user_sets_compaction_thresholds_for_each_model` ·
  **Docs.** [Instructions and compaction](../architecture.md#instructions-and-compaction)

## RUN-040 · Token usage accounting

- **Need.** Users and scripts need exact token counts per reply and per
  session.
- **Behaviour.** Input, output, cache read, cache write and reasoning
  tokens are recorded per reply as reported, kept in the session and
  summed across resume, compaction and side requests.
- **Scope.** Every model request, including titles, compaction and
  retries.
- **Depends on.** RUN-005
- **Acceptance.**
  1. Fields a provider does not report are recorded as unknown, not zero.
  2. Totals per turn and per session survive resume and compaction.
  3. Side requests are counted and labelled by purpose.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Implemented. Each reply's input, output,
  cache read, cache write and reasoning tokens are recorded as its
  provider reported them, in a `usage` record of the session log, and
  summed per turn and per session. A count no reply reported stays null.
  Compaction is the only side request so far and is labelled
  `compaction`; titles do not exist yet. A reply cut off by an
  interruption or a failure reports no usage, so it is not counted, and
  neither is an attempt the provider sent again (`tests/cli/retry.rs`
  `a_rate_limited_request_is_sent_again_and_the_turn_is_recorded_once`).
  Evidence: `crates/axio-runtime/src/usage/tests.rs`
  `totals_sum_each_count_and_keep_unreported_ones_unknown` and
  `codec_usage_keeps_what_each_provider_reported` (statement 1);
  `crates/axio-runtime/src/session/tests.rs`
  `each_reply_records_its_usage_after_its_items_and_every_branch_counts`,
  `a_compaction_records_its_usage_and_keeps_the_session_total` and
  `usage_records_from_a_newer_axio_still_count_and_malformed_ones_are_damage`,
  `tests/cli/usage.rs`
  `a_turn_costs_its_replies_at_the_catalogue_prices_and_the_session_keeps_the_total`
  and `tests/cli/interactive.rs`
  `compaction_keeps_prompts_and_answers_and_the_next_request_carries_it`
  (2 and 3) · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence),
  [Model registry and usage](../architecture.md#model-registry-and-usage)

## RUN-041 · Spend estimates from model prices

- **Need.** Users want to know what a task costs while it runs.
- **Behaviour.** Spend is estimated from registry prices, including cache
  and tiered rates, and marked as an estimate. A provider-reported cost
  replaces the estimate when available. Subscription plans show plan
  usage instead of a price. Optional notices flag cache misses and extra
  charges.
- **Scope.** Per reply, turn, session and agent.
- **Depends on.** RUN-040, PRV-001
- **Acceptance.**
  1. A scripted turn's cost matches a hand-computed value from fixed
     registry prices, including cache reads and writes.
  2. A provider-reported cost replaces the estimate and the source is
     shown.
  3. An unknown price is shown as unknown, never as zero.
- **Verification.** Unit test
- **Stage.** 08 · **Status.** Partially implemented: each reply's cost
  is estimated from the registry's prices (PRV-001), including cache
  reads and writes and tiered rates, and shown per turn and per session
  in the interactive session, on `axio ask`'s stderr and in its JSON
  events, always marked as an estimate. For mixed session pricing,
  `/usage` labels the priced subtotal and coverage separately from the
  unknown total. See `details_say_honestly_what_is_unknown` and
  `one_unknown_cost_makes_the_total_unknown`. Statements 1 and 3 hold. No
  provider reports a cost yet, so statement 2 is unproven. Plan usage
  for subscriptions, notices for cache misses and extra charges, and
  spend per agent are not built. Evidence:
  `crates/axio-runtime/src/models/tests.rs`
  `a_reply_costs_its_uncached_cached_written_and_output_tokens` and
  `a_reply_over_a_tier_pays_that_tier_for_every_token`, and
  `tests/cli/usage.rs`
  `a_turn_costs_its_replies_at_the_catalogue_prices_and_the_session_keeps_the_total`
  and `cache_writes_are_priced_and_shown_for_an_anthropic_model`
  (statement 1); `unknown_fields_and_prices_stay_unknown`,
  `a_model_without_prices_reports_usage_with_an_unknown_cost` and
  `src/usage.rs` `costs_read_as_estimates_and_unknown_is_never_zero` (3) ·
  **Docs.** [08 · Providers and context](../roadmap.md#08--providers-and-context),
  [Model registry and usage](../architecture.md#model-registry-and-usage)

## RUN-042 · Turn timing and throughput

- **Need.** Users want to see how long work took and how fast the model
  answered.
- **Behaviour.** Each turn records elapsed time, time to first token and
  output speed. Each tool result records its duration.
- **Scope.** Events and the session. Timings use a monotonic clock.
- **Depends on.** RUN-006
- **Acceptance.**
  1. A scripted turn with a 300 ms first-token delay reports a time to
     first token of at least 300 ms.
  2. Each tool result event carries its duration.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Planned · **Docs.** [Showing work](../interaction.md#showing-work)

## RUN-043 · Pause at a safe point

- **Need.** Upgrading Axio or handing a session to another host should
  not break a running turn.
- **Behaviour.** A running turn pauses only at a safe boundary, never
  during compaction or a retry, so the process can restart or hand over.
- **Scope.** Turns hosted by a long-running process.
- **Depends on.** RUN-007
- **Acceptance.**
  1. A pause requested mid-compaction takes effect after it.
  2. A paused turn continues in a new process with no lost item.
- **Verification.** Unit test
- **Stage.** 14 · **Status.** Deferred: it serves in-place upgrades and
  handover, which need the optional background service. Revisit with
  that service. · **Docs.** [Background service and remote clients](../target-architecture.md#background-service-and-remote-clients)

## RUN-044 · Exactly resumable runs

- **Need.** A remote client should be able to reconnect to a run that
  continued without it.
- **Behaviour.** Run state is committed before it is shown, so a
  reopened process resumes exactly. Submissions carry a request id, so
  a repeat has no effect.
- **Scope.** Hosted runs.
- **Depends on.** SES-001
- **Acceptance.**
  1. A submission repeated with the same id starts nothing new.
  2. A reopened process resumes with no lost or repeated item.
- **Verification.** Unit test
- **Stage.** 14 · **Status.** Deferred: committing each step before the
  next (SES-001) covers the first releases. Revisit with the background
  service and remote clients. · **Docs.** [Background service and remote clients](../target-architecture.md#background-service-and-remote-clients)

## RUN-045 · Long waits without a running process

- **Need.** Waiting hours for a person, a webhook or another agent should
  not hold a process open.
- **Behaviour.** A tool can park a run with a checkpoint and wake it
  later.
- **Scope.** Hosted runs.
- **Depends on.** RUN-044
- **Acceptance.**
  1. A parked run holds no process and resumes from its checkpoint.
  2. Waking it twice resumes it once.
- **Verification.** Unit test
- **Stage.** 14 · **Status.** Deferred: it needs the background service
  and scheduled work. Revisit when they exist. · **Docs.** [Background service and remote clients](../target-architecture.md#background-service-and-remote-clients)

## RUN-046 · Request hooks for embedders

- **Need.** Programs that embed Axio may need to adjust each request,
  such as its messages, model or reasoning level.
- **Behaviour.** Deferred. Once an embeddable library exists, an embedder
  can transform the message list, model and reasoning level just before
  each request, and the log records the transformed request.
- **Scope.** Embedding only. Extension processes use hooks (EXT-025).
- **Depends on.** AUT-024
- **Acceptance.**
  1. Reconsider when the embeddable library (AUT-024) is planned.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Extensions](../target-architecture.md#extensions)

## RUN-047 · Custom message kinds

- **Need.** Applications built on Axio may add their own transcript
  entries.
- **Behaviour.** An application registers a message kind and decides how
  it is converted for the model.
- **Scope.** Embedding.
- **Depends on.** AUT-024
- **Acceptance.**
  1. A custom kind round-trips through the session log.
  2. Hosts that do not know it show a placeholder.
- **Verification.** Unit test
- **Stage.** 14 · **Status.** Deferred: it waits for a real embedder
  (AUT-024). Unknown item kinds already show a placeholder. ·
  **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## RUN-048 · Single-threaded host mode

- **Need.** Hosts such as WebAssembly in a browser have no threads.
- **Behaviour.** The engine runs cooperatively on one thread and runs
  tools one after another.
- **Scope.** Embedding.
- **Depends on.** AUT-024
- **Acceptance.**
  1. A scripted turn completes on a single-threaded executor.
  2. Cancellation still stops it at the next boundary.
- **Verification.** Unit test
- **Stage.** 14 · **Status.** Deferred: browsers are not a target for the
  first releases. The synchronous engine keeps the option open. Revisit
  with a concrete embedding. · **Docs.** [Execution model](../target-architecture.md#execution-model)

## RUN-049 · Run budgets for tokens, cost and time

- **Need.** Unattended and delegated work needs a hard ceiling on what it
  can spend.
- **Behaviour.** A run can carry limits for tokens, estimated cost, wall
  time and tool calls. At a limit, no new step starts. An interactive
  session asks the user; a headless run ends with a budget class.
- **Scope.** One agent's run. (Not included: forecasts across an agent
  tree, covered by orchestration.)
- **Depends on.** RUN-040, RUN-041
- **Acceptance.**
  1. With a $0.10 limit and a scripted provider costing $0.04 per step,
     the third step does not start.
  2. A step in flight at the limit completes; nothing is cut mid-write.
  3. Spend and remaining budget appear in events.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 11 · **Status.** Planned · **Docs.** [Several agents in one terminal](../interaction.md#several-agents-in-one-terminal)

## RUN-050 · Bounded check-and-fix loop

- **Need.** After an edit, failing checks should lead to a fix, but not
  to an endless loop.
- **Behaviour.** After a change, Axio runs the project's declared checks.
  On failure it gives the model the failures with their surrounding code
  and lets it fix them, at most three times, then stops and reports what
  still fails. This is runtime policy, not prompt text.
- **Scope.** Declared checks only (CFG-017).
- **Depends on.** CFG-017, TOOL-014
- **Acceptance.**
  1. A scripted change that fails its check three times stops after the
     third attempt and reports the remaining failures.
  2. Each attempt is recorded with its command, exit code and output
     digest.
  3. The loop can be turned off, and never runs an undeclared command.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 14 · **Status.** Planned · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## RUN-051 · Evidence review before a goal is reported done

- **Need.** In long unattended runs, a model's claim that the work is
  done is not proof.
- **Behaviour.** A goal-driven run ends as done only after an
  independent review compares the claimed result with recorded evidence.
  Unsupported claims are reported as unverified.
- **Scope.** Long-running and autonomous modes.
- **Depends on.** RUN-050, RUN-053
- **Acceptance.**
  1. A run whose final claim has no supporting check is reported as
     unverified, not done.
  2. The review's cost and time are shown and counted against the budget.
- **Verification.** Scripted provider fixture
- **Stage.** 14 · **Status.** Research required: is a second model's
  review worth its cost and latency compared with re-running the
  declared checks, and who chooses the reviewer? · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## RUN-052 · Opt-in advisor review

- **Need.** A second opinion can catch a wrong plan early, if its cost is
  under control.
- **Behaviour.** When enabled, a configured model reviews each turn's
  plan or result within a budget. Its notes go to the transcript and the
  session, and to the model only if the user chose so.
- **Scope.** Off by default.
- **Depends on.** PRV-015, RUN-053
- **Acceptance.**
  1. With the advisor off, no advisor request is made.
  2. With it on, each advisor call appears as its own labelled model call
     with its cost.
  3. At its budget, the advisor stops and says so.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## RUN-053 · Every model call is disclosed

- **Need.** Users should see every request Axio makes on their behalf,
  not only the main conversation.
- **Behaviour.** Every model request, including titles, compaction,
  retries, reviews and delegated agents, appears as an event with its
  purpose, model, tokens, cost and time. The session can list them all.
- **Scope.** All model requests.
- **Depends on.** RUN-040
- **Acceptance.**
  1. A scripted session with a retry, a title and a compaction reports
     each of those requests as a labelled call with usage.
  2. A loopback provider counts exactly as many requests as Axio reports.
  3. Spend can be shown per purpose.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Planned · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## RUN-054 · Local overhead separated from model latency

- **Need.** Users and maintainers need to know whether slowness comes
  from the model, the tools or Axio.
- **Behaviour.** Each turn's time is split into waiting for the
  provider, running tools and Axio's own local work, and shown on
  request.
- **Scope.** Every turn.
- **Depends on.** RUN-042
- **Acceptance.**
  1. With a loopback provider that waits 500 ms before replying, the
     report attributes at least 500 ms to the provider.
  2. Local time from turn start to complete request bytes is reported
     and stays within 10 ms at p95 over loopback.
- **Verification.** Scripted provider fixture; hosted benchmark
- **Stage.** 08 · **Status.** Planned · **Docs.** [Performance targets](../performance.md#targets-for-the-agent)

## RUN-055 · Deterministic simulation of the engine

- **Need.** Rare interleavings of crashes, stalls and cancellations are
  hard to reproduce with ordinary tests.
- **Behaviour.** The step machine, session store and transport run under
  a seeded scheduler and clock with injected faults: torn writes,
  stalls, crashes and reordered completions. A failing seed reproduces
  exactly.
- **Scope.** A property-test suite for maintainers.
- **Depends on.** OPS-005, OPS-010
- **Acceptance.**
  1. A failing seed reproduces the same event sequence on every run.
  2. The suite injects a crash at every session write and a cancellation
     at every transport phase.
- **Verification.** Unit test
- **Stage.** 14 · **Status.** Research required: can the runtime's I/O
  boundary be simulated deterministically without a second
  implementation of the transport and the store? · **Docs.** [Execution model](../target-architecture.md#execution-model)
