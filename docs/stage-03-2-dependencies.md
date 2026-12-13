# Stage 03.2 · Provider costs and architecture review

13 December 2026 · Private hosted evaluation · No provider approved

**Recommendation.** Review one offline wire-codec PR next. Keep the
three-package layout in the [Stage 03 proposal](stage-03-design.md).
For the later transport proof, prefer a directly driven Hyper HTTP/1
connection, a current-thread Tokio runtime, explicit async resolution and
native TLS, conditional on proving platform trust and cancellation.
Keep Rustls with AWS-LC as the fallback if the platform path cannot meet
those requirements. Do not adopt either stack yet.

The deciding workload is one fresh CLI invocation that delivers useful
text. Native TLS had the smaller artifact everywhere and the lower fresh
median on Linux and macOS. The Windows medians were close and the ranges
overlap. AWS-LC used less observed resident memory and won the warmed
first-callback comparison on all three systems. On Linux native connector
construction alone consumed 10.81 ms at the median. Treat that as work
to investigate, especially before considering a long-lived client.
No experiment here establishes a 1,000× improvement, nor a reason
to relax the 512 KiB goal.

## Where the Linux size budget goes

The stripped baseline is **451,560 bytes**, leaving **72,728 bytes**
before 524,288. The comparison harness itself adds 25,000 bytes.
The table below uses the same comparison build throughout. Each delta
is against its named parent, in bytes.

| Increment | Parent | Added bytes |
| --- | --- | ---: |
| SSE framing | Lab control | 2,600 |
| Typed JSON request and events | Lab control | 95,208 |
| Typed JSON plus SSE | Lab control | 97,552 |
| JSON value tree plus SSE | Lab control | 47,808 |
| Tokio reactor, time and stop integration | Typed JSON plus SSE | 129,440 |
| Direct HTTP/1 with native TLS, fixed address | Tokio | 422,240 |
| reqwest plain HTTP | Tokio | 1,220,480 |
| Native TLS on reqwest | reqwest plain HTTP | 169,048 |
| Rustls and AWS-LC on reqwest | reqwest plain HTTP | 3,965,216 |
| Explicit DNS plus reqwest Hickory feature | reqwest with AWS-LC | 1,993,352 |
| Explicit DNS with direct Hyper | Hyper with ring | 1,695,080 |

Typed JSON plus SSE alone exceeds the available increment. In this
workload the tree saves 49,744 bytes but takes 478 allocation calls
versus 161 for typed events, and requests 35.0 versus 7.7 KiB.
Direct Hyper with AWS-LC and DNS saved 1,442,784 bytes over the proposed
reqwest stack in the comparison. It also makes connection driving and
shutdown our responsibility. The costs above include linked code and
feature changes. They cannot identify bytes belonging to individual
libraries or price OS-provided crypto.

**Size sensitivity.** The second Linux job set opt-level `z`, fat LTO
and one codegen unit in the environment for a separate stripped build.
Panic behavior was unchanged. Both complete compact executables ran the
chunked workload and verified the reply. Compact controls ran version only.
No shipping setting changed.

| Focused Linux build | Ordinary release bytes | Size-oriented bytes |
| --- | ---: | ---: |
| Baseline | 451,560 | 381,360 |
| Lab control | — | 399,776 |
| Typed SSE | — | 439,696 |
| Hyper, native TLS and DNS | 2,820,680 | 1,520,568 |
| Hyper, AWS-LC and DNS | 6,449,256 | 3,253,592 |

Even the smaller complete compact build is **996,280 bytes over stretch**.
This is evidence about these implementations, not a lower bound on HTTPS.
The next high-value size question is whether an owned, cancellable
system resolver can eliminate the roughly 1.7 MB increment without
losing split DNS, portability or bounded teardown. Even the fixed-address
native Hyper control exceeded 512 KiB in ordinary release mode. Resolver
work alone cannot close that gap. Do not make a fixed IP, a detached
lookup, an unverified certificate or an uncounted helper the solution.

## Focused comparison · chunked HTTPS

This is the primary evidence. Both complete paths use Hyper, the same
bounded wire codec and a real Hickory lookup whose single validated
loopback answer supplies the connection address. The synthetic test
names for resolution and certificate verification are distinct.
Only a private CA is trusted. The peer sends 5,408 body bytes in 67-byte
HTTP chunks with no declared body length. Both clients must emit the
same 373 bytes and report successful completion. The DNS-only control
replays the body after a lookup. Each candidate checks 362 successful
turns per platform, comprising a gated active sample, three sequences
of 10 warm-ups plus 100 measured turns, 30 fresh processes and one
allocation probe. No failed samples in this run.

### Startup and compilation

| System | First launch ms | Warm launch median / p95 ms | Warm range ms | Clean or shared / rebuild s | Fresh text range ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Linux base | 1.21 | 0.79 / 0.83 | 0.74–1.06 | 3.53 / 0.67 | — |
| Linux native | 2.36 | 1.76 / 1.89 | 1.64–2.59 | 77.19 / 8.75 | 18.65–22.32 |
| Linux AWS-LC | 1.82 | 0.99 / 1.04 | 0.92–1.35 | 94.58 / 9.55 | 40.55–48.40 |
| macOS base | 4.34 | 3.26 / 4.30 | 2.55–5.41 | 3.91 / 0.41 | — |
| macOS native | 4.19 | 3.41 / 4.74 | 2.70–5.37 | 18.21 / 2.53 | 10.27–14.96 |
| macOS AWS-LC | 5.09 | 3.58 / 4.61 | 2.83–5.42 | 24.83 / 3.06 | 30.32–41.82 |
| Windows base | 12.89 | 5.69 / 6.32 | 4.45–7.92 | 6.41 / 1.64 | — |
| Windows native | 10.81 | 7.40 / 8.23 | 5.93–16.04 | 139.88 / 18.13 | 56.06–80.16 |
| Windows AWS-LC | 10.30 | 6.58 / 7.42 | 5.19–7.73 | 193.95 / 20.63 | 55.08–77.04 |

