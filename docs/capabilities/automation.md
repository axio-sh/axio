# Automation

Running Axio without the interactive terminal: one-shot headless runs,
exit codes, JSON results and event streams, the line-delimited RPC mode,
the Agent Client Protocol for editors, embedding and use in CI. Every
mode is a host over the same command and event protocol, as set out
under [Commands and events](../target-architecture.md#commands-and-events)
in the target architecture. Headless behaviour is described under
[Surfaces](../interaction.md#surfaces).

`axio ask`, `--json`, `axio rpc` and `axio acp` are settled by
[decision 7](../decisions.md#7--command-names). Other flags and the
permission modes keep working names until the first terminal release.

| ID | Capability | Core | Stage | Status |
| --- | --- | :---: | --- | --- |
| AUT-001 | Headless one-shot run | ✓ | 04 | Implemented |
| AUT-002 | Stable exit codes | ✓ | 06 | Partially implemented |
| AUT-003 | Several prompts in one invocation |  | 13 | Deferred |
| AUT-004 | Attach files and images from the command line | ✓ | 08 | Planned |
| AUT-005 | Per-run setting overrides |  | 07 | Partially implemented |
| AUT-006 | Headless runs never wait for input | ✓ | 04 | Implemented |
| AUT-007 | Structured JSON result | ✓ | 04 | Implemented |
| AUT-008 | JSON Lines event stream | ✓ | 04 | Partially implemented |
| AUT-009 | Machine-readable output for every command |  | 13 | Planned |
| AUT-010 | Command-line misuse hints |  | 07 | Partially implemented |
| AUT-011 | Version and help output | ✓ | 07 | Partially implemented |
| AUT-012 | Line-delimited JSON RPC mode |  | 10 | Planned |
| AUT-013 | Acknowledge prompt dispositions |  | 10 | Planned |
| AUT-014 | Interface requests over the protocol |  | 10 | Planned |
| AUT-015 | Orderly protocol shutdown |  | 10 | Planned |
| AUT-016 | Typed client for the protocol |  | 14 | Deferred |
| AUT-017 | Signed external control channel |  | 14 | Deferred |
| AUT-018 | Agent Client Protocol server |  | 10 | Planned |
| AUT-019 | Steering over the editor protocol |  | 10 | Research required |
| AUT-020 | Client-supplied tool servers |  | 10 | Planned |
| AUT-021 | Approvals forwarded to the editor |  | 10 | Planned |
| AUT-022 | Session options over the editor protocol |  | 10 | Planned |
| AUT-023 | Editor-buffer file access |  | 13 | Planned |
| AUT-024 | Embeddable agent library |  | 14 | Deferred |
| AUT-025 | Standalone provider library |  | 14 | Deferred |
| AUT-026 | Engine checkpoint and restore |  | 14 | Deferred |
| AUT-027 | Durable sessions across processes |  | 14 | Deferred |
| AUT-028 | Reconnectable event stream |  | 14 | Planned |
| AUT-029 | Execution observation callbacks |  | 14 | Deferred |
| AUT-030 | Terminal interface in a web page |  | 14 | Deferred |
| AUT-031 | Rebrandable command and paths |  | 14 | Deferred |
| AUT-032 | Self-hosted multi-client agent server |  | 14 | Deferred |
| AUT-033 | Chat platform bridge |  | 14 | Deferred |
| AUT-034 | Hands-free voice mode |  | 14 | In progress |
| AUT-035 | Scoped worker command |  | 13 | Planned |
| AUT-036 | CI review workflow |  | 14 | Deferred |
| AUT-037 | Native desktop application |  | 14 | Partially implemented |
| AUT-038 | Declared client capabilities |  | 10 | Planned |
| AUT-039 | Versioned protocol with experimental opt-in |  | 10 | Planned |
| AUT-040 | Published protocol schema |  | 10 | Planned |
| AUT-041 | Attach a second client to a running session |  | 14 | Planned |
| AUT-042 | Reusable task files |  | 13 | Research required |
| AUT-043 | Change record for each mutating turn |  | 14 | Planned |
| AUT-044 | Re-run a change record's checks |  | 14 | Planned |
| AUT-045 | Protocol conformance suite |  | 10 | Planned |
| AUT-046 | Headless and interactive runs emit the same events |  | 05 | Planned |

## AUT-001 · Headless one-shot run

- **Need.** Scripts and CI jobs must run a task without an interactive
  terminal.
- **Behaviour.** `axio ask` runs a prompt given as an argument or on
  stdin. `ask` reads one line. `-p` and `--print` read through EOF as
  one prompt and remove one final LF or CRLF. Each form accepts the
  same options. It never enters raw mode or prompts. The answer goes to stdout
  and diagnostics to stderr. Presentation adapts to whether stdout is a
  terminal.
- **Scope.** One prompt per run.
- **Depends on.** RUN-001, SEC-018
- **Acceptance.**
  1. `axio ask "prompt"` and `axio ask` with the prompt on stdin each run
     one turn against a scripted provider.
  2. Answer text goes only to stdout and diagnostics only to stderr.
  3. A prompt that is empty, not UTF-8 or over the size limit is refused
     with exit code 2, and the refusal does not echo the prompt.
  4. A closed stdout ends the run quietly with exit code 1.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Implemented for `axio ask` with the
  development-only scripted provider and with the OpenAI Responses
  provider, tested against a loopback server. On a terminal, output
  adapts only by losing escape sequences and controls (SEC-018). Without
  `--json`, each call is reported on stderr in the interactive
  session's words, and with it stderr is unchanged.
  Evidence: `tests/cli.rs`
  `ask_answers_a_prompt_from_the_argument_or_stdin` (statement 1),
  `print_mode_accepts_an_argument_or_one_complete_piped_prompt` (1),
  `print_mode_rejects_invalid_input_after_a_valid_first_line` (3),
  `ask_edits_a_file_through_the_responses_provider_under_its_rules`
  (statements 1 and 2),
  `ask_runs_a_task_that_its_rules_allow`,
  `ask_reports_a_failed_call_with_the_end_of_its_output` and
  `ask_refuses_actions_outside_the_rules_and_says_why` (2),
  `ask_takes_the_first_line_of_stdin_as_sent` (1),
  `ask_refuses_unusable_prompts_without_echoing_them` (3) and
  `ask_stops_quietly_on_a_closed_pipe` (4), with `src/tests.rs`
  `prompt_is_one_bounded_line_of_utf8` and
  `oversize_input_is_rejected_without_reading_to_eof` for the shared
  stdin reader. · **Docs.** [Headless tasks](../architecture.md#headless-tasks)

## AUT-002 · Stable exit codes

- **Need.** Scripts decide what to do next from the exit code.
- **Behaviour.** Exit codes are documented and mean the same in every
  command: 0 success, 1 failure, 2 usage or input error, 130 interrupted.
  A termination signal stops the run with cleanup and a documented code.
- **Scope.** All commands, including `axio ask`, `axio rpc` and the
  Agent Client Protocol server.
- **Depends on.** —
- **Acceptance.**
  1. Success exits 0, a failed run 1, unsupported arguments or input 2,
     and Ctrl+C or SIGINT 130.
  2. SIGTERM and SIGHUP stop the run, release every resource and exit
     with the documented code.
  3. Every command added later passes the same exit code tests.
  4. The codes are listed in the help output or the reference
     documentation.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 06 · **Status.** Partially implemented: statements 1 and 4
  hold for `axio ask`. With `--strict`, an otherwise successful run exits
  1 for any unsuccessful tool attempt or incomplete cleanup. An interrupt
  still exits 130. See `strict_preserves_the_interrupt_exit_code_and_tool_status`,
  `strict_keeps_completed_edits_when_a_later_command_is_refused`,
  `strict_partial_edits_remain_reviewable_on_interactive_resume`,
  `strict_keeps_failed_attempts_even_after_a_successful_retry`,
  `strict_clean_run_succeeds_and_unsupported_forms_are_usage_errors`
  and the unit test `strict_requires_finished_tools_and_complete_cleanup`.
  Evidence: `tests/cli.rs`
  (`ask_runs_a_task_that_its_rules_allow` for 0,
  `ask_stops_quietly_on_a_closed_pipe` for 1,
  `unsupported_input_fails_without_echoing_it` and
  `ask_refuses_unusable_prompts_without_echoing_them` for 2,
  `interrupting_a_command_stops_its_process_tree_and_still_reports` and
  `interrupting_a_streaming_reply_exits_130_with_a_result` for 130,
  `provider_errors_are_reported_in_one_line_with_exit_code_1` for
  provider failures, and
  `no_arguments_without_a_terminal_and_help_show_the_same_usage` for the
  codes in the help), `src/interrupt.rs` (`interrupt_after_first_fragment`
  for 130) and `src/interrupt/stdio.rs` (`empty_input`, Ctrl+C before
  `axio ask` reads the first byte of stdin, for 130).
  · **Docs.** [Interruption](../architecture.md#interruption)

## AUT-003 · Several prompts in one invocation

- **Need.** A script may want several prompts in one session.
- **Behaviour.** Not planned. A script can continue a session with a
  second `axio ask`, or queue follow-ups through the RPC mode.
- **Scope.** —
- **Depends on.** AUT-012, RUN-023
- **Acceptance.**
  1. Reconsider if scripts show a need that continuing a session and the
     RPC mode do not meet.
- **Verification.** Manual check
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## AUT-004 · Attach files and images from the command line

- **Need.** A headless task often concerns a particular file, log or
  screenshot.
- **Behaviour.** Command-line arguments attach text files or images to
  the prompt. When stdin is piped and a prompt is also given, stdin is
  attached as text.
- **Scope.** Text files from Stage 07; images when image input lands in
  Stage 08.
- **Depends on.** AUT-001, TOOL-001, TOOL-002
- **Acceptance.**
  1. An attached text file appears in the first request with its path.
  2. Piped stdin with a prompt argument is attached as text.
  3. An attachment that is missing or unreadable is refused with exit
     code 2 before any request.
  4. An image attached for a model without image input is refused before
     sending.
- **Verification.** Scripted provider fixture
- **Stage.** 08 · **Status.** Planned · **Docs.** [The prompt editor](../interaction.md#the-prompt-editor)

## AUT-005 · Per-run setting overrides

- **Need.** A script must choose the model, provider, reasoning level or
  permission mode for one run without changing saved settings.
- **Behaviour.** Flags override any setting for a single run. Flags are
  the highest configuration layer and are never written back.
- **Scope.** Settings defined in the schema. A flag can narrow but not
  bypass protected paths or trust.
- **Depends on.** CFG-001
- **Acceptance.**
  1. A model flag changes the model for that run only; the settings file
     is unchanged afterwards.
  2. An unknown setting name is refused with exit code 2 and the closest
     valid name.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 07 · **Status.** Partially implemented: `axio ask --model`
  (a working name) chooses the model for one run, over `AXIO_MODEL`.
  No settings file exists yet to stay unchanged, and other settings and
  the closest-name hint (statement 2) wait for the settings schema.
  Evidence: `tests/cli.rs`
  `the_json_result_names_the_model_and_sums_its_usage` · **Docs.**
  [Configuration](../target-architecture.md#configuration),
  [Headless tasks](../architecture.md#headless-tasks)

## AUT-006 · Headless runs never wait for input

- **Need.** A CI job that waits for an answer no one can give hangs until
  it times out.
- **Behaviour.** Without a terminal, a run never waits for input. A
  missing model or sign-in prints one stderr line naming the setup
  command and exits 2. Actions outside the rules are refused and
  reported with reasons.
- **Scope.** `axio ask` and any run without a terminal.
- **Depends on.** SEC-004
- **Acceptance.**
  1. With no model configured and no terminal, the run prints one stderr
     line and exits 2.
  2. A scripted edit outside the rules is refused, the file is unchanged
     and the refusal with its reason is in the output.
  3. No headless run reads from the terminal device.
- **Verification.** Scripted provider fixture
- **Stage.** 04 · **Status.** Implemented. With no model configured, or
  a model but no usable key, `axio ask` prints one line naming what to
  set up; no setup command exists yet for it to name. Calls the approval rules do not allow are
  refused with their reason, in the model's tool result and on stderr.
  With no prompt argument and a terminal on stdin, it exits 2 instead of
  reading. Evidence: `tests/cli.rs`
  `ask_without_a_model_prints_one_line_and_exits_2` and
  `ask_without_an_api_key_exits_2_before_reading_anything` (statement 1),
  `ask_refuses_actions_outside_the_rules_and_says_why` (2) and, on Linux
  and macOS, `ask_never_reads_a_terminal` (3) · **Docs.**
  [Launch and first run](../interaction.md#launch-and-first-run),
  [Headless tasks](../architecture.md#headless-tasks)

## AUT-007 · Structured JSON result

- **Need.** Scripts need the outcome of a run in a form they can parse.
- **Behaviour.** With `--json`, the last line of the stream is a result
  object with the final text, model, provider, session id, step count,
  usage, tool calls, refusals and any interruption details. The result
  separates `turn_outcome` from the process `outcome` and reports
  `cleanup` and `strict`. See the CLI test
  `strict_refusals_keep_the_answer_and_distinguish_the_turn_from_the_exit`.
- **Scope.** Every headless run, including failed and interrupted ones.
- **Depends on.** AUT-001, AUT-008
- **Acceptance.**
  1. A successful run's last stdout line parses as a result object with
     every field listed above.
  2. An interrupted run still writes a result with its outcome before
     exiting 130.
  3. A refused action appears in the result's refusals with its reason.
- **Verification.** Scripted provider fixture
- **Stage.** 04 · **Status.** Implemented. With the Responses provider,
  `provider` is `openai`, `model` is the model id and `usage` sums the
  replies' token counts; with the Messages provider it is `anthropic`,
  and with an endpoint from the user's settings the endpoint's name.
  With the development script, `provider` is `script` and `model` and
  `usage` are null. The result also has the turn's estimated `cost` and
  the session's `session_usage` and `session_cost` (RUN-040, RUN-041); a
  cost the registry cannot estimate is null. `reasoning` gives the
  reasoning level asked for, the level in effect and the model's levels
  (PRV-012). Evidence: `tests/cli.rs`
  `json_events_are_keyed_by_item_and_end_with_a_result` and
  `the_json_result_names_the_model_and_sums_its_usage`,
  `tests/cli/usage.rs`
  `a_turn_costs_its_replies_at_the_catalogue_prices_and_the_session_keeps_the_total`,
  `tests/cli/reasoning.rs`
  `a_level_the_model_lacks_becomes_the_nearest_with_a_notice`,
  and `tests/cli/endpoints.rs`
  `a_keyless_local_endpoint_edits_a_file_without_any_key` (statement 1),
  `interrupting_a_command_stops_its_process_tree_and_still_reports` and
  `interrupting_a_streaming_reply_exits_130_with_a_result` on Linux and
  macOS (2), `ask_refuses_actions_outside_the_rules_and_says_why`
  and `deny_rules_win_and_a_chain_needs_every_command_allowed` (3), and
  `reaching_the_step_limit_is_reported_and_fails` and
  `provider_errors_are_reported_in_one_line_with_exit_code_1` for a
  failed run ·
  **Docs.** [Event stream](../architecture.md#event-stream)

## AUT-008 · JSON Lines event stream

- **Need.** Tools that wrap Axio need every step as it happens.
- **Behaviour.** `--json` writes the event stream to stdout as JSON
  Lines, one event per line ending in LF. Events are upserts keyed by
  item id: started, delta and completed. Nothing else is written to
  stdout. The stream is marked experimental until the protocol is
  declared stable, and its fields are documented.
- **Scope.** Turn, item, tool, queue, compaction, retry and result
  events.
- **Depends on.** AUT-001, RUN-006
- **Acceptance.**
  1. Every stdout line of a scripted run parses as one JSON object.
  2. Each item's events share its id and end with a completed event.
  3. A decoder that ignores unknown fields and kinds still reads a
     stream with an added event kind.
  4. The stream's version appears in its first event.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 04 · **Status.** Partially implemented: statements 1, 2 and
  4 hold for turn, step, item, tool result, refusal, reply usage, retry,
  compaction and result events, documented and marked experimental.
  Statement 3 waits for a decoder of the stream, and queue events for
  the features that emit them. Evidence: `tests/cli.rs`
  `json_events_are_keyed_by_item_and_end_with_a_result`, whose events
  helper parses every line in each JSON test, `tests/cli/usage.rs`
  `a_turn_costs_its_replies_at_the_catalogue_prices_and_the_session_keeps_the_total`
  for `step.usage`, `tests/cli/retry.rs`
  `a_rate_limited_request_is_sent_again_and_the_turn_is_recorded_once`
  for `step.retrying`,
  `a_reply_that_breaks_off_is_discarded_everywhere_and_sent_again` for
  its `broken` and `discarded` fields, and `tests/cli/compaction.rs`
  `crossing_the_threshold_compacts_before_the_next_request_and_reports_it`
  for `compaction.started` and `compaction.completed`, and
  `a_limited_summary_request_is_sent_again_and_its_wait_is_the_compactions`
  for a compaction's `step.retrying` · **Docs.**
  [Event stream](../architecture.md#event-stream)

## AUT-009 · Machine-readable output for every command

- **Need.** Scripts inspect status, sessions, models and settings.
- **Behaviour.** Status, health, configuration, session, model and usage
  commands accept a JSON flag. Inspecting never changes anything.
- **Scope.** Local commands.
- **Depends on.** —
- **Acceptance.**
  1. Each listed command's JSON output parses and has a documented
     schema.
  2. Running an inspection command leaves every file in Axio's
     directories unchanged.
  3. Local commands open no network connection.
- **Verification.** Unit test
- **Stage.** 13 · **Status.** Planned · **Docs.** [Diagnostics](../target-architecture.md#diagnostics)

## AUT-010 · Command-line misuse hints

- **Need.** A mistyped command should say how to fix it.
- **Behaviour.** Unsupported input exits 2 and points to help without
  echoing what was typed. Unknown commands and flags suggest the closest
  match, and common mistakes, such as an unquoted multi-word prompt, get
  a specific hint.
- **Scope.** All commands and flags.
- **Depends on.** AUT-002
- **Acceptance.**
  1. Unsupported arguments exit 2, the message names `--help`, and the
     input is not echoed.
  2. A flag one letter away from a real flag suggests that flag.
  3. An unquoted multi-word prompt gets a hint to quote it.
- **Verification.** Unit test
- **Stage.** 07 · **Status.** Partially implemented: statement 1 holds on
  main. Evidence: `tests/cli.rs`
  (`unsupported_input_fails_without_echoing_it`). · **Docs.** [The prompt editor](../interaction.md#the-prompt-editor)

## AUT-011 · Version and help output

- **Need.** Users and scripts need the installed version and a summary of
  usage.
- **Behaviour.** `--version` and `-V` print the version, with the commit
  for development builds. `--help` and `-h` print grouped commands and
  flags with an example each, generated from the one command registry.
  Both stay local.
- **Scope.** The root command and each subcommand.
- **Depends on.** —
- **Acceptance.**
  1. `--version` and `-V` print `axio` and the package version to stdout,
     write nothing to stderr and exit 0.
  2. `--help`, `-h` and, without a terminal, no arguments print the same
     usage to stdout and exit 0.
  3. A development build's version includes its commit.
  4. Help groups commands and flags and gives an example for each
     command.
- **Verification.** Unit test
- **Stage.** 07 · **Status.** Partially implemented: statements 1 and 2
  hold on main; with a terminal on both stdin and stdout, no arguments
  open the interactive session instead. Statement 3 holds for a build
  made with `just build`, which stamps the commit into `--version`; a
  plain `cargo build` has no build script to find it and shows the
  package version alone. The first screen groups common tasks.
  Command help has options and examples. `axio help COMMAND` and
  subcommand topics match their scoped help (`tests/cli/help.rs`,
  `help_command_shows_the_help_of_a_command_or_subcommand`). Evidence:
  `src/tests.rs` (`the_version_names_the_commit_a_build_was_stamped_with`),
  `tests/cli.rs`
  (`version_matches_the_package`,
  `no_arguments_without_a_terminal_and_help_show_the_same_usage`) and
  `tests/cli/interactive.rs`
  (`no_arguments_open_a_session_only_when_stdin_and_stdout_are_terminals`). · **Docs.** [Launch and first run](../interaction.md#launch-and-first-run)

## AUT-012 · Line-delimited JSON RPC mode

- **Need.** Programs that drive Axio need more than one prompt and need
  to steer, cancel and answer requests.
- **Behaviour.** `axio rpc` accepts JSON Lines commands on stdin and
  writes events and responses on stdout. Commands cover prompt, steer,
  follow up, withdraw a queued message, cancel, answer an approval or
  question, change model, effort or mode, compact, fork, list sessions
  and close.
- **Scope.** The engine's own protocol over stdio.
- **Depends on.** AUT-008, AUT-039
- **Acceptance.**
  1. Each command type has a fixture that sends it and checks the
     response and events.
  2. A malformed line gets an error response naming the line and does
     not end the session.
  3. Requests from the engine, such as approvals, accept only the first
     valid answer.
- **Verification.** Scripted provider fixture
- **Stage.** 10 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## AUT-013 · Acknowledge prompt dispositions

- **Need.** A client must know whether its prompt started a turn, steered
  the current one or was queued.
- **Behaviour.** Each submitted prompt is acknowledged as started,
  steered into the current turn or queued as a follow-up.
- **Scope.** RPC and the Agent Client Protocol.
- **Depends on.** AUT-012, RUN-022, RUN-023
- **Acceptance.**
  1. A prompt sent while idle is acknowledged as started.
  2. A steer sent during a tool call is acknowledged as steered.
  3. A follow-up is acknowledged as queued and starts a turn after the
     current one ends.
- **Verification.** Scripted provider fixture
- **Stage.** 10 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## AUT-014 · Interface requests over the protocol

- **Need.** Extensions that ask the user something must work in editors
  and scripts, not only in the terminal.
- **Behaviour.** Extension dialogs and notices become requests and
  notifications in the protocol, with ids, and can be withdrawn. Clients
  that cannot show them answer as unavailable.
- **Scope.** Extension processes.
- **Depends on.** AUT-012, EXT-045
- **Acceptance.**
  1. An extension's question reaches an RPC client as a request with an
     id.
  2. A client that declares no interface support causes an unavailable
     answer, and the extension receives it.
- **Verification.** Scripted provider fixture
- **Stage.** 10 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## AUT-015 · Orderly protocol shutdown

- **Need.** Closing a protocol session must not lose work or leave
  processes running.
- **Behaviour.** When stdin closes or a termination signal arrives, Axio
  finishes recording the current step, closes every scope and exits. A
  second signal exits at once, still restoring what it can.
- **Scope.** `axio rpc` and the Agent Client Protocol server.
- **Depends on.** AUT-012
- **Acceptance.**
  1. Closing stdin during a tool call leaves no child process and a
     session log whose last step is recorded.
  2. A second SIGTERM exits within the signal budget.
- **Verification.** Scripted provider fixture
- **Stage.** 10 · **Status.** Planned · **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation)

## AUT-016 · Typed client for the protocol

- **Need.** Programs in other languages want typed methods instead of
  raw JSON.
- **Behaviour.** Not planned now. Bindings follow a real embedding
  consumer.
- **Scope.** —
- **Depends on.** AUT-040
- **Acceptance.**
  1. Reconsider when an out-of-process client commits to using one.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Packages](../target-architecture.md#packages)

## AUT-017 · Signed external control channel

- **Need.** Another program may want to send prompts to a running Axio.
- **Behaviour.** Not planned. RPC, the Agent Client Protocol and the
  later socket transport cover external control.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider if a client cannot own the Axio process and the
     background service does not meet its need.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Background service and remote clients](../target-architecture.md#background-service-and-remote-clients)

## AUT-018 · Agent Client Protocol server

- **Need.** Editors that speak the Agent Client Protocol should be able
  to use Axio.
- **Behaviour.** Axio serves the Agent Client Protocol over stdio as an
  adapter over its own events. It implements version 1 first: initialise,
  authentication, session create and load, prompts with streamed updates,
  cancellation, commands and setup errors. Later protocol versions and
  session list, resume, fork and close follow as the protocol defines
  them. Axio's events are shaped so that version 2 needs no engine
  change ([decision 16](../decisions.md#16--agent-client-protocol-version)).
- **Scope.** Version 1 first.
- **Depends on.** RUN-001, SES-001, AUT-008
- **Acceptance.**
  1. A recorded client exchange for version 1 initialise, new session,
     prompt and cancel passes against Axio.
  2. Cancelling a prompt ends the turn with a cancelled stop reason and
     leaves no child process.
  3. An unsupported protocol version is refused during initialise with an
     error naming the supported versions.
- **Verification.** Scripted provider fixture
- **Stage.** 10 · **Status.** Planned · **Docs.** [10 · Integrations](../roadmap.md#10--integrations)

## AUT-019 · Steering over the editor protocol

- **Need.** Editor users want to correct the agent mid-turn, as terminal
  users can.
- **Behaviour.** To be decided. Version 1 of the Agent Client Protocol has
  no steering method. Open question: offer steering as an experimental
  extension method now, or wait until the protocol defines it?
- **Scope.** The Agent Client Protocol server.
- **Depends on.** AUT-018, RUN-022
- **Acceptance.**
  1. A decision is recorded.
  2. If offered, a client learns whether the steering was delivered or
     dropped.
- **Verification.** Scripted provider fixture
- **Stage.** 10 · **Status.** Research required · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## AUT-020 · Client-supplied tool servers

- **Need.** Editors pass their own tool servers to the agent for a
  session.
- **Behaviour.** Model Context Protocol servers supplied by the client
  when it creates a session are connected for that session. Servers from
  the user's own settings join only when the user opts in.
- **Scope.** The Agent Client Protocol server.
- **Depends on.** AUT-018, EXT-008
- **Acceptance.**
  1. A server passed at session creation is available in that session
     and not in another.
  2. Without the opt-in, servers from user settings are not started.
- **Verification.** Scripted provider fixture
- **Stage.** 10 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## AUT-021 · Approvals forwarded to the editor

- **Need.** An editor user must approve actions in the editor.
- **Behaviour.** Permission requests, with diffs for edits, go to the
  editor client. The approval binds to the exact action and file content
  as in the terminal, and a stale request is withdrawn.
- **Scope.** The Agent Client Protocol server.
- **Depends on.** AUT-018, SEC-001
- **Acceptance.**
  1. An edit outside the rules produces a permission request with its
     diff.
  2. If the file changes before the client answers, the request is
     withdrawn and nothing is written.
  3. A declined request writes nothing.
- **Verification.** Scripted provider fixture
- **Stage.** 10 · **Status.** Planned · **Docs.** [Review and permission](../interaction.md#review-and-permission)

## AUT-022 · Session options over the editor protocol

- **Need.** Editor users choose the model, reasoning level and mode.
- **Behaviour.** Clients read the available options and choose the
  provider, model, reasoning level and permission mode. The choices are
  stored with the session.
- **Scope.** The Agent Client Protocol server.
- **Depends on.** AUT-018
- **Acceptance.**
  1. A client lists the options before choosing.
  2. A chosen model is used for the next request and stored with the
     session.
  3. Choosing a looser permission mode needs the same confirmation as in
     the terminal.
- **Verification.** Scripted provider fixture
- **Stage.** 10 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## AUT-023 · Editor-buffer file access

- **Need.** An editor may hold unsaved changes that the agent should see
  and edit.
- **Behaviour.** When the client offers file access, Axio's read, write
  and edit tools go through the editor's buffers. The change ledger still
  records hashes and the stale-read guard still applies.
- **Scope.** Clients that offer file access.
- **Depends on.** AUT-018, TOOL-010
- **Acceptance.**
  1. A read returns the buffer's unsaved content.
  2. An edit to a buffer changed since the read is refused as stale.
- **Verification.** Scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## AUT-024 · Embeddable agent library

- **Need.** Applications may want Axio's engine inside their own
  process.
- **Behaviour.** Not planned now. Embedding packages and bindings for
  other languages follow a real embedding consumer. The engine stays
  free of runtime dependencies so this stays possible.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider when an embedding consumer commits to it.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Packages](../target-architecture.md#packages)

## AUT-025 · Standalone provider library

- **Need.** Other programs may want Axio's wire formats on their own.
- **Behaviour.** Not planned now. The wire-format package has no I/O and
  could be published, but a package is extracted only when a second
  consumer needs it.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider when a second consumer needs the wire formats.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Packages](../target-architecture.md#packages)

## AUT-026 · Engine checkpoint and restore

- **Need.** An embedder may want to save a conversation to bytes and
  restore it later.
- **Behaviour.** Not planned now. Sessions already persist through the
  session log.
- **Scope.** —
- **Depends on.** AUT-024
- **Acceptance.**
  1. Reconsider with AUT-024.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## AUT-027 · Durable sessions across processes

- **Need.** A host may want a new process to continue an interrupted
  turn.
- **Behaviour.** Not planned now. Resume already continues from the last
  committed step without rerunning actions.
- **Scope.** —
- **Depends on.** AUT-024, RUN-043
- **Acceptance.**
  1. Reconsider with AUT-024, with an authorisation check on hand-off.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## AUT-028 · Reconnectable event stream

- **Need.** A client that disconnects should catch up without missing
  events.
- **Behaviour.** Events carry the session log's sequence numbers. A client
  reconnecting through the background service names the last number it
  saw and receives every later event.
- **Scope.** The socket transport of the background service.
- **Depends on.** AUT-041, SES-001
- **Acceptance.**
  1. A client that reconnects from sequence number N receives every event
     after N once, in order.
  2. A number older than the retained range gets a snapshot followed by
     live events.
- **Verification.** Scripted provider fixture
- **Stage.** 14 · **Status.** Planned · **Docs.** [Background service and remote clients](../target-architecture.md#background-service-and-remote-clients)

## AUT-029 · Execution observation callbacks

- **Need.** Embedders want to trace model requests and tool calls.
- **Behaviour.** Not planned now. The event stream and the opt-in local
  trace cover observation.
- **Scope.** —
- **Depends on.** AUT-024
- **Acceptance.**
  1. Reconsider with AUT-024.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Diagnostics](../target-architecture.md#diagnostics)

## AUT-030 · Terminal interface in a web page

- **Need.** Running the terminal interface in a browser.
- **Behaviour.** Not planned. It is not a terminal-first need.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider if a concrete user need is recorded after the terminal
     workflow is a reliable daily tool.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Deliberately later](../vision.md#deliberately-later)

## AUT-031 · Rebrandable command and paths

- **Need.** Forks may want their own command name and paths.
- **Behaviour.** Not planned. It serves forks rather than users.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider only if a maintained downstream distribution asks for
     it.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Distribution](../target-architecture.md#distribution)

## AUT-032 · Self-hosted multi-client agent server

- **Need.** A personal server hosting sessions for web, terminal and
  desktop clients.
- **Behaviour.** Axio Desktop uses a local CLI process per agent turn.
  A server remains deferred until a client needs persistent shared access.
  Attaching multiple clients to one session is covered by AUT-041.
- **Scope.** —
- **Depends on.** AUT-041
- **Acceptance.**
  1. Reconsider when a client needs access across machines or process lifetimes.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Deliberately later](../vision.md#deliberately-later)

## AUT-033 · Chat platform bridge

- **Need.** Starting sessions from chat channels.
- **Behaviour.** Not planned. Team features are deliberately later.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider with team features.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Deliberately later](../vision.md#deliberately-later)

## AUT-034 · Hands-free voice mode

- **Need.** Dictate a prompt or ask about work without sending a turn.
- **Behaviour.** Choose dictation or a question before speaking. Dictation
  edits only the focused draft. A question can read status, show the
  selected or sole running turn in a project, or ask to stop the selected
  turn. Free-form
  questions can start a local conversation with optional spoken replies.
  Speech cannot start a provider turn or confirm an action. An explicit
  launch opt-in allows manual submission of an idle draft through the
  same confirmation as the regular app. [Shortcut tests](../../desktop/src/keys.rs)
  separate this action from holding a voice control.
- **Scope.** Separate desktop development builds with fixed text or local
  recognition. The latter defaults to generated speech. Using a microphone
  requires an explicit opt-in and a visible hold or an explicitly
  started foreground conversation. macOS also checks for an existing
  microphone grant. On Linux and Windows the OS controls device access.
  No background listening, screen capture or cloud fallback.
- **Depends on.** AUT-037
- **Acceptance.**
  1. Insert a final transcript at the original selection as one undoable
     edit. Cancel without changing text. Reject late or misdirected results.
  2. Answer status questions from speech and text using this window’s
     agents. Keep actions separate from generated text. Confirm a stop manually and
     recheck the exact turn before interrupting it.
  3. Keep only recent completed exchanges in the local model context.
     Display streaming text. Speak only finished replies, honour mute and
     ignore late results after cancellation or a change of chat.
  4. In hands-free mode, finish a turn after a pause. In the original
     focused chat, allow speech to interrupt playback with visible mic
     state and echo cancellation. Pause playback on probable voice onset,
     resume if unconfirmed and keep the beginning of the follow-up.
     If voice processing is unavailable, wait until playback finishes.
     Accept a spoken stop, Escape or a click. Never initiate agent controls.
  5. Verify opt-in capture, interruption, consent for the destination
     and the absence of silent fallbacks on a physical microphone.
- **Verification.** Run `./desktop/check.sh --voice-local` for the
  [event tests](../../desktop/src/voice.rs), [scripted turns](../../desktop/src/agent/tests.rs),
  [native edits](../../desktop/tests/TextViewUndo.m),
  [generated speech](../../desktop/tests/SpeechTrial.swift),
  [conversation state](../../desktop/src/conversation.rs) and
  [on-device round trip](../../desktop/tests/ConversationTrial.swift).
  [Portable trial tests](../../desktop/src/local/tests.rs) check PCM,
  cancellation and release, source selection, refusal of components
  resolved inside opened projects and context transport on Windows and
  Linux. [Local generation](../../desktop/src/local/output.rs)
  checks partial text, process exit and invalid or oversized replies.
  [Interruption tests](../../desktop/src/local/duplex.rs) cover first-word
  retention, false starts, audio drift and replayed text. Run the
  [Linux audio checks](../../desktop/README.md#windows-and-linux-local-voice-trial)
  for generated voices with delayed echo and dummy playback. Without a
  paired echo filter the portable adapter waits through playback.
  [Batch recognition](../../desktop/src/local/batch.rs) bounds speech in
  memory and sends a single WAV to an explicitly configured local process.
  Run `./desktop/check.sh --models` for [offline recognition, conversation
  and synthesis](../../desktop/src/local/model_trial.rs) using installed
  models. The optional echo check also tests first-word preservation
  through transcription. Verify speech quality, timing and hardware
  separately per platform.
  On macOS run `./desktop/check.sh --speech` to measure the response to generated
  speech on silent playback, including batched input and false starts.
  These cover 1–4 where installed assets allow. Check 5 separately with
  an authorised microphone before release.
- **Stage.** 14 · **Status.** In progress · **Docs.** [Offline demo](../../desktop/README.md#try-the-voice-demo-offline)

## AUT-035 · Scoped worker command

- **Need.** CI jobs want a run limited to named tools, declared paths and
  a step count, with a machine-readable outcome.
- **Behaviour.** A headless run takes a list of tools, read and write
  scopes and a step limit. It refuses anything outside them and returns
  JSON with the diff and every refusal.
- **Scope.** Headless runs.
- **Depends on.** AUT-007, TOOL-028, SEC-004, RUN-002
- **Acceptance.**
  1. A write outside the declared write scope is refused and listed in
     the result.
  2. The run stops at the step limit and reports it.
  3. The result includes the full diff of every change.
- **Verification.** Scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Permissions and containment](../target-architecture.md#permissions-and-containment)

## AUT-036 · CI review workflow

- **Need.** Reviewing pull requests automatically in CI.
- **Behaviour.** Not planned now. Posting to a hosting service is an
  outward action, and `axio ask --json` can be called from any CI
  workflow.
- **Scope.** —
- **Depends on.** AUT-007
- **Acceptance.**
  1. Reconsider when the headless interface is declared stable.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Surfaces](../interaction.md#surfaces)

## AUT-037 · Native desktop application

- **Need.** Ask about a project, review agent actions and edit in one window.
- **Behaviour.** Keep a conversation, unsaved edits and a terminal per
  project. Confirm before sending. Use the CLI's session store and show
  whether a turn completed, stopped or failed, what each tool step acted
  on and why a turn failed.
- **Scope.** Local macOS, Windows and Linux source builds. Packaging for
  distribution is separate. Windows and Linux share the
  [Rust text surfaces](../../desktop/src/portable/mod.rs) and
  [editing tests](../../desktop/src/portable/model.rs). Native gates exercise
  [terminal integration](../../desktop/src/terminal/tests.rs), recovery and
  the matching engine. Windows uses a per-tab pseudoconsole and DPAPI.
  Native platform checks and interactive accessibility testing remain
  necessary before release.
- **Depends on.** AUT-007, AUT-008
- **Acceptance.**
  1. Stream and interrupt turns, resume the same session and refuse agent
     shell commands and writes by default.
  2. Retain unsaved files across switches and detect conflicting disk edits.
  3. Run, resize and interrupt a separate manual terminal in each project.
  4. Find and reopen saved sessions in the window after restart.
  5. Find next and previous matches in a file, review or conversation
     without losing the reading position to a streaming reply.
  6. Search commands and open project files by name and line. Recall a
     question in its own chat without replacing an edited draft. Search
     loaded prompts and jump back to the latest reply.
  7. Switch, close and reopen files, flag external edits and replace
     matches as one undoable edit. Save and recover a draft copy on
     request without sending or overwriting a working file.
  8. Resize the terminal, select output and search a stable copy of
     retained rows without typing into the shell.
  9. Show the latest agent turn per open chat, elapsed time and
     unread results. Opening activity never sends or stops a turn.
  10. Find text across visible files and unsaved edits. Open a matching
      line and step through matches. Show logical line numbers, indent
      selected lines and continue the current indentation on Return.
  11. Ask before keeping local recovery copies for one project. Restore
      prompts without sending and file edits without saving. Respect
      external changes and let the user remove copies or close a project.
  12. Navigate to a one-based line and column from Quick Open or a file
      link. Count composed characters. In the Rust editor, move and
      select across wrapped rows, group consecutive typing and deletion,
      and keep paste and dictation separate in the undo history.
  13. For an explicitly reviewed turn, show the exact command or full
      hunk, confirm each action separately, reject stale answers and
      report individual tool outcomes. Respect existing denials.
  14. Add selected file text to a draft as one undoable edit. Search
      this folder's saved prompts explicitly, including follow-ups.
  15. Let the user opt into tab and pane recovery separately from draft
      copies. Keep pending agent reviews reachable across projects.
  16. Create a file without overwriting an existing path. Inspect staged,
      unstaged or eligible untracked text without changing the index.
  17. Run two separately confirmed read-only chats per project. Keep
      reviewed actions exclusive, stop only the selected run and filter
      Activity by running turns, pending reviews or unread replies.
      Jump to the next unread reply across collapsed projects.
  18. Jump from a patch to a matching saved line and add a complete
      preview to a draft as one undoable edit without sending.
  19. Change text size between 85% and 150% while retaining editable
      text, undo history and search queries. Resize the shell grid and
      recover the size when restoring a saved layout.
  20. Browse projects, chats and files with one Tab stop per list.
      Move focus without opening an item and use Return to open it.
      Expose the visible terminal text to accessibility clients.
  21. Page through this folder's saved chats and prompt search results.
      Reveal earlier messages and jump to the matching question even
      when an earlier reply quotes it. Page through large transcripts
      without replacing the current draft or changing recall order.
      Step through matches across pages of this chat, including earlier
      replies. Preserve the current page on no match or cancellation.
  22. Review separate edits with the surrounding source intact. Keep
      markers in the margin, outside the searchable and selectable text.
      Preserve draft undo when returning to the editor.
  23. Let a project remember pinned chats, archive choices and names
      independently of drafts. Require an explicit history request
      before displaying saved chats and preserve session logs.
- **Verification.** For 23, the [restart trial](../../desktop/tests/window/history.rs)
  checks a pinned name beyond page one, resetting the name, leaving
  the archive during a restore, reopening a chat and deleting the
  settings. [Storage tests](../../desktop/src/drafts/tests.rs) cover
  isolation, expiry, conflicts, deletion and sensitive names.
  For 22, [line comparison tests](../../desktop/src/changes.rs)
  reconstruct both versions after distant edits. The
  [native review test](../../desktop/tests/TextViewReview.m) checks
  source text, margin marks, line endings, search and private pasteboard
  output. The [window trial](../../desktop/tests/window/trial.rs)
  checks selection, the read-only review and undo after switching back.
  For 21, the [history trial](../../desktop/tests/window/history.rs)
  browses 53 sessions by keyboard and checks stale queries, draft
  preservation, a 410-part conversation, paging through a split reply,
  finding an older question and recalling recent prompts. It also
  checks Find across styled replies, keyboard focus, cancellation and
  a new reply. [Navigation tests](../../desktop/src/find/pages.rs)
  check wraparound across empty pages and new turns. The
  [history reader tests](../../desktop/src/saved.rs) check a bundled
  engine export above 4 MiB, page boundaries, identity, roles and format
  changes. [Rendering tests](../../desktop/src/transcript.rs) keep
  fragments inert and reject stale links.
  For 19–20, the [window trial](../../desktop/tests/window/trial.rs)
  exercises zoom, selection, undo, picker focus, layout recovery,
  long lists and nested folders. Unix runs check the actual shell grid.
  macOS runs inspect the fixture’s accessibility tree for Send, row
  position and terminal contents. [Editor tests](../../desktop/tests/TextViewUndo.m)
  and [reply tests](../../desktop/tests/TranscriptView.m) cover native text sizing.
  For 17, [adapter tests](../../desktop/src/agent/tests.rs)
  run two scripted engine processes, check separate sessions, reject
  overlap with reviews and interrupt only one child.
  [Activity tests](../../desktop/src/picker.rs) keep the selection and
  query when the list changes. For 18, [navigation tests](../../desktop/src/changes.rs)
  cover stale and dirty files, Unicode line breaks and incomplete previews.
  For 15–18, the [window trial](../../desktop/tests/window/trial.rs)
  exercises Settings, simultaneous reviews, stale decisions and file
  creation, filters Activity, undoes an inserted patch, jumps to a
  changed line and checks recovery in a second process.
  [Layout tests](../../desktop/src/drafts/tests.rs) cover opt-in, stale
  updates, malformed records, expiry, disk changes and linked files.
  [Git tests](../../desktop/src/changes.rs) separate staging from later
  edits, check ignore rules and verify the index stays unchanged.
  For 13, the [engine tests](../../tests/cli/desktop.rs)
  and [adapter tests](../../desktop/src/agent/tests.rs) cover decisions,
  stale files, interrupted reviews, failed commands and default denials.
  Both sides reject invisible controls in commands, diffs and paths.
  For 14, the [window trial](../../desktop/tests/window/trial.rs) checks
  selection and undo. [Saved history tests](../../desktop/src/saved.rs)
  check prompt search, export and folder scope.
  Run `./desktop/check.sh` on each desktop platform.
  Use `--voice-local` for the optional offline adapter. The
  [scripted agent tests](../../desktop/src/agent/tests.rs),
  [editor tests](../../desktop/src/project.rs) and
  [PTY tests](../../desktop/src/terminal/tests.rs) cover 1–3.
  [Windows console startup tests](../../desktop/src/terminal/conpty.rs)
  check that the terminal answers a split device query before delivering
  queued input and drops that input if the shell never reaches a prompt.
  On Windows the PTY tests also launch a host with redirected streams
  and check that shell input, output and errors stay in the project console.
  The [native undo test](../../desktop/tests/TextViewUndo.m) checks that
  each file and draft keeps its own undo and redo across review and
  chat and file switches, and that only the focused editor changes.
  It also checks undo after prompt reuse, recall and growth as text wraps.
  For 7, the editor and native tests check tab order, dirty buffers,
  missing files, recovery limits, stale edits, Unicode replacement
  and undo. For 8, PTY, layout and native tests check selection,
  wrapped rows, scrollback and read-only output. For 9, picker and
  agent tests check ordering, exact chat targeting and elapsed time.
  For 10, [project search tests](../../desktop/src/picker/search.rs)
  and the native undo test cover edited text, Unicode, file boundaries,
  indentation, rendering and undo. For 11, [recovery tests](../../desktop/src/drafts/tests.rs)
  cover reopening after process exit, conflicting edits, expiry, unsafe
  stores, late writes and project removal. For 12, run
  `./desktop/check.sh --window` in a graphical session. The
  [window test](../../desktop/tests/window/trial.rs) drives the Rust
  editor with a disposable project. The
  [native editor test](../../desktop/tests/TextViewReview.m) and
  [Rust model tests](../../desktop/src/portable/model.rs) verify Unicode
  positions and out-of-range jumps. The scripted agent tests
  exercise repeated simultaneous turns and cancellation in two folders.
  [Navigation tests](../../desktop/src/picker.rs) cover path matching,
  exclusions and keyboard selection for 6. The editor tests cover prompt
  matching. The native tests cover line offsets and jumping to the end.
  The [native review test](../../desktop/tests/TextViewReview.m) checks
  review colours and, with the [native conversation test](../../desktop/tests/TranscriptView.m),
  Unicode matching, wraparound and stable streaming selections for 5. A
  [layout test](../../desktop/src/ui.rs) keeps room for the composer
  beside an open terminal as the prompt grows to eight lines.
  [Shortcut tests](../../desktop/src/keys.rs) cover the key table, where
  Tab moves focus instead of being typed, region order and what ⌘W
  closes. [Colour tests](../../desktop/src/theme.rs) hold each text and
  focus ring pairing to a contrast minimum.
  [Saved chat tests](../../desktop/src/saved.rs) cover listing, exact
  identity, stopped turns and folder boundaries for 4. Check restart by
  reopening the same folder, loading saved chats and continuing a ready
  one. [Snapshot tests](../../desktop/src/changes.rs) cover tracked
  changes separately from unsaved drafts.
  [Markdown tests](../../desktop/src/markdown.rs) cover rendering,
  replies that are still arriving, hostile input, markup shown as text
  and which links may lead where, and
  [conversation tests](../../desktop/src/transcript.rs) cover the blocks
  each chat shows. The [native conversation test](../../desktop/tests/TranscriptView.m)
  checks that the conversation is selectable and read-only, that a
  growing reply leaves earlier text, a selection and the reading
  position alone, that the view follows new text only from the end,
  and that Tab walks links in order and Return follows one. A
  [sidebar test](../../desktop/src/ui/sidebar.rs) gives chats with the
  same title distinct names for assistive technology. The agent tests
  also cover the target each tool step names and which targets link to
  project files, the cause a failed turn gives, removal of synthetic
  credentials and home folder paths from engine output, and an engine
  that can still be interrupted when the app ignores interrupts.
  [Workspace tests](../../desktop/src/work.rs) cover what marks the
  changes snapshot out of date and that the setup check is typed
  without a line ending, and a PTY test that it waits for an idle
  prompt. A [window test](../../desktop/src/main.rs) keeps errors until
  dismissed while confirmations clear.
- **Stage.** 14 · **Status.** Partially implemented. The in-window
  history and workspace changes are tracked in
  [#205](https://github.com/umbral-au/axio/issues/205).
  **Docs.** [Desktop guide](../../desktop/README.md)

## AUT-038 · Declared client capabilities

- **Need.** Clients must know exactly what Axio supports, rather than
  discover gaps at run time.
- **Behaviour.** During initialisation, Axio declares each capability it
  supports, such as load, fork, steering, image input and durable pending
  requests. It never claims a capability it emulates badly.
- **Scope.** RPC and the Agent Client Protocol.
- **Depends on.** AUT-012, AUT-018
- **Acceptance.**
  1. Every declared capability has a conformance test that exercises it.
  2. A method for an undeclared capability returns a not-supported error.
- **Verification.** Scripted provider fixture
- **Stage.** 10 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## AUT-039 · Versioned protocol with experimental opt-in

- **Need.** Clients must keep working as the protocol grows.
- **Behaviour.** The protocol carries a version. Decoders ignore unknown
  fields and kinds. Experimental methods work only after the client opts
  in.
- **Scope.** The event stream, RPC and extension processes.
- **Depends on.** AUT-008
- **Acceptance.**
  1. A client built for an earlier version reads a stream with added
     fields.
  2. An experimental method called without the opt-in is refused.
- **Verification.** Unit test
- **Stage.** 10 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## AUT-040 · Published protocol schema

- **Need.** Client authors need a precise, current description of the
  protocol.
- **Behaviour.** A JSON Schema for every command, event and request is
  generated from the protocol types and published with each release. The
  generator is a development-only tool.
- **Scope.** The engine's own protocol.
- **Depends on.** AUT-039
- **Acceptance.**
  1. CI fails when the protocol types change and the schema is not
     regenerated.
  2. Every event in the scripted fixtures validates against the schema.
- **Verification.** Unit test
- **Stage.** 10 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## AUT-041 · Attach a second client to a running session

- **Need.** A task started in the terminal should be viewable and
  steerable from an editor while it runs.
- **Behaviour.** With the optional background service, more than one
  client attaches to the same session and sees the same events. Requests
  go to every attached client and accept only the first valid answer.
- **Scope.** Local clients on one machine. Not included: relays between
  machines.
- **Depends on.** AUT-012, AUT-039
- **Acceptance.**
  1. Two attached clients receive the same event sequence.
  2. An approval answered in one client is withdrawn in the other.
  3. Without the background service, the in-process path works unchanged.
- **Verification.** Scripted provider fixture
- **Stage.** 14 · **Status.** Planned · **Docs.** [Background service and remote clients](../target-architecture.md#background-service-and-remote-clients)

## AUT-042 · Reusable task files

- **Need.** Teams repeat the same headless tasks with different inputs.
- **Behaviour.** To be decided. A versioned task file would declare
  parameters, the prompt, the expected result shape, success checks and
  cleanup on failure, and `axio ask` would run it. Open question: does a
  task file add enough over prompt templates and shell scripts to justify
  a new format?
- **Scope.** Headless runs.
- **Depends on.** AUT-007, EXT-001
- **Acceptance.**
  1. A decision is recorded with the cases that prompt templates and
     scripts could not cover.
- **Verification.** Manual check
- **Stage.** 13 · **Status.** Research required · **Docs.** [Extensions](../target-architecture.md#extensions)

## AUT-043 · Change record for each mutating turn

- **Need.** Reviewers, pull requests and other agents should check what
  a turn did instead of trusting its summary.
- **Behaviour.** Each turn that changes files ends with a change record
  in the session log and the event stream: the hunks it changed, the
  checks it ran with their commands, exit codes and output digests, the
  tree hash the checks ran against, and each claim in its summary linked
  to that evidence. The record states what was not verified.
- **Scope.** Every turn that changes files, in every mode.
- **Depends on.** SEC-026, TOOL-014
- **Acceptance.**
  1. A scripted turn that edits two files and runs one check produces a
     record listing both files and the check with its exit code.
  2. The tree hash in the record matches the files the check ran
     against.
  3. A change made after the last check is listed as unverified.
- **Verification.** Scripted provider fixture
- **Stage.** 14 · **Status.** Planned · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## AUT-044 · Re-run a change record's checks

- **Need.** Anyone holding a change record should be able to confirm it.
- **Behaviour.** `axio verify` takes a change record, checks that the
  working tree matches its tree hash and re-runs its checks under the
  normal permissions, reporting any difference.
- **Scope.** Records produced by AUT-043.
- **Depends on.** AUT-043
- **Acceptance.**
  1. Verifying a record on a matching tree reruns its checks and reports
     the same exit codes.
  2. Verifying on a tree that differs reports the difference and runs
     nothing until confirmed.
- **Verification.** Scripted provider fixture
- **Stage.** 14 · **Status.** Planned · **Docs.** [14 · Beyond](../roadmap.md#14--beyond)

## AUT-045 · Protocol conformance suite

- **Need.** Axio and the clients built on it must agree on the protocol.
- **Behaviour.** A replay-based conformance suite runs each protocol
  (RPC and the Agent Client Protocol) against Axio with recorded
  exchanges. It is published so client authors can run it too.
- **Scope.** Every protocol Axio serves.
- **Depends on.** AUT-012, AUT-018
- **Acceptance.**
  1. The suite runs in routine CI on three platforms.
  2. Each declared capability has at least one exchange in the suite.
  3. With every integration disabled, the standalone terminal and
     headless paths still pass their own tests.
- **Verification.** Scripted provider fixture
- **Stage.** 10 · **Status.** Planned · **Docs.** [10 · Integrations](../roadmap.md#10--integrations)

## AUT-046 · Headless and interactive runs emit the same events

- **Need.** A feature that behaves differently in scripts and in the
  terminal cannot be trusted in either.
- **Behaviour.** The terminal and headless hosts are projections of one
  event stream. A test runs the same scripted turn both ways and compares
  the events.
- **Scope.** Every scripted fixture that runs in both modes.
- **Depends on.** AUT-008
- **Acceptance.**
  1. One scripted turn with a read, a rule-approved edit and a command
     produces matching event sequences interactively and with
     `axio ask --json`, apart from timestamps.
  2. In the headless run, stdout holds only JSON Lines.
- **Verification.** Scripted provider fixture; PTY script
- **Stage.** 05 · **Status.** Planned · **Docs.** [Acceptance scenarios](../interaction.md#acceptance-scenarios)
