# Capabilities

This specification lists what Axio should do for its users, one
capability at a time. It is independent of how each capability is built.
The [target architecture](../target-architecture.md) describes the
structure and the [roadmap](../roadmap.md) the order.

## Areas

| Code | Area | Covers |
| --- | --- | --- |
| RUN | [Agent runtime](runtime.md) | Turns, steps, streaming, tool calls, retries, cancellation, steering and queues, usage, compaction triggers |
| PRV | [Providers and models](providers.md) | Wire formats, providers, sign-in, model registry, reasoning levels, local models, cost |
| TOOL | [Tools](tools.md) | Files, edits, search, shell, background processes, web, images, task lists, questions to the user |
| TUI | [Terminal](terminal.md) | Rendering, editor, keys, commands, completion, attachments, markdown, diffs, themes, status, accessibility |
| SES | [Sessions](sessions.md) | Storage, resume, trees and forks, export, search, crash recovery |
| CTX | [Context](context.md) | Instructions, discovery, memory, prompt caching, compaction content, context inspection |
| EXT | [Extensions](extensions.md) | Skills, hooks, custom tools, commands and providers, tool servers, plugin bundles |
| AUT | [Automation](automation.md) | Print and headless modes, JSON events, RPC, the Agent Client Protocol, embedding, CI use, exit codes |
| ORC | [Orchestration](orchestration.md) | Subagents, delegation, isolated workspaces, parallel and background work, budgets |
| CFG | [Configuration](configuration.md) | Settings, precedence, environment, project trust, first run |
| SEC | [Security](security.md) | Permissions, containment, approvals, secrets, privacy, network policy, undo |
| DST | [Distribution](distribution.md) | Installation, updates, channels, platforms, completions, removal |
| OPS | [Operations](operations.md) | Diagnostics, logs, traces, performance budgets and benchmarks |

## Identifiers

Each capability has an identifier such as `TOOL-012`. Identifiers are
permanent. A capability that is split keeps its identifier for the
larger part and the new part gets the next free number. A capability
that is dropped stays listed as **Deferred** with the reason. Numbers
are never reused.

## Entries

Each capability records:

- **Need.** The user problem, in one or two sentences.
- **Behaviour.** What Axio does, observable from outside.
- **Scope.** What is included and, where useful, what is not.
- **Depends on.** Other capability identifiers.
- **Acceptance.** Testable statements that are all true when it is done.
- **Verification.** How each statement is checked:
  - **Unit test:** in process, with no I/O beyond temporary files.
  - **Command test:** the built executable driven through pipes.
  - **Scripted provider fixture:** a deterministic provider with no
    network.
  - **Replay:** recorded terminal bytes checked through an emulator.
  - **PTY script:** the executable driven through a pseudo-terminal or
    console on hosted runners.
  - **Fault injection:** a failure forced at a chosen write or call.
  - **Hosted benchmark.**
  - **Manual check.**
  - **Live run:** a real provider. Live runs happen only with the
    owner's authorisation and within a spending cap. Every other method
    uses synthetic inputs.
- **Stage.** The roadmap stage expected to deliver it.
- **Status.** One of the values below, with evidence where required.
- **Docs.** Related design or user documentation.

Capabilities marked **Core** belong to the everyday loop: starting,
asking, reading, editing, running, approving, reviewing, stopping,
resuming, configuring and installing. Most are scheduled by the
[first usable](../roadmap.md#07--first-usable) stage. Installation,
updates and some provider breadth follow when Axio is distributed.

## Status

| Status | Meaning | Evidence required |
| --- | --- | --- |
| Research required | The behaviour or approach is not yet clear | The open question |
| Planned | Behaviour and acceptance are agreed | — |
| In progress | Work has started on a branch | Branch or pull request |
| Partially implemented | Some acceptance statements are true on main | Which statements, with tests |
| Implemented | Every acceptance statement has code and tests on main | Commit and tests |
| Verified | Implemented, and verified by the stated method on every supported platform | CI run or recorded check |
| Deferred | Deliberately not planned now | Reason and what would change it |
| Blocked | Cannot proceed | The blocker and its owner |

A pull request that changes a capability's behaviour updates its status
and evidence in the same change. Status is never raised without the
evidence in the table above.
