# Speed and size baseline

`run.py` measures how long axio takes to build, rebuild and test, how big
and fast the release binary is, and how the terminal UI responds, then
writes one JSON file. No model is called. The terminal measures drive the
release binary in a pseudo-terminal against a local stub provider (an
OpenAI-compatible server on loopback, as in `e2e/`), with temporary `HOME`,
`XDG_*` and `AXIO_HOME` folders.

```sh
python3 bench/run.py                         # everything, about 7 minutes on an M5 Max
python3 bench/run.py --only tui,memory       # some sections
python3 bench/run.py --quick                 # one run of each, to try the harness
python3 bench/run.py --out bench/baseline/macos-arm64.json
```

Requirements: Python 3.9 or later and the Rust toolchain. `hyperfine` adds a
second `--version` measure when installed, and `gh` (signed in) adds the CI
section; without them those parts are skipped. The default output is
`target/bench/<os>-<arch>.json`.

`build` runs `cargo clean` several times, and `incremental` edits three
source files and restores them (also on error or Ctrl-C). Do not edit those
files or run other builds in the checkout while it runs.

## Sections

Every timed measure records its samples with `n`, `median`, `min`, `max`
and `stdev`, plus `p95` when there are at least 10 samples. `--runs`
(default 5) sets the runs for builds, rebuilds and tests.

