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
| OPS-017 | Launch phase timings | | 13 | Planned |
| OPS-018 | Interactive latency budgets | | 05 | Planned |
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

- **Need.** A change that breaks one platform must be caught before it
  reaches main.
- **Behaviour.** Every pull request that changes more than
  documentation runs lint and the workspace tests on Linux, macOS and
  Windows, and checks formatting. A failure on one platform does not
  cancel the others. A pull request that changes only Markdown
  documentation keeps the three check names, checks privacy and the CI
  scripts (including `test_public_docs.py`) on Linux and lists in each job summary what it skipped. A push
  to main does the same, unless the same tree on the same runner images
  already passed in full, or only documentation was added to such a
  tree. A nightly run then checks main's head in full. A first attempt
  that fails only because hosted runners never acquired some of its
  jobs re-runs those jobs once.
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
  6. A push to main skips the build and tests on a platform only when
     the Actions API shows a full run of the same tree, from this
     repository's workflow, on that platform's runner image, and the
     push changes nothing under `.github/`. A tree that differs from
     such a run's tree only in documentation counts too, and is never
     itself evidence. Any doubt runs everything, and main's head gets a
     full run of its own each night unless it has one.
  7. A CI or Resume timing run whose first attempt failed only because
     hosted runners never acquired some jobs re-runs those jobs once,
     while CI's run still has its pull request's or branch's head. A job
     that started, a later attempt, a run started by hand or any doubt
     re-runs nothing.
