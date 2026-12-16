# Roadmap

## Current position

[`v0.1.0-alpha.1`](https://github.com/umbral-au/axio/releases/tag/v0.1.0-alpha.1)
is published as an unsigned prerelease from `581fc33`
([first alpha](alpha.md)). Stage 07 is
[accepted](#07--first-usable) on the evidence
[decision 28](decisions.md#28--stage-07-acceptance-and-the-unsigned-alpha)
sets out: 11 of 11 passing first-usable live runs, every past fix
passing live on three models and the release rehearsal on the release
commit.

| Work | Implemented | Still open |
| --- | --- | --- |
| [45](#45--preserve-intent) | Workspace confirmation, model changes on replay, draft recovery, file refresh on open, strict automation | Changes while the file picker stays open and attachment compaction |
| [46](#46--one-terminal-experience) | Picker focus, readable transcripts, usage details, numbered undo reviews | Broader terminal replay and hosted streaming measurements |
| [47](#47--from-first-launch-to-a-second-day) | Guided setup, user defaults, active-branch history, prompt recovery and stop controls | Project settings writes, repository history and steering |
| [48](#48--measure-the-experience) | Idle redraw reduction, hosted launch and echo timings, startup breakdown | Collect streaming results, measure process wakeups, investigate slow starts |
| [49–50](#4950--distribution-and-extension) | Unsigned archives and synthetic side-by-side recovery | Clean installations, upgrades, rollback, signing and extended workflows |

The stages below describe the longer plan. Their proposed features
extend beyond the first prerelease.

## Completed

| Stage | Evidence |
| --- | --- |
| 01 · Foundations | A standalone Rust workspace with hosted checks on three platforms. The repository was private at this stage and is now public. |
| 02 · Runtime | [One offline turn](architecture.md) streams a fragment, stops on interruption and releases its resources. |
| 02.1 · Measurements | [Hosted baselines](performance.md) cover launch, first output, interruption, idle CPU, memory, size and cleanup on three platforms. |
| 03.1 · Interruption | The [offline CLI](architecture.md#interruption) handles interrupted input and blocked output. |
| 03.2 · Dependencies | The [hosted comparison](https://github.com/axio-sh/axio/actions/runs/49039728787) measures two HTTPS candidates. The [runtime transport](architecture.md#https-transport) now uses Tokio and platform TLS. |
| 03.3 · Wire codec | The [private adapter](architecture.md#offline-responses-codec) encodes and replays one bounded text response offline. |

## Plan

The [daily use checks](#daily-use-checks) set the order for work after
provider setup and model selection.

**Status · Proposal.** The stages below replace the earlier outline from
Stage 03 onwards. They build toward the [vision](vision.md) along the
[target architecture](target-architecture.md). Each stage names the
[capability](capabilities/README.md) areas it advances. A capability's
own page holds its acceptance criteria and status.

```text
03 Live turn ─────────────────────┐
04 Agent loop ─┬─ 05 Terminal ────┼─ 07 First usable ─┬─ 08 Providers and context ─┐
               └─ 06 Sessions ────┘                   ├─ 09 Containment ───────────┤
                                                      ├─ 10 Integrations ──────────┼─ 13 Breadth ─ 14 Beyond
                                                      ├─ 11 Orchestration ─────────┤
                                                      └─ 12 Distribution ──────────┘
```

**Original critical path.** Approval of the foundation dependencies, then Core
items and events, tools, the headless loop, the terminal host and
session recording, then Stage 07. Transport and the first live provider
run beside it and must land before Stage 07.

**Original parallel tracks.** The start conditions below describe the
initial plan. See [Current position](#current-position) for work still open.

| Track | Owns | Can start |
| --- | --- | --- |
| Engine | Core items, events, scopes, the step machine, tools, the permission gate, headless output | Now |
| Transport and providers | I/O thread, HTTPS, credentials, wire formats | Now ([decision 1](decisions.md#1--foundation-dependencies-and-size-budget)) |
| Terminal | Renderer, input decoding, editor, transcript, diff review | Now, against recorded fixtures |
| Store | Session log, blobs, index, resume | After Core items exist |
| Containment | Platform feasibility, process door, profiles | Research now; code with Stage 04 |
| Measurement | Size ledger, allocation counters, PTY harness, the scripted loopback provider | Now |

**Early prototypes** that reduce the risk of rework:

1. **Inline rendering.** Stream, resize and scroll back on the main
   terminals and a multiplexer, recorded as byte tapes. Confirms the
   rendering model before the editor is built on it.
2. **Windows transport teardown.** Cancel during name lookup, connect,
   TLS and a partial frame on Windows with the system TLS stack.
3. **Containment feasibility.** What each platform and hosted runner
   allows, and what it costs per command.
4. **Long session replay.** Write and resume a synthetic 1,000-turn
   log. Confirms the record format, resume time and memory bounds.
5. **Linux TLS.** New-process cost and size for each candidate backend.
6. **Edit formats.** With live approval and a spending cap, measure
   exact replacement against patch formats per model on a fixed task set
   in this repository.

## Stages

Each stage lists its objective, what a user sees, prerequisites,
boundaries, proposed pull requests, acceptance, verification,
performance, compatibility, risks, open decisions and the evidence that
completes it. Stages 03 to 07 are detailed. Later stages are refined when
they start.

### 03 · Live turn

- **Objective.** One approved provider answers a prompt over HTTPS and
  every phase can be cancelled.
- **User sees.** `axio ask "question"` streams an answer from the approved
  provider, with the key from an environment variable. Ctrl+C stops it
  at any point with exit code 130.
- **Prerequisites.** The foundation dependencies and size budget are
  approved ([decision 1](decisions.md#1--foundation-dependencies-and-size-budget)).
  Live testing needs the owner's monthly spending cap
  ([decision 2](decisions.md#2--first-provider-and-live-testing)).
- **Architecture.** I/O thread, network door, the wire codec, error
  classes.
- **Boundaries.** One provider and one wire format. No tools, sessions
  or terminal interface.
- **Pull requests.** Transport with bounded cancellation. Live provider
  behind the approval.
- **Acceptance.** Cancellation at lookup, connect, TLS, headers, a
  partial frame and blocked output each exits within the signal budget
  and leaves nothing running. Errors are classified as authentication,
  rate limit, overload, context length, network or provider failure,
  with retries only where safe.
- **Verification.** A loopback provider over plain HTTP and private-CA
  TLS in routine CI. A live smoke test only when separately authorised.
- **Performance.** Local overhead to request bytes ≤ 10 ms p95. Print
  agent ≤ 3 MiB. Peak memory ≤ 16 MiB.
- **Compatibility.** Exit codes 0, 1, 2 and 130 keep their meaning.
- **Risks.** Windows teardown tail; Linux TLS size.
- **Open decisions.** The Linux TLS backend, chosen from early
  prototype 5 ([decision 13](decisions.md#13--linux-tls-backend)). The
  first provider is OpenAI Responses, and the command is `axio ask` with
  `--json` ([decisions 2 and 7](decisions.md)).
- **Completion evidence.** Hosted cancellation matrix on three platforms
  and an entry in the size ledger.

### 04 · Agent loop

- **Objective.** The engine runs a multi-step task with tools, asks
  before acting and reports every step as an event.
- **User sees.** `axio ask` reads, searches and edits files and runs
  commands. Actions outside the configured rules are refused and
  reported. `--json` streams machine-readable events.
- **Prerequisites.** None for the scripted provider. Stage 03 for live use.
- **Architecture.** Items and events, scopes, the step machine, tool
  registry, process door, change ledger, permission rules.
- **Boundaries.** Exact replacement edits only. No containment beyond
  approvals and protected paths. Headless only.
- **Pull requests.** Items and events in Core. File reading and exact
  edits. Shell commands with timeouts. Headless tasks with approvals.
- **Acceptance.** A scripted task reads a file, proposes an edit and
  raises an approval request. When a scripted host approves, the edit
  applies only if the file is unchanged, then a command runs and the task
  summarises. A declined or stale edit leaves the file untouched. From
  the command line, actions outside the rules are refused.
  Cancelling a command terminates its whole process group.
- **Verification.** Scripted provider fixtures for every tool and refusal
  path. Tests for cleanup on every exit path.
- **Performance.** Shell overhead ≤ 60 ms median. Tool output capped
  with a handle to the remainder.
- **Compatibility.** The event stream is marked experimental.
- **Risks.** Interface between the synchronous engine and the runtime.
- **Open decisions.** None. The default approval mode is set by
  [decision 6](decisions.md#6--default-approval-mode).
- **Completion evidence.** Fixtures pass on three platforms.

### 05 · Terminal

- **Objective.** An interactive session that is fast, readable and safe
  to interrupt.
- **User sees.** `axio` opens a prompt in the current terminal. Answers
  stream into scrollback, diffs appear for review, approvals are one key,
  and Escape stops the turn. Messages typed while the agent works steer it
  or wait as follow-ups.
- **Prerequisites.** Stage 04.
- **Architecture.** Inline renderer, input decoder, editor, transcript.
- **Boundaries.** No full-screen views except diff review. No themes
  beyond light, dark and no colour.
- **Pull requests.** Inline renderer with replayable fixtures. Interactive
  prompt with streaming, interruption and diff approval.
- **Acceptance.** Keyboard input including paste, resizing, long output,
  contrast and restoration of every terminal mode after exit or a crash.
- **Verification.** Golden frames, byte tapes and pseudo-terminal scripts.
- **Performance.** Editable prompt ≤ 20 ms (Windows 50 ms), key echo
  ≤ 8 ms idle and 16 ms while streaming, and Ctrl+C or Escape to a ready
  editor ≤ 100 ms, all at p95. At most one idle wakeup per second.
- **Compatibility.** Works without colour and in a terminal that
  supports no optional protocols.
- **Risks.** Windows console input; multiplexers.
- **Open decisions.** Keybinding defaults.
- **Completion evidence.** Pseudo-terminal suite on hosted runners and a
  manual check on the main terminals.

### 06 · Sessions

- **Objective.** Work survives exits, crashes and interruptions.
- **User sees.** `axio --continue` and a session picker. Forking from an
  earlier message. A session can be listed, exported and deleted.
- **Prerequisites.** Stage 04.
- **Architecture.** Checksummed append-only log, blobs, rebuildable index.
- **Boundaries.** No cross-device sync. No import from other tools.
- **Pull requests.** Append-only session logs. Resume and fork.
- **Acceptance.** Resuming never replays an action. A tool call without
  a recorded result is shown as possibly partly run. A torn final record
  is repaired. A newer format opens read-only.
- **Verification.** Fault injection at every write. Replay of recorded
  sessions as regression tests.
- **Performance.** Resume 1,000 turns ≤ 50 ms. Memory grows with the
  visible window, not the history.
- **Compatibility.** The log format is versioned from its first release.
- **Risks.** Format mistakes are costly after users have data.
- **Open decisions.** None. Data location is set by
  [decision 8](decisions.md#8--data-location-and-earlier-data).
- **Completion evidence.** Fault-injection suite and resume benchmark.

### 07 · First usable

- **Objective.** A developer can fix a real bug with Axio from start to
  finish, and maintainers use it for Axio's own work.
- **User sees.** The whole task described under acceptance, in the
  terminal or headless, as set out in [interaction](interaction.md).
- **Prerequisites.** Stages 03 to 06. Instructions from `AGENTS.md`.
  Basic compaction. Anthropic Messages as the second wire format. Project trust and safe project
  settings, so a cloned repository cannot run code or widen authority.
- **Boundaries.** One platform tier may lag if its containment or
  terminal work is not ready, and is labelled as such.
- **Pull requests.** Instructions and basic compaction. Second provider.
  The scenario as a fixture. Removal of `demo`.
- **Acceptance.** In a real repository, Axio accepts a task, connects to
  an approved provider, finds and reads the relevant code, diagnoses the
  bug and explains it, shows an exact diff, waits for approval, applies
  it, runs the tests, reads a failure, corrects it, summarises with the
  final diff, keeps the session and releases every resource. The same
  run survives an interruption and a resume.
- **Verification.** A deterministic fixture of the whole scenario in CI.
  A live run when authorised.
- **Performance.** The interactive targets in
  [performance](performance.md) for every capability the stage includes.
- **Completion evidence.** Recorded separately
  ([decision 20](decisions.md#20--implementation-and-acceptance)).
  - **Scripted scenario, complete.** The fixture passes on three platforms.
    [`axio ask`](../tests/cli/scenario.rs) runs the whole task on Linux,
    macOS and Windows, killed during its tests and continued. The
    [interactive session](../tests/cli/interactive/scenario.rs) runs it
    on Linux and macOS with key approvals, Ctrl+C and `axio --continue`.
    Both use the loopback Responses server.
  - **Before real-repository acceptance.** With overflow recovery
    (33) and local model selection (34) in place, choose an
    evaluation build and an authorised provider, then exercise the
    scenario in a real repository. The scripted provider supplies
    the diagnosis and edits, so the fixture cannot measure whether
    a model finds the right files or fixes the bug.
  - **Live run, first pass.**
    [`just live --task first-usable`](../CONTRIBUTING.md#live-checks)
    runs the task on OpenCode Go with `deepseek-v4.1-flash` in an
    invented project. It stops Axio during the tests, continues the
    session and judges the result itself. Offline tests drive it against
    a scripted loopback provider. On 15 December 2026 UTC its first live
    run passed at `42b5a02`, the commit `axio --version` reported, in 2
    turns, 8 replies and 14 tool calls, with 39,040 input and 871 output
    tokens. Axio was stopped while its tests ran and continued the same
    session. The check's own test run then passed with only
    `shelf/dates.py` changed. One run shows that the task can be done
    from start to finish, not how reliably, and the invented project is
    not a real repository.
  - **Live run, repeated.** Ten more runs at `5604b87` on 16 December
    2026 UTC all passed, so 11 of 11 have passed. Their medians were
    31,183 input and 893 output tokens, 13.5 tool calls and 7 replies,
    with 19,817 to 41,090 input tokens, 9 to 16 tool calls and 5 to 9
    replies. OpenCode Go's usage stayed at 0% of its rolling and weekly
    windows.
  - **Past fixes, passing on three models.**
    [`just live --task past-fixes`](../CONTRIBUTING.md#live-checks)
    gives Axio four bugs fixed on `main`
    ([decision 28](decisions.md#28--stage-07-acceptance-and-the-unsigned-alpha)).
    Each runs in a project exported at the fix's parent, with no Git
    history and with the fix's tests added, and the check judges it by
    those regression tests in its own run. On 16 December 2026 UTC every
    fix passed on each of three models:

    | Fix | `deepseek-v4.1-flash` (OpenCode Go) | `claude-haiku-5-5` | `gpt-6-luna` |
    | --- | --- | --- | --- |
    | `terminal-controls` (#60) | `84cae71`, 1.28M tokens | `910bb97`, US$0.022 | `2818ee4`, US$0.011 |
    | `killed-commands` (#47) | `84cae71`, 0.45M tokens | `910bb97`, US$0.022 | `2818ee4`, US$0.041 |
    | `launcher-name` (#86) | `ad10511`, 2.39M tokens | `2818ee4`, US$0.35 | `2818ee4`, US$0.041 |
    | `resume-read-state` (#45) | `2818ee4`, 2.19M tokens | `2818ee4`, US$0.30 | `2818ee4`, US$0.032 |

    The first runs passed two of four. The two broad fixes stalled
    without an edit, and the kept transcripts showed why: compaction
    kept too little of a long turn (#105), OpenCode Go never received
    the model's reasoning back (#106), two tasks contradicted their
    reports or could not add a file (#104), a turn stopped at 50
    requests (#109) and a reply that broke off ended the turn (#110).
    `launcher-name` on OpenCode Go passed with its allowance raised from
    2.0 to 3.5 million tokens and used 2.39 million. Every other pass
    was within the fix's own allowance. The paid runs cost US$1.14 of
    the month's US$10 cap.
  - **Accepted, 16 December 2026.** [Decision 28](decisions.md#28--stage-07-acceptance-and-the-unsigned-alpha)
    replaced the two weeks of maintainer use with evidence gathered now:
    repeated first-usable live runs with their pass rate, a live check
    on real bugs from Axio's own history and the release rehearsal on
    the candidate commit. The first two are recorded above. The
    [release rehearsal](https://github.com/umbral-au/axio/actions/runs/49686208349)
    passed on Linux, macOS and Windows at `581fc33`, and the
    [release run](https://github.com/umbral-au/axio/actions/runs/49687410992)
    built `v0.1.0-alpha.1` from the same commit. Defects found later
    are filed as issues that name the commit `axio --version` shows.

### 08 · Providers and context

Chat Completions-compatible endpoints including local servers, custom
endpoints and Gemini. The model registry with prices, usage and cost
display, and reasoning levels. Skills, prompt templates, file mentions,
images, the context view and compaction with retrievable history.
**Decisions:** subscription sign-in policy; registry refresh.

### 09 · Containment

macOS and Linux containment with escalation on denial, Windows job
objects, trust defaults for headless runs and a network policy. Web fetch and search behind the same policy. **Acceptance:**
automatic modes are unavailable wherever containment is missing.
**Outstanding parity:** Windows access control checks for the trust
record, data and sessions folders and settings files, which Unix
permission checks already cover (CFG-010).

### 10 · Integrations

Model Context Protocol, hooks, `axio rpc`, the Agent Client Protocol,
extension processes and plugin bundles. **Acceptance:** a conformance
suite runs each protocol against Axio and the standalone path still
works with all integrations disabled.

### 11 · Orchestration

Subagents with budgets and narrowed authority, isolated workspaces,
background tasks and structured reports.

### 12 · Distribution

Signed installers and updates with rollback, the `ax` shortcut, shell
completions, `axio doctor` and replacing earlier executables with
migration notes. Earlier data is reported, never read or migrated
([decisions 8 and 15](decisions.md)).

### 13 · Breadth

The remaining capabilities in the specification, ordered by user need.

### 14 · Beyond

The directions in the [vision](vision.md#directions-beyond-the-baseline):
the change ledger as a review surface, verification as a first-class
result, isolated parallel work, editable context and replayable sessions.

## Implementation history and planned changes

The first sixteen pull requests are merged, completing Stage 07's
scripted scenario. They brought the engine, tools, transport, session log,
headless `axio ask`, the Responses provider, the interactive session,
resume and fork, instruction files and compaction, the Messages
provider, layered settings with project trust and the first usable
scenario as a fixture, and retired the temporary `demo` command.

- **Live run.** The live run in number 7 has a
  [cap](decisions.md#18--live-check-budget). Number 23's
  [`just live`](../CONTRIBUTING.md#live-checks) estimates, limits and
  records what each run spends, and `just live --task first-usable` runs
  the Stage 07 task on OpenCode Go within its token bound and the
  subscription's usage. Its first run passed on 15 December 2026 UTC,
  and 11 of 11 runs have passed ([Stage 07](#07--first-usable)).
- **Acceptance.** Stage 07 was accepted on 16 December 2026 on the
  evidence
  [decision 28](decisions.md#28--stage-07-acceptance-and-the-unsigned-alpha)
  sets out.

| # | Merged as | Outcome |
| ---: | --- | --- |
| 1 | [#12](https://github.com/axio-sh/axio/pull/12) | Product vision, capability specification and roadmap |
| 2 | [#15](https://github.com/axio-sh/axio/pull/15), [#17](https://github.com/axio-sh/axio/pull/17) | Core items, events and the turn step machine |
| 3 | [#19](https://github.com/axio-sh/axio/pull/19) | File reads and exact edits with stale-read guards |
| 4 | [#22](https://github.com/axio-sh/axio/pull/22) | Shell commands with timeouts and process-group cleanup |
| 5 | [#18](https://github.com/axio-sh/axio/pull/18) | HTTPS streaming with bounded cancellation |
| 6 | [#27](https://github.com/axio-sh/axio/pull/27) | Headless `axio ask` with approvals and JSON events |
| 7 | [#26](https://github.com/axio-sh/axio/pull/26), [#30](https://github.com/axio-sh/axio/pull/30) | Responses provider, verified on loopback fixtures |
| 8 | [#20](https://github.com/axio-sh/axio/pull/20) | Checksummed append-only session logs |
| 9 | [#25](https://github.com/axio-sh/axio/pull/25) | Inline transcript renderer |
| 10 | [#28](https://github.com/axio-sh/axio/pull/28), [#31](https://github.com/axio-sh/axio/pull/31) | Prompt editor and the interactive session |
| 11 | [#35](https://github.com/axio-sh/axio/pull/35) | Resume and fork sessions |
| 12 | [#36](https://github.com/axio-sh/axio/pull/36) | `AGENTS.md` instructions and basic compaction |
| 13 | [#34](https://github.com/axio-sh/axio/pull/34) | Anthropic Messages, the second wire format |
| 14 | [#39](https://github.com/axio-sh/axio/pull/39) | Layered settings with project trust |
| 15 | [#40](https://github.com/axio-sh/axio/pull/40) | The Stage 07 task from start to finish as a fixture, with an interruption and a resume |
| 16 | [#41](https://github.com/axio-sh/axio/pull/41) | The `demo` command removed; its scripted provider remains a regression fixture |

### Ready for daily use

Daily use after Stage 07 needs a session that
behaves well after an interruption, trust that cannot drift and an easy
way back into earlier work. These pull requests close the gaps the
Stage 07 reviews found. Stage 08 runs alongside them where the
work does not overlap.

| # | Pull request | Outcome | After |
| ---: | --- | --- | --- |
| 17 | `fix(session): keep read state across a resume`, merged as [#45](https://github.com/axio-sh/axio/pull/45) | A continued or forked session can edit an unchanged file the model read before the interruption, and an edit to a file changed since still fails as stale | — |
| 18 | `fix(config): ask again when trusted project settings change`, merged as [#43](https://github.com/axio-sh/axio/pull/43) | Trust covers the settings that were trusted; a trust record or data folder others can write is refused; a damaged record or interrupted write leaves the folder untrusted, never trusted by mistake | — |
| 19 | `feat(interactive): choose a session to resume`, merged as [#44](https://github.com/axio-sh/axio/pull/44) | The interactive session lists this folder's sessions to continue; the no-model notice names every supported provider's key; Ctrl+C stops a streaming Messages reply cleanly | — |
| 20 | `fix(process): end a killed run's commands`, merged as [#47](https://github.com/axio-sh/axio/pull/47) | On Unix, no command Axio started keeps running after Axio itself is killed, matching the job objects on Windows | 17 |

### Stage 08 · Providers and context

The first Stage 08 pull requests followed
[decisions 18 and 19](decisions.md#18--live-check-budget). File mentions have since landed. Later work includes skills,
prompt templates, images, the context view and Gemini.

[ChatGPT plan sign-in](capabilities/providers.md#prv-052--sign-in-with-an-openai-subscription)
has offline coverage for registration, refresh, edits and sign-out.
Browser and native credential-store checks and a separately authorized
live run remain open.

| # | Pull request | Outcome | After |
| ---: | --- | --- | --- |
| 21 | `feat(provider): stream from Chat Completions endpoints`, merged as [#46](https://github.com/axio-sh/axio/pull/46) | Hosted endpoints over HTTPS. Local servers that the user configures explicitly, over plain HTTP only on a verified loopback connection. No cloud credential ever reaches a local server, and endpoints come from user settings only | — |
| 22 | `feat(provider): show usage and cost from a model registry`, merged as [#49](https://github.com/axio-sh/axio/pull/49) | Context windows and prices for known models. Usage and cost per turn and per session, in the terminal and in JSON events | 21 |
| 23 | `test(live): check real providers within the spending cap`, merged as [#53](https://github.com/axio-sh/axio/pull/53) | A manually started check runs a synthetic task against each paid provider. It estimates its cost before starting, refuses to exceed the month's remaining budget and records what it spent | 22 |
| 24 | `feat(context): compact automatically near the context limit`, merged as [#54](https://github.com/axio-sh/axio/pull/54) | Compaction starts before a request would exceed the model's context window | 22 |

### Everyday coding

Axio can find files, search their contents and retry a busy provider.
Users can approve a command for the session. The model picker shows known
context windows. A turn can recover once from a context overflow.
The last column lists the work each change depends on.

| # | Pull request | Outcome | After |
| ---: | --- | --- | --- |
| 25 | `feat(provider): choose a reasoning level`, merged as [#64](https://github.com/axio-sh/axio/pull/64) | Choose a level from off to max, mapped to the provider's settings. Automatic compaction reserves extra reply space at xhigh and max | 22 |
| 26 | `feat(files): find files with an ignore-aware walker`, merged as [#63](https://github.com/axio-sh/axio/pull/63) | `find_files` lists files by glob without a process or approval. It follows `.gitignore` and withholds paths covered by `read_file` or `find_files` deny rules. Content search shares its walker | — |
| 27 | `docs: reconcile capability statuses with the code` | Capability statuses, Stage 07's remaining prerequisites and the README match what the code does | 24 |
| 28 | `fix(ask): strip terminal controls from model text`, merged as [#60](https://github.com/axio-sh/axio/pull/60) | `axio ask` removes escape sequences and control characters from model text bound for a terminal, as the interactive session does. `--json` escapes them | — |
| 29 | `feat(context): tell the model where the session started`, merged as [#66](https://github.com/axio-sh/axio/pull/66) | Each session records the system, shell, date, model, workspace and branch. Only trusted projects run Git for a working tree summary, with fsmonitor and filters off | — |
| 30 | `feat(permission): approve commands for the session`, merged as [#61](https://github.com/axio-sh/axio/pull/61) | `s` approves a command for the rest of the session, exactly as written, and `/permissions` lists every rule that applies and where it comes from | 28 |
| 31 | `feat(tools): search file contents`, merged as [#65](https://github.com/axio-sh/axio/pull/65) | `search_files` searches by literal text or regular expression on 26's walker, with paging, totals and cancellation. `regex-lite` is its one new dependency | 26 |
| 32 | `feat(provider): retry rate limits and transient failures`, merged as [#67](https://github.com/axio-sh/axio/pull/67) | Bounded backoff that honours `Retry-After`, only before any output streams, with a visible countdown that can be cancelled | 25 |
| 33 | `feat(context): recover from an overflow and show context use` ([#71](https://github.com/axio-sh/axio/pull/71)) | A request rejected as too long compacts and retries once, and the usage line shows context used against the window | 24, 32 |
| 34 | `feat(interactive): run slash commands locally and choose models`, merged as [#70](https://github.com/axio-sh/axio/pull/70) | A menu on `/`, with local `/help`, `/model`, `/new` and `--model`. An unknown command never reaches the model | 25, 30 |
| 35 | `feat(interactive): show command output live`, [#74](https://github.com/axio-sh/axio/pull/74) | Show bounded output and elapsed time while a command runs. Open an activity row for details and report activity on stderr in `ask` text mode | 34 |
| 36 | `feat(tools): keep full tool output retrievable`, [#73](https://github.com/axio-sh/axio/pull/73) | Keep the head and tail inline. Save full output for reading by range or search across resume and fork | 31 |
| 37 | `feat(tools): make several edits in one call`, [#72](https://github.com/axio-sh/axio/pull/72) | Apply multiple replacements or replace all matches. Refuse placeholders, preserve untouched bytes and return a compact result | 30 |
| 38 | `feat(tools): run commands in the background`, [#76](https://github.com/axio-sh/axio/pull/76) | Start, poll, read and stop commands by handle. Clean up process groups on exit | 36 |
| 39 | `feat(interactive): render markdown and wrap words`, [#76](https://github.com/axio-sh/axio/pull/76) | Render Markdown, wrap at word boundaries and let users expand a summary of an applied diff | 35 |
| 40 | `feat(session): undo a turn's file changes`, [#76](https://github.com/axio-sh/axio/pull/76) | Check recorded hashes before restoring edited files. Identify changes made by commands and summarise changed files on resume | 37 |
| 41 | `feat(interactive): mention files with @`, [#76](https://github.com/axio-sh/axio/pull/76) | Pick from 100,000 indexed paths within 16 ms at p95. Attach the file as a read so stale edits are refused | 26, 34 |
| 42 | Stage 07 · Public guides, offline setup and terminal guidance ([#77](https://github.com/axio-sh/axio/pull/77), [#78](https://github.com/axio-sh/axio/pull/78), [#80](https://github.com/axio-sh/axio/pull/80)) | Verify the [public content contract](public-docs.md), first task, provider setup, model discovery, command help and diagnostics alongside changes | 34, 41 |
| 43 | Stage 12 · Release documentation | Review the source snapshot, migration notes and actual verified assets against [publication gates](alpha.md) before distribution | 42 |
| 44 | Stages 08 and 10 · Derived references and examples | Generate settings schema and command references from runtime definitions, then export sanitised synthetic scenarios. Review each new source before adding it to the allowlist | 42 |
| 45 | Correctness across interactive and headless sessions | Protect workspace, model, draft and tool intent. Start with the [daily use checks](#daily-use-checks) | 42 |
| 46 | Terminal layout and interaction | Exercise the composer, menus, reviews and recovery as one workflow | 45 |
| 47 | First run and daily work | Make configuration, model selection, history and task control discoverable | 46 |
| 48 | Responsiveness and internal structure | Measure the shipping binary, then remove blocking work and duplicate host logic | 45 |
| 49 | Distribution and recovery | Rehearse installation, coexistence, upgrade, rollback and removal before public distribution | 43, 47, 48 |
| 50 | Extended workflows | Add deeper inspection, integrations and orchestration using the same permission and session rules | 45, 47 |

## Daily use checks

These are planned outcomes for the stages above. The
[capability records](capabilities/README.md) remain the source of
implementation status. A private rehearsal can proceed while work
remains open. It never establishes readiness for public distribution.

### 45 · Preserve intent

The [first changes](https://github.com/axio-sh/axio/pull/81) cover
workspace confirmation, provider names, paste and file completion,
command preparation, branch confirmation and resume hints. The file
picker refreshes after tool changes and whenever it opens.
Headless runs distinguish the model turn from the process result.
Use `--strict` to fail on any unsuccessful tool attempt or incomplete
cleanup. Tracking external changes while the picker remains open and
compacting older attachment bodies remain open.

- Bind resume to the recorded workspace (SES-015). Check before repair,
  settlement or execution. Exercise two projects with identical file
  names, a moved folder, explicit IDs, prefixes and log paths. Provide
  recovery in a terminal and a clear usage error in automation.
- Use the same provider resolution for launch, settings, commands and
  diagnostics. Reject unknown qualified names before a request. Show
  how to keep using a model ID that contains a colon.
- Preserve large pastes and exact attachment paths and ranges through
  completion, rejection, interruption, editing, branching and resume.
  Test the actual request with spaces, Unicode and colliding filenames.
  Refresh indexed files after changes. Keep original records while
  allowing compaction to summarise old attachment bodies.
- Make cancellation effective throughout command preparation. Hold a
  command before launch in a test and verify that Esc prevents it from
  running. Confirm branch changes only after the worker commits them.
  Keep the draft and current branch on failure. Scope details to the
  active session.
- Give a usable resume command for the actual launcher, model and data
  folder. Separate completion of a model turn from the outcome of its
  tools. Cover refusals, recovery, partial edits and unfinished cleanup
  in text, structured results and an opt-in strict automation policy.

### 46 · One terminal experience

The [first terminal changes](https://github.com/axio-sh/axio/pull/82)
cover menu layout, model focus, cursor restoration, prose width and
session commands. The complete replay matrix and hosted streaming input
latency results remain open.

Keep normal scrollback, copyable code and readable diffs. Maintain the
composer and workspace indicator through menus when space permits.
Distinguish keyboard focus from the active model. Give filtering a real
cursor and hide it when nothing accepts text. Keep essential actions
legible without colour. Bound prose width on wide screens. Show unknown
cost once, never as zero. Make detailed usage, permissions, workspace,
model and recovery available on demand.

Replay idle, streaming, tool review, cancellation, error and resumed
states at 40, 80, 120 and 220 columns, including short windows, resize,
light and dark palettes and monochrome. Check cursor restoration, input
latency and the result of each visible shortcut. Verify completion and
refusal with a real terminal fixture as well as rendering snapshots.

### 47 · From first launch to a second day

The first slice covers dismissible setup, draft recovery, effective
settings and recall on the active branch. The CLI can save or remove
user defaults for model, reasoning and turn length. `/queue edit` and
`/stop` recover queued prompts. Workspace-wide history, project settings
writes, metadata verification and mid-turn steering remain open.

Guide a new user through provider selection, hidden key entry, model,
session or saved default, review of a first task and later continuation.
Keep setup dismissible. Recover missing credentials without discarding
a draft. Distinguish configured keys from verified access. Explain
workspace scope at home or root. Keep local diagnostics offline.

Use shared definitions for help, completion, settings validation and
the [public references](public-docs.md). Expose effective configuration,
paths, precedence and overrides without revealing credentials. Check
provider metadata, limits and pricing against the selected transport.
Both hosts record a model change with the next prompt and replay it
on that branch. Keep absent metadata explicit.

Plan status, usage, exit, configuration, permission mode, copy and export
commands alongside bounded workspace history, reverse search, external
editing and separate steering and queued follow-ups. Test approval
boundaries and ensure a read-only mode cannot perform writes. Keep
plain output and the machine interface predictable.

### 48 · Measure the experience

The manual rehearsal can measure first frame and key echo both idle
and streaming on Linux and macOS. Collect streaming results on the
next hosted rehearsal. Static editors skip unchanged layout and menu
searches. Terminal layout now lives separately from event handling. The
[hosted rehearsal](performance.md#ledger)
met the idle echo target on both Unix hosts. Repeat the macOS first
frame measurement with the phase breakdown to investigate its high p95.
Process-wide idle wakeups still need verification.

Use the [performance targets](performance.md) on hosted shipping builds.
Record editable launch and resume, first-submit feedback, streaming key
echo, cancellation, idle wakeups, memory, executable and archive sizes
and linked libraries. Include slow output, a delayed credential store,
large projects, repeated commands and 1,000-turn sessions.

Prioritise work on the input path. Measure deferred discovery, bounded
message processing, output backpressure, deadline-driven wakeups,
incremental indexing and command snapshots. Compare connection reuse
and independent parallel reads with ordered replies, cancellation and
resource cleanup. Retain only demonstrated improvements.

Keep the engine independent of terminal and provider code. Share
resolution, session transitions, tool execution and outcome reporting
where both hosts agree in scripted tests. Separate event handling,
layout and actions. Evaluate shared stream framing before adding crates.

### 49–50 · Distribution and extension

Start with the [three rehearsal targets](alpha.md). Keep prereleases
opt-in. Test launcher identity, settings and credential isolation,
installation beside older versions, interrupted updates, downgrade,
rollback and removal on clean hosts. Never replace an existing shortcut
silently. Verify Windows terminal restoration and storage permissions.
Require explicit approval for additional dependencies, signing and
publication. Consider additional architectures and package managers
after native verification. Keep Web updates separately reviewed.

Evaluate platform command containment, richer activity and diff views,
syntax highlighting, images, extensions, tool servers, protocol clients
and coordinated agents against the same permission, interruption,
performance and recovery checks. Record evidence before claiming support.