| Section | Measure | Meaning |
|---|---|---|
| `build` | `clean_release`, `clean_debug` | `cargo build [--release] --locked` after `cargo clean`, dependencies included. |
| | `timings_release`, `timings_debug` | One more clean build with `--timings`: the ten slowest units and their front-end (type-check) share. The HTML report stays in `target/cargo-timings/`. |
| `incremental` | `<file>/<profile>` | A comment line inserted at the top of a file, then `cargo build --locked` (`debug`) or `cargo test --workspace --locked --no-run` (`test-no-run`), from warm builds. Each run inserts a different comment. Files: `core-leaf` is `axio-core/src/toml_lite.rs` (only `import.rs` uses it), `core-central` is `axio-core/src/agent.rs`, `tui` is `axio/src/ui.rs`. |
| `test` | `workspace` | `cargo test --workspace --locked` with the tests already built, and each test binary's own time from the last run. |
| `size` | `release_bytes` | Size of `target/release/axio`. `[profile.release]` sets `strip = true`, so this is already the stripped size. |
| `version` | `python_spawn`, `hyperfine` | Wall time of `axio --version`: 300 runs from Python (includes Python's spawn cost), and `hyperfine -N` when installed. |
| `tui` | `first_frame` | From `fork` to axio's first byte, and to the drawn prompt with the cursor on it (`\r\e[2C`, the marker `e2e/golden_tui.py` waits for). 20 runs after two warm-ups, fresh `AXIO_HOME` each. Also lists any request axio sent the stub before its first frame. |
| | `typing_while_streaming` | The stub streams 1,200 tokens, one every 20 ms. axio does not echo the prompt editor during a turn (`echo_while_streaming` records whether any typed text appeared before Enter), so each of 40 samples types a word and presses Enter, and the measure is Enter to the `queued: <word>` notice. The turn loop checks for input between stream events and at least every 20 ms (`recv_timeout` in `axio-core/src/agent.rs`), so this ranges from 0 to about 25 ms. `stream_token_to_screen` is the time from the stub writing a token to that token reaching the terminal. The process's CPU time and peak RSS for the whole session are recorded too. |
| | `esc_to_stopped` | Esc during a streaming reply to the `stopped` line. Includes axio's 30 ms wait to tell a lone Esc from an escape sequence (`ESC_WAIT` in `term.rs`) and the same 20 ms input check. |
| `memory` | `idle_rss`, `idle_peak_rss` | Resident size one second after the first frame (`ps -o rss`), and peak resident size over the process's life (`wait4` `ru_maxrss`). |
| | `session_in_context` | A generated 60-turn session (240 messages, about 300 KB) resumed with `--session`: time to the prompt, RSS after resume, then one more turn that sends the whole history, RSS after it and peak RSS. |
| | `session_long` | The same with 1,000 turns (4,000 messages, about 5 MB; `--session-turns`). It is over the stub model's 128k-token window, so the next turn compacts first; `next_turn_requests` shows the request sizes. |
| `ci` | `jobs`, `slowest_steps` | Duration of each job of `ci.yml` in the last five successful runs on `main`, from `gh run view --json jobs`, and the four slowest steps per job. |

The generated sessions use the JSONL form `crates/axio-core/src/session.rs`
writes. Each turn is a user prompt, a Bash call, a 60-line result and a
markdown answer. If that form changes, `write_session` must follow, and the
harness fails if axio does not report resuming every message.

## Noise

- **Clean builds** depend on CPU frequency, thermal state, other load and
  the file system cache. Expect 10 to 30 percent spread on a laptop. The
  `--timings` build is not one of the samples.
- **Incremental rebuilds** are short (around a second), so a few hundred
  milliseconds of spread is normal. Compare medians.
- **Test wall time** is dominated by a few slow tests (see
  `per_binary_last_run`); it moves when those change.
- **First exec on macOS**: the first run of a newly built binary takes
  hundreds of milliseconds longer while the system checks it. The harness
  runs `axio --version` three times before timing anything.
- **Terminal latencies** are a few milliseconds and include Python's own
  scheduling. They are good at catching a jump from 5 to 50 ms, not a change
  from 5 to 6 ms. `stream_token_to_screen` is sub-millisecond on loopback.
- **Memory** is stable to a few hundred KiB between runs. macOS reports
  `ru_maxrss` in bytes and Linux in KiB; the harness converts both.
- **CI times** depend on the runner and its caches, and the job set changes
  when `ci.yml` does: read `n` beside each step.

## Platforms

- **macOS and Linux** run every section.
- **Windows** runs `build`, `incremental`, `test`, `size`, `version` and
  `ci`. `tui` and `memory` need a POSIX pseudo-terminal (Python's `pty`
  module) and `wait4`, so they are skipped there with a reason in `skipped`.
  A Windows version would need ConPTY and the process's
  `PeakWorkingSetSize`.
- **Linux memory** uses the same `ps -o rss` and `wait4`. Without the
  harness, `/usr/bin/time -v axio ...` prints "Maximum resident set size
  (kbytes)", and `/proc/<pid>/status` has `VmRSS` and `VmHWM` (peak).
  On macOS the equivalent is `/usr/bin/time -l` ("maximum resident set
  size", in bytes).

## Baselines and budgets

`baseline/<os>-<arch>.json` is a full run on a named machine, with the
machine (CPU, cores, RAM, OS, rustc) and the commit measured. `budgets.json`
proposes a budget per measure: the baseline (median, or p95 for the
queued-notice and token latencies) plus a stated margin, never less than a
minimum slack in the measure's unit, so tiny numbers are not flagged for
jitter.
The budgets are absolute for that machine; nothing enforces them yet.

A CI check would compare a pull request against `main` on the same runner,
in the same job, rather than against these absolute numbers, because hosted
runners differ from this Mac and from each other:

1. Check out the base (`main`'s merge base) and the head in two worktrees.
2. Run `python3 bench/run.py --only incremental,test,size,version,tui,memory`
   on each, alternating base and head so that drift on the runner hits both.
   Skip `build` on pull requests; its clean builds are slow and noisy.
3. For each measure, fail when the head's median exceeds the base's median
   by more than that measure's `margin` in `budgets.json`, and the
   difference is larger than the spread of both (for example, the head's
   `min` above the base's `max`). Binary size and memory are steady enough
   to compare directly.
4. Post both medians as a job summary, so a reviewer can accept a known
   cost.