- **Verification.** Manual check of the hosted CI run.
- **Stage.** 03 · **Status.** Implemented. Commit `8723714`: the `check`
  job in `.github/workflows/ci.yml` runs on `ubuntu-latest`,
  `macos-latest` and `windows-latest` with `fail-fast: false`, runs
  `cargo clippy --locked --workspace --all-targets -- -D warnings` and
  `cargo test --locked --workspace` on each, and `cargo fmt --check` on
  Linux. Statement 5: the `classify` job runs `.github/ci/changes.py`.
  Tests in `.github/ci/test_changes.py` cover each rule, the fallback to
  full CI and the job summary, and fail if a Rust or Python source
  starts reading Markdown. Statement 6: the `classify` and `check` jobs
  run `.github/ci/evidence.py`. Tests in `.github/ci/test_evidence.py`
  cover what counts as full platform evidence, its cross-checks against
  the API and runner logs, jobs carried over from an earlier attempt
  when failed jobs are re-run, the image comparison, documentation on top
  of a verified commit, the nightly run and the fallback to full CI.
  Statement 7: `.github/workflows/rerun.yml` runs `.github/ci/rerun.py`
  when a run completes. Tests in `.github/ci/test_rerun.py` cover a job
  never acquired, one beside a job that started and failed or was
  cancelled, a queued job that a newer run cancelled, later attempts,
  runs that did not fail or were started by hand, superseded heads, API
  errors and Resume timing. · **Docs.** [Verification](../../CONTRIBUTING.md#verification)

## OPS-002 · Guards on CI configuration

- **Need.** Local checks and CI drift apart, and a workflow change can
  weaken checks unnoticed.
- **Behaviour.** A test compares the commands in the local check script
  with those in the workflow. Workflow changes need a maintainer's
  review. Instruction and documentation files have size limits checked
  in CI. Tests keep every action pinned to a commit and caching off, and
  only the re-run workflow may write, and only to Actions.
- **Scope.** Workflow files, local check scripts and instruction files.
- **Depends on.** OPS-001
- **Acceptance.**
  1. Changing a command in only one of the workflow and the local script
     fails CI.
  2. A workflow change cannot merge without a maintainer's approval.
  3. An instruction file over its size limit fails CI.
  4. A workflow file outside the guards, an action not pinned to a
     commit, a cache, or any write permission but the re-run workflow's
     `actions: write` fails CI.
- **Verification.** Unit test; manual check.
- **Stage.** 04 · **Status.** Partially implemented. Statement 4 holds:
  `WorkflowTests` in `.github/ci/test_rerun.py` require every workflow
  file to be one of `ci.yml`, `resume.yml` and `rerun.yml`, with pinned
  actions and no cache, and check the re-run workflow's trigger,
  checkout and permissions. `.github/ci/test_resume.py` keeps CI and
  Resume timing read-only. · **Docs.** [Local checks](../../CONTRIBUTING.md#local-checks)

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
  `.github/workflows/ci.yml` passes `--locked` to every build. Weekly
  update proposals come from `.github/dependabot.yml`. No advisory or
  licence check runs. · **Docs.** [Stage 03.2 dependencies](../stage-03-2-dependencies.md)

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
  the step "Test and check for leftover temporary files" in
  `.github/workflows/ci.yml` sets `TMPDIR`, `TEMP` and `TMP` to a fresh
  directory and fails on any leftover. · **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation)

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
  `a_script_returns_text_reasoning_and_tool_calls_as_separate_items`),
  `src/tests.rs` (`scripted_tool_calls_are_named_but_not_run`) and
  `crates/axio-openai/src/tests.rs`
  (`escaped_unicode_and_additive_fields_survive_every_split`).
  Statement 4 is partly met: the transport's loopback server in
  `crates/axio-runtime/src/tests/server.rs` serves chunked bodies over
  plain HTTP and private-authority TLS and stalls at each phase, but
  speaks no wire format yet. · **Docs.** [Offline Responses codec](../architecture.md#offline-responses-codec)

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
- **Stage.** 05 · **Status.** Planned. Groundwork on main:
  `interrupt_terminal_without_another_key_or_mode_change` in
  `src/interrupt/stdio.rs` drives a test child of the stdio layer in a
  pseudo-terminal, not the `axio` executable, and `tests/cli.rs` drives
  the executable through pipes. · **Docs.** [Verification](../architecture.md#verification)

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
  2. Every pull request measures local command launch, and a large
     regression fails.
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
- **Stage.** 13 · **Status.** Planned · **Docs.** [Main risks as the product grows](../performance.md#main-risks-as-the-product-grows)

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
- **Stage.** 05 · **Status.** Planned · **Docs.** [Launch and first run](../interaction.md#launch-and-first-run)

## OPS-019 · Performance harness

- **Need.** Budgets mean nothing without repeatable measurements.
- **Behaviour.** A harness runs in tiers. Every pull request (≤ 30 s
  added): size, linked libraries, allocation counts and local launch.
  When terminal, runtime, transport, tools or containment change
  (≤ 3 min): interactive readiness, key echo, event to terminal, Escape
  to stopped, idle wakeups and shell overhead. Nightly or manual
  (≤ 15 min per platform): loopback TLS turns, cancellation at each
  phase, retention, resume, long turns, large outputs, search and
  teardown. Releases record all of it.
- **Scope.** Three platforms on hosted runners.
- **Depends on.** OPS-005
- **Acceptance.**
  1. The harness measures launch, first output, interruption, idle CPU,
     peak memory, executable size and growth across turns on three
     platforms.
  2. Each tier runs on its trigger within its time limit.
  3. Failed samples or leftover resources fail the job, and no sample is
     discarded.
  4. Reports give median, nearest-rank p95 and interquartile range.
- **Verification.** Hosted benchmark.
- **Stage.** 03 · **Status.** Partially implemented. Statements 1, 3 and
  4 hold for dispatched runs: test `baseline` in
  `src/interrupt/performance.rs`, runner `.github/ci/performance.py`,
  tests in `.github/ci/test_performance.py`
  (`test_an_unowned_leftover_fails_the_trial`). Of the pull request
  tier, size and allocation counts run on three platforms: steps
  `Record executable sizes` and `Count allocations` in
  `.github/workflows/ci.yml`. Linked libraries, local launch and the
  other tiers are not automated. · **Docs.** [How these are measured](../performance.md#how-these-are-measured)

## OPS-020 · Paired base and head comparison

- **Need.** Hosted runners are noisy, so a measurement only means
  something next to its base.
- **Behaviour.** Base and head builds run in alternating order on the
  same runner. Deterministic counters (bytes, allocations, system calls
  and, on Linux, instructions) gate pull requests. Wall time is reported
  and blocks only large regressions.
- **Scope.** All benchmark tiers.
- **Depends on.** OPS-019
- **Acceptance.**
  1. Base and head alternate on one runner within one job.
  2. A counter over its blocking budget fails the pull request.
  3. Reports include the paired difference for each measurement.
- **Verification.** Hosted benchmark; unit test.
- **Stage.** 03 · **Status.** Partially implemented. Statement 1 holds:
  test `baseline` in `src/interrupt/performance.rs` reverses the setup
  and runtime order on alternate rounds. Statements 2 and 3 hold for
  executable bytes and allocation counts: `.github/ci/size.py` and
  `.github/ci/allocations.py` measure the base in the same job, report
  each paired difference and fail a pull request above 5% without an
  owner label. Tests in `.github/ci/test_size.py` and
  `.github/ci/test_allocations.py`
  (`test_a_large_increase_in_either_metric_fails_without_the_label`)
  cover the thresholds. System calls, instructions and wall time are not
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
- **Behaviour.** Every pull request that changes more than documentation
  records the stripped size of each executable against its base. An
  increase above 50 KB needs a reason in the pull request. An increase
  above 5% needs owner approval. Held values for memory, allocations and
  request overhead only rise with a recorded reason.
- **Scope.** Every executable and tracked counter.
- **Depends on.** OPS-020
- **Acceptance.**
  1. Each pull request shows size deltas per platform.
  2. An increase above 50 KB without a stated reason fails.
  3. Each new dependency records its measured increment.
- **Verification.** Hosted benchmark.
- **Stage.** 03 · **Status.** Partially implemented. Statement 1
  holds: step `Record executable sizes` in `.github/workflows/ci.yml`
  runs `.github/ci/size.py` on three platforms and writes base and head
  stripped bytes per executable to each job summary. A
  documentation-only pull request builds nothing, and each job summary
  says its sizes equal the base's. Tests in
  `.github/ci/test_size.py` cover the comparison and thresholds. An
  increase above 5% fails a pull request without the `size-approved`
  label. An increase above 50 KB is flagged, but a missing reason does
  not fail, so statement 2 does not hold. Allocation counts are held
  against the base: step `Count allocations` runs
  `.github/ci/allocations.py`, and a rise above 5% fails a pull request
  without the `allocations-approved` label. Dependencies, memory and
  request overhead are not recorded yet. · **Docs.** [How these are measured](../performance.md#how-these-are-measured)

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
  run spent in a local spending record.
- **Scope.** OpenAI and Anthropic, each with its own key, run from a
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
- **Verification.** Unit test; scripted provider fixture; live run.
- **Stage.** 08 · **Status.** Implemented, not yet accepted: the owner's
  first live run is still to come
  ([decision 20](../decisions.md#20--implementation-and-acceptance)).
  Statements 1 to 5 hold offline, against a fake `axio` that plays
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
  `test_axio_does_the_task_with_each_provider_at_its_estimated_cost`,
  `test_a_request_dropped_after_it_was_sent_counts_at_its_worst_case`,
  `test_a_summary_request_dropped_after_it_was_sent_counts_at_its_worst_case`,
  `test_a_compaction_request_counts_toward_the_spend_the_allowance_and_the_record`,
  `test_a_failed_compaction_counts_its_request_at_its_worst_case`,
  `test_axio_compacts_within_the_bound_and_the_record_counts_the_summary`,
  `test_a_failed_compaction_counts_at_its_worst_case_and_the_task_goes_on`,
  `test_axio_is_stopped_once_its_replies_and_a_summary_cost_the_allowance` and
  `test_each_provider_gets_only_its_own_key_and_no_key_is_shown` ·
  **Docs.** [Live checks](../../CONTRIBUTING.md#live-checks),
  [design](../architecture.md#live-checks)
