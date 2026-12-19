# Product vision

Axio is a coding agent for developers who work in a terminal. You give
it a task in your own repository. It reads the code, proposes and makes
changes, runs your checks and shows you exactly what it did. It should be
fast enough to feel like a native command, careful enough to trust with
real work and open enough to fit the tools you already use.

The terminal agent comes first. [Axio Desktop](../desktop/README.md)
uses the same engine on macOS, Linux and Windows. Editors, scripts, CI
and remote clients should be able to use it too.

## What working with Axio should feel like

- **Starting.** `axio` opens below your shell prompt with no visible
  delay. Earlier output stays in your scrollback. Help, version and status
  commands never touch the network or a provider.
- **Watching.** Activity reads as plain sentences: what Axio is reading,
  running or changing, and why it is waiting. When the model is thinking,
  your machine stays quiet.
- **Steering.** You can add a correction while Axio works, take back a
  queued message, interrupt a step or stop everything. Ctrl+C returns your
  terminal with your files intact and the work actually stopped.
- **Reviewing.** Every change is a precise diff. An approval applies to
  the exact action you saw. Declining changes nothing.
- **Returning.** Sessions survive crashes, restarts and machine sleep.
  Resuming tells you what changed, what was checked and what still needs
  you. Axio never silently repeats an action that already ran.
- **Trusting.** Nothing runs with more authority than you granted, nothing
  leaves the machine without your knowledge, and everything Axio stores can
  be read, exported and deleted.

## Principles

1. **One engine, many surfaces.** The engine owns conversations, tools,
   permissions and persistence. Terminal, headless, protocol and future
   graphical clients are thin hosts over the same event stream.
2. **Speed is a feature.** Startup, input latency, first visible output,
   cancellation, idle cost, memory and size have published budgets and
   hosted measurements. Avoiding work beats optimising it.
3. **Durable by default.** Each completed step is recorded before the next
   begins. The stored session reproduces what the model saw. Recovery
   reports interrupted actions instead of rerunning them.
4. **Least authority.** Permissions are explicit and scoped to exact
   actions. Shell commands run inside an operating-system sandbox where
   the platform allows it. Repository-supplied executables and settings
   need a recorded trust decision.
5. **Inspectable.** Context, costs, stored data and the reasons for each
   pause are visible on request, in readable formats.
6. **Small core, open edges.** Skills, prompts, commands, themes and hooks
   are declarative. Tool servers and extensions run in their own processes
   over documented protocols. Third-party code never runs inside the
   engine.
7. **Provider-neutral.** Hosted APIs, subscriptions where permitted,
   compatible endpoints and local models all use one model registry. A
   request configured to stay local stays local.
8. **Honest status.** The [capability specification](capabilities/README.md)
   records what works, how it is verified and what is still planned.

## Directions beyond the baseline

These are Axio's own bets. Each starts as a research or planned entry in
the capability specification and earns its place with evidence.

- **A change ledger.** Attribute every file change to its turn, tool call
  and agent, with content hashes before and after. Review, keep or revert
  per file or hunk, across sessions and clients, without overwriting
  edits you made in between.
- **Verification as a first-class result.** Know which checks cover a
  change, run them, record the evidence and report exactly what was and
  was not verified.
- **Isolated parallel work.** Run delegated tasks in separate worktrees or
  copy-on-write workspaces with explicit budgets for time, tokens, money
  and concurrency. Integrate the results and request an independent review.
- **Context you can see and edit.** Show what the model will receive,
  what it costs and why each item is there. Pin, drop or summarise items
  deliberately.
- **Resume anywhere.** One session protocol lets a task started in the
  terminal continue in an editor, a desktop workspace or a paired device
  while the computer keeps running it.
- **Measured honesty about time and cost.** Separate model latency from
  local overhead, show cache effectiveness and spend per task, and make
  every background request visible.

## Desktop voice trial

The [offline voice experiment](../desktop/README.md#try-the-voice-demo-offline)
supports dictation, local agent status, hands-free conversation and
spoken replies in a separate development build. The trial starts with
generated speech. Microphone use requires explicit opt-in. A user must
still confirm an agent action manually.

## Deliberately later

Desktop distribution, mobile, voice in release builds, hosted services,
a public extension catalogue and team features stay out of the first
releases. The engine and protocol must
not prevent them. Reconsider each when the terminal workflow is a reliable
daily tool and a concrete user need or partner asks for it.

Axio collects no telemetry. Any future opt-in reporting needs its own
design, review and user-visible control.
