# Performance

Correctness and cleanup are mandatory. The
[targets for the agent](#targets-for-the-agent) were adopted on
14 December 2026 ([decision 5](decisions.md#5--performance-targets)).
The size ledger and allocation counters gate pull requests, as described
under [how these are measured](#how-these-are-measured).
Timing targets guide work, and wall time blocks only large regressions.

## Targets for the agent

A full agent adds HTTPS, a terminal interface, tools and long sessions.
These targets replace the [earlier targets](#earlier-targets), which were
written for one offline turn and no longer measure the right thing. The
512 KiB executable stretch, for example, is below the smallest HTTPS
stack measured in [Stage 03.2](stage-03-2-dependencies.md), so it now
guards only the offline core. Values are starting / stretch.

| Measurement | Applies to | Target |
| --- | --- | ---: |
| Launch to first output, p95, Linux and macOS | Local commands: help, version, settings, session lists | 20 / 2 ms |
| Launch to first output, p95, Windows | Local commands | 50 / 5 ms |
| Launch to an editable prompt, p95, Linux and macOS | Interactive, including 50 skills and 5 slow tool servers | 20 / 10 ms |
| Launch to an editable prompt, p95, Windows | Interactive | 50 ms |
| Start to complete request bytes over loopback HTTP, p95 | Headless. TLS setup is reported separately | 10 ms |
| Model event to bytes written to the terminal, p95 | Interactive | 16 / 2 ms |
| Key press to echo, p95, idle / streaming | Interactive on Linux and macOS. Windows allows 16 / 24 ms | 8 / 16 ms |
| Ctrl+C or Escape to stopped work and a ready editor, p95 | Interactive | 100 / 16 ms |
| Interrupt to every cooperating child reaped | All modes. Children still running after 3 s are killed | 500 ms |
| Signal to reaped process during a silent wait, p95 | All modes | 100 / 10 ms |
| Wakeups per second with nothing animating | Interactive | ≤ 1 |
| Peak resident memory | Local commands | 4 MiB |
| Peak resident memory | Headless turn with HTTPS | 16 MiB |
| Resident memory when idle | Interactive | 16 MiB |
| Resident memory after 1,000 turns | Interactive. Grows with the visible window, not with history | 32 MiB |
| Retained growth from turn 200 to 300 | Interactive | 1 MiB |
| Resume a 1,000-turn session to an editable prompt | Interactive | 50 ms |
| File mention query over 100,000 paths, p95 | Interactive | 16 ms |
| Added overhead per shell command, median | Tools, with and without containment | 60 ms |
| Stripped executable | Offline core control, as a regression guard | 512 KiB |
| Stripped executable | Headless agent with one provider | 3 / 1.5 MiB |
| Stripped executable | Full interactive agent | 8 / 5 MiB |
| Leftover children, tool servers, helpers, listeners, temporary files and terminal modes | All modes | 0 |
| Routine CI per platform with a warm dependency cache | All changes. The 45 s stretch applies to an offline lane only | 120 s |

### How these are measured

- **Gate on counters, report time.** Hosted runners are noisy. Pull
  requests are checked against deterministic measures: executable bytes,
  allocation counts, system call counts and, on Linux, instruction counts.
  Wall time is reported and only blocks large regressions.
- **Pair and interleave.** Base and head run in the same job in
  alternating order. Reports give the median, nearest-rank p95, the
  interquartile range and the paired difference. Slow samples are kept.
- **No model or network latency.** A scripted loopback provider speaks
  each supported wire format over plain HTTP and over TLS with a private
  certificate authority. It controls token timing, pauses between phases
  and records when each request byte arrives.
- **A size ledger.** Every pull request that changes more than
  documentation records stripped size per executable against its base.
  An increase above 50 KB needs a reason in the pull request, and an
  increase above 5% needs owner approval.
  [CI](../.github/ci/size.py) builds each workspace executable with the
  `ship` profile in the root manifest: opt-level `z`, fat LTO, one
  codegen unit and stripped symbols. It builds the head, then the first
  parent as the base, with the head's toolchain and one target directory,
  so the base reuses the head's dependencies. Cargo judges workspace
  members fresh by file times and could hand one revision the other's
  build, so the step fails unless Cargo reports building each revision's
  executables and workspace members itself.
  For a pull request the first parent is the base branch. A base that
  predates the profile gets the head's settings. Each platform's job
  summary shows the profile, both sizes and the difference in bytes and
  percent. It flags an increase above 50,000 bytes. On a pull request,
  an increase above 5% or a new executable fails the job until an owner
  adds the `size-approved` label, which takes effect without a rebuild
  (see approval labels below). Pushes to `main` and manual runs report
  without failing. Offline baseline runs skip it.
  The step took 6 to 10 s per platform when it was introduced.
- **Allocation counters.** Every pull request that changes more than
  documentation counts allocation requests and requested bytes for fixed
  synthetic workloads against its base. A
  Core turn's scripted provider streams 60 and 1,000 text deltas, and the
  Responses decoder reads a stream of 60 and 1,000 text deltas into a
  turn. Both sinks discard the output. [CI](../.github/ci/allocations.py)
  runs each crate's `allocations` integration test with the test
  profile, reusing the routine test build. The test binary's global
  allocator counts only on the measuring thread. A reallocation counts as
  one request for its whole new size. Each workload runs once to warm up,
  then three times with identical counts, and two head processes must
  agree. The test harness writes each result in parts, so a count line
  can follow another test's result on the same line, and the parser
  finds it anywhere in a line. When the processes disagree, the summary
  says whether a workload is missing or differs, and shows each
  process's counts and raw count lines. The base is the first parent in
  a temporary worktree with the
  head's workload files copied over it, so both revisions run the same
  workload against their own library code. It builds in its own target
  directory. A base that cannot compile the head's workloads is reported
  without a comparison. Counts differ by platform, since the standard
  library allocates differently on each. Each platform's job summary
  shows both counts and the difference, and flags any increase. On a
  pull request, an increase above 5% in allocations or bytes for any
  workload fails the job until an owner adds the `allocations-approved`
  label, which takes effect without a rebuild. Pushes to `main` and
  manual runs report without failing, and offline baseline runs skip
  it. The counts are
  exact, so the threshold is not a noise margin. It lets a small fixed
  cost pass with a flag, while a cost per delta moves the 1,000-delta
  workloads far past 5%, as an extra allocation per delta does by more
  than 1,000%. The release profile gave the same counts locally. The
  inline renderer streams answers of 60 and 1,000 lines between tool
  results into a writer that discards. Request building joins the
  workloads when it exists.
- **Approval labels.** Each platform's job measures sizes and counts
  first, then [judges](../.github/ci/gate.py) them in a separate step.
  That step reads the pull request's labels from GitHub at that moment,
  not from the event that started the run, so a label added while a run
  builds still counts. Every full run saves a small `gate-<os>` artifact
  per platform, even when a step fails: the head commit, the run, the
  outcome of privacy, formatting, lint and tests, and the raw sizes and
  counts. Adding or removing `size-approved` or `allocations-approved`
  runs the three `check (…)` jobs on Linux in a label-only mode. Each
  waits up to eight minutes for a full run of the same head that is
  still running its platform, takes the newest saved artifact and fails
  unless every correctness step passed and both measurements completed.
  It then judges the saved numbers with the current labels and writes
  the same tables. Nothing rebuilds and no macOS runner starts. Without
  a usable artifact the job fails and asks for a full rerun from the
  Actions page. A label event never cancels a full run. Any other label
  skips the job, which then reports one check named `check` that no rule
  requires. A pull request that changes only documentation measures
  nothing and saves no artifact, so an approval label on it repeats the
  documentation-only checks instead
  ([Verification](../CONTRIBUTING.md#verification)).
- **Runs on `main`.** A push to `main` whose tree, on the same runner
  images, already passed full CI on all three platforms reuses that run
  instead of rebuilding
  ([decision 24](decisions.md#24--equivalent-runs-on-main)). So does a
  push that adds only documentation to a commit with such a run. It
  measures nothing and saves no `gate-<os>` artifact. Its summary links
  the run whose sizes and counts apply, since documentation changes
  neither. A nightly run
  measures `main`'s head in full unless the head has a full run of its
  own.
- **Resume timing.** The [Resume timing](../.github/workflows/resume.yml)
  workflow builds `resuming_a_thousand_turns` in release on each
  platform and reports the median of 20 resumes of a 1,000-turn log in
  the job summary. It fails past the 50 ms target. It runs nightly
  against `main`, when started by hand, and after a push to `main` that
  [can change resume time](../.github/ci/resume.py). That means a change
  to `axio-runtime` or a crate it links, any Cargo manifest, the
  lockfile, the toolchain, Cargo configuration or the timing itself. Any
  doubt about a push times it too. A push that changes none of these
  says so in its summary and a notice, and lists its files. Pull
  requests never time a resume. Its jobs, `decide` and `resume (…)`, are
  separate from CI's required checks and cannot stand in for them.

| Tier | When | Added time | Workloads |
| --- | --- | ---: | --- |
| Every pull request except documentation-only | Routine CI on three platforms | ≤ 30 s | Size ledger, linked libraries, dependency and licence changes, allocation counts for stream decoding and request building with 60 and 1,000 messages, rendering a fixed transcript, local command launch |
| When paths change | Terminal, runtime, transport, tools or containment | ≤ 3 min | Interactive ready with light and heavy fixtures, key echo while streaming, event to terminal bytes, Escape to stopped, idle wakeups, 100 shell commands with and without containment |
| Push to `main` with an equivalent full run | Same tree and runner images as a run that passed in full, or only documentation added to that tree | None | None. The reused run's measurements apply, and a nightly run measures `main`'s head |
| Resume timing | Nightly, after a merge to `main` that can change resume time, or by hand, on three platforms | None in CI | The median of 20 resumes of a 1,000-turn log, failing past 50 ms |
| Manual or nightly | Three platforms | ≤ 15 min each | New-process headless turn over loopback TLS, cancellation at every connection phase, retention over 100 turns, resume at 60, 1,000 and 4,000 messages, a 500-step turn, a 100 MB tool output, a 100,000-file search, five tool servers starting, Windows teardown |
| Release | All of the above | Manual | The full record for release notes and budget changes |

### Main risks as the product grows

| Risk | Mitigation |
| --- | --- |
| Start-up discovery of settings, instructions, skills, tool servers and credentials | Local commands do none of it. Interactive mode draws first and discovers afterwards. Nothing waits on the network before the first frame |
| Re-rendering the whole transcript | Finished blocks are rendered once and cached by width and theme |
| Re-encoding long histories for each request | Stored messages keep their encoded bytes, and requests are assembled from them |
| Large tool output | Bounded buffers, head and tail truncation, stored overflow with a handle |
| Shell start-up cost | Capture the login environment once per session and reuse it |
| Environment context at session start | Gathered once per session and recorded. The branch comes from reading `HEAD`, so a project that is not trusted starts no process. Git reads the working tree only in a trusted project, as two processes under a 500 ms cap |
| Tool servers and their schemas | Start on first use, defer schemas behind search, cap schema bytes |
| Idle wakeups | Event-driven loops; animation stops when nothing changes or the terminal loses focus |
| TLS and name lookup on every request | One keep-alive pool per session; connect while the user types |

### Terminal latency of a prebuilt binary

[`scripts/terminal_latency.py`](../scripts/terminal_latency.py) times
the editable first frame and idle key press to echo of an `axio` that
is already built, in a pseudo-terminal on Linux or macOS. Enable
`terminal_latency` in the manual [alpha rehearsal](alpha.md) to test the
shipping binary in the build folder. This option defaults to off. To reproduce
the step on a hosted runner, build the shipping binary there with
`cargo build --locked --profile ship --bin axio`, with no other
benchmark running:

```sh
python3 -B scripts/terminal_latency.py target/ship/axio --launches 30 --keys 20 --timeout 5
```

Each launch runs `axio` with no arguments in a new 80 by 30
pseudo-terminal and its own session, in a new private folder that holds
its home, data, configuration, cache, temporary and working folders. The
environment holds only those folders, `PATH=/usr/bin:/bin`,
`TERM=xterm-256color` and `AXIO_DEV_SCRIPT` set to
[an offline fixture](../tests/fixtures/ask/answer.json). The scripted
provider is chosen before any key lookup, so no keys, saved credentials,
system secret store, user settings or network are read, in any build.
No prompt is submitted.

- **First frame** runs from just before spawn until the read that
  completes a frame with bracketed paste on and the `Ask Axio`
  placeholder visible, outside any open synchronized update. The harness
  answers the device attributes query as a terminal without the kitty
  keyboard protocol would. The first launch counts, with no warm-up.
- **Echo** waits until the session has written nothing for 100 ms, then
  runs from writing a single `^` until the read that shows it. The probe
  must be absent from the idle frame. Backspace must restore the empty
  editor before the next sample. Each launch takes `--keys` samples.
- Every wait stops after `--timeout` seconds, at most 30, and fails the
  run. Ctrl+D must exit successfully. On failure the harness stops the
  remaining session process group. It removes the temporary folder.

It prints the count, nearest-rank median, p95 and maximum in
milliseconds, then names each p95 above the starting targets of 20 ms
for the first frame and 8 ms for idle echo. These are targets, not
gates: the exit status reports only whether the measurement completed.
Times include pseudo-terminal transport and the harness's reads, not
paint in a real terminal. Echo is idle only; streaming echo, Windows and
startup with skills or tool servers are not covered. Its
[tests](../scripts/test_terminal_latency.py) use a fake executable and
time nothing real.

## Ledger

New results are rows here, not prose sections
([decision 4](decisions.md#4--verification-weight)). Each row links the
hosted run and the commit it measured. Records made before the ledger
keep their sections below. Their demo rows measured the `demo` command,
which has since been removed. The harness now runs the same input and
reply through `axio ask`, so those rows are history, not a baseline for
new runs.

| Date (UTC) | Change | Head | Hosted run | Result |
| --- | --- | --- | --- | --- |
| 12 December 2026 | Baseline | `6f3f403` | [49028171463](https://github.com/axio-sh/axio/actions/runs/49028171463/attempts/1) | [Baseline](#baseline--12-december-2026-utc) |
| 12 December 2026 | Interruptible stdio | `050f7dd` | [49032277610](https://github.com/axio-sh/axio/actions/runs/49032277610/attempts/1) | [Interruptible stdio](#interruptible-stdio--12-december-2026-utc) |
| 13 December 2026 | Offline Responses codec | `ab1dd22` | [49050517395](https://github.com/axio-sh/axio/actions/runs/49050517395) | [Stage 03.3](#stage-033--offline-responses-codec) |
| 13 December 2026 | Size ledger, `ship` profile | `5401e10` | [49156290718](https://github.com/axio-sh/axio/actions/runs/49156290718/attempts/1) | Stripped `axio`: Linux X64 381,360, macOS ARM64 337,120, Windows X64 182,784 bytes |
| 14 December 2026 | Inline renderer, `axio-term` | `8847ffd` | None; local macOS ARM64, Rust 1.98.1 | The CLI does not link the renderer, so `axio` is unchanged. Its `inline` example, built with the `ship` profile, is 352,496 bytes stripped, 66,256 more than a standard-library program that prints similar lines, built the same way. Adds `unicode-width` 0.2.3 and `unicode-segmentation` 1.14.0, and, for tests only, `vt100` 0.18.1 with `vte`, `arrayvec` and `itoa` |
| 14 December 2026 | `axio ask` replaces `demo` as the launch workload | `aade16d` | [49290001442](https://github.com/axio-sh/axio/actions/runs/49290001442/attempts/1) | Median (p95). Warm help launch: Linux X64 1.53 (1.66) ms, macOS ARM64 5.33 (8.86) ms, Windows X64 5.07 (5.39) ms. `axio ask` first output byte: 3.57, 12.3 and 8.81 ms. Peak memory: 6.9, 7.5 and 6.2 MB. Idle CPU 0 on all three; growth across 100 turns 0 on Linux and Windows, 80–115 KB on macOS |
| 14 December 2026 | Dependency cache trial | `fd296b9` | [49299107754](https://github.com/axio-sh/axio/actions/runs/49299107754) cold, [49301851214](https://github.com/axio-sh/axio/actions/runs/49301851214) warm | A Cargo registry and dependency-output cache of 55 to 76 MiB per platform. Warm runs compiled no dependency for lint and tests, and Cargo's build time for both fell by 16 s on Linux, 19 s on Windows and about 12 to 22 s on macOS, where runner speed varied twice as much. That is about 10% of a macOS job, which first queued for 600 s in both runs, so routine CI does not cache |
| 15 December 2026 | Content search, `regex-lite` | `4b66817` | None; local macOS, Rust 1.98.1 | Stripped `axio`, `ship` profile, against `d3b1128`: macOS ARM64 1,541,792 to 1,608,384 bytes (+66,592, +4.3%) and macOS X64 1,723,952 to 1,814,448 bytes (+90,496, +5.2%). With `regex-lite` replaced by a stub, it accounts for 49,888 and 53,520 bytes of that. Adds `regex-lite` 0.1.9. Over 100,000 synthetic files with a warm cache on macOS ARM64, a literal search took a median of 1.8 s, where walking alone took 62 ms and a plain open and read of every file about 1.55 s; a regular expression that requires no literal text took 3.6 s; a cancelled search returned in a median of 0.02 ms, at most 0.06 ms in 18 runs |

## Earlier targets

These targets were written for one offline turn. The records below were
measured against them.

| Measurement | Starting target | Stretch target |
| --- | ---: | ---: |
| Linux and macOS launch to first output, p95 | 20 ms | 2 ms |
| Windows launch to first output, p95 | 50 ms | 5 ms |
| First useful event to completed flush, p95 | 5 ms | 0.1 ms |
| Signal to reaped process during a silent wait, p95 | 100 ms | 10 ms |
| CPU during 30 seconds of silence, one core | < 1% | < 0.1% |
| Peak resident memory or working set | 16 MiB | 4 MiB |
| Stripped release executable | 5 MiB | 512 KiB |
| Retained growth across 100 turns | 1 MiB | 64 KiB |
| Leftover children, listeners and temporary files | 0 | 0 |
| Routine CI execution per platform | 120 s | 45 s |

## Baseline · 12 December 2026 UTC

[Hosted run, attempt 1](https://github.com/axio-sh/axio/actions/runs/49028171463/attempts/1)
used [harness 424eb82](https://github.com/axio-sh/axio/commit/424eb82f95fcd9afaf59f1e01568f7eb94a442ae)
with [setup a82741d](https://github.com/axio-sh/axio/commit/a82741de57383991e99c1a261c7f1850aa505eb0)
and [runtime 6f3f403](https://github.com/axio-sh/axio/commit/6f3f403684f196173186fdf66b9726a988f60fb4).
All jobs used Rust 1.98.1 (48a229cea), default `cargo build --release --locked`
for CLI timings and `cargo test --release --locked` for fixtures. Separate
size builds set `CARGO_PROFILE_RELEASE_STRIP=symbols`. Sizes count executable
bytes only. Symbol removal depends on the target linker.

| Job and image | Architecture | Clock step | Page | CPU counter unit |
| --- | --- | ---: | ---: | ---: |
| [ubuntu26 20261129.15.1](https://github.com/axio-sh/axio/actions/runs/49028171463/job/150805583233) | x64 | 20 ns | 4 KiB | 10 ms |
| [macos26 20261207.0551.1](https://github.com/axio-sh/axio/actions/runs/49028171463/job/150805583267) | arm64 | 41 ns | 16 KiB | 125/3 ns |
| [win25-vs2026 20261207.335.1](https://github.com/axio-sh/axio/actions/runs/49028171463/job/150805583058) | x64 | 100 ns | 4 KiB | 100 ns |

The first help launch took 0.774 → 0.790 ms on Linux, 2.00 → 2.95 ms
on macOS and 6.66 → 6.01 ms on Windows (setup → runtime, one observation
each). These were the first executions of each binary on that runner.

Values below are **median / p95 in milliseconds**. Launch and fixture
rows use 200 warm samples each. Demo rows use 30 and have greater tail
uncertainty.

| Workload | Linux | macOS | Windows |
| --- | ---: | ---: | ---: |
| Setup help | 0.772 / 0.805 | 1.65 / 1.95 | 3.33 / 3.88 |
| Runtime help | 0.781 / 0.816 | 2.84 / 3.40 | 3.35 / 3.93 |
| Setup version | 0.765 / 0.811 | 1.62 / 1.89 | 3.26 / 3.92 |
| Runtime version | 0.778 / 0.837 | 2.79 / 3.28 | 3.27 / 3.97 |
| Demo input sent | 0.323 / 0.473 | 0.528 / 1.11 | 1.36 / 1.52 |
| Demo first byte | 1.096 / 1.293 | 7.372 / 13.05 | 4.086 / 4.639 |
| Demo complete prefix | 1.097 / 1.294 | 7.374 / 13.05 | 4.088 / 4.642 |
| Demo exit | 1002 / 1002 | 1042 / 1089 | 1015 / 1021 |
| Fixture event to flush | 0.0061 / 0.0064 | 0.0047 / 0.0090 | 0.0146 / 0.0180 |
| Fixture interrupt to reap | 0.277 / 0.325 | 0.323 / 0.427 | 11.37 / 43.24 |

| Resource | Linux | macOS | Windows |
| --- | ---: | ---: | ---: |
| Maximum peak over 30 demos, MiB | 3.03 | 5.80 | 4.016 |
| Setup → runtime executable, bytes | 354,024 → 431,440 | 342,304 → 395,984 | 138,752 → 186,880 |
| Growth per 100 turns, KiB | 0, 0, 0 | 48, 32, 48 | 0, 0, 0 |
| Idle CPU per 30 seconds, % of one core | 0, 0, 0 | 0, 0, 0.000027 | 0, 0, 0 |

All starting goals were met within the checks below. Stretch misses were
macOS launch, macOS and Windows peak memory, and Windows interruption.
Warm version p95 rose by 1.38 ms on macOS with identical output. Linux and
Windows warm launch p95 changes were under 0.05 ms. One runner per
image cannot establish whether small differences repeat. No shell built-in
was timed.

Windows interruption ranged from 2.53 to 57.55 ms (IQR 4.11 ms). Its
separate trigger transport p95 was 0.210 ms. A follow-up should timestamp
provider drop, process exit and reap for each native interrupt, then compare
with direct cancellation in the same isolated fixture. This would show how
much of the tail an earlier provider wake could remove.

No samples failed or were excluded. No fixture resources were left behind
in the checks below.
Each performance job queued for 2 s. Linux, macOS and Windows executed for
148, 143 and 221 s respectively, including 30 demo pauses and three idle
windows each. [Routine CI on the same revision](https://github.com/axio-sh/axio/actions/runs/49028063338)
queued for 2 s per job and ran for 20, 16 and 34 s on attempt 1. Record time
from review readiness to verified merge after post-merge CI passes.

## Interruptible stdio · 12 December 2026 UTC

[Run 49032277610, attempt 1](https://github.com/axio-sh/axio/actions/runs/49032277610/attempts/1)
compared [main at e58f5b0](https://github.com/axio-sh/axio/commit/e58f5b0aee023b8b3f91299a0b7d0fe418f500cd)
with [CLI and harness 050f7dd](https://github.com/axio-sh/axio/commit/050f7dd107bba349dce058544445edf613d4a887).
Each job alternated the two executables on one machine. The arrows
compare separate distributions. Warm launch has 200 observations per
flag and build. For 30 demos the p95 is the second slowest observation.
The first launch had uncontrolled cache state. See the job summaries
for all samples in aggregate, including spread and first uses.

| Before → after | [Linux x64](https://github.com/axio-sh/axio/actions/runs/49032277610/job/150818845056) | [macOS arm64](https://github.com/axio-sh/axio/actions/runs/49032277610/job/150818845095) | [Windows x64](https://github.com/axio-sh/axio/actions/runs/49032277610/job/150818844860) |
| --- | ---: | ---: | ---: |
| Warm help p95, ms | 0.524 → 0.536 | 2.76 → 2.79 | 5.44 → 5.43 |
| Warm version p95, ms | 0.546 → 0.552 | 3.23 → 3.32 | 5.24 → 5.33 |
| Demo prefix median, ms | 0.710 → 0.722 | 12.09 → 12.03 | 4.98 → 5.12 |
| Demo prefix p95, ms | 0.770 → 0.788 | 13.29 → 14.00 | 6.08 → 6.13 |
| Demo exit p95, ms | 1001 → 1001 | 1174 → 1162 | 1014 → 1019 |
| Maximum peak, MiB | 3.10 → 3.10 | 5.78 → 5.77 | 4.01 → 4.04 |
| Stripped bytes | 431,440 → 451,952 | 395,984 → 413,088 | 186,880 → 217,088 |
| Fresh build, s | 2.20 → 2.28 | 4.18 → 2.04 | 4.06 → 3.08 |
| Unique dependencies | 7 → 7 | 11 → 11 | 4 → 4 |

The lockfile is unchanged. The CLI now uses the existing platform
bindings directly. Counts include Core and build dependencies. Feature
changes and code changes are measured together. There was one build per
revision after dependency resolution, main first. Build order and runner
noise limit comparisons. No conclusion about cold launch or repeatable
speedups follows from these measurements.

| New runtime only | Linux | macOS | Windows |
| --- | ---: | ---: | ---: |
| Event to flush p95, ms | 0.0084 | 0.0106 | 0.0573 |
| Silent interrupt to reap p95, ms | 0.275 | 0.372 | 19.67 |
| Growth per 100 turns, KiB | 0, 0, 0 | 112, 112, 112 | 0, 0, 0 |
| Idle CPU per 30 seconds, % core | 0, 0, 0 | 0, 0, 0 | 0, 0, 0 |

All starting goals were met in these checks. All binaries stayed below
512 KiB. Stretch misses were macOS and Windows launch and peak memory,
macOS growth, Windows interruption and Windows routine CI. The macOS
growth was seven 16 KiB pages per trial. Windows interruption ranged from
3.44 to 92.08 ms with a 4.22 ms interquartile range. Its separate trigger
transport p95 was 0.409 ms. These fixtures have no same-run control.

All jobs used the images and Rust version in the Stage 02.1 table.
Observed clock steps were 17, 41 and 100 ns respectively. No samples
failed or were excluded. The fixture directories were empty. Performance
jobs queued for 1, 1 and 2 s and ran for 178, 183 and 356 s.
[Routine CI on the measured commit](https://github.com/axio-sh/axio/actions/runs/49032274673)
queued for 1, 1 and 2 s and ran for 23, 17 and 53 s on attempt 1.
A subsequent test change restored console handles and moved the
Windows test rendezvous directly before the console read. The comparison
above identifies the exact measured commit. Later changes to Windows
console output, Unix retries and fragment delivery affect release code.
The pipe timings did not exercise a nonblocking readiness race.
A new dispatch compares the reviewed head against `e58f5b0`.

### Focused follow-ups

[macOS retention](https://github.com/axio-sh/axio/actions/runs/49033559622)
used [e532931](https://github.com/axio-sh/axio/commit/e5329314a7521b216a06d2662cb9ec9f1bf85af1)
on `974fe8a`. Four alternating pairs of fresh processes compared locked
stdout with interruptible output in one arm64 release test binary. Each
child completed ten warm-ups and 1,000 in-process turns with synthetic
input, two flushes per turn and no provider delay or dispatcher. At 100 turns
median resident growth was 48 KiB (32–64) and 80 KiB (32–128) respectively.
The latter exceeds the 64 KiB stretch goal. A separate four pairs also
sampled allocator counters. Live bytes, block count and allocated bytes
showed no net change at any checkpoint. In all 16 children the resident
readings at turns 500 and 1,000 matched. This leaves the cause
of the early growth open. Page size was 16 KiB.

[Linux stderr experiment](https://github.com/axio-sh/axio/actions/runs/49034065216)
used [3b438aa](https://github.com/axio-sh/axio/commit/3b438aad829a6e0954983e1ddbf9cb25e159ae8f)
on `974fe8a` with Rust 1.98.1, x64 Ubuntu 26 image 20261129.15.1. The
release fixture alternated 30 pairs per condition. The test-only 5 ms
budget applied solely to the interruption message. Times below run from
SIGINT request to reap, including watchdog shutdown. Each cell gives
median / nearest-rank p95 in ms and the count of complete diagnostics.

| Reader | 100 ms budget | 5 ms budget |
| --- | ---: | ---: |
| Draining | 0.295 / 0.347, 30/30 | 0.290 / 0.369, 30/30 |
| Full until exit | 100.54 / 100.61, 0/30 | 5.34 / 5.93, 0/30 |
| Starts draining ≥20 ms after SIGINT request | 20.35 / 20.39, 30/30 | 5.34 / 5.37, 0/30 |

All 180 children returned 130 without a suffix and confirmed provider
cleanup. No samples were excluded. The shorter budget saved a paired
median of 95.20 ms on a full pipe but lost every delayed diagnostic.
The CLI retains the 100 ms budget. These results cover a
single Linux runner. The linked experiment commits each accept their
full SHA through the manual CI input `retention_sha` or `diagnostic_sha`,
respectively, on a temporary branch pointing at the experiment.

The [release stress run](https://github.com/axio-sh/axio/actions/runs/49034320838)
uses the source of `c3b36ca` with a temporary workflow at
[`6829e84`](https://github.com/axio-sh/axio/commit/6829e845d7ba3ca866f21d892c754a953b1f97bb)
and the `stress_sha` input. It builds stripped executables alongside
`974fe8a` and repeats the focused cancellation tests with one and four
test threads. These runs do not measure startup or console rendering.

## Stage 03.3 · Offline Responses codec

The [manual comparison](https://github.com/axio-sh/axio/actions/runs/49050517395)
used [harness d6cd229](https://github.com/axio-sh/axio/commit/d6cd22934ae3d7e01d09e94c2f4e861946e8082a)
on 13 December 2026 UTC, attempt 1, Rust 1.98.1 (48a229cea). It checked
out [base e74c5cc](https://github.com/axio-sh/axio/commit/e74c5cc93c9095c3990b517fb2885c1d16bb6225)
and [codec ab1dd22](https://github.com/axio-sh/axio/commit/ab1dd22010b3f69caa326535fc7f361d847fb607).
All three jobs queued for 3 s. All used locked release builds with
`CARGO_PROFILE_RELEASE_STRIP=symbols`. The CLI's normal and build
dependency trees including features matched after normalizing checkout
paths. The adapter adds two direct and nine indirect external packages
to the workspace lockfile. The CLI does not link them.

| Hosted job and image | CLI bytes both | First launch ms | Warm p95 ms | Paired median Δ ms | Probe control → codec bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Linux x64, ubuntu26 20261129.15.1, 31 s](https://github.com/axio-sh/axio/actions/runs/49050517395/job/150878244402) | 451,560 | 0.641 → 0.602 | 0.541 → 0.546 | +0.001 | 407,456 → 531,944 |
| [macOS arm64, macos26 20261207.0551.1, 22 s](https://github.com/axio-sh/axio/actions/runs/49050517395/job/150878244395) | 413,088 | 3.18 → 3.90 | 2.832 → 2.831 | −0.005 | 394,416 → 496,768 |
| [Windows x64, win25-vs2026 20261207.335.1, 52 s](https://github.com/axio-sh/axio/actions/runs/49050517395/job/150878244185) | 221,184 | 12.72 → 8.35 | 4.87 → 4.93 | +0.006 | 192,512 → 312,832 |

Launch measures direct process creation through the parent's first byte
of `--version`. Check all bytes, empty stderr and exit 0. First use has
uncontrolled caches. Alternate order over 30 pilot and 200 measured
pairs. Nominal parent clock resolutions were 1, about 42 and 100 ns in
table order. The paired differences span both signs on every platform.
One runner per platform cannot establish a startup change.

The [separate probe](https://github.com/axio-sh/axio/blob/d6cd22934ae3d7e01d09e94c2f4e861946e8082a/.github/ci/codec_probe.rs)
encodes a synthetic prompt and replays 32 text deltas plus completion.
It verifies each fragment in memory and checks usage after Core accepts
success. The control sends the same text through Core directly. The
Linux increment of 124,488 bytes exceeds the CLI's 72,728-byte stretch
headroom. This is a linked example comparison. It does not predict the
size of a provider-enabled CLI.

Each cell shows the range of three nearest-rank p95 values in µs or
three signed memory changes in KiB. Warm up ten turns in each process,
then time 100 complete turns. First callback and total both start
before Core turn creation. No transport, terminal or OS write is timed.

| Platform | Chunk bytes | First callback µs | Total µs | Resident growth KiB |
| --- | ---: | ---: | ---: | ---: |
| Linux | 31 | 6.3–7.3 | 65–77 | +12, +12, +12 |
| Linux | 1 | 19.5–28.4 | 231–342 | +12, +12, +12 |
| macOS | 31 | 5.5–5.6 | 48–52 | +128, +128, +112 |
| macOS | 1 | 15.2–15.8 | 174–182 | +112, +112, +128 |
| Windows | 31 | 5.0–5.3 | 59–61 | +12, +12, +12 |
| Windows | 1 | 21.0–25.9 | 254–256 | +12, +28, +12 |

A separate single-turn allocator probe counted 123 allocation or
reallocation requests on Linux and Windows (8,726 cumulative bytes,
3,217 peak additional live bytes) and 125 on macOS (8,854 and 3,297).
Both chunk sizes produced the same counts and zero net live requested
bytes after the measured turn. The allocator probe excludes process
peak memory. Current RSS or working set uses the live
counters below at turns 10 and 110. macOS exceeds the 64 KiB stretch
goal and stays within 1 MiB. Page residency and allocator effects remain
unresolved. Thread and descriptor or handle counts matched at the two
gates. The harness reaped children, removed its scratch directories and
reported no failed samples. Raw timings stay out of the repository.

The archived codec study used the `codec_sha` input with commit
`d6cd22934ae3d7e01d09e94c2f4e861946e8082a`. Its workflow checks the
harness revision and parent before measuring.

### Recover a historical benchmark

The four study branches were retired. The maintainer keeps a private
Git bundle with their full histories. The commit IDs below identify
the original source. Current CI has its own performance checks.

| Study | Archived ref | Commit |
| --- | --- | --- |
| Codec | `codec-evidence` | `d6cd22934ae3d7e01d09e94c2f4e861946e8082a` |
| Provider costs | `provider-costs` | `df7f5a99e13bbc5fdbbf53717bfa1a39069859ef` |
| Provider follow-up | `provider-focus` | `e222867118f0a9315217cdb8cda54374f3049068` |
| Runtime diagnostics | `runtime-diagnostics` | `793d1d9331251c37c921ffeccf86f53b1d586476` |

With access to the archive, set `BUNDLE` to the absolute path of
`benchmarks.bundle` and run these commands in a fresh directory.
Substitute the desired archived ref for `codec-evidence`.

```sh
git init
git bundle verify "$BUNDLE"
git fetch "$BUNDLE" refs/heads/codec-evidence
git rev-parse FETCH_HEAD
```

Compare the full result with the table before inspecting the historical
workflow with `git show FETCH_HEAD:.github/workflows/ci.yml`. For an
approved hosted rerun, review the workflow and its dependencies first.
Use a temporary ref at the verified commit and the original inputs in
an approved repository. Remove that ref afterwards. Runner images and
toolchains may have changed since the recorded runs.

## Reproduce on hosted runners

Use a reviewed branch containing this workflow and the same runtime
inputs. The current comparison uses main at `a2e7209`, the last revision
with `demo`, as `setup` and the dispatch commit as `runtime`. Its
`axio ask` runs the same workload, and its help differs only by the
`demo` line. The records above compared against `e58f5b0`, and the
original Stage 02.1 comparison used the harness linked in its record.
From the reviewed checkout, dispatch once with the full expected head.

```sh
branch=$(git branch --show-current)
sha=$(git rev-parse HEAD)
gh workflow run ci.yml --repo axio-sh/axio --ref "$branch" -f baseline_sha="$sha"
```

Verify the run's head and attempt. An empty input runs ordinary CI.
The [runner](../.github/ci/performance.py) checks the workflow, dispatch and
checkout SHAs before building. The runner pins the Git objects for
`src`, `crates`, the root manifest and workspace lockfile. The offline
adapter changes the lockfile without adding dependencies to the CLI.
The setup revision retains its own lockfile and both revisions must use
the same toolchain. Review input changes before updating these pins. Each
platform uses its own runner and isolated temporary targets.

Read each job summary for revisions, environment, first uses, counts,
median, nearest-rank p95, range and interquartile range. Small sets show
individual values. Failed samples or cleanup fail the job. No outliers
are discarded. Temporary samples stay on the runner.

## What the measurements cover

- **Launch.** Pair setup and runtime on one runner, alternating order.
  Time direct process creation through the parent's first one-byte pipe
  read. Validate the remaining bytes, stderr and exit. Each flag has
  one first use, 30 pilot and 200 warm samples per binary. Help goes first.
  Version follows all help trials. Cache state is uncontrolled. Both
  versions now have identical output. Only the original Stage 02.1
  comparison changed help from 121 to 203 bytes including LF.
- **Headless reply.** Alternate the two actual executables, 30 runs of
  `axio ask` each with `one two` and LF on stdin. The scripted provider
  (`AXIO_DEV_SCRIPT`) replies `bytes=7`, pauses for one second, then
  replies ` words=2` and LF. Each run gets a fresh private folder for its
  script, working directory, session data and home folders, so it reads
  no user settings or instructions. All timestamps start before spawn.
  Record input write completion, first byte, complete `bytes=7` while
  still running, and reaping. Require the exact suffix, empty stderr and
  exit 0. Total time includes the deliberate one-second wait. Pipe
  receipt cannot measure terminal paint. Unlike the removed `demo`, the
  run also reads settings, records a session and starts the I/O thread,
  so it is not comparable with the demo rows above. The Stage 02.1
  comparison had no demo on the setup side.
- **Internal timing.** The [release test fixture](../src/interrupt/performance.rs)
  uses the real prompt reader, turn, signal handler and output writer.
  Its 30 pilot and 200 warm children measure registration through input
  validation, preparation through provider entry, formatting to first
  event, then `Stream::text` through successful flush. Registration
  moved from preparation to validation. Windows now starts the trigger
  thread during preparation. Compare these intervals only within a run.
  There is no separate request builder. The test banner warms stdout.
  Keep these intervals separate from uninstrumented parent observations.
- **Interruption.** After the prefix and readiness marker the provider waits
  without a deadline. The marker immediately precedes the wait. It cannot
  prove the OS has parked the thread. Time positive-PID SIGINT or the
  isolated Windows console Ctrl+C call through blocking reap. Windows
  verifies the sole occupant and reports trigger transport separately
  using the performance counter. Require provider drop, interruption
  diagnostic, no suffix and exit 130. Timing includes draining, exit
  bookkeeping and watchdog shutdown. Windows also joins the trigger
  thread and writes its timestamp. There is no polling interval.
  The silent-provider benchmark uses draining output. Separate
  [blocked I/O tests](architecture.md#verification) establish correctness
  without measuring cancellation latency on a full pipe.
- **Idle.** Three more children wait for 30 seconds each. Sample process
  user plus kernel CPU from the parent at both ends, including the
  dispatcher. Divide the delta by monotonic elapsed time and multiply
  by 100. Counter reads add boundary overhead. Zero means no observed
  increment. Counter units and the smallest positive back-to-back clock
  reading do not guarantee equivalent accuracy.
- **Memory.** Peak covers each real `axio ask` child's lifetime. Growth is the
  signed change in current resident bytes across 100 completed sequential
  Core turns in one process after ten warm-ups and a probe warm-up.
  Repeat in three fresh processes. Each turn validates input and writes
  both fragments without the delay or repeated signal registration.
  The CLI runs one turn. Pages, allocator reuse, shared mappings
  and OS reclamation limit this proxy for retention.

[Native counters](../src/interrupt/performance/system.rs) differ by platform.
Compare only like images, architectures and builds.

| Platform | CPU | Peak | Current |
| --- | --- | --- | --- |
| Linux | Process stat ticks | Per-child wait4 maximum RSS in KiB | smaps_rollup RSS |
| macOS | Task times converted with the Mach timebase | Per-child wait4 maximum RSS in bytes | Task resident bytes |
| Windows | GetProcessTimes in 100 ns units | Peak working set in bytes | Current working set |

The Unix high-water mark can include memory inherited before exec. Windows
uses the retained child handle. Routine tests cover invalid input, failed
output, closed readers, interruption, timeout and observer panic. Guards
own the children and pipe handles. Scoped threads join before returning.
Worktrees and build directories are temporary. The fixture directory must
be empty before deletion. No listener is created. This checks owned
resources and does not audit all runner processes, handles or sockets.
