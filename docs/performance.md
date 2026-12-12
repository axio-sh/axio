# Performance plan

These are engineering goals for the offline runtime. No release-build
runtime baseline has been measured yet. Correctness and cleanup are
mandatory. Timing and size results remain informational until we know
how much they vary.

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

## First measurement pass

Use on-demand GitHub-hosted Linux, macOS and Windows runs. Record the
commit, runner image, CPU architecture, Rust version, release flags and
fixture. Compare identical workloads on like runners. Report sample
count, median, p95 and spread. Start with 30 exploratory samples and
use at least 200 warm launches for tail comparisons. Report first
launches separately. A fresh runner does not guarantee a cold disk cache.

- Compare help and version against [the setup revision](https://github.com/axio-sh/axio/commit/a82741de57383991e99c1a261c7f1850aa505eb0).
  Measure from process creation request to the parent's first received byte.
- Start a fresh demo baseline with `one two` piped in. Record input ready,
  provider invocation, first useful event, flush, parent receipt and exit.
  Separate the synthetic pause and future provider latency from local work.
- Interrupt the gated provider with a draining reader. Record signal to
  exit and check cleanup after success, failure and interruption.
- Record peak memory for the process and retained growth from a warmed
  state after 100 turns in one process. Keep OS accounting methods separate.
- Record job queue and execution times separately, repeat attempts and
  time from review readiness to verified merge. Keep expensive stress
  tests out of routine pull request checks.