The first two builds per OS are clean. AWS-LC uses the shared target
after native TLS. Rebuild times reflect a touched CLI source. Comparing
a part-cached build with a clean build cannot establish a clean-build
speed ratio. On Windows even the clean native build alone took 140 s,
above the routine CI starting budget. Keep large comparisons manual.
Investigate locked build reuse and how to keep the quick offline lane
before making the adapter a default build input.

### Combined dependency cost

Each cell gives added direct / added indirect packages relative to
the unchanged CLI. Counts include build dependencies and identify
packages by name and version. The third number is the whole stripped
executable's increase in bytes over that platform's baseline, including
the study harness. The controller overhead is visible in the appendix.

| Candidate | Linux | macOS | Windows |
| --- | ---: | ---: | ---: |
| Focused Hyper native | 10 / 101 / 2,369,120 | 10 / 96 / 2,199,600 | 10 / 91 / 2,523,136 |
| Focused Hyper AWS-LC | 8 / 105 / 5,997,696 | 8 / 104 / 4,782,672 | 8 / 105 / 4,812,800 |
| Initial reqwest AWS-LC + DNS | 5 / 121 / 7,431,040 | 5 / 124 / 6,058,592 | 5 / 127 / 6,325,760 |

### Time to useful text

Paired numbers are median / p95. Fresh means process creation to first
received byte, across 30 launches. Other timings pool the 300 measured
in-process turns. Setup times client construction, excluding lookup,
TCP and handshake. The clock starts with turn creation for first text
and total turn time.

| OS and TLS | Bytes | Fresh to pipe ms | TLS setup µs | First text ms | Write p95 µs | Mean gap µs | Turn ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Linux native | 2,820,680 | 19.66 / 22.24 | 10806.2 / 11352.1 | 13.33 / 14.17 | 17 | 15 / 15.6 | 13.93 / 14.77 |
| Linux AWS-LC | 6,449,256 | 42.26 / 45.11 | 4 / 4.8 | 1.96 / 2.5 | 13.7 | 14.2 / 15 | 2.48 / 2.91 |
| macOS native | 2,612,688 | 10.89 / 12.56 | 5.4 / 7.1 | 2.52 / 3.21 | 9.8 | 55.3 / 64 | 4.55 / 5.34 |
| macOS AWS-LC | 5,195,760 | 32.31 / 40.07 | 2.4 / 3.7 | 1.54 / 1.77 | 8.2 | 52.2 / 62.5 | 3.48 / 4.01 |
| Windows native | 2,744,320 | 57.17 / 73.53 | 17.6 / 89 | 8.54 / 12.99 | 53.3 | 42.7 / 44.8 | 10.35 / 14.31 |
| Windows AWS-LC | 5,033,984 | 55.77 / 74.24 | 7.8 / 74.2 | 8.16 / 13.09 | 52.1 | 43.1 / 44.6 | 9.75 / 14.22 |

The first-process penalty deserves its own profile. For example,
on Linux the AWS-LC median is 1.96 ms inside warmed turns but 42.26 ms
from new process to parent receipt. This gap includes different process
state, lazy initialization, setup outside the turn and observer work.
Do not subtract the medians and call the difference cryptography.
First instrument cold process initialization, trust and first handshake
separately. Test a reusable verified TLS configuration only for a real
multi-turn workload. Keeping a daemon alive would change the product.

### Resources

| OS and TLS | Peak MiB | Three growth values KiB | Active threads / handles | After 10 → 110 | Rust calls / KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Linux native | 12.86 | 36, 36, 36 | 1 / 7 | 1 / 3 → 1 / 3 | 516 / 125.1 |
| Linux AWS-LC | 7.25 | 4, 8, 8 | 1 / 7 | 1 / 3 → 1 / 3 | 650 / 195.9 |
| macOS native | 11.59 | 224, 208, 208 | 3 / 7 | 3 / 3 → 3 / 3 | 606 / 151 |
| macOS AWS-LC | 10.44 | 160, 96, 112 | 1 / 7 | 1 / 3 → 1 / 3 | 743 / 221.8 |
| Windows native | 12.43 | 84, 20, 4 | 7 / 280 | 7 / 276 → 7 / 276 | 537 / 186.7 |
| Windows AWS-LC | 7.77 | 192, 268, 232 | 4 / 68 | 4 / 65 → 4 / 65 | 657 / 232.1 |

Peaks here are the maximum of three loop processes. The two count
columns show threads and open descriptors or handles. The latter pair
is from the final loop. Counts are sampled during the first callback
in a separate process and after teardown in the loop. Equal endpoint
counts cannot establish the absence of transient work or leaks. Native
TLS on Windows warrants scrutiny for the extra handles and threads.
On macOS neither candidate consistently meets 64 KiB retained growth.
The three native observations also exceed the recorder's footprint
after its pages and stdin were warmed. This is evidence of resident
growth, not proof of a leak.

### Cancellation and failure

