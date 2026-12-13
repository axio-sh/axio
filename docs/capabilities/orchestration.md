# Orchestration

Delegating work to other agents: subagents, their authority and
budgets, isolated workspaces, parallel and background work, and the
reports they return. Subagents are sessions on the same runtime, as set
out under [Orchestration](../target-architecture.md#orchestration) in the
target architecture. How several agents appear in one terminal is in
[Several agents in one terminal](../interaction.md#several-agents-in-one-terminal).

| ID | Capability | Core | Stage | Status |
| --- | --- | :---: | --- | --- |
| ORC-001 | Delegate to named subagents |  | 11 | Planned |
| ORC-002 | Delegation that does not block |  | 11 | Planned |
| ORC-003 | Run subagents in parallel |  | 11 | Planned |
| ORC-004 | Steer, stop and close subagents |  | 11 | Planned |
| ORC-005 | Subagent questions and approvals go to the user through the parent |  | 11 | Planned |
| ORC-006 | Limits on subagent count and depth |  | 11 | Planned |
| ORC-007 | Per-subagent model and reasoning |  | 11 | Planned |
| ORC-008 | Subagent roles with scoped authority |  | 11 | Planned |
| ORC-009 | Subagent context modes |  | 11 | Research required |
| ORC-010 | Subagent authority never exceeds the parent's |  | 11 | Planned |
| ORC-011 | Subagent tool-server calls through the parent |  | 11 | Planned |
| ORC-012 | Subagent progress and usage |  | 11 | Planned |
| ORC-013 | Subagent recovery on resume |  | 11 | Planned |
| ORC-014 | Process-isolated agent workers |  | 14 | Deferred |
| ORC-015 | Several conversations in one terminal |  | 14 | Deferred |
| ORC-016 | Attention routing across agents |  | 11 | Planned |
| ORC-017 | Task graph with child tasks |  | 14 | Deferred |
| ORC-018 | Scripted multi-agent workflows |  | 14 | Deferred |
| ORC-019 | Scheduled and background routines |  | 14 | Deferred |
| ORC-020 | Remote control from another device |  | 14 | Deferred |
| ORC-021 | Isolated workspace per task |  | 11 | Planned |
| ORC-022 | Structured delegation reports |  | 11 | Planned |
| ORC-023 | Budgets for each delegated agent |  | 11 | Planned |
| ORC-024 | Subagents visible to protocol clients |  | 11 | Planned |
| ORC-025 | Independent review before completion |  | 14 | Planned |
| ORC-026 | Budget forecast and admission before fan-out |  | 14 | Research required |
| ORC-027 | Change-aware parallel work |  | 14 | Research required |
| ORC-028 | Assisted merge of parallel results |  | 14 | Research required |

## ORC-001 · Delegate to named subagents

- **Need.** Some tasks split into parts that are easier to do with a
  fresh, focused context.
- **Behaviour.** The main agent delegates a task to a named subagent. Each
  subagent is a session with its own conversation, scope and transcript,
  linked to its parent and stored with it. The parent can send it further
  messages by name.
- **Scope.** Subagents on the same runtime as the parent.
- **Depends on.** RUN-001, SES-001, ORC-010
- **Acceptance.**
  1. A delegated task produces a child session linked to its parent in
     the session log.
  2. A second message to the same name continues that subagent's
     conversation.
  3. The subagent's transcript is readable from the parent's detail view.
  4. Closing the parent session closes every subagent scope.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 11 · **Status.** Planned · **Docs.** [Orchestration](../target-architecture.md#orchestration)

## ORC-002 · Delegation that does not block

- **Need.** The parent should keep working while a subagent runs.
- **Behaviour.** Delegating returns at once. The subagent's report
  arrives as a message to the parent when it finishes, and optionally on
  failure only or after each of its turns.
- **Scope.** Reports to the parent. The user sees progress through
  ORC-012.
- **Depends on.** ORC-001, ORC-022
- **Acceptance.**
  1. The parent's next step starts while the subagent is still working.
  2. The report reaches the parent exactly once when the subagent ends.
  3. With failure-only reporting, a successful subagent sends no report
     message.
- **Verification.** Scripted provider fixture
- **Stage.** 11 · **Status.** Planned · **Docs.** [Orchestration](../target-architecture.md#orchestration)

## ORC-003 · Run subagents in parallel

- **Need.** Independent parts of a task finish sooner in parallel.
- **Behaviour.** Several subagents run at once up to a concurrency limit.
  Each shows as one live row, and one Ctrl+C stops the model, every tool
  and every delegated agent.
- **Scope.** Before delegated work starts, Axio shows how many agents will
  run, where each writes and its limits.
- **Depends on.** ORC-001, ORC-021, ORC-023
- **Acceptance.**
  1. With a limit of two, a third subagent waits until one finishes.
  2. One Ctrl+C stops every running subagent, and no child process
     remains after 3 seconds.
  3. At most four rows show; the rest fold into one count.
- **Verification.** Scripted provider fixture; PTY script
- **Stage.** 11 · **Status.** Planned · **Docs.** [Several agents in one terminal](../interaction.md#several-agents-in-one-terminal)

## ORC-004 · Steer, stop and close subagents

- **Need.** The user and the parent must be able to correct or end a
  subagent's work.
- **Behaviour.** `/agents` lists every agent to read, steer or stop. The
  parent can message a working subagent, stop its turn (dropping its
  queued messages) or close it for good.
- **Scope.** Terminal, headless and protocol hosts.
- **Depends on.** ORC-001, RUN-022, RUN-026
- **Acceptance.**
  1. A steer to a subagent reaches it after its running tool call.
  2. Stopping a subagent's turn ends that turn only; its siblings keep
     working.
  3. A closed subagent accepts no further messages.
- **Verification.** Scripted provider fixture; PTY script
- **Stage.** 11 · **Status.** Planned · **Docs.** [Several agents in one terminal](../interaction.md#several-agents-in-one-terminal)

## ORC-005 · Subagent questions and approvals go to the user through the parent

- **Need.** A subagent must not prompt the user behind the parent's back
  or hang waiting for an answer no one sees.
- **Behaviour.** Subagents never prompt directly. Their approvals and
  questions join one queue in arrival order, each naming its agent and
  workspace. Answering one never answers another. Without a host that
  can answer, the request is refused.
- **Scope.** Every request from every agent in the tree.
- **Depends on.** ORC-001, SEC-001
- **Acceptance.**
  1. Two agents requesting approval within 10 ms produce two prompts,
     one at a time, each naming its agent.
  2. Answering the first prompt leaves the second pending.
  3. In a headless run, a subagent's approval request is refused and
     reported in the parent's result.
- **Verification.** Unit test; PTY script
- **Stage.** 11 · **Status.** Planned · **Docs.** [Several agents in one terminal](../interaction.md#several-agents-in-one-terminal)

## ORC-006 · Limits on subagent count and depth

- **Need.** Delegation must not grow without bound.
- **Behaviour.** Caps bound the number of open subagents, the nesting
  depth and the size of a report returned to the parent. A delegation
  above a cap is refused with the reason.
- **Scope.** The whole agent tree.
- **Depends on.** ORC-001
- **Acceptance.**
  1. With a depth limit of one, a subagent's attempt to delegate is
     refused.
  2. A report over the size cap is truncated with a handle to the full
     report.
  3. Opening more subagents than the cap is refused.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 11 · **Status.** Planned · **Docs.** [Orchestration](../target-architecture.md#orchestration)

## ORC-007 · Per-subagent model and reasoning

- **Need.** Simple subtasks can use a cheaper or faster model.
- **Behaviour.** Each subagent can use its own model and reasoning level,
  chosen by the parent from an allowed list or inherited. The choice
  never falls back silently to another model or provider.
- **Scope.** Models available to the parent session.
- **Depends on.** ORC-001, PRV-001
- **Acceptance.**
  1. A subagent started with a named model sends its requests to that
     model.
  2. A model outside the allowed list is refused.
  3. Without a choice, the subagent inherits the parent's model and
     reasoning level.
- **Verification.** Scripted provider fixture
- **Stage.** 11 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## ORC-008 · Subagent roles with scoped authority

- **Need.** Common kinds of delegated work, such as review or test
  runs, need a repeatable setup.
- **Behaviour.** Agent definitions are declarative files that set a
  subagent's tools, tool servers, permission mode, model and instructions.
  They are fixed when the subagent starts and load from user folders,
  installed bundles or trusted project folders.
- **Scope.** A definition can only narrow the parent's authority.
- **Depends on.** ORC-001, ORC-010, EXT-055, SEC-016
- **Acceptance.**
  1. A role that lists two tools gives its subagent only those tools.
  2. A role from an untrusted project folder is not loaded.
  3. A role that asks for a looser mode than the parent's runs with the
     parent's mode and reports the difference.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 11 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## ORC-009 · Subagent context modes

- **Need.** A subagent may need only a brief, the project's instructions,
  or the parent's whole conversation.
- **Behaviour.** To be decided. A subagent starts with a brief plus the
  project's instructions. Open question: is a copy of the parent's
  conversation worth its token cost, or does a written brief do as well
  on measured tasks?
- **Scope.** The starting context of a subagent.
- **Depends on.** ORC-001, CTX-005
- **Acceptance.**
  1. A subagent started with a brief receives the brief and the
     instruction files, and no earlier parent messages.
  2. A measurement on a fixed task set compares the modes for success
     and tokens.
- **Verification.** Scripted provider fixture; live run
- **Stage.** 11 · **Status.** Research required · **Docs.** [Orchestration](../target-architecture.md#orchestration)

## ORC-010 · Subagent authority never exceeds the parent's

- **Need.** Delegation must not become a way around the user's
  permissions.
- **Behaviour.** A subagent's containment, approval policy and rules are
  never looser than its parent's. Session-scoped approvals given to the
  parent do not pass down unless the user says so.
- **Scope.** Every level of the agent tree.
- **Depends on.** ORC-001, SEC-004, SEC-013
- **Acceptance.**
  1. A parent in read-only mode cannot start a subagent that edits
     files.
  2. A deny rule in the parent applies to every subagent.
  3. A subagent that asks for network access its parent lacks gets an
     approval request, not the access.
- **Verification.** Unit test
- **Stage.** 11 · **Status.** Planned · **Docs.** [Orchestration](../target-architecture.md#orchestration)

## ORC-011 · Subagent tool-server calls through the parent

- **Need.** Each subagent starting its own tool servers would multiply
  processes and bypass trust decisions.
- **Behaviour.** Subagents start no tool servers. They use the
  connections already open on the shared runtime, limited to the servers
  their role grants. Calls to other servers are refused.
- **Scope.** Model Context Protocol servers and extension processes.
- **Depends on.** ORC-001, EXT-008
- **Acceptance.**
  1. Starting three subagents starts no additional tool-server process.
  2. A call to a server the role does not grant is refused with the
     reason.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 11 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## ORC-012 · Subagent progress and usage

- **Need.** The user must see what each agent is doing and what it
  costs.
- **Behaviour.** Each delegated agent is one live row with task, state,
  current step, time and spend. States are `working`, `needs you`,
  `done`, `failed` and `stopped`. Spend shows per agent and in total, in
  the terminal and in headless and protocol results.
- **Scope.** Every agent in the tree.
- **Depends on.** ORC-001, RUN-040
- **Acceptance.**
  1. A running subagent's row shows its state, step, time and spend.
  2. The total spend equals the sum of each agent's spend.
  3. A headless result lists each subagent with its steps, tool calls and
     usage.
- **Verification.** Unit test; scripted provider fixture; PTY script
- **Stage.** 11 · **Status.** Planned · **Docs.** [Several agents in one terminal](../interaction.md#several-agents-in-one-terminal)

## ORC-013 · Subagent recovery on resume

- **Need.** Delegated work should not be lost or repeated when a session
  is resumed.
- **Behaviour.** On resume, reports owed to the parent are delivered.
  Subagents that were working are listed as interrupted and can be
  continued with one command. A subagent tool call with no recorded
  result is reported as possibly partly run and is never rerun
  automatically.
- **Scope.** Subagents of the resumed session.
- **Depends on.** ORC-001, RUN-029, RUN-030
- **Acceptance.**
  1. A report completed before a kill reaches the parent after resume.
  2. An interrupted subagent is listed and continues on request.
  3. A subagent tool that increments a counter and was killed mid-call
     leaves the counter at 1 after resume.
- **Verification.** Unit test; PTY script
- **Stage.** 11 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## ORC-014 · Process-isolated agent workers

- **Need.** A fault in one agent should not end the others.
- **Behaviour.** Not planned now. Subagents are sessions on the shared
  runtime, and third-party code already runs outside the engine.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider if a subagent fault takes down its parent in practice, or
     if the background service needs one worker per session.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Orchestration](../target-architecture.md#orchestration)

## ORC-015 · Several conversations in one terminal

- **Need.** Some users want to switch between separate conversations
  without leaving the terminal.
- **Behaviour.** Not planned now. One terminal hosts one conversation;
  delegated agents show as rows within it.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider after Stage 11 if users report juggling several Axio
     terminals for one task.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Several agents in one terminal](../interaction.md#several-agents-in-one-terminal)

## ORC-016 · Attention routing across agents

- **Need.** A request from an agent the user is not watching must not
  wait unnoticed.
- **Behaviour.** The status line counts the requests waiting for the
  user across every agent, such as `2 need you`. No agent waits
  uncounted.
- **Scope.** Every agent in the session.
- **Depends on.** ORC-005
- **Acceptance.**
  1. Two pending requests from different agents show `2 need you`.
  2. The count falls as each is answered.
  3. The count stays visible at the narrowest supported width.
- **Verification.** Unit test; PTY script
- **Stage.** 11 · **Status.** Planned · **Docs.** [Showing work](../interaction.md#showing-work)

## ORC-017 · Task graph with child tasks

- **Need.** Large work breaks into tasks that wait on each other.
- **Behaviour.** Not planned now. The subagent tree with reports covers
  the first needs.
- **Scope.** —
- **Depends on.** ORC-001
- **Acceptance.**
  1. Reconsider when scheduled or background work (ORC-019) is planned.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Orchestration](../target-architecture.md#orchestration)

## ORC-018 · Scripted multi-agent workflows

- **Need.** Repeated patterns such as fan-out and review could be
  scripted.
- **Behaviour.** Not planned now. In-process scripting waits for a
  demonstrated need, and shell scripts can already drive `axio ask`.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider when headless runs are stable and users show workflows
     that shell scripts cannot express.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Extensions](../target-architecture.md#extensions)

## ORC-019 · Scheduled and background routines

- **Need.** Some work should run on a schedule or a trigger.
- **Behaviour.** Not planned now. It needs the optional background
  service, and nothing runs in the background by default.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider when the background service ships.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Background service and remote clients](../target-architecture.md#background-service-and-remote-clients)

## ORC-020 · Remote control from another device

- **Need.** Following or steering a session away from the computer.
- **Behaviour.** Not planned now. Mobile and remote clients are
  deliberately later.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider when the terminal workflow is a reliable daily tool and a
     concrete user need is recorded.
- **Verification.** Manual check
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Deliberately later](../vision.md#deliberately-later)

## ORC-021 · Isolated workspace per task

- **Need.** Agents writing to the same folder at once overwrite each
  other's work.
- **Behaviour.** Each delegated task gets an isolation mode: the shared
  workspace read-only, a git worktree, or a copy-on-write copy where the
  file system supports it. Writing agents use their own workspace and
  return diffs for review. Paths are canonical, so an agent never assumes
  its working directory is the main checkout.
- **Scope.** Isolation is chosen per task before it starts.
- **Depends on.** ORC-001, ORC-010
- **Acceptance.**
  1. A read-only subagent's attempt to write in the shared workspace is
     refused.
  2. A worktree subagent's edits leave the main checkout's bytes
     unchanged until the user accepts its diff.
  3. On a file system with copy-on-write support, a copy of a large
     repository is created without copying file contents.
  4. A workspace Axio created is removed when its task is closed and its
     changes are accepted or discarded.
- **Verification.** Unit test; scripted provider fixture; hosted
  benchmark
- **Stage.** 11 · **Status.** Planned · **Docs.** [Orchestration](../target-architecture.md#orchestration)

## ORC-022 · Structured delegation reports

- **Need.** The parent and the user need to know exactly what a subagent
  did, not only what it says it did.
- **Behaviour.** A subagent ends with a structured report: its diff, the
  checks it ran with their results, its usage and any unresolved
  questions.
- **Scope.** Every subagent, successful or not.
- **Depends on.** ORC-001
- **Acceptance.**
  1. A report lists every file the subagent changed with its diff.
  2. A check the subagent ran appears with its command and exit status.
  3. A failed subagent's report says what failed and what was left
     undone.
- **Verification.** Scripted provider fixture
- **Stage.** 11 · **Status.** Planned · **Docs.** [Orchestration](../target-architecture.md#orchestration)

## ORC-023 · Budgets for each delegated agent

- **Need.** Delegated work must not spend without limit.
- **Behaviour.** Each subagent has a budget for steps, tokens, money and
  wall time. An agent at its limit starts no new step and asks the user.
  The limits show before delegated work starts.
- **Scope.** Each subagent. A child's budget is part of its parent's.
- **Depends on.** ORC-001, RUN-040
- **Acceptance.**
  1. A subagent at its step limit starts no further step and raises a
     request to the user.
  2. A child's spend counts toward its parent's budget.
  3. The pre-start summary lists each agent's limits.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 11 · **Status.** Planned · **Docs.** [Several agents in one terminal](../interaction.md#several-agents-in-one-terminal)

## ORC-024 · Subagents visible to protocol clients

- **Need.** Editors and other clients must show delegated work, not only
  the terminal.
- **Behaviour.** Subagents appear in the event stream as sessions with
  ids, a parent link and lifecycle events. Protocol clients can list,
  wait for and close them.
- **Scope.** The engine's own protocol. Agent Client Protocol support
  depends on the protocol.
- **Depends on.** ORC-001, AUT-012
- **Acceptance.**
  1. Starting a subagent emits an event with its id and parent id.
  2. A client can wait for a subagent and receives its report.
  3. Closing a subagent from a client emits its closed event.
- **Verification.** Scripted provider fixture
- **Stage.** 11 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## ORC-025 · Independent review before completion

- **Need.** An agent that marks its own work done may be wrong.
- **Behaviour.** For long or delegated tasks, completion can require an
  independent review: a separate agent with read-only access checks the
  change record and the evidence before the task is reported done.
- **Scope.** Opt-in per task or role.
- **Depends on.** ORC-021, ORC-022, AUT-043
- **Acceptance.**
  1. With review on, a task is not reported done until the reviewer's
     result is recorded.
  2. The reviewer cannot write to any workspace.
  3. A reviewer that finds a claim without evidence returns it to the
     working agent with the reason.
- **Verification.** Scripted provider fixture
- **Stage.** 14 · **Status.** Planned · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## ORC-026 · Budget forecast and admission before fan-out

- **Need.** The user should know what delegated work will cost before it
  starts.
- **Behaviour.** To be decided. One budget would cover tokens, cost, time,
  agent count and tool calls across the agent tree. Before delegating,
  Axio would forecast the cost and refuse work that cannot fit. Open
  question: can forecasts be accurate enough to be useful from past
  sessions alone?
- **Scope.** The whole agent tree.
- **Depends on.** ORC-023
- **Acceptance.**
  1. A measurement compares forecasts with actual spend over a fixed
     task set.
  2. A delegation forecast above the remaining budget is refused before
     any request.
- **Verification.** Scripted provider fixture; live run
- **Stage.** 14 · **Status.** Research required · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## ORC-027 · Change-aware parallel work

- **Need.** Isolated agents do not see interference until their results
  are merged.
- **Behaviour.** To be decided. Before fan-out, Axio would predict which
  tasks touch the same symbols and order them. During a turn, it would
  tell an agent when code it relied on was changed by a sibling. Open
  question: is symbol-level prediction accurate enough to reduce merge
  conflicts on real repositories?
- **Scope.** Agents in isolated workspaces of one repository.
- **Depends on.** ORC-021, TOOL-043
- **Acceptance.**
  1. A sibling's change to a function another agent read produces a
     notice for that agent.
  2. A measurement reports merge conflicts with and without ordering.
- **Verification.** Scripted provider fixture; hosted benchmark
- **Stage.** 14 · **Status.** Research required · **Docs.** [14 · Beyond](../roadmap.md#14--beyond)

## ORC-028 · Assisted merge of parallel results

- **Need.** Results from parallel agents must be combined into one
  change.
- **Behaviour.** To be decided. Axio would propose a combined diff from
  several agents' results and flag conflicting hunks for the user. Open
  question: how much can be merged safely beyond what git already
  merges?
- **Scope.** Results from isolated workspaces.
- **Depends on.** ORC-021, ORC-022
- **Acceptance.**
  1. Non-overlapping results combine into one diff that the user reviews
     before anything is written.
  2. Conflicting hunks are shown side by side and never merged silently.
- **Verification.** Unit test
- **Stage.** 14 · **Status.** Research required · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)
