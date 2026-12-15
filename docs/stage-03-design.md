# Stage 03 proposal · One cancellable provider turn

> Historical proposal. See the [completed stages](roadmap.md#completed)
> and [current architecture](architecture.md) for what was implemented.

**Decision requested** · Approve the offline interruption work first. Keep
network dependencies, credentials, paid requests and live acceptance behind
separate decisions. This is a proposal against [main at e58f5b0](https://github.com/axio-sh/axio/commit/e58f5b0aee023b8b3f91299a0b7d0fe418f500cd).
No provider implementation is included.

| Decision | Recommendation |
| --- | --- |
| Next PR | Fix interruption during input and backpressured output using offline fixtures |
| First provider | One text-only OpenAI Responses turn, pending approval |
| Ownership | CLI for stdio and signals, dependency-free Core for outcome and wake, one private adapter for HTTPS and decoding |
| Main risk | A cancelled task can leave a blocked syscall, resolver, runtime or output writer alive |
| Performance priority | Protect the local command path. Measure Windows process teardown and macOS linkage before tuning Core |
| Out of scope | Live calls, dependencies, tools, persistence and changes to release profiles without further approval |

## Outcome and scope

One explicit command reads one bounded prompt, streams useful text as it
arrives, reports one terminal outcome and releases all per-turn resources.
Help, version, invalid arguments and deterministic fixtures need no account,
network, config discovery or transport initialisation. Keep the existing
65,536-byte UTF-8 first-line contract, LF/CRLF and EOF rules, whitespace
validation, stdout for results, stderr for diagnostics and exits 0/1/2/130.
Keep the demo until the real turn is accepted. Retire its public command
then, preserving the provider in tests. No workspace reads, tools, history,
background agent, model discovery or automatic retries in this stage.

**Proposed interface** · `axio ask --model <approved-id>` with the prompt on
stdin. Require an explicit model in the first version. Reject unsupported
options locally. A provider-enabled build must reach all local commands
without asking for a key. A build lacking network support fails locally
and clearly on `ask`. Do not send user content during development or CI.

## What the hosted evidence changes

[PR #5](https://github.com/axio-sh/axio/pull/5) went ready at 21:36:11 UTC
on 12 December 2026 and merged at 21:36:18. Its squash tree matched the
reviewed head. [Main CI](https://github.com/axio-sh/axio/actions/runs/49029306892)
finished at 21:37:04, 53 seconds from readiness through successful checks.
Each job queued for 2 s. Linux, macOS and Windows took 22, 16 and 41 s on
attempt 1. All passed 25 Rust tests, with 12 Python tests on Linux.

The [separate diagnostic](https://github.com/axio-sh/axio/actions/runs/49029549522)
ran on [793d1d9](https://github.com/axio-sh/axio/commit/793d1d9331251c37c921ffeccf86f53b1d586476)
using Rust 1.98.1 (48a229cea), release builds and locked inputs. Both jobs
queued for 2 s on attempt 1. Windows ran for 165 s, macOS for 22 s.
Ordinary checks were skipped on this manual dispatch. No sample was rejected
and the fixture temporary directories were empty. The experimental code
stays off main. For the [archived runtime diagnostic](performance.md#recover-a-historical-benchmark),
the historical workflow took the full commit above as `diagnostic_sha`.

### Windows · Measure the exit path before changing Core

[Windows x64, win25-vs2026 20261207.335.1](https://github.com/axio-sh/axio/actions/runs/49029549522/job/150810017454).
The [probe](https://github.com/axio-sh/axio/blob/793d1d9331251c37c921ffeccf86f53b1d586476/src/interrupt/performance/windows_latency.rs)
alternated 30 pilot and 200 warm pairs. Each child had a fresh console,
the same handler, real Core and a synthetic indefinitely waiting provider.
After the parent read the exact seven bytes and readiness marker, the
trigger either verified sole console occupancy and sent Ctrl+C or called
the weak cancellation handle directly. Both required provider drop, exact
interruption diagnostic, no suffix and exit 130. The timestamped adapter
mirrors the CLI around Core. The synthetic provider's destructor writes a
marker and does no network cleanup.

| Interval, milliseconds | Native median | Native p95 | Direct median | Direct p95 |
| --- | ---: | ---: | ---: | ---: |
| Trigger pipe through request, excluded | 0.171 | 0.346 | 0.138 | 0.246 |
| Native request to handler callback | 0.387 | 2.001 | — | — |
| Callback or direct request to wait return | 0.011 | 0.013 | 0.073 | 0.088 |
| Provider drop including marker | 0.005 | 0.007 | 0.004 | 0.005 |
| Outcome, report and trigger join | 0.009 | 0.013 | 0.010 | 0.018 |
| Final child marker to observed exit | 10.473 | 14.549 | 10.049 | 13.661 |
| Remaining observer work through reap | 0.078 | 0.107 | 0.078 | 0.111 |
| Request through reap | 11.372 | 15.310 | 10.286 | 13.998 |

The child and parent used [QPC](https://learn.microsoft.com/en-us/windows/win32/sysinfo/acquiring-high-resolution-time-stamps)
at 10 MHz. Allow one tick of cross-thread ambiguity. A separate reader
drained the pipes while the parent [blocked on the process handle](https://learn.microsoft.com/en-us/windows/win32/procthread/terminating-a-process).
The exit interval is an **upper bound** including the last timing write,
test-process exit and rescheduling of the parent. Observer time after that
boundary covers joining the reader, the final exit check, watchdog shutdown
and wait. Readiness immediately precedes the condition wait. It does not
prove a thread was already parked.

Native totals ranged from 2.59 to 49.28 ms. 133/200 exceeded 10 ms, as did
111/200 direct controls. The paired native-minus-direct median was 0.981 ms.
In the ten slowest native trials, the mean total was 26.17 ms, including
19.05 ms in the exit interval and 6.63 ms in delivery. These are components
of the same trials. Percentiles cannot be added. Native pilot p95 was
53.66 ms. The [earlier 43.24 ms p95](performance.md) used a different
observer. The difference is not evidence of a speedup.

**Decision** · Preserve the condition variable. Measure cancellation to
last provider resource release as well as process reap. Next, use a minimal
child with the same console and immediate exit as a teardown control if
the 10 ms target still fails. Keep end-to-end reap as the target.

### macOS · Stripping did not close the launch gap

[macOS arm64, macos26 20261207.0551.1](https://github.com/axio-sh/axio/actions/runs/49029549522/job/150810017209).
Same image version as the original run. Rotate order within four-build
blocks, reverse direction, time direct spawn to first pipe byte, verify
identical version output, empty stderr and status 0. Each cell had one
first launch, 30 pilots and 200 warm observations. The first launch is
not cache-controlled. Values below are warm median / nearest-rank p95.

| Source | Default release, ms | Strip symbols, ms | Default → stripped bytes |
| --- | ---: | ---: | ---: |
| Setup a82741d | 1.615 / 1.983 | 1.623 / 2.019 | 435,408 → 342,304 |
| Runtime 6f3f403 | 2.743 / 3.494 | 2.774 / 3.437 | 509,872 → 395,984 |

Runtime was slower in all 200 matched default blocks and all 200 stripped
blocks. Median paired gaps were 1.070 and 1.120 ms. Stripping the runtime
changed its paired median by −0.005 ms, with 99/200 changes positive.
`otool -L` showed libSystem in setup and additional Foundation, libobjc and
libiconv linkage in runtime. Version bypasses handler installation. The
comparison cannot assign causality to a library.

**Decision** · Preserve the release profile. Before accepting network
dependencies, repeat the same command on the actual provider-enabled binary
and inspect the linked images. A useful control varies signal-adapter
linkage alone with identical version code, flags, signing and output.
No conclusion about other architectures or terminal rendering follows.

## Provider decision

Start with **OpenAI Responses over HTTPS and server-sent events** for one
text turn. Its [typed stream](https://developers.openai.com/api/docs/guides/streaming-responses)
distinguishes incremental text from response-level success and failure.
The [event reference](https://developers.openai.com/api/reference/resources/responses/streaming-events)
also gives us identifiers for future structured output. This is a choice
about protocol fit. No provider was timed, ranked for coding quality or
contacted with a prompt.

[Anthropic Messages](https://platform.claude.com/docs/en/build-with-claude/streaming)
is a good second test of the boundary. It has ordered content blocks, text
and partial tool JSON, message deltas and a final message stop. It would
exercise a different mapping of usage and content lifetimes. Implement one
adapter first. A local model would add model distribution, server lifecycle
and hardware variance to the first acceptance test. Defer that decision.

Use the fixed Responses origin and path, one POST, streaming enabled,
`store: false`, one approved model and a bounded output limit. No previous
response, file attachments, background mode, tools, redirects, automatic
retries or streaming reconnects. A lost connection can leave the remote
outcome and cost unknown. Local cancellation ends local ownership and
closes the transport. It cannot guarantee remote cancellation or a refund.
[Storage controls](https://developers.openai.com/api/docs/guides/your-data)
still allow other retention such as abuse monitoring. Require explicit
approval for the model, account, credential source, exact synthetic
payload and maximum spend before a live turn. Never put a secret in
arguments, fixtures, logs or workflow configuration.

## Boundaries and data flow

| Owner | Responsibilities | Keep outside |
| --- | --- | --- |
| Root `axio` | Parse commands, select approved model, validate bounded stdin, own Ctrl+C, adapt terminal and pipes, present text and safe diagnostics, assign exit status | HTTP details, raw response bodies, protocol-specific tool handling |
| `crates/axio-core` | Dependency-free turn, borrowed text, fallible synchronous consumer, one terminal outcome, cancellation registration and wake | CLI, sockets, credentials, async runtime, provider SDKs, queues |
| Proposed private `crates/axio-openai` | One typed request, HTTP client, incremental SSE decoder, event-state validation, safe error categories, usage mapping | Global settings, direct printing, tool execution, transcript persistence |
| Adapter tests and CLI fixtures | Scripted byte streams, gated loopback peer, transport shutdown witnesses, isolated signal children, aggregate measurements | Production switches, public listeners, external services |

Keep resolver 3, one lockfile and Rust 1.98.1. The root composes Core and
the adapter. The adapter depends on Core. Keep HTTP and wire decoding as
private modules in that crate. Extract a shared protocol or transport only
when a second implementation has the same requirement.

1. Resolve arguments before creating a runtime. For a turn, construct
   state and arm the dispatcher before the first stdin read. Keep the
   current prompt cap, never read a project automatically, validate before
   initialising a network client, and send nothing on invalid input.
2. Pass the validated borrowed prompt into the existing synchronous
   provider closure. A concrete adapter owns the model selection and
   request configuration. It drives one current-thread I/O loop and emits
   borrowed fragments through `Stream::text`. Keep the consumer synchronous
   and fallible. No thread per event, speculative second request, token
   queue or retained transcript.
3. Do not read the next body chunk while an admitted fragment is pending.
   Account for HTTP, TLS and kernel buffering separately. Bound each
   decoder allocation before extending it. Deliver each validated text
   delta once and acknowledge only after successful write and flush.
4. Keep the first terminal result under the existing mutex. The adapter
   validates the response terminal event, drops the body and connection,
   shuts down its owned runtime and returns. Core accepts success only
   after provider return and all output succeeds. A prior cancellation
   or output failure still wins. Attach optional usage to the adapter's
   return record only after Core accepts completion. Do not enlarge the
   public Core API solely to expose vendor fields.

### Wire and evolution policy

| Capability | First turn | Extension point |
| --- | --- | --- |
| Model choice | One explicit approved identifier and checked capabilities. No model-list request | Add a second record only when its request shape is tested. A model name alone does not imply feature support |
| Streaming | Frame complete UTF-8 events incrementally. Route output text deltas in wire order | Carry item and part identifiers within the adapter. Introduce a typed Core event only when another consumer needs it |
| Reasoning | Request no summaries by default. Discard private reasoning payloads. Preserve optional reported token counts | A requested, supported [reasoning summary](https://developers.openai.com/api/docs/guides/reasoning) needs a distinct visible event and policy |
| Tools | Advertise none. Unexpected action items fail closed. Execute nothing | Accumulate bounded [argument deltas](https://developers.openai.com/api/docs/guides/function-calling) by item ID, validate complete arguments and bind the call ID only after finalisation. Stage 04 owns approval and execution |
| Caching | No local response cache or stored conversation. Keep stable request material ordered consistently | Observe [provider cache reads and writes](https://developers.openai.com/api/docs/guides/prompt-caching) when reported. Evaluate only with controlled repeat workloads |
| Usage | Optional final input, output, total, cache details and reasoning counts. Missing stays unknown. Use checked counters | Preserve vendor semantics. Never add cached input or reasoning subsets twice. Keep pricing, requests and per-turn totals separate |

Use [SSE framing](https://html.spec.whatwg.org/multipage/server-sent-events.html)
across arbitrary HTTP chunks. Handle an initial BOM, LF, CRLF, CR including
split delimiters, UTF-8 split across reads, comments, joined data lines
and multiple events per read. An empty line completes an event. Reject
invalid UTF-8, malformed required JSON, inconsistent item references,
out-of-order known events and unknown semantic content. Reject duplicate
item declarations and repeated sequence numbers. Multiple ordered deltas
for the same output and part indexes are valid. Ignore documented
keepalives and unrelated additive fields. No rendering from partial JSON.
Never replay the final full text after emitting deltas.

Require a successful HTTP response with the expected stream type, one
matching response identity, meaningful text and an explicit
`response.completed` with successful status. A part's done event is
insufficient. Distinguish refusal, incomplete response, provider failure,
transport failure, protocol failure and early EOF. Preserve any flushed
prefix, return a safe diagnostic and exit 1 for an unsuccessful turn.
Treat a refusal as its own reported outcome, never as an executable
instruction. Drop the body at the validated terminal event. Do not require
the peer to close a keep-alive connection. Avoid echoing raw server data
or terminal control sequences in diagnostics.

## Cancellation and ownership

**One race to decide the result.** Keep the existing condition variable
for the offline path. Add a single scoped wake registration available to
the turn or active stream. Check state and register under the same mutex.
If already stopped, return immediately. A winning stop takes the wake
handle under the lock and signals it after unlocking. A guard removes
only its own registration on normal return, error or unwind. An old wake
may be harmlessly late and must never target a recycled handle or another
turn. The [single process dispatcher](https://docs.rs/ctrlc/latest/ctrlc/)
keeps weak turn ownership. No I/O, user callbacks or joins under the
outcome lock.

Before moving the turn into the provider, the CLI obtains one weak,
observe-only stop handle from the turn. Pass a clone to the input reader
and capture another in the output closure. The dispatcher alone receives
the cancellation capability. Register a wake target for one operation at
a time. A repoll replaces a changed waker under the lock. Each guard has
an identity, so dropping an older guard cannot clear a newer registration.
The weak handle treats an expired turn as stopped.

Make rejection before provider entry participate in the same first-winner
decision. A consuming rejection operation on the turn records a generic
input failure if still open and returns the actual winner. Keep the
specific diagnostic and exit code in the CLI. Invalid input winning first
returns 2, a read failure returns 1 and cancellation winning first returns
130. No provider runs in any of these cases. Use bounded, best-effort
diagnostics on every exit, even registration failure. Never rely on a
second interrupt to unblock reporting after a terminal result.

| Phase | Required action on cancellation | Evidence before acceptance |
| --- | --- | --- |
| Empty or partial stdin | Arm before reading. Wake the actual read, discard incomplete bytes and return 130. Before successful registration native behaviour remains | Keep writer open without LF or EOF. Interrupt on a separate control path. No client or request created |
| DNS, connect, TLS, request send, wait for headers | Race the whole pending operation against sticky stop and an absolute deadline. Drop request and connection on stop | Gate each phase independently. No final byte, timeout or peer close needed to progress. Account for resolver and verifier work |
| Silent body or half frame | Race every pending chunk read. Check state between coalesced events and bounded decode steps. Drop partial frame and never wait for a delimiter | Stall mid-UTF-8, CRLF, field, JSON and after a flushed prefix. Disconnect the peer before releasing its gate |
| Full or closed output | Stop admission, wake the writer and unwind the provider. Preserve only accepted bytes. A broken pipe that wins first returns 1 quietly | Reader stays open and never drains until the process has stopped. Test stdout and stderr independently |
| Finish racing Ctrl+C | First recorded terminal result wins. Stop is idempotent. Cancellation prevents any subsequent admission | Force both orderings, repeated interrupts, output errors, provider panic and stale handles with barriers |

Use a scoped stop future holding a standard-library waker for each async
wait. Drop that registration before writing to the synchronous sink. The
sink must register its own wake and recheck sticky state before entry.
This closes the handoff race. Dropping a future cannot interrupt arbitrary
blocking work on its executor. [Tokio selection](https://docs.rs/tokio/latest/tokio/macro.select.html)
and [runtime shutdown](https://docs.rs/tokio/latest/tokio/runtime/struct.Runtime.html)
make this an explicit test obligation.

**Stdio design spike first.** Use raw, bounded operations on the calling
thread. Keep owned wake resources alive until the last signal completes.
Avoid an implicit flush during process shutdown. On cancellation attempt
only a nonblocking diagnostic, allowing silence on a full stderr. Keep
the ordinary interruption message when stderr drains. Bound failure
diagnostics too. Do not place an uncancellable call in a background pool.
[Tokio stdin](https://docs.rs/tokio/latest/tokio/io/fn.stdin.html) explicitly
uses an uncancellable blocking read.

- **Unix.** Wait on input or output readiness and a private wake pipe.
  Give wake priority, handle EINTR, short operations and EAGAIN, and cap
  pipe writes at the descriptor's atomic-write limit. Use nonblocking
  mode only on independently owned descriptions. [Duplicates share
  status flags](https://man7.org/linux/man-pages/man2/dup.2.html) and
  [readiness alone](https://man7.org/linux/man-pages/man2/poll.2.html)
  cannot guarantee a write never blocks. Test simultaneous readers and
  writers. Never leave a caller's descriptor flags or terminal mode changed.
- **Windows.** Distinguish console, synchronous redirected and overlapped
  handles. For owned overlapped I/O wait on operation completion plus a
  stop event, cancel the exact operation, then await completion before
  releasing the buffer. For inherited synchronous pipes prototype a single
  active operation with an owned thread handle and generation number.
  Recheck stop before entering the call. On stop request synchronous
  cancellation and close the pre-entry race with acknowledgement and
  reissue only while that same cancelled operation remains active. The
  issuing thread must acknowledge completion and cannot enter another
  syscall until the cancelling side acknowledges that no more attempts
  can be in flight. Test cancellation on both sides of syscall entry
  and immediately after completion, including entry to the next write.
  [Windows cancellation is best effort](https://learn.microsoft.com/en-us/windows/win32/fileio/canceling-pending-i-o-operations).
  No idle polling and no cancellation of unrelated calls.
- **Fallback decision.** Test the support matrix before enabling transport.
  Where a blocking inherited handle cannot be interrupted safely, reject
  that unsupported mode before sending anything. If normal terminals or
  anonymous pipes fail, block live integration. Evaluate one owned stdio
  helper with bounded acknowledged IPC and kill-and-reap containment only
  after reviewing the launch and memory cost. Never detach a writer or
  count an emergency watchdog kill as successful cancellation.

Accepted bytes cannot be recalled. Preserve that limit even after the
blocked-writer work. Keep separate timestamps for cancellation request,
provider resource release, last admitted byte, process exit observation
and reap. A stalled provider with a draining reader and a blocked sink
are separate workloads.

## Dependencies to evaluate, pending approval

Start with the standard library for state, wake registration, synthetic
peers and incremental SSE byte framing. Keep `ctrlc` 3.5.4 as the existing
CLI dependency. Moving `libc` or `windows-sys` from dev-only to runtime,
or adding any native dependency, needs explicit approval. The first
test-only prototypes can use the existing dev dependencies.

| Candidate | Proposed use | Cost and decision rule |
| --- | --- | --- |
| Serde and serde_json | Typed request and selective [decoding from a slice](https://docs.rs/serde_json/latest/serde_json/fn.from_slice.html) in the adapter | Derives add build work. Borrow where valid, allocate only for escaped strings and bounded request data. Ignore duplicate full response text without building a JSON tree |
| Tokio 1, current-thread runtime | Enable only runtime, network, time and the selection machinery needed. Construct on a validated provider path | Reactor, timers and transitive dependencies have a fixed cost. Check actual feature unification, worker counts and shutdown. Keep Core synchronous |
| reqwest 0.13 candidate, default features off | Start with HTTP/1.1, `rustls`, `hickory-dns` and [incremental response chunks](https://docs.rs/reqwest/0.13.5/reqwest/struct.Response.html#method.chunk). No SDK, compression, cookies, HTTP/2 or extra stream utilities initially | The [feature graph](https://docs.rs/crate/reqwest/0.13.5/features) includes TLS, crypto and resolver costs. Measure final linked bytes and transitive features. Require explicit native-build approval |
| Lower-level Hyper HTTP/1 client | Fallback only if request ownership, buffer bounds or size fail | More code to own connection driving, DNS, TLS and cleanup. Require a measured win or a demonstrated correctness need |
| Blocking client, external command or provider SDK | Defer | A blocking call needs its own interrupt mechanism. A child adds IPC, launch and reaping. An SDK adds provider surface beyond the single request. No comparative speed claim |

Use the [client builder](https://docs.rs/reqwest/0.13.5/reqwest/struct.ClientBuilder.html)
to disable proxies, redirects, idle pooling and [protocol retries](https://docs.rs/reqwest/latest/reqwest/retry/fn.never.html).
Keep certificate and hostname verification on. The [TLS backend](https://docs.rs/reqwest/latest/reqwest/tls/index.html)
may include AWS-LC and platform verification. Compare native TLS only if
the first build fails the cost or portability review. Native TLS shifts
dependencies to the OS on Windows and macOS and OpenSSL on Linux.

The default resolver can use a blocking thread pool. Evaluate the
[async resolver](https://docs.rs/reqwest/latest/reqwest/struct.ClientBuilder.html#method.hickory_dns)
with system settings and a deterministic local test override. Never silently
fall back to a public resolver. Inspect resolver configuration, trust-store
loading and certificate verification for blocking work on all three OSes.
A current-thread scheduler alone does not establish cancellation. Reject
a candidate that leaks work, needs unbounded shutdown or cannot satisfy
the supported network policy. Pin exact versions in the existing lockfile
after approval and review the resulting dependency and licence diff.

## Budgets and evidence

All [existing targets](performance.md) remain in force. Apply them to the
actual provider-enabled artifact as well as the offline control. Keep the
offline evidence if the provider build misses. A missed goal requires a
reported explanation and a decision on the trade-off. Integrity, bounded
memory, cancellation correctness and cleanup remain mandatory.

| Measurement | Starting | Stretch |
| --- | ---: | ---: |
| Linux and macOS launch to first output p95 | 20 ms | 2 ms |
| Windows launch to first output p95 | 50 ms | 5 ms |
| First useful event to completed flush p95 | 5 ms | 0.1 ms |
| Signal to reaped process during silent wait p95 | 100 ms | 10 ms |
| CPU during 30 s of silence, one logical core | < 1% | < 0.1% |
| Peak resident memory or working set | 16 MiB | 4 MiB |
| Stripped release executable | 5 MiB | 512 KiB |
| Retained growth across 100 turns | 1 MiB | 64 KiB |
| Leftover children, listeners and temporary files | 0 | 0 |
| Routine CI execution per platform | 120 s | 45 s |

**New proposed safety bounds, subject to review.** One active request,
one decoder and at most one admitted output fragment. No application
backlog. Cap encoded requests at 512 KiB, complete SSE events including
all joined lines at 256 KiB, response body at 4 MiB, cumulative visible
output at 256 KiB and generated tokens at 1,024. Limit a line before
appending it and apply byte limits to ignored events too. Count actual
bytes independent of HTTP length headers. Use checked addition. Reject
oversize input or terminal snapshots explicitly, with no silent truncation.
These limits are starting design choices. Validate against synthetic worst
cases and review the client's separate header, chunk and TLS allocations.

Propose a 10 s connect budget, 30 s without meaningful protocol progress
and an absolute 120 s turn deadline starting after input. Heartbeats and
unfinished bytes cannot extend either progress or absolute limits.
Include output in the absolute deadline. Pass the remaining budget to
every native wait. A timer on the current-thread executor cannot run
while the sink blocks. For synchronous Windows I/O an independent
deadline source must use the same operation and acknowledgement protocol
as interruption. Include its ownership, shutdown and CPU cost in the
prototype. Check the deadline between decoder steps as well.
Timeout is an operation failure unless cancellation already won. These
limits bound failure. They do not implement cancellation. Test deadlines
with a controlled clock. Never wait two minutes in routine CI.

**New proposed local latency goals.** On a warmed fixture serving a
prebuilt event, target ≤1 ms p95 from complete event bytes to text
admission and ≤5 ms p95 from recorded cancellation to release of local
provider resources. Keep the original event-to-flush clock at the
provider's first useful event and include a second full decode-to-flush
metric so moving a boundary cannot hide work. Record fresh-process
launch to received prefix, request preparation, fixture response delay,
terminal-to-reap and blocked-output cancellation separately. Set no
model-latency claim from a local fixture.

**Measurement protocol.** Use one manual workflow on the existing hosted
matrix. Compare fixed base and candidate SHAs under the same harness.
The Stage 02.1 runner intentionally rejects changes to pinned runtime
inputs. Version its comparison path explicitly for Stage 03 and preserve
the historical replay. Record checked-out SHAs, image, architecture,
date, compiler, flags, build modes, feature trees, run link and attempt.
Use isolated locked release builds. Compare four increments where practical
on the same job — baseline, interruptible stdio, wire codec and complete
provider-enabled binary. Exercise real code in each build so dead-code
elimination cannot turn an unused dependency into a claimed zero cost.

- Compare first use, 30 pilots and at least 200 interleaved warm samples
  per fast workload. Keep 30 real delayed demos, three 30 s idle windows
  and three warmed 100-turn sequences. Include the whole client and
  transport in an additional retained-growth run. Record peak per process
  and concurrent totals if a helper is ever introduced.
- Report median, nearest-rank p95, range, IQR, paired differences, failures,
  exclusions and clock precision. Retain slow observations. Show small
  sets individually. Repeat on another comparable runner before generalising.
  Keep network, generated-token time and local handling separate.
- Record raw and symbol-stripped executable bytes, linked images, new
  direct and transitive packages, native tools, build and CI time, peak
  and current memory, threads, handles and idle CPU. Keep job queue,
  execution, retries, manual experiment cost and delivery time distinct.
  Raw samples remain ephemeral.
- Treat 1,000× faster, 100× smaller and 10× lower memory as falsifiable
  workload questions. First try to remove work entirely — zero requests on
  invalid input, no config or transport on local commands, no transcript
  rebuild, no whole-body buffering and no speculative tools. Measure
  end-to-end absolute changes and uncertainty. Claim a ratio only with
  matching nonzero denominators above counter resolution. A zero counter
  delta is not proof of zero consumption.

## Implementation order and acceptance

Each proposed change needs its own scope approval. Start with a focused
issue and a short-lived branch from verified main. Show failing examples
on a draft first. Use hosted workspace formatting, lint and tests on all
three platforms for the exact revision. Keep large trials opt-in.

1. **Prove interruption before opening the network.** First PR candidate
   `fix(cli): interrupt blocked input and output`.
   Establish deterministic empty and partial input, full stdout, full
   stderr, closed-reader and simultaneous-completion fixtures. Use a
   separate control channel from stdin, positive child PIDs on Unix and
   verified fresh single-occupant consoles on Windows. Prove actual
   backpressure without sleeping. The parent must observe exit 130 before
   draining, closing or sending more bytes. Require the existing 0/1/2
   paths too. Follow the failing tests with the smallest approved CLI and
   Core wake change. Split by platform if native dependencies need review.
2. **Prove the adapter contract offline.** Review parser dependencies first.
   Replay hand-authored response events at every byte split, including
   one-byte chunks, split Unicode, multiline events, successive deltas
   sharing both indexes, refusal, truncated
   success, duplicate data, malformed JSON, unknown actions, missing
   usage and exact size limits. Verify streaming before completion and
   one terminal result under competing failures. No model or API key.
3. **Cost the transport, then prove teardown.** After dependency approval,
   compare the locked candidate against the previous increment. Use an
   in-memory scripted resolver and private ephemeral loopback peers. Gate
   resolution, connect, handshake, upload, headers, partial events and
   post-prefix silence. Verify EOF or connection close, dropped bodies,
   joined workers, closed listeners and no residual temp entries on every
   path, including panic and timeout. No external DNS or model traffic.
   Do not disable TLS verification in the shipping adapter.
4. **Wire one explicit command, still offline in CI.** Inject the synthetic
   transport at the test boundary. Keep the production endpoint fixed.
   Verify exact stdout/stderr, no accidental sends, one request, bounded
   memory under a slow sink, and failure after partial output. Check the
   final provider-enabled binary against every budget in a separate run.
   Record any unmet goal and proposed remediation for review.
5. **Live acceptance only by separate approval.** Confirm one model,
   credential source, storage policy, request cap, spend ceiling and
   synthetic prompt. One manual, supervised turn with no tools, retry or
   automatic fallback. Check the first visible fragment, final result,
   usage and resource cleanup without saving prompts, responses or keys.
   An unavailable account, uncertain send or interrupted request is not
   a successful acceptance. Stop for review before any repeat, release,
   tool work or production change.

**Decision now** · Authorise only the first offline scope if the design
is accepted. Resolve the normal pipe and console support matrix before
shipping a transport. Provider choice, dependency adoption and a live
request are distinct decisions.