Ten direct stop requests per cell, per platform, for 300 HTTPS cases
plus 30 separate DNS-control stops. Values are median / maximum in µs.
External maximum spans trigger pipe write through the returned-turn marker
and observed peer closure, while the child is still gated. For UDP it
ends at the marker. Reap follows a separate release. Never interpret
these numbers as native Ctrl+C-to-exit.

| OS and TLS | DNS | ClientHello | Headers | Partial | Prefix | Slowest external µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Linux native | 52 / 87 | 119 / 174 | 115 / 130 | 112 / 142 | 124 / 148 | 287 |
| Linux AWS-LC | 52 / 71 | 139 / 165 | 80 / 110 | 89 / 111 | 84 / 90 | 298 |
| macOS native | 55 / 66 | 56 / 71 | 63 / 126 | 67 / 77 | 50 / 78 | 228 |
| macOS AWS-LC | 51 / 65 | 58 / 72 | 54 / 74 | 47 / 300 | 34 / 49 | 370 |
| Windows native | 361 / 412 | 344 / 408 | 396 / 462 | 335 / 520 | 351 / 551 | 1125 |
| Windows AWS-LC | 389 / 511 | 339 / 391 | 283 / 324 | 245 / 298 | 224 / 327 | 602 |

Every interrupted case required exit 130 and no extra output. For the
prefix gate the parent read the exact first fragment before requesting
stop. Every TCP stall required actual EOF or reset before process exit.
The two-second failure bound is shorter than the socket timeout.
The wrong-name and untrusted-root tests rejected the connection before
HTTP. Omitting the final HTTP chunk terminator failed even after all
373 visible bytes were accepted. Consumers must respect the exit code.
The harness waited for children, joined readers, closed listeners,
removed its worktrees and ephemeral CA files, and checked the child
temporary directory. All three focused jobs reported cleanup and 13 Core
plus three codec tests passing. This is a library test lane, separate
from routine CLI CI. No system-wide handle census or production
cleanup claim.

### Budget decisions

- The ordinary native build remains under 5 MiB everywhere. AWS-LC exceeds
  it on Linux. No complete build meets 512 KiB. Keep both targets.
- Warm version p95 clears starting goals everywhere. Only Linux reaches
  stretch in the focused comparison. Both macOS and Windows baselines
  also miss stretch in that run. Measure the local command path again
  on a matched image before assigning a regression to the provider.
- First admitted event to completed output stays below 0.1 ms p95
  on each measured path in the focused study. The separate complete
  frame-to-admission goal remains open. No remote response claim.
- Observed peaks fit 16 MiB and exceed 4 MiB. All 100-turn growth
  observations fit 1 MiB. Only Linux consistently fits 64 KiB.
- Direct cancellation probes support further development. The original
  100 / 10 ms native interruption, idle CPU below 1% / 0.1%, end-to-end
  zero leaks and 120 / 45 s routine CI goals still require provider
  integration evidence. No prior standalone diagnostics were repeated.

## Interpretation and limitations

- **JSON and framing.** Keep the bounded byte framer and typed selective
  decoding as the first design to test. Serde borrows unescaped strings
  where possible and skips the terminal text tree. The value-tree variant
  actually links smaller on every OS, but allocates more and materializes
  fields the adapter immediately discards. Its smaller size is important
  counterevidence. Compare a selective visitor without extra derives
  against the typed implementation before adding a JSON library or
  maintaining a custom JSON grammar. Validate malformed input identically.
- **Scheduling and HTTP.** A single synchronous Core call can drive an
  async client on the calling thread. A new multi-thread scheduler,
  producer queue, transcript rebuild or detached worker solves no
  demonstrated problem here. The blocking control uses native TLS, a
  cloned TCP socket for shutdown and httparse with strict length framing.
  It cannot interrupt connection establishment or guarantee cancellation
  during platform trust verification. It lacks DNS, chunked streaming and
  a general HTTP implementation. Keep it as a lower-cost control.
  Plain HTTP exists solely to isolate cost on loopback.
