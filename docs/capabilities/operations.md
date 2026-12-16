# Operations

How Axio is tested, measured and diagnosed: CI, test harnesses,
performance budgets and benchmarks, local traces and crash records. Axio
sends no telemetry (SEC-025). Diagnostics stay on the machine, are
opt-in and redact credentials and prompt content; `axio doctor` is
CFG-016. See [diagnostics](../target-architecture.md#diagnostics) and the
[performance targets](../performance.md#targets-for-the-agent).

| ID | Capability | Core | Stage | Status |
| --- | --- | :---: | --- | --- |
| OPS-001 | Cross-platform CI | | 03 | Implemented |
| OPS-002 | Guards on CI configuration | | 04 | Partially implemented |
| OPS-003 | Dependency checks | | 03 | Partially implemented |
| OPS-004 | Isolated test environment | | 04 | Partially implemented |
| OPS-005 | Scripted offline provider | | 03 | Partially implemented |
| OPS-006 | Terminal end-to-end suite |  | 05 | Planned |
| OPS-007 | Golden replay fixtures | | 07 | Partially implemented |
| OPS-008 | Protocol conformance suites | | 10 | Planned |
| OPS-009 | Fuzzing of external decoders | | 03 | Planned |
| OPS-010 | Formal models of recovery | | 14 | Research required |
| OPS-011 | Thread sanitizer builds | | 13 | Deferred |
| OPS-012 | Limit on sleeps in tests | | 04 | Planned |
| OPS-013 | Model evaluation suites | | 13 | Planned |
| OPS-014 | Enforced module boundaries | | 04 | Planned |
| OPS-015 | Deterministic recovery planner | | 03 | Partially implemented |
| OPS-016 | Launch budget | | 05 | Partially implemented |
| OPS-017 | Launch phase timings | | 13 | Partially implemented |
| OPS-018 | Interactive latency budgets | | 05 | Partially implemented |
| OPS-019 | Performance harness | | 03 | Partially implemented |
| OPS-020 | Paired base and head comparison | | 03 | Partially implemented |
| OPS-021 | Memory budgets for long work | | 04 | Planned |
| OPS-022 | Shell command overhead budget | | 04 | Partially implemented |
| OPS-023 | Size and resource ledger | | 03 | Partially implemented |
| OPS-024 | Comparative benchmarks | | 13 | Deferred |
| OPS-025 | Local diagnostic trace | | 12 | Planned |
| OPS-026 | Debug log | | 12 | Planned |
| OPS-027 | Crash records | | 06 | Planned |
| OPS-028 | Terminal recording and replay | | 05 | Planned |
| OPS-029 | Metrics export | | 13 | Deferred |
| OPS-030 | Redacted failure details | | 07 | Planned |
| OPS-031 | Bug report bundle | | 12 | Planned |
| OPS-032 | Shared encrypted traces | | 14 | Deferred |
| OPS-033 | Lint policy for panics and held locks | | 04 | Planned |
| OPS-034 | Edit format benchmark | | 08 | Planned |
| OPS-035 | Recorded sessions as regression tests | | 14 | Planned |
| OPS-036 | Deterministic simulation with faults | | 14 | Research required |
| OPS-037 | Local overhead apart from model time | | 08 | Planned |
| OPS-038 | Live provider checks within a spending cap | | 08 | Implemented |

## OPS-001 · Cross-platform CI

- **Need.** Catch platform regressions without making every merge wait
  for a scarce runner.
- **Behaviour.** Code PRs run on Linux, Windows and macOS. Linux and
  Windows are required. macOS is advisory for merges. Linux alone checks
  documentation-only changes, including privacy and public guide tests.
  Main runs in full nightly. Rehearsal requires all three platforms.
- **Scope.** Routine CI. Benchmarks are separate (OPS-019).
- **Depends on.** —
- **Acceptance.**
  1. Lint with warnings denied runs on Linux, macOS and Windows.
  2. The workspace tests run with the lockfile on all three platforms.
  3. Formatting is checked once per run.
  4. One platform failing leaves the other jobs running to completion.
  5. A pull request takes the shorter documentation check only when Git
     shows every changed file is documentation. Any other change, an
     empty diff, a doubt or an error runs everything.
  6. Nightly and manual verification run in full even after a green PR.
  7. Each rehearsal job checks the workspace before packaging.
- **Verification.** Workflow tests and hosted runs.
- **Stage.** 03 · **Status.** Implemented. `.github/ci/verify.py` runs
  locked Clippy and workspace tests, offline script tests and the
  temporary directory check. Linux runs formatting once. In
  `.github/ci/`, `test_changes.py` covers Git classification, fallback
  and the summary. `test_workflows.py` checks job names, triggers,
  permissions and rehearsal order. Required checks live in the main
  ruleset. · **Docs.** [Verification](../../CONTRIBUTING.md#verification)

## OPS-002 · Guards on CI configuration

- **Need.** Local checks and CI drift apart, and a workflow change can
  weaken checks unnoticed.
- **Behaviour.** A test compares the commands in the local check script
  with those in the workflow. Workflow changes need a maintainer's
  review. Instruction and documentation files have size limits checked
  in CI. Tests keep every action pinned to a commit and require read-only permissions and no cache.
- **Scope.** Workflow files, local check scripts and instruction files.
- **Depends on.** OPS-001
- **Acceptance.**
  1. Changing a command in only one of the workflow and the local script
     fails CI.
  2. A workflow change cannot merge without a maintainer's approval.
  3. An instruction file over its size limit fails CI.
  4. A workflow file outside the guards, an action not pinned to a
     commit, a cache or any write permission fails CI.
- **Verification.** Unit test and manual review.
- **Stage.** 04 · **Status.** Partially implemented. Statements 1 and 4 hold.
  `test_local_and_hosted_rust_checks_match` compares the Cargo commands.
  `WorkflowTests` in `.github/ci/test_workflows.py` covers the three
  workflows, pins, permissions, checkout credentials and caching.
  · **Docs.** [Local checks](../../CONTRIBUTING.md#local-checks)

## OPS-003 · Dependency checks

- **Need.** Every dependency adds licence, security and size risk.
- **Behaviour.** CI fails when the lockfile is out of date, when a
  dependency has a known advisory, or when its licence is not on the
  allowed list. Direct dependencies are pinned. Each new dependency
  records its size increment.
- **Scope.** Rust dependencies and CI actions.
- **Depends on.** OPS-023
- **Acceptance.**
  1. A build that would change the lockfile fails.
  2. A dependency with a known advisory fails CI.
  3. A dependency with a licence outside the allowed list fails CI.
  4. Every direct dependency uses an exact or bounded version recorded in
     its pull request.
- **Verification.** Manual check of the hosted CI run.
- **Stage.** 03 · **Status.** Partially implemented. Statement 1 holds:
  `.github/ci/verify.py` runs Clippy and the workspace tests with
  `--locked`. The rehearsal build in `scripts/rehearse.py` also uses
  the lockfile. Dependabot proposes weekly updates as configured in
  `.github/dependabot.yml`. No advisory or licence check runs. ·
  **Docs.** [Stage 03.2 dependencies](../stage-03-2-dependencies.md)

## OPS-004 · Isolated test environment

- **Need.** Tests that touch the user's home or leave files behind hide
  bugs and damage machines.
- **Behaviour.** Tests run with private home, temporary and cache
  directories. A run fails if it leaves files, child processes or
  listeners behind.
- **Scope.** All workspace tests.
- **Depends on.** —
- **Acceptance.**
  1. A test run that leaves an entry in its temporary directory fails.
  2. Tests see a private home and cache directory, never the user's.
  3. A test that leaves a child process running fails.
- **Verification.** Manual check of the hosted CI run; unit test.
- **Stage.** 04 · **Status.** Partially implemented. Statement 1 holds:
  `.github/ci/verify.py` sets `TMPDIR`, `TEMP` and `TMP` to a fresh
  directory for the workspace and offline script tests. It fails if
  the tests leave any entries there. · **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation)

## OPS-005 · Scripted offline provider

- **Need.** Agent behaviour must be testable without a network, keys or
  model variance.
- **Behaviour.** A scripted provider drives whole sessions offline: text,
  reasoning, tool calls, usage, errors and pacing. A loopback server
  speaks each supported wire format over plain HTTP and TLS with a
  private certificate authority. Recorded streams replay through each
  codec.
- **Scope.** Engine, codecs, transport and CLI tests.
- **Depends on.** —
- **Acceptance.**
  1. A scripted provider drives a turn with text, cancellation and
     provider failures, without I/O.
  2. Recorded wire streams replay through the codec at every split
     point.
  3. The scripted provider returns tool calls, reasoning and usage.
  4. The loopback server serves each wire format over HTTP and TLS with
     controlled timing.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 03 · **Status.** Partially implemented. Statements 1 and 2
  hold, and statement 3 holds for tool calls and reasoning. The scripted
  provider in `crates/axio-core/src/script.rs` does not report usage
  yet. Evidence: `crates/axio-core/src/tests.rs`
  (`cancellation_interrupts_a_provider_wait`,
  `output_failure_survives_provider_retries_and_cancellation`,
  `cancellation_interrupts_a_scripted_pause`,
  `a_scripted_failure_keeps_the_partial_message`,
  `a_script_returns_text_reasoning_and_tool_calls_as_separate_items`)
  and `crates/axio-openai/src/tests.rs`
  (`escaped_unicode_and_additive_fields_survive_every_split`).
  Both `crates/axio-openai/src/chat/tests.rs` and
  `crates/axio-anthropic/src/tests.rs` run
  `a_split_at_every_byte_boundary_reports_the_same_events`.
  Statement 4 is partly met. The transport tests in
  `crates/axio-runtime/src/tests.rs` cover chunked HTTP, private-authority
  TLS and stalls. Separate loopback fixtures in `tests/cli.rs` and
  `tests/cli/endpoints.rs` exercise Responses, Messages and Chat
  Completions. Coverage of every format over both transports remains
  open. · **Docs.** [Offline Responses codec](../architecture.md#offline-responses-codec)

## OPS-006 · Terminal end-to-end suite

- **Need.** The real executable must be tested in a real terminal, not
  only through pipes.
- **Behaviour.** Tests start the release executable in a pseudo-terminal
  on Unix and a console on Windows, drive it against the scripted
  provider and check output and terminal modes. Suites run in parallel
  shards, and a test that passes only on retry is reported.
- **Scope.** Interactive and headless modes.
- **Depends on.** OPS-005
- **Acceptance.**
  1. The executable runs in a private pseudo-terminal or console and
     leaves its terminal mode unchanged after an interruption.
  2. The interactive suite covers typing, paste, resize, streaming,
     approval and interruption against the scripted provider.
  3. A test that passes only on retry is marked in the run summary.
- **Verification.** Pseudo-terminal script.
- **Stage.** 05 · **Status.** Planned. The Unix tests in
  `tests/cli/interactive.rs` already drive the Cargo test build of
  `axio` in a private pseudo-terminal and check the terminal modes on
  exit. They cover approval, resize and interruption, including
  `ctrl_c_stops_a_streaming_messages_reply_and_the_session_goes_on`.
  The console check `interrupt_terminal_without_another_key_or_mode_change`
  in `src/interrupt/stdio.rs` exercises a test child. The full release
  suite across platforms and retry reporting remain planned. · **Docs.** [Verification](../architecture.md#verification)

## OPS-007 · Golden replay fixtures

- **Need.** A harness change should show exactly what it changed in
  requests, output and files.
- **Behaviour.** Recorded provider replies and protocol transcripts
  replay through the headless host, the terminal and the protocol
  hosts. Requests sent, output and resulting files must equal the
  recording.
- **Scope.** The first-usable scenario and each protocol.
- **Depends on.** OPS-005
- **Acceptance.**
  1. The first-usable scenario replays as a fixture on three platforms.
  2. A change to request encoding shows as a fixture difference.
  3. Updating a recording is an explicit command, never automatic.
- **Verification.** Scripted provider fixture.
- **Stage.** 07 · **Status.** Partially implemented: statement 1 holds.
  The first usable task runs as a fixture against the loopback
  Responses server, which replays a scripted reply for each request:
  headless on Linux, macOS and Windows (`tests/cli/scenario.rs`
  `a_bug_is_found_fixed_and_tested_across_an_interruption`) and in a
  pseudo-terminal on Linux and macOS
  (`tests/cli/interactive/scenario.rs`
  `a_bug_is_fixed_with_approvals_across_ctrl_c_and_continue`). Each
  checks the requests sent, the events or screen, the resulting files
  and the session log. Requests are checked by their items and the
  tool output they carry rather than byte for byte, and the replies are
  written in the test rather than recorded, so statements 2 and 3 do
  not hold yet. · **Docs.** [Roadmap stage 07](../roadmap.md#07--first-usable)

## OPS-008 · Protocol conformance suites

- **Need.** Axio must behave correctly towards every protocol peer.
- **Behaviour.** CI runs available conformance suites for the Model
  Context Protocol and the Agent Client Protocol, plus Axio's own suites
  for `axio rpc` and extension processes.
- **Scope.** Implemented protocols.
- **Depends on.** EXT-008, AUT-018
- **Acceptance.**
  1. Each implemented protocol has a suite that runs in CI.
  2. With all integrations disabled, the standalone suite still passes.
- **Verification.** Unit test; manual check of the hosted CI run.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Roadmap stage 10](../roadmap.md#10--integrations)

## OPS-009 · Fuzzing of external decoders

- **Need.** Bytes from providers, terminals, tool servers and session
  files can be malformed or hostile.
- **Behaviour.** Every decoder of outside bytes has a fuzz target: wire
  codecs, stream framing, terminal input, protocol messages and session
  records. Targets run on a schedule and before release.
- **Scope.** All decoders of external input.
- **Depends on.** —
- **Acceptance.**
  1. Each decoder has a fuzz target listed in one inventory.
  2. Scheduled runs report crashes, hangs and memory growth.
  3. Every crash found becomes a regression test.
- **Verification.** Unit test; manual check of scheduled runs.
- **Stage.** 03 · **Status.** Planned · **Docs.** [Offline Responses codec](../architecture.md#offline-responses-codec)

## OPS-010 · Formal models of recovery

- **Need.** Recovery, sessions and protocols have interleavings that
  tests rarely reach.
- **Behaviour.** A formal model of the recovery planner, with a driver
  that walks the real code through the model's states.
- **Scope.** Recovery planner first.
- **Depends on.** OPS-015
- **Acceptance.**
  1. A model of the recovery planner exists and its checker runs in CI.
  2. The driver reaches every modelled state in the real code.
- **Verification.** Unit test.
- **Stage.** 14 · **Status.** Research required. Open question: does a
  model find defects that property tests and deterministic simulation
  (OPS-036) miss, at an acceptable maintenance cost? · **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation)

## OPS-011 · Thread sanitizer builds

- **Need.** Data races across the UI, I/O and worker threads are hard to
  find.
- **Behaviour.** Deferred. The sanitizer needs an unstable toolchain,
  and Axio pins a stable one.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider when the sanitizer is available on stable Rust, or the
     owner approves a separate scheduled lane on an unstable toolchain.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Execution model](../target-architecture.md#execution-model)

## OPS-012 · Limit on sleeps in tests

- **Need.** Tests that sleep are slow and flaky.
- **Behaviour.** Tests wait on events or a controllable clock. CI counts
  sleeps in tests and fails when the count rises.
- **Scope.** Workspace tests.
- **Depends on.** —
- **Acceptance.**
  1. A new sleep in a test fails CI unless the recorded limit is raised
     in the same change with a reason.
  2. Runtime tests use a paused, controllable clock.
- **Verification.** Unit test.
- **Stage.** 04 · **Status.** Planned · **Docs.** [Execution model](../target-architecture.md#execution-model)

## OPS-013 · Model evaluation suites

- **Need.** Prompt, tool and edit changes affect models differently.
- **Behaviour.** A suite runs the headless agent over a fixed task set
  for chosen models and tool sets, and records results, usage and the
  workspace after each turn.
- **Scope.** Manual runs with a spending cap.
- **Depends on.** AUT-001
- **Acceptance.**
  1. A run stops when its spending cap is reached.
  2. Each result records model, tools, usage and pass or fail.
  3. Two runs can be compared task by task.
- **Verification.** Live run.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Roadmap plan](../roadmap.md#plan)

## OPS-014 · Enforced module boundaries

- **Need.** Cancellation, close and proxy rules only hold if every child
  process and network request goes through one entry point.
- **Behaviour.** Packages and module privacy make the process door and
  the network door the only ways to start a child or open a connection.
  A check fails if other code does either.
- **Scope.** The whole workspace.
- **Depends on.** —
- **Acceptance.**
  1. Starting a process outside the process door fails CI.
  2. Opening a network connection outside the network door fails CI.
  3. The engine package has no dependency on a host, transport or
     executor.
- **Verification.** Unit test.
- **Stage.** 04 · **Status.** Planned · **Docs.** [Packages](../target-architecture.md#packages)

## OPS-015 · Deterministic recovery planner

- **Need.** Retry, wait and resume decisions must be predictable and
  testable.
- **Behaviour.** A pure function of events and times decides retries,
  waits and resumption. The same inputs always give the same plan.
- **Scope.** Provider retries, continuation and resume.
- **Depends on.** RUN-033
- **Acceptance.**
  1. The planner has no I/O and no clock of its own.
  2. Repeated runs with the same inputs give the same plan.
  3. Every error class has a test of the planner's decision.
- **Verification.** Unit test.
- **Stage.** 03 · **Status.** Partially implemented: statements 1 to 3
  hold for provider retries. `Policy::plan` decides from the failure,
  the server's hint, the attempts made, the time already waited and a
  jitter share its caller supplies, with no I/O and no clock of its own,
  and `retry_after` reads a hint against a clock it is given.
  Continuation and resume have no planner yet. Evidence: in
  `crates/axio-runtime/src/provider/retry/tests.rs`,
  `every_failure_has_one_decision`, `the_same_inputs_give_the_same_plan`
  and `retry_after_reads_an_http_date_against_the_clock` · **Docs.**
  [Execution model](../target-architecture.md#execution-model),
  [Responses provider](../architecture.md#responses-provider)

## OPS-016 · Launch budget

- **Need.** Axio should start like a native command.
- **Behaviour.** Launch is measured against the budgets: local commands
  reach first output within 20 ms p95 on Linux and macOS and 50 ms on
  Windows. The interactive prompt is editable within 20 ms and 50 ms,
  with 50 skills and five slow tool servers. Discovery happens after the
  first frame.
- **Scope.** Local commands and interactive launch.
- **Depends on.** OPS-019
- **Acceptance.**
  1. Local command launch is measured per platform with base and head on
     one runner.
  2. Hosted reports track local launch and flag budget misses.
  3. Interactive launch with the heavy fixture stays within budget.
  4. Nothing waits on the network before the first frame.
- **Verification.** Hosted benchmark.
- **Stage.** 05 · **Status.** Partially implemented. Statement 1 holds
  for help and version on dispatched runs: `launch` in
  `src/interrupt/performance.rs` (test `baseline`), run by
  `.github/ci/performance.py`. · **Docs.** [Performance targets](../performance.md#targets-for-the-agent)

## OPS-017 · Launch phase timings

- **Need.** When launch is slow, users and maintainers need to see which
  phase took the time.
- **Behaviour.** An opt-in switch prints the duration of each launch
  phase: settings, instructions, skills, tool servers and first frame.
- **Scope.** Interactive and headless launch.
- **Depends on.** OPS-025
- **Acceptance.**
  1. With the switch off, launch records nothing.
  2. With it on, each phase reports its duration once.
- **Verification.** Unit test; pseudo-terminal script.
- **Stage.** 13 · **Status.** Partially implemented. The opt-in
  rehearsal harness measures process creation, time to terminal setup
  and time left to the editable frame. The p95 breakdown uses one
  launch. See `test_p95_breakdown_uses_one_launch_even_when_phase_peaks_differ`
  and `test_spawn_excludes_preparing_the_fixture_environment` in
  `scripts/test_terminal_latency.py`. These are external observations.
  Internal phase timings and a CLI switch remain open. · **Docs.** [Main risks as the product grows](../performance.md#main-risks-as-the-product-grows)

## OPS-018 · Interactive latency budgets

- **Need.** Typing and stopping must feel immediate, even while a model
  streams.
- **Behaviour.** A pseudo-terminal benchmark measures, at p95: key echo
  within 8 ms idle and 16 ms while streaming (16 and 24 ms on Windows),
  model event to terminal bytes within 16 ms, Escape or Ctrl+C to a ready
  editor within 100 ms, and file mention results over 100,000 paths
  within 16 ms. Nothing on the input path waits on the network or a
  child process.
- **Scope.** Interactive mode.
- **Depends on.** OPS-006
- **Acceptance.**
  1. Each measurement above runs when terminal or runtime paths change.
  2. With nothing animating, the process wakes at most once per second.
  3. Results report median and p95 per platform.
- **Verification.** Hosted benchmark; pseudo-terminal script.
- **Stage.** 05 · **Status.** Partially implemented. The opt-in
  pseudo-terminal rehearsal measures first frame and key echo when idle
  and while a scripted reply streams on Linux and macOS. See the
  [hosted first-frame and idle results](../performance.md#ledger) and
  `scripts/test_terminal_latency.py`, including
  `test_streaming_echo_requires_new_output_between_probes_and_a_clean_stop`
  and `test_redrawing_the_same_chunk_cannot_pass_as_streaming`. Hosted
  streaming results, Windows, cancellation latency and wakeup measurements
  remain open. · **Docs.** [Launch and first run](../interaction.md#launch-and-first-run)

## OPS-019 · Performance harness

- **Need.** Budgets mean nothing without repeatable measurements.
- **Behaviour.** Scheduled and manual runs measure size, allocation
  counts and resume time. Rehearsals can measure interactive startup
  and key echo. Extend hosted measurements to linked libraries, local
  launch, cancellation, idle wakeups, long turns and teardown. Releases
  record the full set.
- **Scope.** Three platforms on hosted runners.
- **Depends on.** OPS-005
- **Acceptance.**
  1. The harness measures launch, first output, interruption, idle CPU,
     peak memory, executable size and growth across turns on three
     platforms.
  2. Each tier runs on its documented trigger within its workflow timeout.
  3. Failed samples or leftover resources fail the job, and no sample is
     discarded.
  4. Reports give median, nearest-rank p95 and interquartile range.
- **Verification.** Hosted benchmark.
- **Stage.** 03 · **Status.** Partially implemented. Statements 1, 3 and
  4 hold for dispatched runs: test `baseline` in
  `src/interrupt/performance.rs`, runner `.github/ci/performance.py`,
  tests in `.github/ci/test_performance.py`
  (`test_an_unowned_leftover_fails_the_trial`). Scheduled and manual runs in
  `.github/workflows/resume.yml` measure size, allocations and resume time.
  `.github/workflows/rehearse.yml` can run `scripts/terminal_latency.py`
  on Unix. Linked libraries and the full workload set remain open. · **Docs.** [How these are measured](../performance.md#how-these-are-measured)

## OPS-020 · Paired base and head comparison

- **Need.** Hosted runners are noisy, so a measurement only means
  something next to its base.
- **Behaviour.** Base and head builds run in alternating order on the
  same runner. Counters and timing reports are advisory for pull
  requests through alpha. Revisit enforcement before v1.
- **Scope.** All benchmark tiers.
- **Depends on.** OPS-019
- **Acceptance.**
  1. Base and head alternate on one runner within one job.
  2. Reports flag growth above the reporting thresholds.
  3. Reports include the paired difference for each measurement.
- **Verification.** Hosted benchmark; unit test.
- **Stage.** 03 · **Status.** Partially implemented. Statement 1 holds:
  test `baseline` in `src/interrupt/performance.rs` reverses the setup
  and runtime order on alternate rounds. Statements 2 and 3 hold for
  executable bytes and allocation counts: `.github/ci/size.py` and
  `.github/ci/allocations.py` measure the base in the same job, report
  each paired difference and flag growth above 5%. Tests in
  `.github/ci/test_size.py` and `.github/ci/test_allocations.py` cover
  both thresholds. System calls, instructions and wall time are not
  compared yet. · **Docs.** [How these are measured](../performance.md#how-these-are-measured)

## OPS-021 · Memory budgets for long work

- **Need.** Memory must not grow with history or long turns.
- **Behaviour.** Benchmarks check peak resident memory of 16 MiB for a
  headless turn with HTTPS, 32 MiB after 1,000 interactive turns, and at
  most 1 MiB retained growth from turn 200 to 300. A 500-step turn runs
  nightly.
- **Scope.** Headless and interactive modes.
- **Depends on.** OPS-019
- **Acceptance.**
  1. A scripted 500-step turn completes under its peak budget.
  2. Retained growth from turn 200 to 300 stays within 1 MiB.
  3. Memory after 1,000 turns stays within 32 MiB.
- **Verification.** Hosted benchmark.
- **Stage.** 04 · **Status.** Planned · **Docs.** [Performance targets](../performance.md#targets-for-the-agent)

## OPS-022 · Shell command overhead budget

- **Need.** Agents run many short commands, and overhead adds up.
- **Behaviour.** Axio's added cost per shell command stays within 60 ms
  median, with and without containment. The login environment is
  captured once per session and reused.
- **Scope.** Shell tool on every platform.
- **Depends on.** TOOL-014, TOOL-020
- **Acceptance.**
  1. One hundred commands run with median added overhead within 60 ms.
  2. Shell start-up files are read once per session unless one changes.
  3. The measurement runs with and without containment.
- **Verification.** Hosted benchmark.
- **Stage.** 04 · **Status.** Partially implemented: statement 1 holds
  without containment. A test on each CI platform runs `exit 0` 100
  times through the shell tool and 100 times with the same shell
  started directly, and fails if the median added overhead reaches
  60 ms. A local debug build on Apple silicon macOS measured a median
  of 2.4 ms through the tool against 1.5 ms direct, 0.9 ms added.
  Statements 2 and 3 wait for TOOL-020 and containment, and the hosted
  benchmark is not recorded yet. Evidence:
  `crates/axio-runtime/tests/children/shell.rs`
  `shell_overhead_stays_within_budget` ·
  **Docs.** [Roadmap stage 04](../roadmap.md#04--agent-loop)

## OPS-023 · Size and resource ledger

- **Need.** Size and resource costs grow one small change at a time.
- **Behaviour.** Scheduled and manual reports compare stripped size and
  allocation counts with a base revision on each platform.
- **Scope.** Every executable and tracked counter.
- **Depends on.** OPS-020
- **Acceptance.**
  1. Reports show both revisions and size deltas per platform.
  2. Flag size growth above 50 KB or 5% and any allocation increase.
  3. Each new dependency records its measured increment.
- **Verification.** Hosted benchmark and unit tests.
- **Stage.** 03 · **Status.** Partially implemented. Statements 1 and 2
  use `.github/workflows/resume.yml` with `size.py` and `allocations.py`.
  `ComparisonBaseTests` checks scheduled and manual base selection.
  `test_large_growth_is_reported` and `test_any_increase_is_flagged`
  cover reporting. Dependency, memory and request overhead reports
  remain open. · **Docs.** [How these are measured](../performance.md#how-these-are-measured)

## OPS-024 · Comparative benchmarks

- **Need.** Users may want to know how Axio's speed compares with other
  terminal tools.
- **Behaviour.** Deferred. Axio's budgets are absolute and measured on
  its own builds. Comparisons depend on other tools' versions and
  settings and would gate nothing.
- **Scope.** —
- **Depends on.** OPS-019
- **Acceptance.**
  1. Reconsider when a reproducible, published method exists that others
     can rerun.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Performance](../performance.md#targets-for-the-agent)

## OPS-025 · Local diagnostic trace

- **Need.** Diagnosing a slow or failed session needs a record of what
  happened, without exposing secrets or prompts.
- **Behaviour.** An opt-in setting writes a local trace of timings per
  turn and step, tool calls, network phases, failures, compaction and
  settings in effect. Credentials and prompt content are redacted. The
  file is private to the user and nothing is sent anywhere.
- **Scope.** All modes.
- **Depends on.** SEC-019
- **Acceptance.**
  1. With the setting off, no trace file is created.
  2. A trace from a scripted session holds no credential or prompt text
     from the fixture.
  3. The trace file is readable only by the user.
  4. Producing a trace makes no network request.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 12 · **Status.** Planned · **Docs.** [Diagnostics](../target-architecture.md#diagnostics)

## OPS-026 · Debug log

- **Need.** Some problems need more detail than the trace.
- **Behaviour.** An opt-in switch writes diagnostics, rendered lines and
  session messages to a local log file, with the same redaction as the
  trace.
- **Scope.** Interactive and headless modes.
- **Depends on.** OPS-025
- **Acceptance.**
  1. The log is written only when the switch is on.
  2. Redaction applies as for the trace.
  3. The log has a size cap and rotates.
- **Verification.** Unit test.
- **Stage.** 12 · **Status.** Planned · **Docs.** [Diagnostics](../target-architecture.md#diagnostics)

## OPS-027 · Crash records

- **Need.** After a crash, the user needs a working terminal and
  maintainers need to know what failed.
- **Behaviour.** A panic or unhandled error restores the terminal first,
  then saves a redacted local crash record. The next launch mentions it
  once.
- **Scope.** All modes.
- **Depends on.** SEC-019
- **Acceptance.**
  1. After an injected panic, every terminal mode is restored.
  2. The crash record holds no credential or prompt text.
  3. The next launch shows a one-line notice naming the record.
- **Verification.** Pseudo-terminal script; unit test.
- **Stage.** 06 · **Status.** Planned · **Docs.** [Accessibility and terminal compatibility](../interaction.md#accessibility-and-terminal-compatibility)

## OPS-028 · Terminal recording and replay

- **Need.** Rendering bugs are hard to reproduce from a description.
- **Behaviour.** A debug switch records every byte written to the
  terminal and every resize. A replay command renders the recording
  headlessly into frames that tests can compare.
- **Scope.** Interactive mode.
- **Depends on.** —
- **Acceptance.**
  1. A recorded session replays to the same final frame.
  2. Recordings serve as golden fixtures in the terminal suite.
  3. Recording is off unless the switch is set.
- **Verification.** Unit test; pseudo-terminal script.
- **Stage.** 05 · **Status.** Planned · **Docs.** [Terminal host](../target-architecture.md#terminal-host)

## OPS-029 · Metrics export

- **Need.** Some teams want request timings and usage in their own
  monitoring.
- **Behaviour.** Deferred. Axio sends no telemetry, and any reporting
  needs its own design, review and user-visible control.
- **Scope.** —
- **Depends on.** OPS-025
- **Acceptance.**
  1. Reconsider when users ask for export to a collector they run, with
     no content and an explicit setting.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Deliberately later](../vision.md#deliberately-later)

## OPS-030 · Redacted failure details

- **Need.** A failure message must be short, but the details must not be
  lost.
- **Behaviour.** A failed or retried step shows one plain line. The
  provider status, error class and runtime details go into a redacted
  local record that the line names.
- **Scope.** Provider, tool and runtime failures.
- **Depends on.** SEC-019
- **Acceptance.**
  1. A scripted provider error shows one line naming what failed and
     what happens next.
  2. The linked record holds the error class and status without
     credentials.
- **Verification.** Scripted provider fixture.
- **Stage.** 07 · **Status.** Planned · **Docs.** [Showing work](../interaction.md#showing-work)

## OPS-031 · Bug report bundle

- **Need.** A useful bug report needs version, platform and settings,
  and users should not have to collect them.
- **Behaviour.** A command builds a local bundle: version, platform,
  terminal, settings without credentials and the health-check results,
  with an optional session transcript. The user previews everything
  before saving it. Axio uploads nothing. It can open the project's
  issue page on request.
- **Scope.** Local export.
- **Depends on.** CFG-016, SEC-019
- **Acceptance.**
  1. The bundle contains no credential from a test environment.
  2. The transcript is included only when chosen.
  3. The preview shows the full content before anything is written.
  4. The command makes no network request.
- **Verification.** Unit test.
- **Stage.** 12 · **Status.** Planned · **Docs.** [Diagnostics](../target-architecture.md#diagnostics)

## OPS-032 · Shared encrypted traces

- **Need.** Sharing a trace with a maintainer could be easier than
  attaching a file.
- **Behaviour.** Deferred. Sharing through a link needs a hosted
  service, which is deliberately later.
- **Scope.** —
- **Depends on.** OPS-025
- **Acceptance.**
  1. Reconsider with hosted services.
- **Verification.** Manual check.
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Deliberately later](../vision.md#deliberately-later)

## OPS-033 · Lint policy for panics and held locks

- **Need.** An unexpected panic or a lock held across a wait can break
  interruption and cleanup.
- **Behaviour.** Workspace lints deny unchecked unwrapping outside tests
  and holding a lock across an asynchronous wait. Exceptions need a
  comment with the reason.
- **Scope.** All workspace packages.
- **Depends on.** —
- **Acceptance.**
  1. Unchecked unwrapping in non-test code fails lint.
  2. Holding a lock across an asynchronous wait fails lint.
  3. Each allowed exception carries a reason.
- **Verification.** Unit test.
- **Stage.** 04 · **Status.** Planned · **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation)

## OPS-034 · Edit format benchmark

- **Need.** Edit formats perform differently per model, and choices
  should follow data.
- **Behaviour.** A benchmark applies a fixed set of edit tasks in this
  repository with each supported edit format per model. It records
  success, malformed edits, retries and tokens.
- **Scope.** Manual runs with approval and a spending cap.
- **Depends on.** —
- **Acceptance.**
  1. The harness runs offline against the scripted provider.
  2. A live run stops at its spending cap.
  3. Results report success rate per model and format with the number of
     tasks.
- **Verification.** Scripted provider fixture; live run.
- **Stage.** 08 · **Status.** Planned · **Docs.** [Roadmap plan](../roadmap.md#plan)

## OPS-035 · Recorded sessions as regression tests

- **Need.** Prompt, edit and compaction changes should be tested against
  real work, not only synthetic tasks.
- **Behaviour.** A command anonymises a recorded session, keeping
  provider streams and tool input and output, and stores it as a
  fixture. Replaying it shows how a harness change alters requests and
  results.
- **Scope.** Sessions the user chooses to export.
- **Depends on.** OPS-007, SES-001
- **Acceptance.**
  1. An exported fixture contains no path, name or credential from the
     source session.
  2. The fixture replays deterministically on three platforms.
  3. A prompt change shows as a request difference in the replay.
- **Verification.** Scripted provider fixture.
- **Stage.** 14 · **Status.** Planned · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## OPS-036 · Deterministic simulation with faults

- **Need.** Rare interleavings of cancellation, storage and transport
  failures are where data loss hides.
- **Behaviour.** The engine runs against simulated time, storage and
  transport, with faults injected from a seed. Any failure reproduces
  from its seed.
- **Scope.** Step machine, session store and transport.
- **Depends on.** OPS-015
- **Acceptance.**
  1. A failing seed reproduces the same failure on every run.
  2. Injected faults cover torn writes, dropped connections and late
     cancellation.
- **Verification.** Unit test.
- **Stage.** 14 · **Status.** Research required. Open question: can the
  runtime be driven by a simulated executor without changing production
  interfaces? · **Docs.** [Execution model](../target-architecture.md#execution-model)

## OPS-037 · Local overhead apart from model time

- **Need.** When a turn is slow, users need to know whether the model or
  Axio was the cause.
- **Behaviour.** Each turn reports model time (to first token and to
  completion), tool time and Axio's own overhead separately. The figures
  come from the same timings as the trace and are available without it.
- **Scope.** Interactive and headless modes.
- **Depends on.** RUN-040
- **Acceptance.**
  1. A scripted turn with fixed provider delays reports model time within
     1 ms of the delays.
  2. Local overhead appears as its own figure in the turn summary and the
     JSON events.
- **Verification.** Scripted provider fixture.
- **Stage.** 08 · **Status.** Planned · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## OPS-038 · Live provider checks within a spending cap

- **Need.** Fixtures show that Axio speaks each wire format as written,
  but only a real provider shows that it still works with the service,
  and paid calls must stay within the owner's budget.
- **Behaviour.** A maintainer starts a check by hand. It runs a
  synthetic task with tool calls against each paid provider through
  `axio ask --json`. Before starting it works out each run's worst-case
  cost and refuses to exceed what the month has left of the cap. It
  stops a run whose replies reach its allowance, and records what each
  run spent in a local spending record. A second task runs the Stage 07
  task on a subscription provider, bounded in tokens and by the
  subscription's usage instead of the cap. A third gives that provider,
  or a paid one within the cap, bugs from Axio's own history and judges
  each with the regression tests its fix added
  ([decision 28](../decisions.md#28--stage-07-acceptance-and-the-unsigned-alpha)).
- **Scope.** OpenAI and Anthropic, each with its own key, and OpenCode
  Go with `deepseek-v4.1-flash` for the Stage 07 tasks, whose past
  fixes also run on OpenAI or Anthropic, run from a
  maintainer's terminal. Never in CI and never from a workflow
  ([decision 18](../decisions.md#18--live-check-budget)). Not part of the
  shipped executable. Measuring model quality is OPS-013.
- **Depends on.** PRV-001, RUN-040, AUT-008
- **Acceptance.**
  1. Before anything runs, the check shows each run's worst case, from
     the catalogue's prices and Axio's limits, with the month's spending
     and what is left. A dry run stops there and spends nothing.
  2. It refuses to start when the worst case is more than the calendar
     month (UTC) has left of the cap, and refuses a model whose catalogue
     entry lacks prices or a context window.
  3. A run stops once its replies' estimated costs reach its allowance.
  4. Each run is recorded at its worst case before Axio starts and
     settled at its estimated cost afterwards, with a request that may
     have been cut off counted at its worst case. A crash leaves the
     worst case recorded.
  5. Each run receives only its own provider's key, and no key appears
     in the check's output or record.
  6. The Stage 07 task fixes a planted bug in an invented project. The
     check stops Axio while the tests run and continues the session. The
     run passes only when the check's own test run passes, only the
     source file the fix needs has changed, the stopped session's log
     is kept, and nothing outside the project has changed. Otherwise
     it names each reason, and a model that never runs the tests fails.
  7. A subscription run is bounded in tokens, shows its worst case
     before it starts, stops at its token allowance and is never
     charged to the cap. The record marks it as covered by the
     subscription, with its tokens and usage.
  8. Before a subscription run starts, the check reads the
     subscription's usage, sending the key only to its service. It
     refuses a rate-limited window, rolling usage at or above its
     threshold, or usage it cannot read.
  9. The past-fixes task gives Axio each past fix's bug report in a
     project made from the fix's parent with `git archive`, with no Git
     history or later commit, the fix's test files added and its tests
     built before Axio starts. The test files are every command test
     the fix changed, so none at the parent contradicts the report.
     Axio may edit and create files and run only the fix's test
     command. A fix passes only when its regression tests pass in the
     check's own run, the fix's test files are unchanged, every other
     change or new file is Rust source outside the tests and nothing
     outside the project has changed. Otherwise it names each reason.
  10. Each past fix shows its own worst case in tokens before anything
      starts and stops at its own allowance. The check reads the
      subscription's usage before each fix and stops before one the
      usage refuses. Every build, test run and Axio run has a time
      limit, and each fix's folder, its build output included, is
      removed when the fix ends. A fix that does not pass keeps Axio's
      events, keys redacted, beside the record, readable only by the
      user, and its record entry names the file.
  11. A maintainer command that runs no model and needs no key checks
      that each past fix's regression tests fail at its parent with its
      test files and pass at the fix, and that its report names no code
      the fix changed.
  12. The past fixes can run on OpenAI or Anthropic instead, charged to
      the cap.
      Each fix's worst case is its dollar allowance and two requests,
      each request bounded by the run's compaction threshold at the
      model's dearest rates, long-context prices included. The check
      shows each fix's bound, the total and the month's spending, and
      refuses to start over what the month has left. Each fix receives
      only that provider's key, reads no subscription usage and is
      recorded at its cost.
- **Verification.** Unit test; scripted provider fixture; live run.
- **Stage.** 08 · **Status.** Implemented, not yet accepted
  ([decision 20](../decisions.md#20--implementation-and-acceptance)).
  The Stage 07 task's first live run passed on 15 December 2026 UTC at
  `42b5a02`. It read the subscription's usage before and after, stopped
  Axio during its tests, continued the session and judged the result.
  Ten more first-usable runs at `5604b87` all passed, so 11 of 11 have
  passed. The edit task's first live run is still to come. The
  past-fixes task's first live run, on 16 December 2026 UTC at
  `84cae71`, passed 2 of 4 fixes; the other two stopped at their token
  allowances without changing a file. After #104 to #110, every fix
  passed that day on `deepseek-v4.1-flash`, `claude-haiku-5-5` and
  `gpt-6-luna`, the last runs at `2818ee4`. `launcher-name` on OpenCode
  Go passed with its allowance raised to 3.5 million tokens; every other
  pass was within its fix's own allowance. The
  [roadmap](../roadmap.md#07--first-usable) lists each run.
  `--verify-tasks` held for all four of its fixes on macOS on
  16 December 2026, and again that day once each fix's changed command
  tests were added to its test files.
  Statements 1 to 12 hold offline, against a fake `axio` that plays
  scripted events and against the built `axio` with loopback servers as
  its development endpoints. Statements 3 and 4 hold with automatic
  compaction too: a summary request's usage counts toward the allowance
  and the record, and one that failed counts at its worst case. Each
  attempt Axio sent again that may have been billed, a turn's request
  or a summary request, counts at its worst case toward both.
  Evidence: in `scripts/test_live.py`,
  `test_a_dry_run_spends_nothing`,
  `test_a_request_costs_at_most_its_largest_input_and_output_at_the_dearest_rates`,
  `test_a_run_costs_at_most_its_allowance_and_two_requests`,
  `test_the_limits_match_axio`,
  `test_refuses_when_the_worst_case_exceeds_what_is_left`,
  `test_only_runs_started_this_calendar_month_count`,
  `test_last_months_spending_leaves_this_months_budget_whole`,
  `test_unknown_costs_are_refused_before_anything_runs`,
  `test_running_spend_stops_the_run`,
  `test_axio_is_stopped_once_its_replies_cost_the_allowance`,
  `test_the_run_is_recorded_at_its_worst_case_before_axio_starts`,
  `test_a_crash_leaves_the_run_counted_at_its_worst_case`,
  `test_a_run_cut_off_mid_reply_counts_that_request_at_its_worst_case`,
  `test_a_retried_attempt_that_may_have_been_billed_counts_at_its_worst_case`,
  `test_a_retried_attempt_counts_toward_the_allowance`,
  `test_a_retried_summary_request_counts_with_its_compaction`,
  `test_a_reply_that_broke_off_counts_its_attempt_and_none_of_its_calls`,
  `test_axio_does_the_task_with_each_provider_at_its_estimated_cost`,
  `test_a_request_dropped_after_it_was_sent_counts_at_its_worst_case`,
  `test_a_summary_request_dropped_after_it_was_sent_counts_at_its_worst_case`,
  `test_a_compaction_request_counts_toward_the_spend_the_allowance_and_the_record`,
  `test_a_failed_compaction_counts_its_request_at_its_worst_case`,
  `test_axio_compacts_within_the_bound_and_the_record_counts_the_summary`,
  `test_a_failed_compaction_counts_at_its_worst_case_and_the_task_goes_on`,
  `test_axio_is_stopped_once_its_replies_and_a_summary_cost_the_allowance`,
  `test_each_provider_gets_only_its_own_key_and_no_key_is_shown`,
  `test_a_bug_is_found_and_fixed_across_a_stop_during_its_tests`,
  `test_tests_that_still_fail_fail_the_run`,
  `test_a_changed_test_fails_the_run`,
  `test_a_changed_distractor_fails_the_run`,
  `test_a_change_outside_the_work_folder_fails_the_run`,
  `test_a_model_that_never_runs_the_tests_fails_without_a_continuation`,
  `test_a_continuation_must_keep_the_stopped_session`,
  `test_a_first_usable_run_uses_at_most_its_allowance_and_three_requests`,
  `test_a_dry_run_shows_the_token_bound_and_reads_no_usage`,
  `test_the_allowance_counts_both_processes`,
  `test_a_run_records_its_usage_and_tokens_and_no_dollar_cost`,
  `test_rate_limited_or_heavy_usage_refuses_the_run`,
  `test_usage_that_cannot_be_read_refuses_the_run`,
  `test_the_table_names_three_to_five_usable_fixes`,
  `test_each_fixs_bound_is_its_allowance_and_two_requests`,
  `test_each_fix_is_in_this_checkout_when_its_history_is`,
  `test_a_malformed_table_is_refused`,
  `test_a_command_past_its_limit_stops_with_everything_it_started`,
  `test_a_dry_run_shows_each_fixs_bound_and_reads_no_usage`,
  `test_the_project_is_the_fixs_parent_with_its_tests_and_nothing_of_later`,
  `test_a_fix_passes_when_its_regression_tests_do`,
  `test_each_fix_stops_at_its_own_allowance`,
  `test_the_time_limit_stops_a_past_fix`,
  `test_usage_refuses_the_check_and_stops_it_between_fixes`,
  `test_a_build_that_fails_or_runs_too_long_starts_no_axio`,
  `test_a_fix_holds_when_its_tests_fail_at_its_parent_and_pass_at_the_fix`,
  `test_each_reason_a_fix_does_not_hold_is_named`,
  `test_a_past_fix_is_found_and_fixed`,
  `test_regression_tests_that_still_fail_fail_the_run`,
  `test_changed_tests_fail_the_run`,
  `test_a_change_outside_the_rust_source_fails_the_run`,
  `test_a_fix_in_a_new_source_file_passes`,
  `test_a_new_test_or_document_fails_the_run`,
  `test_a_past_fix_that_writes_outside_its_project_fails`,
  `test_an_anthropic_fixs_bound_is_its_dollar_allowance_and_two_requests`,
  `test_a_dry_run_shows_each_fixs_dollar_bound_and_the_months_spending`,
  `test_a_fix_passes_charged_to_the_cap_with_only_the_anthropic_key`,
  `test_a_fix_stopped_at_its_allowance_counts_the_request_it_cut_off`,
  `test_a_compaction_left_over_the_context_limit_stops_the_fix`,
  `test_a_check_that_could_pass_the_cap_is_refused_before_anything_starts`,
  `test_a_missing_anthropic_key_is_reported_and_the_go_key_is_not_needed` and
  `test_a_past_fix_is_found_and_fixed_at_its_estimated_cost` ·
  **Docs.** [Live checks](../../CONTRIBUTING.md#live-checks),
  [design](../architecture.md#live-checks)
