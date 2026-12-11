# Coding-agent footprint

Internal comparison from 2026-12-11. The [session results](results-2026-12-11.json) and [paired latency results](latency-2026-12-11.json) contain per-run measurements, pooled latency statistics, request counts and run orders. The session image digest is `sha256:401230fd12408cf88c3af4ada1a4fe53c60f0888c047202f558df182287b047c`. The paired run used the same pinned build recipe and Axio source revision, with rebuilt image digest `sha256:f6737ac91e2432b71852b98293613c6f06d331c629426a7c28390c2a64a1cf00`. This is a terminal benchmark with synthetic replies. The task-quality comparison is a separate experiment.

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

Within each run set, all five tools share one Debian Bookworm Linux arm64 image on an Apple M5 Max through OrbStack. The container has a four-CPU quota, 4 GiB memory, a read-only benchmark mount and a loopback-only network. Each launch gets an empty work directory and fresh home, XDG and temp directories. The container's benchmark process reaps any surviving helpers after each launch so they cannot affect the next tool. The [provider configs](config/) point to the same local base URL, select the same model ID and supply a dummy bearer key. Each steady-state Pi launch copies [one saved setting](config/pi-settings.json) before timing. Pi skips its one-time overlay when `radiusIntroShown` is true. Other settings use the tools' defaults. [Pi 1.9.1 startup](https://github.com/earendil-works/pi/blob/85d8aa1104042064da11f68c1f77cbd931dbb769/packages/coding-agent/src/modes/interactive/interactive-mode.ts#L1281-L1287).

The version check uses `hyperfine -N`, one timed invocation per tool in each of 30 rounds, following one version invocation to read the version. The TUI check rotates the tool order for five rounds so each tool runs once in each position. Runs reuse the container and OS page cache, and each process starts fresh. The version check happens before the TUI rounds.

The [existing benchmark](../run.py) drives the 100×30 `xterm-256color` PTY and timestamps its reads. The driver replies to terminal capability queries. The first-frame clock starts at the PTY fork and includes the same GNU time wrapper for each tool.

| Tool | Prompt-ready marker |
| --- | --- |
| Axio | `CR CSI 2 C`, the cursor repositioned after the prompt. |
| Pi | `0.0%/128k (auto)` in the first complete editor frame. The historical first-run measurement includes the Radius overlay and two Esc keypresses to dismiss it. |
| fx | `Run /help for commands` followed by the synchronized frame end and cursor show. |
| OpenCode | The first complete frame with the configured model or provider label (`Benchmark model` or `Benchmark stub`). |
| Codex CLI | `test default` in the first complete frame with the configured model selected. |

At two seconds after the ready marker, the runner reads `VmRSS` and starts a ten-second idle CPU window. The CPU number is milliseconds of user plus system CPU per second of wall time, using `/proc/<pid>/stat` ticks for the process tree. Zero means the interval recorded zero ticks. `VmRSS` and `VmHWM` are summed across the application and its live subprocesses, excluding the meter and stub. Peaks are the maximum observed sum of the member high-water marks, sampled about every 100 ms. The members can reach their individual peaks at different times, and helpers that live entirely between samples can escape the peak count. The per-run `/usr/bin/time -v` record provides a whole-command cross-check.

The stub issues 1,200 text chunks in the first reply and 120 chunks in each of nine further turns. Each chunk carries one six-character marker plus whitespace. A chunk is the benchmark's unit and may correspond to several model tokenizer tokens. The target spacing is 8 ms between writes. The runner samples RSS two seconds after the first reply and again two seconds after the tenth reply. The multi-turn exchange leaves each tool's normal session behavior in place and avoids translating between its persisted session formats. Request metadata records how much conversation history each client sent.

Latency measures the first reply from just before each stub write to the first PTY read that contains the complete marker. The runner checks both the written text and a terminal-state replay for words completed by in-place updates. The measurement includes parsing, rendering, buffering and driver scheduling up to PTY output, before display hardware.

The paired pass runs one 1,200-chunk reply per launch, alternating the stream order within each tool and rotating tool order over five rounds. Both streams use the same markers and 8 ms target spacing. In the paragraph stream, 100 of 1,200 chunks end in two newlines and the rest end in a space. In the newline-rich stream, 1,200 of 1,200 chunks end in two newlines. The second newline creates a paragraph break even in renderers that treat single Markdown line breaks as spaces. TUI-ready comes from the paragraph launches in this pass. Install, version, idle and ten-turn session measurements come from the original run set.

### How fx displays streamed text

An fx user sees the unfinished answer grow in paced updates above the prompt, then the completed lines enter terminal scrollback.

In the original five fx runs, the first marker appeared in 11.21–19.05 ms. The stub wrote the first newline 89.59–105.24 ms after its first chunk. Each run showed four or five markers before the first newline. The 500 chunks that carried a newline still took 107.85 ms median to appear. In fx 0.0.20 at commit `1da8221cafc4df7893d5afd78ede6b93f1413837`, the Markdown parser buffers input until a newline to process a line and the stream separately publishes provisional text. The interactive client queues both completed text and provisional updates for its pacer. The pacer uses a 16 ms minimum reveal interval and 100 ms rate, drain and finish windows to guide queue release. [Markdown line intake](https://github.com/vercel-labs/fx/blob/1da8221cafc4df7893d5afd78ede6b93f1413837/src/core/agent/assistant_presentation.zig#L423-L440), [stream presentation](https://github.com/vercel-labs/fx/blob/1da8221cafc4df7893d5afd78ede6b93f1413837/src/core/agent/runtime/assistant_stream.zig#L689-L699), [interactive queue](https://github.com/vercel-labs/fx/blob/1da8221cafc4df7893d5afd78ede6b93f1413837/src/core/app/app_callbacks.zig#L1743-L1746), [provisional queue](https://github.com/vercel-labs/fx/blob/1da8221cafc4df7893d5afd78ede6b93f1413837/src/core/app/app_callbacks.zig#L1790-L1801), [pacer settings](https://github.com/vercel-labs/fx/blob/1da8221cafc4df7893d5afd78ede6b93f1413837/src/ui/assistant/pacer.zig#L61-L66), [reveal logic](https://github.com/vercel-labs/fx/blob/1da8221cafc4df7893d5afd78ede6b93f1413837/src/ui/assistant/pacer.zig#L973-L1016).

In the paired pass, fx’s median fell from 120.54 ms with paragraph breaks to 108.66 ms with a break on every chunk. Both streams expose the paced reveal delay. The more frequent breaks reduced it by 11.88 ms.

## Fairness notes

- Axio, Pi, fx and OpenCode use Chat Completions. Codex uses the Responses API, its documented custom-provider transport. Both endpoints replay identical text chunks at the same target cadence. The wire envelopes, event parsing and final response events differ. OpenCode and Codex also make their default title request, which the stub answers separately with the same short title. [Pi models](https://github.com/earendil-works/pi/blob/v1.9.1/packages/coding-agent/docs/models.md), [fx custom connections](https://fx.sh/docs/configure-fx/custom-model-connections), [OpenCode providers](https://opencode.ai/docs/providers/#custom), [Codex configuration reference](https://developers.openai.com/codex/config-reference/).
- Pi and OpenCode warm up their JavaScript runtimes within each process. Full-screen redraws, in-place updates and scrollback output have different buffering and frame scheduling. Summed RSS can count pages shared by subprocesses more than once. A live terminal emulator may negotiate different capabilities from the PTY driver.
- Pi's headline startup uses the saved overlay flag and a new process and home. Pi's historical idle and session values come from runs that dismissed the overlay before the first memory sample.
- All installs share a kernel, OS image and meter. The official fx and Codex artifacts are static executables, while Axio and OpenCode link to the image's glibc. The comparison uses the shipped linking choices.
- The fixture contains only assistant text, so the results cover text delivery and session growth. Tool execution and context compaction would need a different workload.

## Results

The table uses median [minimum–maximum], followed by the number of runs. The latency rows show the pooled median and p95, then the spread of per-run medians. MiB uses 1,048,576 bytes and install size uses allocated bytes.

| Measure | Axio | Pi | fx | OpenCode | Codex CLI |
| --- | ---: | ---: | ---: | ---: | ---: |
| `--version` (ms) | 0.29 [0.23–0.48] (30) | 148.99 [123.67–234.63] (30) | 0.20 [0.15–0.33] (30) | 37.68 [29.59–51.59] (30) | 1.32 [1.04–1.79] (30) |
| TUI ready (ms) | 2.87 [1.62–6.45] (5) | 211.02 [158.72–221.04] (5) | 4.50 [3.63–5.47] (5) | 478.41 [373.32–617.36] (5) | 1585.93 [1506.45–1700.94] (5) |
| Pi first-run TUI ready (ms) | — | 5887.72 [5873.99–5908.16] (5) | — | — | — |
| Idle RSS (MiB) | 3.99 [3.98–3.99] (5) | 184.39 [176.61–187.93] (5) | 7.07 [7.04–7.13] (5) | 433.75 [425.75–438.93] (5) | 401.85 [401.25–402.60] (5) |
| Idle peak (MiB) | 3.99 [3.98–3.99] (5) | 184.39 [176.61–187.93] (5) | 7.97 [7.94–8.05] (5) | 549.57 [545.50–554.26] (5) | 631.95 [631.38–632.40] (5) |
| RSS after first reply (MiB) | 4.60 [4.59–4.61] (5) | 187.56 [179.57–191.13] (5) | 23.71 [20.61–24.79] (5) | 441.58 [439.30–443.23] (5) | 422.30 [422.18–423.36] (5) |
| RSS after 10 turns (MiB) | 4.86 [4.70–4.86] (5) | 187.51 [134.44–191.02] (5) | 39.12 [35.29–40.95] (5) | 488.29 [471.39–509.38] (5) | 433.79 [433.18–435.35] (5) |
| Session peak (MiB) | 5.02 [4.92–5.02] (5) | 194.64 [187.84–197.89] (5) | 39.41 [35.70–41.04] (5) | 570.12 [559.09–581.12] (5) | 662.10 [660.71–662.29] (5) |
| Idle CPU (ms CPU/s) | 0.00 [0.00–0.00] (5) | 0.00 [0.00–1.00] (5) | 0.00 [0.00–1.00] (5) | 16.00 [11.99–18.99] (5) | 1.00 [1.00–2.00] (5) |
| Install payload (MiB, one reading) | 3.57 | 165.34 | 7.66 | 255.43 | 473.78 |
| Chunk to PTY, paragraph (ms) | 0.15 / 0.31 [0.09–0.21] (5) | 8.98 / 16.39 [8.62–9.48] (5) | 120.54 / 136.65 [112.93–125.36] (5) | 70.36 / 116.89 [69.77–70.69] (5) | 9.89 / 20.19 [8.38–10.18] (5) |
| Chunk to PTY, newline-rich (ms) | 0.15 / 0.31 [0.08–0.18] (5) | 9.98 / 17.85 [9.50–10.42] (5) | 108.66 / 120.80 [103.42–111.57] (5) | 70.05 / 116.12 [67.11–71.59] (5) | 11.07 / 109.74 [10.87–11.22] (5) |

The original sessions have five valid TUI runs and 6,000 matched chunks per tool. One OpenCode differential redraw omitted part of the raw model label. The timeout is retained in the session JSON, and a fresh same-image run using the provider label replaced that sample. The additional fx control is recorded separately.

The paired pass matched all 6,000 paragraph chunks per tool. In the newline-rich pass, OpenCode matched 5,751 chunks and Codex matched 5,760. The other tools matched all 6,000. Latency statistics use the matched chunks.

Pi's external Node distribution adds **227.86 MiB**, including **146.09 MiB** for the Node executable. The shared `fdfind` and `rg` executables add 2.44 and 3.75 MiB. OpenCode's embedded Bun runtime is counted in the OpenCode executable.

## Nightly on hosted Linux

[`harness-compare.yml`](../../.github/workflows/harness-compare.yml) runs this comparison every night on a GitHub-hosted `ubuntu-latest` runner (x86_64). It builds Axio from `main` and uses the same pinned releases for Pi and fx, at five launches per tool. OpenCode and Codex CLI run only when a manual dispatch names them: on x86_64 runners OpenCode's ready marker can arrive split across a redraw, and Codex's launch did not finish in the first trial run. The JSON report is kept for 90 days as a run artifact; that is the history. The table and a list of tools whose latest release is newer than the pinned one go in the run summary. A pull request that touches this folder runs `--quick` to check the wiring. Hosted numbers are for spotting a change from one night to the next; they are not comparable with the OrbStack arm64 runs above. Bumping a tool means a new pinned version and hash in the [Dockerfile](Dockerfile), or a new [Pi lockfile](install/pi/), in their own pull request.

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
bench/harnesses/run.sh --latency-pair > bench/harnesses/latency-local.json
python3 bench/harnesses/report.py bench/harnesses/results-local.json \
  --latency-pair bench/harnesses/latency-local.json
docker image rm axio-harness-footprint:local
docker buildx rm axio-footprint-local
```

The session pass takes about 18 minutes and the paired latency pass takes about 14 minutes. `--quick` is a wiring check with a shorter workload. `--only`, `--runs` and `--version-runs` change the comparison set and sample counts. The first-run Pi row appears when the input session report records the original overlay measurement.

The runner writes a slim JSON report by default. It keeps a latency and chunk-spacing summary for each run and the pooled latency median and p95 for each tool. To retain individual chunk timings, run this before removing the image.

```sh
raw_dir=$(mktemp -d "${TMPDIR:-/tmp}/axio-harness-raw.XXXXXX")
bench/harnesses/run.sh --raw > "$raw_dir/results.json"
bench/harnesses/run.sh --latency-pair --raw > "$raw_dir/latency.json"
python3 bench/harnesses/report.py --slim "$raw_dir/results.json" > bench/harnesses/results-local.json
python3 bench/harnesses/report.py --slim "$raw_dir/latency.json" > bench/harnesses/latency-local.json
```

Print the table from the committed report without Docker.

```sh
python3 bench/harnesses/report.py bench/harnesses/results-2026-12-11.json \
  --latency-pair bench/harnesses/latency-2026-12-11.json
```