- **Resolver.** Use explicit configuration and fail closed if it is
  unavailable. The [reqwest 0.13.5 resolver](https://docs.rs/reqwest/0.13.5/src/reqwest/dns/hickory.rs.html#56-69)
  can fall back to Google DNS. The study disables that integration while
  exercising Hickory directly. No public lookup is part of the workload.
  [Tokio address resolution](https://docs.rs/tokio/latest/src/tokio/net/addr.rs.html)
  can delegate to a [blocking job](https://docs.rs/tokio/latest/tokio/task/fn.spawn_blocking.html)
  that cannot be aborted once started. A timeout around the waiter does
  not give ownership of that job. Hickory's measured single UDP A query
  omits search domains, hosts files, IPv6, split DNS and TCP fallback.
  Respect system policy before any live use. An independent resolver
  must not silently bypass it. A smaller cancellable platform resolver
  is worth comparing if these constraints can be met.
- **Trust.** [native-tls](https://docs.rs/native-tls/0.2.18/native_tls/)
  delegates to Schannel, Security Framework or OpenSSL. Their code and
  allocations are partly outside these numbers. On Linux the
  [connector loads discovered certificate locations](https://docs.rs/native-tls/0.2.18/src/native_tls/imp/openssl.rs.html#286-317)
  before replacing its store, even in the private-root experiment.
  Measure initialization independently. Do not disable validation,
  hard-code addresses or omit system trust work to cut Linux startup.
  Rustls uses a dedicated test root here. Its production verifier and
  root provisioning are additional decisions. The hosted compiler warned
  that Rustls's ring provider is deprecated for lack of post-quantum
  algorithms. Keep that result as a comparator. AWS-LC adds native
  compilation and a substantial static footprint. No platform-wide
  security equivalence is established by two rejection cases.
- **Cancellability.** The trigger thread calls the real weak Core handle
  after a peer gate. It does not send an OS signal. The inner clock
  covers request through synchronous return, including runtime drop.
  A server that sent half a frame proves a silent peer, not the decoder's
  precise program counter. Likewise a ClientHello gate precedes trust
  verification. One executor cannot preempt a blocking syscall inside a
  poll. Require cancellation to work at each missing phase before use.

### Manifest for review

For the first offline change use only the path dependency and two Serde
lines in a private, unpublished Rust 2024 adapter. Keep the root package
as the default command, keep Core dependency-free and use the workspace
lockfile. This is a proposal, not an instruction to merge a study branch.

```toml
[package]
name = "axio-openai"
version = "0.0.1"
edition = "2024"
publish = false

[dependencies]
axio-core = { path = "../axio-core" }
serde = { version = "1", features = ["derive"] }
serde_json = "1"

# Only after the separate transport review
tokio = { version = "1", default-features = false, features = ["rt", "net", "time", "sync"] }
hyper = { version = "1", default-features = false, features = ["client", "http1"] }
hyper-util = { version = "0.1", default-features = false, features = ["tokio"] }
http-body-util = "0.1"
hickory-resolver = { version = "0.26", default-features = false, features = ["tokio"] }
# Enable std explicitly for the isolated resolver graph.
once_cell = { version = "1", features = ["std"] }
native-tls = "0.2"
tokio-native-tls = "0.3"
```

The proposed transport set reproduces the private-CA fixture graph.
System resolver configuration and trust policy still need design and
measurement. Compare against replacing the two native TLS lines with
`tokio-rustls = { version = "0.26", default-features = false, features = ["aws_lc_rs", "tls12"] }`.
A private test root does not constitute a shipment trust store. Do not
add both TLS stacks or a runtime backend selector. The root CLI would
depend on the adapter only at the approved integration stage. Keep
`--lab`, fixtures, allocator hooks, ephemeral certificates and all
experimental workflow inputs off main.

Locked study versions include serde 1.0.230, serde_json 1.0.157, Tokio
1.54.2, Hyper 1.13.1, hyper-util 0.1.22, http-body-util 0.1.5,
Hickory 0.26.4, once_cell 1.21.4, native-tls 0.2.18, tokio-native-tls
0.3.1, tokio-rustls 0.26.6, Rustls 0.23.49, aws-lc-sys 0.48.0 and
reqwest 0.13.5. Review native compilation, dynamic library availability,
licences and feature unification again before adopting a lockfile.

## Decision sequence for Stage 03.3

Keep one private `crates/axio-openai` package alongside the existing
CLI and dependency-free `crates/axio-core`. No new general provider,
HTTP, authentication or streaming crates. No provider types in Core.
The existing callback and first-terminal-wins state suffice for one turn.

1. **First independently reviewable PR · offline wire contract.** After
   explicit dependency and scope approval, open an issue and draft from
   verified main. Keep the CLI entry points, default dependency graph
   and existing release profile unchanged. Start with failing hosted
   tests for the adapter's private request encoder, frame decoder and
   event reducer. No HTTP, runtime, credentials or new command. Verify a
   streaming prefix before completion at every byte split, split UTF-8,
   invalid UTF-8, surrogate escapes, BOM, CR/LF/CRLF, comments, multiline
   data and multiple frames per chunk. Reject malformed, repeated,
   truncated, out-of-order, incomplete or oversized events and success
   without required completion data. Test refusal and provider errors
   separately. Do not print the duplicate terminal snapshot. Verify
   exactly one terminal result under sink errors and interruption.
2. **Bound the work.** Initially keep the existing 65,536-byte prompt
   contract, propose 512 KiB encoded request, 256 KiB per framed event
   including ignored lines, 4 MiB decoded body and 256 KiB cumulative
   output. Check before extending buffers, including escape expansion,
   with exact-limit and one-over tests. Use a single outstanding fragment
   and backpressure. Measure worst-case whitespace, nested and ignored
   objects, escaped text, many tiny events and a large final snapshot.
   The study's narrow fixture schema is insufficient for production.
   Preserve model selection as an explicit validated input. Keep usage
   as terminal metadata. Distinguish cached, reasoning and total tokens
   when present. Never expose hidden reasoning or execute tool payloads.
   Reject unsupported actions explicitly. Introduce correlation IDs,
   tool results, summaries and caching policy only with concrete features.
3. **Prove transport ownership in a separate approved change.** One
   lazy, current-thread executor on the provider path. Drive the HTTP/1
   connection alongside the body consumer. Drop the body, socket, resolver
   and executor before returning. Re-arm the Core wake after each sink
   operation, including cancellation racing re-registration. Disable
   redirects, implicit proxies, pooling and retries. Cover address
   selection, IPv6, system resolver policy, trust loading, hostname and
   chain verification, handshake, connect, stalled upload, headers, partial
   frames, post-prefix silence, blocked output and reader closure.
   A dropped future cannot preempt a blocking verifier. Demonstrate a
   finite bound or reject that backend. Never detach an unjoined helper.
   Include invalid roots, expiration, wrong name, missing DNS settings,
   truncation, excessive headers, deadline and panic cleanup. Count live
   resources before process exit. No live endpoint or credentials.
4. **Only then propose CLI integration.** Keep signals, bounded stdin,
   stdout, stderr and 0/1/2/130 in the CLI. Never initialize networking
   for local commands, invalid input or an interrupted read. Preserve
   the 100 ms diagnostic deadline. Test the proposed 10 s connect,
   30 s meaningful-progress and 120 s absolute budgets with a controlled
   clock and an independently interruptible synchronous sink. A partial
   byte or heartbeat must not renew them. A completed write may survive
   interruption. Require the native signal-to-reap test with the actual
   adapter before making that claim. Keep service acceptance, secrets,
   model, storage, spend, publishing and release separately authorized.

For each product change require exact-head hosted workspace verification,
failing-first evidence, a reviewed feature and licence diff, and a separate
manual performance comparison including first output, full decode-to-flush,
three 30 s silent periods, three 100-turn sequences and cleanup. Keep
expensive builds off ordinary CI. Preserve the [existing budgets](performance.md)
including every stretch goal. The proposed additional local budgets remain
1 ms p95 from complete event bytes to admission and 5 ms p95 from stop
request to provider release. Neither replaces the original endpoint clocks.

## How to read the comparison

Both studies use the private repository's hosted runners. The CLI is built
directly with Rust 1.98.1, Cargo resolver 3, the checked-in study lockfile,
`cargo build --release --locked -p axio` and
`CARGO_PROFILE_RELEASE_STRIP=symbols`. The first build comes from a detached
checkout of [e74c5cc](https://github.com/axio-sh/axio/commit/e74c5cc93c9095c3990b517fb2885c1d16bb6225).
Neither the product release profile nor Core changed. The other executables
include the CLI and a temporary measurement entry point. The control isolates
its cost. Subtract the control to estimate component growth, and compare
the entire artifact to the baseline and budgets. Linker reachability,
feature unification and different driver paths make these differences
conditional. Don't sum independent increments.

- **Launch** starts immediately before spawning the executable directly and
  ends at the first byte the parent reads from a pipe. Require the entire
  version string, no diagnostic and success. Report first execution
  separately. Hosted page, executable and trust caches are uncontrolled.
  No true cold-cache claim. Rotate order, discard 30 designated warm-ups,
  then keep all 200 warm launches per binary. The lab flag check adds
  argument handling even to local launches.
- **Work per turn** includes a new Core turn, request encoding, runtime and
  client setup where applicable, delivery to the real unbuffered CLI sink
  and teardown. No persistent connection or response transcript. Inputs
  come from a synthetic prompt and a private CA file, outside the internal
  clock. Fresh-process timing includes those reads. There is no credential,
  actual signal registration, terminal painting, model or network latency
  beyond loopback. The loop reuses a process, never the client.
- **Fixture** has 32 deltas with raw and escaped Unicode, quotes,
  backslashes and newlines, followed by a completion with duplicate text
  and usage. Check the POST body, sequence, exact output and total of
  42 synthetic tokens. Replay splits SSE every 31 bytes. JSON-only gets
  complete payloads. Control and framing-only emit raw payloads and do
  more output work. Their timings are unsuitable for comparing decoding.
  The separate allocation build counts Rust allocation, zeroed allocation
  and reallocation requests and their requested bytes in one turn.
  Native TLS heaps, resident pages and live bytes are different quantities.
- **Timing** uses monotonic clocks. First means turn start to first decoded
  text at the adapter callback. Write means that callback through the first
  completed native output, including Core admission. Gap is the average
  inter-callback interval per turn over the remaining 31 deltas. The peer
  sends a burst. This cannot predict token cadence or time spent waiting
  for a remote model. Quantiles use nearest-rank p95 and the conventional
  median. Log arrays are median, p95, minimum and maximum in nanoseconds.
  No outlier filtering. Small cancellation probes are exploratory.
- **Memory** uses Linux smaps_rollup, macOS proc_pidinfo and Windows
  working set at a live gate after 10 and 110 completed turns. Report
  signed changes including allocator and OS effects. The focused run uses
  macOS wait4 and the largest live Linux VmHWM or Windows
  PeakWorkingSetSize through the last gate. Live peaks are lower bounds.
  Exclude Linux wait4 peaks from the first study because their pattern
  suggests contamination by the parent's pre-exec high water. A snapshot
  can miss transient threads and descriptors. Handles and resident
  memory are only comparable within the same platform. The observer and
  private peer share a parent process outside the measured child.
- **Build cost** is wall time including Cargo overhead and any needed
  package downloads. The baseline and the first Hyper/native + DNS build
  in each job use clean targets. Subsequent variants share compiler output deliberately.
  A forced CLI rebuild touches main.rs with warm dependencies and uses
  ordinary release settings. It does not enable incremental compilation.
  Package counts are unique name/version pairs for the target's normal
  and build edges. Direct means external normal dependencies of the
  adapter. Total excludes all Axio workspace crates and includes CLI
  dependencies. It counts neither platform libraries nor every version
  in the multi-platform lock.

## Reproduction and provenance

[Resolve](https://github.com/axio-sh/axio/actions/runs/49037676154)
generated one experimental lock from the baseline. The
[Linux pilot](https://github.com/axio-sh/axio/actions/runs/49038084178)
checked seven configurations and passed five typed/blocking and three
tree parser tests. A check alone did not prove linkability.

| Study | Linux x64 | macOS arm64 | Windows x64 |
| --- | --- | --- | --- |
| [Comparison df7f5a9](https://github.com/axio-sh/axio/commit/df7f5a99e13bbc5fdbbf53717bfa1a39069859ef) | [380 s](https://github.com/axio-sh/axio/actions/runs/49038330914/job/150838429286) | [211 s](https://github.com/axio-sh/axio/actions/runs/49038330914/job/150838428948) | [929 s](https://github.com/axio-sh/axio/actions/runs/49038330914/job/150838429232) |
| [Focused e222867](https://github.com/axio-sh/axio/commit/e222867118f0a9315217cdb8cda54374f3049068) | [480 s](https://github.com/axio-sh/axio/actions/runs/49039728787/job/150842993925) | [94 s](https://github.com/axio-sh/axio/actions/runs/49039728787/job/150842994014) | [628 s](https://github.com/axio-sh/axio/actions/runs/49039728787/job/150842993739) |

The two matrices used 2,722 aggregate runner-seconds before billing
rounding or platform factors, excluding resolution and the pilot.
Both were manual runs on 13 December 2026 Perth time, attempt 1. Routine
checks were skipped. Queue delays from run creation to job start were
3 / 3 / 4 s and 4 / 4 / 6 s in table order. Compiler 1.98.1 (48a229cea).
Images were ubuntu26 20261129.15.1, macos26 20261207.0551.1 and
win25-vs2026 20261207.335.1. The parent clock reported nominal resolution
1 ns, about 42 ns and 100 ns respectively. These are not accuracy claims.
One job per OS per study. Retain ranges in the job's `COST` records.
Differences across jobs are descriptive. Repeat matched builds before
attributing small changes to a dependency.

The branches are evidence only. Do not merge them. To reproduce, verify
the remote ref first, then use one of these manual dispatches with
included Actions capacity. The workflow rejects a mismatched SHA.
The first reproduces the recorded failed cells. The second isolates the
finalists and corrected DNS probe. Only run the latter for a review.

```sh
gh workflow run ci.yml -R axio-sh/axio --ref provider-costs \
  -f study=measure -f cost_sha=df7f5a99e13bbc5fdbbf53717bfa1a39069859ef
gh workflow run ci.yml -R axio-sh/axio --ref provider-focus \
  -f study=measure -f cost_sha=e222867118f0a9315217cdb8cda54374f3049068
```

## Appendix · measured increments

The initial comparison used a fixed-length HTTP/1 body. Its DNS
variants validated a private A response, then connected to the
hard-coded matching loopback address. The follow-up above exercises
address handoff and chunked framing. The first comparison timed 100
turns after ten warm-ups and one allocation probe per candidate.
The recorder and first stdin gate could affect growth, so use the
focused figures for retention. In the initial comparison the complete
reqwest client measured median / p95 trigger-to-reap of 0.33 / 0.43 ms
on Linux, 0.30 / 0.39 ms on macOS and 2.18 / 2.99 ms on Windows after
a prefix, 30 per platform. Trigger transport is included. The other
phases and five-sample controls are in the linked job records.

**Failed cells remain visible.** The initial matrix failed on all three
systems. Standalone DNS failed at link on all three, and direct Hyper
with native TLS plus DNS failed to link on Linux and Windows. The
once_cell critical-section symbols were unresolved. Explicitly enabling
its standard-library feature in those graphs resolved all five link
failures in the focused study. On Windows two fixed-length Hyper runs
also exited before an expected loop gate, ring without DNS and AWS-LC
with DNS. Their build and version results stand, but no response samples
are accepted. The revised AWS-LC workload passed. That does not explain
the original failure. Reproduce it with phase-specific errors and both
clean and abrupt TLS EOF before approving transport. No result from a
failed turn is included as a fast observation.

¹ DNS-only and native plus DNS use the focused run. No cross-harness
control delta is shown for those rows. Other rows come from the first
study, including the AWS-LC row. Version warm and first text are
median / p95. Mean gap shows the median turn-average. Calls / KiB
counts requests and total requested bytes in KiB. Direct / total
counts exclude the Core path. To get added indirect packages subtract
the baseline external total and the adapter's new direct count from
the final external total. For example the Linux native path adds 10
direct and 101 other packages. See the exact feature sets in the
[study manifest](https://github.com/axio-sh/axio/blob/e222867118f0a9315217cdb8cda54374f3049068/crates/axio-openai/Cargo.toml).

### Linux x64

| Variant | Bytes | Δ vs control | Direct / total | Build / rebuild s | First ms | Warm ms | Calls / KiB | First text µs | Mean gap µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline CLI | 451,560 | — | 0 / 6 | 2.62 / 0.47 | 1.16 | 0.58 / 0.62 | — | — | — |
| Lab control | 476,560 | 0 | 0 / 6 | 0.62 / 0.57 | 0.91 | 0.58 / 0.62 | 68 / 2.1 | — | — |
| SSE only | 479,160 | 2,600 | 0 / 6 | 0.67 / 0.57 | 1.15 | 0.58 / 0.63 | 80 / 6.7 | — | — |
| Typed JSON only | 571,768 | 95,208 | 2 / 17 | 3.88 / 0.87 | 1.06 | 0.59 / 0.63 | 149 / 3.1 | 0.6 / 0.8 | 3.7 |
| SSE + typed JSON | 574,112 | 97,552 | 2 / 17 | 1.12 / 0.97 | 1.03 | 0.59 / 0.63 | 161 / 7.7 | 1 / 1.6 | 4.6 |
| SSE + JSON tree | 524,368 | 47,808 | 2 / 17 | 0.97 / 0.82 | 1.1 | 0.58 / 0.62 | 478 / 35 | 1.1 / 1.4 | 5.33 |
| Wire + Tokio | 703,552 | 226,992 | 3 / 21 | 4.48 / 0.97 | 1.02 | 0.59 / 0.63 | 177 / 28.7 | 5.1 / 5.5 | 4.93 |
| Tokio + Hickory¹ | 2,456,560 | — | 5 / 94 | 27.73 / 7.14 | 1.49 | 0.91 / 0.97 | 310 / 94 | 153.1 / 185 | 8.85 |
| reqwest HTTP | 1,924,032 | 1,447,472 | 4 / 76 | 21.25 / 1.27 | 1.04 | 0.62 / 0.66 | 274 / 68.1 | 135.9 / 160 | 4.85 |
| reqwest + native TLS | 2,093,080 | 1,616,520 | 4 / 92 | 24.36 / 1.27 | 1.85 | 1.19 / 1.34 | 291 / 69.6 | 7,266.9 / 7,506.1 | 5.16 |
| Blocking HTTP + native TLS | 646,368 | 169,808 | 4 / 31 | 6.43 / 0.92 | 1.77 | 1.14 / 1.27 | 175 / 8.4 | 7,208.4 / 7,381.6 | 4.9 |
| Hyper + native TLS | 1,125,792 | 649,232 | 8 / 47 | 2.63 / 2.33 | 1.91 | 1.15 / 1.28 | 219 / 54.7 | 7,325.1 / 8,379.9 | 5.02 |
| Hyper + ring | 2,584,944 | 2,108,384 | 7 / 46 | 19.43 / 2.77 | 1.13 | 0.62 / 0.68 | 364 / 116.4 | 1,070.1 / 1,482.1 | 5.05 |
| reqwest + AWS-LC | 5,889,248 | 5,412,688 | 4 / 97 | 18.08 / 1.37 | 1.16 | 0.68 / 0.72 | 440 / 143.3 | 955.1 / 977.2 | 5 |
| Hyper + native + DNS¹ | 2,820,680 | — | 10 / 117 | 77.19 / 8.75 | 2.36 | 1.76 / 1.89 | 516 / 125.1 | 13,331.3 / 14,168.2 | 15 |
| Hyper + ring + DNS | 4,280,024 | 3,803,464 | 8 / 115 | 23.41 / 6.19 | 1.08 | 0.7 / 0.75 | 495 / 181.6 | 1,177.4 / 1,205.4 | 4.88 |
| Hyper + AWS-LC + DNS | 6,439,816 | 5,963,256 | 8 / 119 | 47.7 / 6.54 | 1.26 | 0.74 / 0.78 | 489 / 190.8 | 1,023.1 / 1,225.7 | 4.96 |
| reqwest + AWS-LC + DNS | 7,882,600 | 7,406,040 | 5 / 132 | 35.05 / 4.93 | 1.21 | 0.77 / 0.81 | 573 / 209 | 1,051 / 1,072.9 | 4.89 |

### macOS arm64

| Variant | Bytes | Δ vs control | Direct / total | Build / rebuild s | First ms | Warm ms | Calls / KiB | First text µs | Mean gap µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline CLI | 413,088 | — | 0 / 10 | 3.79 / 0.36 | 3.75 | 2.69 / 3.3 | — | — | — |
| Lab control | 447,600 | 0 | 0 / 10 | 0.58 / 0.5 | 4.62 | 2.71 / 3.24 | 137 / 6.5 | — | — |
| SSE only | 447,744 | 144 | 0 / 10 | 0.6 / 0.49 | 5 | 2.7 / 3.32 | 149 / 11 | — | — |
| Typed JSON only | 516,800 | 69,200 | 2 / 21 | 3.48 / 0.63 | 4.83 | 2.71 / 3.29 | 216 / 7.3 | 0.7 / 1.2 | 2.37 |
| SSE + typed JSON | 516,992 | 69,392 | 2 / 21 | 0.79 / 0.62 | 4.72 | 2.68 / 3.22 | 228 / 11.9 | 1.3 / 2.7 | 2.72 |
| SSE + JSON tree | 481,504 | 33,904 | 2 / 21 | 0.68 / 0.51 | 4.62 | 2.7 / 3.21 | 545 / 39.2 | 2.1 / 2.8 | 3.74 |
| Wire + Tokio | 655,136 | 207,536 | 3 / 25 | 2.96 / 0.56 | 4.08 | 2.72 / 3.32 | 256 / 53.9 | 28.1 / 32 | 2.33 |
| Tokio + Hickory¹ | 2,264,624 | — | 5 / 97 | 7.18 / 2.1 | 4.08 | 3.36 / 4.39 | 397 / 119.8 | 148.3 / 164 | 2.34 |
| reqwest HTTP | 1,828,656 | 1,381,056 | 4 / 80 | 8.23 / 0.82 | 4.36 | 2.81 / 3.44 | 356 / 93.5 | 253.6 / 320.3 | 2.94 |
| reqwest + native TLS | 2,005,664 | 1,558,064 | 4 / 95 | 6.61 / 0.7 | 4.16 | 2.83 / 3.45 | 408 / 96.6 | 2,342.6 / 3,240.9 | 2.67 |
| Blocking HTTP + native TLS | 609,568 | 161,968 | 4 / 33 | 0.98 / 0.55 | 4.42 | 2.77 / 3.46 | 242 / 12.5 | 2,143.6 / 2,893.4 | 2.71 |
| Hyper + native TLS | 1,072,976 | 625,376 | 8 / 49 | 1.4 / 1.1 | 4.4 | 2.79 / 3.41 | 301 / 80 | 2,880.2 / 4,042.3 | 3.15 |
| Hyper + ring | 2,228,944 | 1,781,344 | 7 / 50 | 13.51 / 1.76 | 8.05 | 2.8 / 3.42 | 446 / 141.9 | 2,037 / 3,325.7 | 3.62 |
| reqwest + AWS-LC | 4,697,856 | 4,250,256 | 4 / 103 | 8.44 / 0.87 | 5.37 | 2.98 / 3.59 | 523 / 168.7 | 1,576.6 / 2,327.4 | 3.37 |
| Hyper + native + DNS¹ | 2,612,688 | — | 10 / 116 | 18.21 / 2.53 | 4.19 | 3.41 / 4.74 | 606 / 151 | 2,518.1 / 3,209.9 | 55.35 |
| Hyper + ring + DNS | 3,785,024 | 3,337,424 | 8 / 118 | 10.04 / 3.11 | 5.4 | 2.83 / 3.56 | 591 / 207.9 | 1,847.4 / 2,205.3 | 2.86 |
| Hyper + AWS-LC + DNS | 5,195,760 | 4,748,160 | 8 / 122 | 24.56 / 2.77 | 4.6 | 2.98 / 3.58 | 585 / 216.9 | 1,214.7 / 1,311.9 | 2.63 |
| reqwest + AWS-LC + DNS | 6,471,680 | 6,024,080 | 5 / 139 | 15.27 / 2.72 | 5.49 | 3.07 / 3.67 | 668 / 234.6 | 1,569.1 / 1,688 | 3.07 |

### Windows x64

| Variant | Bytes | Δ vs control | Direct / total | Build / rebuild s | First ms | Warm ms | Calls / KiB | First text µs | Mean gap µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline CLI | 221,184 | — | 0 / 3 | 6.72 / 1.28 | 13.23 | 3.5 / 4.24 | — | — | — |
| Lab control | 254,976 | 0 | 0 / 3 | 2.62 / 1.36 | 7.61 | 3.48 / 4.21 | 69 / 2.9 | — | — |
| SSE only | 256,000 | 1,024 | 0 / 3 | 1.57 / 1.4 | 7.93 | 3.48 / 4.1 | 81 / 7.4 | — | — |
| Typed JSON only | 346,112 | 91,136 | 2 / 14 | 8.16 / 1.95 | 7.53 | 3.48 / 4.13 | 150 / 3.9 | 1.6 / 2.2 | 14.45 |
| SSE + typed JSON | 348,160 | 93,184 | 2 / 14 | 2.29 / 2.02 | 8.21 | 3.47 / 4.13 | 162 / 8.4 | 2.9 / 4.3 | 16.44 |
| SSE + JSON tree | 304,128 | 49,152 | 2 / 14 | 2.22 / 1.94 | 7.59 | 3.46 / 4.13 | 479 / 35.7 | 2.5 / 3.6 | 17.64 |
| Wire + Tokio | 493,056 | 238,080 | 3 / 18 | 8.85 / 2.21 | 7.86 | 3.69 / 4.38 | 182 / 65.7 | 24.6 / 27.8 | 16.1 |
| Tokio + Hickory¹ | 2,384,384 | — | 5 / 92 | 108.4 / 15.87 | 13.52 | 6.63 / 7.26 | 317 / 131.1 | 529.7 / 876.5 | 24.44 |
| reqwest HTTP | 1,802,240 | 1,547,264 | 4 / 75 | 46.45 / 2.92 | 8.49 | 4.02 / 4.9 | 285 / 105.7 | 429.3 / 485.4 | 16.47 |
| reqwest + native TLS | 2,035,712 | 1,780,736 | 4 / 81 | 28.09 / 2.89 | 8.63 | 4.63 / 5.38 | 363 / 131.9 | 6,520.6 / 7,001.7 | 17.07 |
| Blocking HTTP + native TLS | 413,184 | 158,208 | 4 / 17 | 2.7 / 2.28 | 8.37 | 4.44 / 5.17 | 189 / 31.1 | 6,062.1 / 6,678.2 | 17.17 |
| Hyper + native TLS | 943,616 | 688,640 | 8 / 33 | 6.37 / 5.83 | 8.56 | 4.59 / 5.43 | 244 / 114.4 | 7,348.4 / 14,680.5 | 16.97 |
| Hyper + ring | 2,315,264 | 2,060,288 | 7 / 44 | 48.72 / 6.27 | 11.11 | 5.01 / 5.89 | — | — | — |
| reqwest + AWS-LC | 4,430,336 | 4,175,360 | 4 / 95 | 54.45 / 3.15 | 8.54 | 4.31 / 5.12 | 449 / 179.8 | 6,061.2 / 6,986.9 | 17.26 |
| Hyper + native + DNS¹ | 2,744,320 | — | 10 / 104 | 139.88 / 18.13 | 10.81 | 7.4 / 8.23 | 537 / 186.7 | 8,536.3 / 12,988.3 | 42.71 |
| Hyper + ring + DNS | 4,110,848 | 3,855,872 | 8 / 113 | 50.96 / 14.84 | 10.42 | 5.01 / 5.9 | 472 / 215.7 | 5,598.4 / 16,294.9 | 15.16 |
| Hyper + AWS-LC + DNS | 5,030,912 | 4,775,936 | 8 / 116 | 161.78 / 14.65 | 9.08 | 4.08 / 4.74 | — | — | — |
| reqwest + AWS-LC + DNS | 6,546,944 | 6,291,968 | 5 / 135 | 90.63 / 11.43 | 11.03 | 6.04 / 7.19 | 583 / 245.3 | 6,509.3 / 10,089 | 16.66 |
