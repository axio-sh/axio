# Target architecture

**Status · Proposal.** This describes where Axio's architecture should go
to support the [product vision](vision.md) and the
[capability specification](capabilities/README.md). It is written
against main at `8723714`. [Architecture](architecture.md) remains the
record of what is implemented today. Each section says which decisions
should be made now, which can wait and what evidence would change them.

## Shape

One engine runs every conversation. Hosts present it. Everything a host
can do goes through one command and event protocol, so a feature built
for the terminal is also available to scripts, editors and future
graphical or remote clients. The [desktop source builds](../desktop/README.md)
already use the print / JSONL path for agent turns. The bundled pair
also uses a [private review protocol](architecture.md#desktop) for
per-action decisions and scoped session exports for history. These
interfaces can inform a future common protocol. They do not establish
a public RPC contract.

```text
             terminal       print / JSONL      RPC (stdio)      ACP (stdio)     later: socket, remote
                 │                │                 │                │                       │
                 └────────────────┴──── commands ───┴──── events ────┴───────────────────────┘
                                                    │
                                        ┌───────────┴───────────┐
                                        │        engine         │  sessions · turns · items · scopes
                                        │  (synchronous core)   │  planners · permission decisions
                                        └───────────┬───────────┘
                                                    │ requests and completions
                                        ┌───────────┴───────────┐
                                        │        runtime        │  transport · providers · tools
                                        │  (one I/O thread)     │  process door · sandbox · store
                                        └───────────────────────┘  MCP · extension processes
```

Dependencies point inward. The engine never depends on a host, a
transport, a terminal or an executor. Provider wire formats never reach
the renderer.

## Packages

| Package | Owns | Dependencies | When |
| --- | --- | --- | --- |
| `axio` (root) | Arguments, hosts (terminal, headless, RPC, ACP), signals, exit codes | Everything below | Exists |
| `crates/axio-term` | Inline renderer, keyboard and paste decoding, text width and layout. No dependency on the engine | Standard library and Unicode tables ([decision 17](decisions.md#17--terminal-text-tables-and-test-emulator)) | Developed alongside Stage 04 and wired in Stage 05 |
| `crates/axio-core` | Session, turn and item model; commands and events; cancellation scopes; turn step machine; pure planners for retry, compaction triggers, tool scheduling and permission evaluation; context projection from the session log | Standard library, plus `serde` derives for protocol and storage types | Exists; grows in Stage 04 |
| `crates/axio-wire` | Provider wire formats without I/O: request encoding, stream framing, event normalisation, error classification | `serde`, `serde_json` | `axio-openai` and `axio-anthropic` today, one per wire format; merged under this name, with one shared stream framer, once both have settled |
| `crates/axio-runtime` | The I/O thread and everything it owns: HTTP transport, credentials, model registry data, built-in tools, process door, sandbox launchers, session store, MCP client, extension processes | Runtime, HTTP and TLS stack ([decision 1](decisions.md#1--foundation-dependencies-and-size-budget)) | Stage 03, with the transport |

Five packages carry Axio through the first usable release. The renderer
is separate from the start so that it can be built and tested in
parallel against recorded fixtures. Rust module
privacy provides most boundaries inside a package. Extract a new package
only when a second consumer needs it or a dependency must be isolated:

- **Protocol types** become their own published package when an
  out-of-process client written in Rust (an extension kit, a desktop
  client) needs them without the engine.
- **Bindings** for other languages follow a real embedding consumer.

*Alternative considered.* A larger split (protocol, core, providers,
tools, sandbox, store, terminal, CLI, ACP) gives each area a single owner
from the start. It adds build and coordination cost before any of those
boundaries has a second consumer. Moving a module into a package later is
cheap when dependencies already point inward, so this is easy to revisit.

## Execution model

**Decision now.** It shapes every I/O interface and is expensive to
change later.

| Thread | Owns | Never does |
| --- | --- | --- |
| Main or UI | Terminal input and rendering in interactive mode; stdout writing in headless mode | Awaits network, disk or child processes |
| I/O | One current-thread asynchronous runtime, created on first use and kept for the process lifetime. HTTP, child process pipes, MCP connections, timers and the session store | Parses or renders large documents |
| CPU pool | Two to four workers for search, diffs, highlighting and large JSON | Holds work past a cancellation request or shutdown |
| Signal dispatcher | Ctrl+C, termination and hang-up delivery into the engine | Anything else |

- Local commands (help, version, status, listing sessions) construct no
  runtime, read no project files and open no connections.
- The engine's state machines and planners are synchronous and pure. The
  runtime feeds them completions and executes their requests. Retry,
  continuation, compaction and permission decisions are therefore testable
  without I/O or a clock.
- Communication between threads uses bounded channels. Backpressure
  flows from the slowest consumer to the provider read, as it does today
  with one admitted fragment.
- Tests run the runtime with a paused, controllable clock.

*Evidence that would change this.* The I/O thread exceeding half a core,
or event-to-flush latency exceeding budget, with sixteen concurrent child
process streams plus a model stream: move I/O to a small multi-threaded
runtime. Blocking I/O with one thread per operation was the previous
implementation's model. It cannot interrupt connection setup or
certificate verification, and it needs dozens of threads with parallel
tools and tool servers.

## Ownership and cancellation

**Decision now.** Retrofitting structured cancellation is the most
expensive change a codebase like this can face.

- Every unit of work belongs to a **scope**: process, session, turn,
  step, then tool call, child process, provider request or tool-server
  request. Each scope records its first terminal outcome. Later outcomes
  lose, as in today's Core turn.
- Closing a scope cancels its children, waits for them with a deadline,
  then terminates process groups (job objects on Windows). A missed
  deadline is reported, never ignored. Nothing is detached.
- One exception is explicit: a system name lookup that cannot be
  cancelled on some platforms. Its result is discarded on cancellation
  and its thread is joined, with a bounded wait, when the session closes.
- Every child process starts through one **process door** that applies
  the sandbox policy, environment, working directory, output limits and
  ownership. Every network request goes through one **network door**
  that applies deadlines, proxy and address policy.
- Temporary files belong to a scope and are removed when it closes,
  including on failure. Tests assert that runs leave nothing behind.

Today's `Turn`, `Cancel`, `StopToken` and `Registration` become the
scope primitive. Their first-winner rule, sticky cancellation and
wake registration carry forward unchanged.

## Commands and events

**Decision now.** This is the contract between the engine and every
host, and later a public protocol.

- **Model.** A session holds turns. A turn holds items: user message,
  assistant message, reasoning, tool call, tool result, approval request,
  question, file change, compaction, notice. Each item has a stable id.
- **Events are upserts keyed by item id**: started, delta, completed. A
  host can render, store or forward them without knowing every kind.
  Unknown item kinds are ignored with a visible placeholder.
- **Two completion signals.** A turn reports its outcome (completed,
  interrupted, failed with a class, refused). The session separately
  reports when no automatic work remains.
- **Prompt disposition.** Each submitted prompt is acknowledged as
  started, steered into the current turn or queued as a follow-up.
- **Commands** include prompt, steer, follow up, withdraw a queued
  message, cancel a turn or a single item, answer an approval or
  question, change model, effort or mode, fork, compact and close.
- **Requests from engine to host** cover approvals, questions and
  sign-in prompts. Every request has an id, can be withdrawn and accepts
  only the first valid answer.
- **Transports.** In process for the terminal and headless hosts. Line-
  delimited JSON on stdio for `axio rpc` and extension processes. The
  Agent Client Protocol is an adapter over the same events. A socket
  transport arrives with the optional background service.
- **Versioning.** The protocol carries a version. Decoders ignore
  unknown fields. Experimental methods require an explicit opt-in.

## Providers and models

**Decision now** for the layering. Individual providers can be added at
any time.

| Layer | Responsibility |
| --- | --- |
| Wire format | Encode a request, frame and decode a stream into normalised events, classify errors from status codes and structured error fields before falling back to message text |
| Provider | Endpoint, authentication, headers, rate-limit signals, known quirks, the models it serves |
| Model registry | Versioned catalogue data bundled with the binary: context and output limits, input kinds, reasoning levels, prices including cache reads and writes, compatibility flags. User overrides. Optional refresh, off by default, with a minimum-version gate |
| Router | Resolves the selected model. No silent fallback to another provider or model. A request configured to stay local stays local |

- **Normalised messages** keep content blocks with their origin
  (provider, wire format and model) and any opaque signatures. Switching
  models mid-session converts history explicitly: reasoning from another
  model is dropped, tool call ids are rewritten and missing results are
  filled with an explicit marker.
- **First wire formats.** OpenAI Responses (the existing codec),
  Anthropic Messages, Chat Completions-compatible endpoints (which covers
  local servers and most gateways) and Gemini.
- **Credentials.** Environment variables, native credential stores,
  private files and command helpers. [Storage defaults](capabilities/providers.md#prv-044--secure-credential-storage)
  depend on the platform and credential. The store takes a lock for every
  read-modify-write, so concurrent sessions never lose a refreshed token.
  Subscription sign-in is added only where the provider's terms permit
  third-party clients, and Axio always identifies itself as Axio.
- **Prompt caching.** The request prefix (system prompt, instructions,
  tool declarations) stays byte-stable. Context changes are appended as
  notes. Rarely used tools sit behind a search tool so the declaration
  list never changes mid-session. Each stored message keeps its encoded
  bytes so a request is assembled, not re-serialised.
- **Transport.** HTTP/1.1 driven directly over the I/O runtime, with
  server-sent events. Operating-system TLS on macOS and Windows. Linux
  TLS is chosen after a fresh-process measurement of the candidates. A
  bounded keep-alive pool per session. WebSocket and HTTP/2 wait for a
  provider that needs them.

## Tools

- **One registry** holds built-in tools, tool-server tools and extension
  tools. All pass through the same validation, permission gate, hooks,
  output budget and event reporting.
- **Scheduling.** Validate and gate calls in order. Run read-only calls
  in parallel. Serialise mutations per canonical path. Shell commands run
  sequentially unless declared read-only by policy. Cancelling one call
  stops only that call unless the turn is cancelled.
- **Output budgets.** Every result has line and byte caps with a head and
  tail, a hint on how to continue, and a spill to a session blob with a
  handle the model can read in ranges or search.
- **File changes** go through the change ledger: content hash before and
  after, atomic write through a temporary file and rename, refusal of
  symbolic and hard links where unsafe, and a stale-read guard so an edit
  only applies to the content the model last saw.
- **Edits.** Exact unique replacement is the baseline, with the closest
  current text returned on a miss. Patch and symbol-anchored formats are
  added per model when measured success justifies them. Tolerant matching
  never changes bytes outside the replaced range.
- **Shell.** Commands run through the process door with a default
  timeout, process-group cleanup, a captured login-shell environment
  reused until a startup file changes, optional pseudo-terminals, and
  background sessions that can be polled, written to and stopped.

## Permissions and containment

**Decision now** for the model. Platform implementations arrive in
stages.

Three independent axes:

1. **Containment** says what a running command can touch: read-only,
   workspace write or full access, with named profiles for paths and
   network. The same policy applies to Axio's own file tools.
2. **Approval policy** says when to ask: always, for anything outside
   the rules, or never.
3. **Rules** say what is allowed, asked or denied, by tool and argument
   pattern. Deny wins. Rules can carry examples that are checked when
   they load.

- **Escalate on denial.** Commands run contained first. When containment
  blocks one, Axio asks to rerun it with the specific extra authority.
- **Exact approvals.** An approval is bound to a hash of the action and
  the policy that judged it. A changed action needs a new answer.
- **Protected paths.** Version-control metadata, Axio's configuration and
  credential directories stay read-only or hidden inside writable roots.
- **Trust.** Project-supplied hooks, tool servers, extensions and
  settings beyond a small safe set need a recorded, path-scoped trust
  decision. Headless runs take explicit flags. A project's settings can
  narrow permissions but never widen them, and approval rules are stored
  in user settings, never in the repository.
- **Platforms.** macOS uses the system sandbox profile tool by absolute
  path. Linux uses Landlock and seccomp in the child, with bubblewrap as
  an optional stronger mode. Windows starts with job objects and
  approvals; a restricted-token sandbox is separate work. Where
  containment is unavailable, automatic modes fall back to asking.
- **Default.** Until containment ships, reads inside the workspace run
  without asking, and edits and commands ask. Once containment works on
  macOS and Linux, the default is contained automatic work inside the
  workspace with escalation on denial
  ([decision 6](decisions.md#6--default-approval-mode)).
- **Optional review.** A model-based review of risky actions can be added
  as an extra check. It never replaces containment.

## Sessions and persistence

**Decision now.** User data must stay readable across every later
version.

- **Source of truth.** One append-only log per session. Each record has a
  sequence number, a parent link (so sessions form trees) and a checksum.
  One writer holds a lock. Opening repairs a torn final record. A newer
  format opens read-only. Directories are private (0700) and files 0600,
  and symbolic links are not followed.
- **Records** cover items, prompt section changes, tool declaration
  changes, model and effort changes, usage, compaction checkpoints,
  context edits, file changes, approval decisions, labels, forks and
  interruption markers.
- **Blobs.** Tool outputs, attachments and kept file contents above
  64 KiB are content-addressed files referenced by handle. Resuming never
  loads them.
- **Durability.** Each completed step is committed before the next one
  starts. A tool call with no recorded result is reported on resume as
  possibly partly run. It is never rerun automatically.
- **Projection.** The model input is rebuilt from the active branch:
  latest compaction checkpoint, later records and context edits. The log
  therefore reproduces exactly what the model saw.
- **Index.** Session lists and search use a cache that can be deleted
  and rebuilt from the logs.
- **Location.** Settings, credentials, sessions and caches live in the
  platform's configuration, data and cache directories, and one
  environment variable moves them into a single directory. A project
  folder holds only shareable settings and untracked local overrides.
  Beta releases from an earlier, separate Axio codebase used `~/.axio`,
  `AXIO_HOME` and project `.axio/` folders with different formats. Axio
  never reads, writes or migrates them, and `axio doctor` reports them
  ([decision 8](decisions.md#8--data-location-and-earlier-data)). Axio
  never modifies files it did not write.
- **Readable without Axio.** Logs are line-delimited JSON with a
  documented schema, so standard tools can read them.

## Context

- **Instructions.** `AGENTS.md` files from the repository root to the
  working directory load at start. Nested files load when a tool first
  touches their folder. Each has a size cap, and Axio shows which loaded.
- **Skills** follow the open Agent Skills format: name and description in
  the prompt, body loaded on use.
- **Compaction** keeps user messages and final answers verbatim, carries
  an append-only ledger of rules, facts and decisions, and keeps every
  compacted item retrievable by the agent. It never splits a tool call
  from its result.
- **Inspection.** A context view shows what the next request contains,
  its size and cost, and why each item is present.

## Terminal host

**Decision now** for the rendering model.

- **Inline and scrollback-first.** Finished output is written once into
  the terminal's own scrollback. A small live region at the bottom holds
  the editor, activity and status. One full-screen view at most, such as
  a diff review or transcript browser, owns the alternate screen at a
  time and restores every mode it changed.
- **Own renderer.** A cell-grid differential renderer on the UI thread,
  with synchronized output and a stable-prefix cache for finished
  blocks. Autowrap is disabled only while the live region is drawn.
  Finished assistant prose is committed with autowrap on as rows
  wrapped between words at the width of the moment, so no word is
  split and list and quote marks stay beside every row; the terminal
  no longer reflows those rows. Tables are laid out at the width of the
  moment too. Code lines, prompts and tool output are committed as
  logical lines the terminal can reflow. After a resize settles, Axio
  redraws only the live region and never clears scrollback.
- **Own input decoding** on top of the existing interruptible stdio
  layer: kitty keyboard protocol, modifyOtherKeys, bracketed paste, focus
  and colour reports. Writes that the terminal has not accepted queue
  without blocking key handling.
- **Verification.** Golden frames through an in-process terminal
  emulator and recorded byte tapes, plus pseudo-terminal scripts on hosted
  runners.

*Evidence that would change this.* Windows console input costing more
than about two weeks: adopt a terminal library for input only. A
full-screen layout becoming the default: adopt a widget library in the
alternate screen.

## Extensions

Four tiers, cheapest first. Third-party code never runs inside the
engine.

| Tier | Examples | Mechanism |
| --- | --- | --- |
| Declarative | Skills, prompt templates, commands, agent definitions, themes, keybindings, status line templates | Files read on demand |
| Hooks | Before and after tool calls, prompt submission, turn end, session start and end, compaction | External commands with JSON on stdin and a JSON decision on stdout, following Axio's documented contract |
| Tool servers | Model Context Protocol over stdio and streamable HTTP | Connected lazily; schemas deferred behind tool search; trust required for project servers |
| Extension processes | Custom tools, commands, providers, event subscriptions, interface requests | The engine's own line-delimited JSON protocol, started on first use, contained like any child |

A **plugin bundle** (manifest plus any of the above) is the unit of
installation, from a git repository or a local folder. Installing runs
nothing. In-process scripting waits for a demonstrated need, and would
then use a small interpreter with CPU and memory limits behind an
optional feature.

## Orchestration

- **Subagents are sessions** on the same runtime with their own scope,
  model, effort and budget (steps, tokens, cost, wall time). Their
  authority is never more than their parent's.
- **Isolation** is chosen per task: shared workspace read-only, a git
  worktree, or a copy-on-write copy where the filesystem supports it.
- **Results** come back as structured reports with the diff, checks run,
  usage and unresolved questions.
- **Background and scheduled work** needs the optional background service
  below. Nothing runs in the background by default.

## Background service and remote clients

**Can wait.** An optional `axio serve` process will host sessions for
desktop, editor, paired-device and scheduled clients over a socket. It
starts only when asked, never stops a service it did not start, and the
in-process path keeps working without it. The protocol and session store
above are designed so this needs no second engine.

## Configuration

- Layers from lowest to highest: built-in defaults, user settings,
  project settings (only keys that are safe to share, and only after
  trust), local untracked overrides, environment variables, command-line
  flags.
- One schema drives validation, error messages with the closest valid
  key, generated reference documentation and completions.
- Writes take a lock, write a temporary file and rename it, and refuse
  files that do not parse rather than overwrite them.

## Diagnostics

- `axio doctor` checks installation, configuration, credentials (without
  printing them), sandbox availability, tool servers and terminal
  capabilities, with a fix for each finding.
- An opt-in local trace records timings per turn and step for
  performance reports. Diagnostics redact credentials and prompt content.
- Axio sends no telemetry.

## Distribution

One executable per platform. Helpers that must run as separate processes,
such as a sandbox launcher, are the same executable started under another
name. Installers and the updater verify a signature from a key that is
independent of the download host. `ax` is installed as a second name for
the same executable. Installers replace the executables earlier releases
put in Cargo's bin directory, with migration notes; development builds
never do ([decision 15](decisions.md#15--earlier-executables)). macOS
and Linux are tier 1. Windows is tier 1 for headless use and tier 2 for
the interactive terminal until its Stage 05 suite passes
([decision 12](decisions.md#12--platform-tiers)).

## Decisions

The owner's recorded decisions, including the data location, are in
[decisions](decisions.md).

| Make now | Can wait, behind one module |
| --- | --- |
| Execution model and threads | TLS backend per platform |
| Scopes, process door and cleanup rules | Resolver implementation |
| Command and event protocol shape | HTTP/2 and WebSocket |
| Session log format and durability contract | Highlighter and diff algorithm |
| Data location and treatment of earlier releases' data | Rules language beyond patterns |
| Provider layering and message model | Fuzzy matcher |
| Permission axes and approval binding | Search index storage |
| Inline rendering model | In-process scripting |
| Extension tiers and trust | Windows restricted-token sandbox |
| Package dependency direction | Background service |

## Migration from today

1. `axio-core` keeps its turn primitive and gains scopes, items and the
   step machine. The demo provider becomes a scripted test provider that
   can return text and tool calls.
2. `axio-openai` becomes the first module of `axio-wire`.
3. The interruptible stdio layer stays as the headless host's input and
   output and becomes the base of the terminal host.
4. `axio-runtime` arrives with the transport and the first tool.
5. The `demo` command is removed when `axio ask` runs a real turn.

## Main risks

- **Boundary between the synchronous engine and the runtime.** A
  careless interface can leak executor types into the engine. Keep
  requests and completions as plain data.
- **Inline rendering on every terminal.** Multiplexers, Windows consoles
  and slow links behave differently. Byte tapes and pseudo-terminal
  scripts must cover them before the renderer is called done.
- **Containment on Linux and Windows.** User-namespace restrictions,
  older kernels and Windows token work can delay safe automatic modes.
  Asking remains the fallback.
- **Size.** The full interactive agent needs a budget near 5 to 8 MiB.
  Every dependency is recorded in the size ledger with its measured
  increment.
- **Protocol stability.** Publishing the protocol too early freezes
  mistakes. Keep it versioned and experimental until two hosts and one
  external client use it.
