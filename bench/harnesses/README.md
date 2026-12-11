# Coding-agent footprint

Internal comparison from 2026-12-11. The [results](results-2026-12-11.json) contain per-run measurements, pooled latency statistics, request counts, run orders and the image digest. The measured image digest is `sha256:401230fd12408cf88c3af4ada1a4fe53c60f0888c047202f558df182287b047c`. This is a terminal benchmark with synthetic replies. The task-quality comparison is a separate experiment.

## Installs

| Tool | Version | Linux arm64 install |
| --- | --- | --- |
| Axio | 0.13.1, source `b2e28a9b866b1f99d9a62592ba472bb28e834751` | `cargo build --release --locked` with Rust 1.98.1. Only the release binary is counted. |
| Pi | 1.9.1 | [`@earendil-works/pi-coding-agent`](https://www.npmjs.com/package/@earendil-works/pi-coding-agent/v/1.9.1) via `npm ci` with the [pinned dependency tree](install/pi/package-lock.json). External Node v26.15.0 from the [official arm64 distribution](https://nodejs.org/dist/v26.15.0/). |
| fx | 0.0.20 | The [Vercel Labs Zig coding agent](https://github.com/vercel-labs/fx/releases/tag/v0.0.20), installed from the arm64 release archive. |
| OpenCode | 2.5.1 | [Official arm64 glibc release archive](https://github.com/anomalyco/opencode/releases/tag/v2.5.1), with Bun embedded in the executable. |
| Codex CLI | 0.177.1 | [Official standalone arm64 musl package](https://github.com/openai/codex/releases/tag/rust-v0.177.1), including its executables, search helper, sandbox helper and voice resources. |

Pi needs the separate Node runtime. The other four installs need no separately installed language runtime. The container provides shared `rg` and `fdfind` as OS packages, including for Pi's startup tool discovery. Their binary sizes are recorded separately. Package directories include shipped documentation and other release files. The toolchain and common OS libraries are shared image costs.

## Method

All runs use the same Debian Bookworm Linux arm64 image on an Apple M5 Max through OrbStack. The container has a four-CPU quota, 4 GiB memory, a read-only benchmark mount and a loopback-only network. Each launch gets an empty work directory and fresh home, XDG and temp directories. The container's benchmark process reaps any surviving helpers after each launch so they cannot affect the next tool. The [provider configs](config/) point to the same local base URL, select the same model ID and supply a dummy bearer key. Other settings use the tools' defaults. No real model, credentials, project files, custom instructions, plugins or themes enter the container.

The version check uses `hyperfine -N`, one timed invocation per tool in each of 30 rounds, following one version invocation to read the version. The TUI check rotates the tool order for five rounds so each tool runs once in each position. Runs reuse the container and OS page cache, and each process starts fresh. The version check happens before the TUI rounds.

The [existing benchmark](../run.py) drives the 100×30 `xterm-256color` PTY and timestamps its reads. The driver replies to terminal capability queries. The first-frame clock starts at the PTY fork and includes the same GNU time wrapper for each tool.

| Tool | Prompt-ready marker |
| --- | --- |
| Axio | `CR CSI 2 C`, the cursor repositioned after the prompt. |
| Pi | `0.0%/128k (auto)` in the first complete editor frame after dismissing the first-run Radius overlay. The driver recognizes the “extends your Pi” overlay title through ANSI styling, then presses Esc twice, 150 ms apart. |
| fx | `Run /help for commands` followed by the synchronized frame end and cursor show. |
| OpenCode | The first complete frame with the configured model or provider label (`Benchmark model` or `Benchmark stub`). |
| Codex CLI | `test default` in the first complete frame with the configured model selected. |

At two seconds after the ready marker, the runner reads `VmRSS` and starts a ten-second idle CPU window. The CPU number is milliseconds of user plus system CPU per second of wall time, using `/proc/<pid>/stat` ticks for the process tree. Zero means the interval recorded zero ticks. `VmRSS` and `VmHWM` are summed across the application and its live subprocesses, excluding the meter and stub. Peaks are the maximum observed sum of the member high-water marks, sampled about every 100 ms. The members can reach their individual peaks at different times, and helpers that live entirely between samples can escape the peak count. The per-run `/usr/bin/time -v` record provides a whole-command cross-check.

The stub issues 1,200 text chunks in the first reply and 120 chunks in each of nine further turns. Each chunk carries one six-character marker plus whitespace. A chunk is the benchmark's unit and may correspond to several model tokenizer tokens. The target spacing is 8 ms between writes. The runner samples RSS two seconds after the first reply and again two seconds after the tenth reply. The multi-turn exchange leaves each tool's normal session behavior in place and avoids translating between its persisted session formats. Request metadata records how much conversation history each client sent.

Latency measures the first reply from just before each stub write to the first PTY read that contains the complete marker. The runner checks both the written text and a terminal-state replay for words completed by in-place updates. The measurement includes parsing, rendering, buffering and driver scheduling up to PTY output, before display hardware.

## Fairness notes

- Axio, Pi, fx and OpenCode use Chat Completions. Codex uses the Responses API, its documented custom-provider transport. Both endpoints replay identical text chunks at the same target cadence. The wire envelopes, event parsing and final response events differ. OpenCode and Codex also make their default title request, which the stub answers separately with the same short title. [Pi models](https://github.com/earendil-works/pi/blob/v1.9.1/packages/coding-agent/docs/models.md), [fx custom connections](https://fx.sh/docs/configure-fx/custom-model-connections), [OpenCode providers](https://opencode.ai/docs/providers/#custom), [Codex configuration reference](https://developers.openai.com/codex/config-reference/).
- Pi and OpenCode warm up their JavaScript runtimes within each process. Full-screen redraws, in-place updates and scrollback output have different buffering and frame scheduling. Summed RSS can count pages shared by subprocesses more than once. A live terminal emulator may negotiate different capabilities from the PTY driver.
- The Pi startup measurement includes reaching the first-run overlay's title and dismissing it. This is part of that release's fresh-home path and should be distinguished from an everyday launch with an established home.
- All installs share a kernel, OS image and meter. The official fx and Codex artifacts are static executables, while Axio and OpenCode link to the image's glibc. The comparison uses the shipped linking choices.
- The fixture contains only assistant text, so the results cover text delivery and session growth. Tool execution and context compaction would need a different workload.

## Results

The table uses median [minimum–maximum], followed by the number of runs. The latency row shows the pooled median and p95, then the spread of per-run medians. MiB uses 1,048,576 bytes and install size uses allocated bytes.

| Measure | Axio | Pi | fx | OpenCode | Codex CLI |
| --- | ---: | ---: | ---: | ---: | ---: |
| `--version` (ms) | 0.29 [0.23–0.48] (30) | 148.99 [123.67–234.63] (30) | 0.20 [0.15–0.33] (30) | 37.68 [29.59–51.59] (30) | 1.32 [1.04–1.79] (30) |
| TUI ready (ms) | 4.82 [2.44–7.45] (5) | 5887.72 [5873.99–5908.16] (5) | 5.91 [5.69–6.51] (5) | 465.00 [431.87–472.44] (5) | 1629.04 [1594.90–2323.35] (5) |
| Idle RSS (MiB) | 3.99 [3.98–3.99] (5) | 184.39 [176.61–187.93] (5) | 7.07 [7.04–7.13] (5) | 433.75 [425.75–438.93] (5) | 401.85 [401.25–402.60] (5) |
| Idle peak (MiB) | 3.99 [3.98–3.99] (5) | 184.39 [176.61–187.93] (5) | 7.97 [7.94–8.05] (5) | 549.57 [545.50–554.26] (5) | 631.95 [631.38–632.40] (5) |
| RSS after first reply (MiB) | 4.60 [4.59–4.61] (5) | 187.56 [179.57–191.13] (5) | 23.71 [20.61–24.79] (5) | 441.58 [439.30–443.23] (5) | 422.30 [422.18–423.36] (5) |
| RSS after 10 turns (MiB) | 4.86 [4.70–4.86] (5) | 187.51 [134.44–191.02] (5) | 39.12 [35.29–40.95] (5) | 488.29 [471.39–509.38] (5) | 433.79 [433.18–435.35] (5) |
| Session peak (MiB) | 5.02 [4.92–5.02] (5) | 194.64 [187.84–197.89] (5) | 39.41 [35.70–41.04] (5) | 570.12 [559.09–581.12] (5) | 662.10 [660.71–662.29] (5) |
| Idle CPU (ms CPU/s) | 0.00 [0.00–0.00] (5) | 0.00 [0.00–1.00] (5) | 0.00 [0.00–1.00] (5) | 16.00 [11.99–18.99] (5) | 1.00 [1.00–2.00] (5) |
| Install payload (MiB, one reading) | 3.57 | 165.34 | 7.66 | 255.43 | 473.78 |
| Chunk to PTY (ms) | 0.13 / 0.30 [0.10–0.18] (5) | 8.89 / 16.53 [8.46–9.10] (5) | 122.55 / 137.93 [113.64–126.11] (5) | 70.98 / 117.42 [69.80–71.69] (5) | 9.73 / 20.25 [9.02–9.93] (5) |

Every tool has five valid TUI runs and 6,000 matched chunks. One OpenCode differential redraw omitted part of the raw model label. The timeout is retained in the JSON, and a fresh same-image run using the provider label replaced that sample. The additional fx control is recorded separately.

Pi's external Node distribution adds **227.86 MiB**, including **146.09 MiB** for the Node executable. The shared `fdfind` and `rg` executables add 2.44 and 3.75 MiB. OpenCode's embedded Bun runtime is counted in the OpenCode executable.

## Rerun on OrbStack

From the repository root on a Linux arm64 Docker context, build a local image and record its source revision. The pinned Rust base digest is in the [Dockerfile](Dockerfile). Release archive hashes and the Pi lockfile fix the tool inputs. Debian package revisions may move and a rebuilt image can have a different digest.

```sh
docker buildx create --name axio-footprint-local --driver docker-container orbstack
docker buildx build --builder axio-footprint-local --platform linux/arm64 --load \
  --tag axio-harness-footprint:local \
  --label "org.opencontainers.image.revision=$(git rev-parse HEAD)" \
  --file bench/harnesses/Dockerfile .
bench/harnesses/run.sh --quick
bench/harnesses/run.sh > bench/harnesses/results-local.json
python3 bench/harnesses/report.py bench/harnesses/results-local.json
docker image rm axio-harness-footprint:local
docker buildx rm axio-footprint-local
```

The full run takes about 18 minutes. `--quick` is a wiring check with a shorter workload. `--only`, `--runs` and `--version-runs` change the comparison set and sample counts.

The runner writes a slim JSON report by default. It keeps a latency and chunk-spacing summary for each run and the pooled latency median and p95 for each tool. To retain individual chunk timings, run this before removing the image.

```sh
raw_dir=$(mktemp -d "${TMPDIR:-/tmp}/axio-harness-raw.XXXXXX")
bench/harnesses/run.sh --raw > "$raw_dir/results.json"
python3 bench/harnesses/report.py --slim "$raw_dir/results.json" > bench/harnesses/results-local.json
```

Print the table from the committed report without Docker.

```sh
python3 bench/harnesses/report.py bench/harnesses/results-2026-12-11.json
```
