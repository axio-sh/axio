# Axio dispatch

`axio-dispatch` is an optional binary and library. Run
`axio-dispatch --help` for the command syntax. New jobs start disabled.
`resume <job-id>` enables the current definition and records its SHA-256
approval. `pause <job-id>` stops new admission. `runs cancel <run-id>`
cancels the specific attempt. Recurring manual runs leave the next scheduled
slot in place. One-shots share one occurrence key with their manual run.

The store is under `context::home()/dispatch/`. Configuration and definitions
have version 1. The run journal records a durable claim before advancing the
job or starting a child. A second journal line marks the point where process
start becomes possible. Recovery can retry a claim that predates that
line. It pauses an attempt with ambiguous execution. A cancellation
reserves the job until its supervisor confirms the child group stopped.

A corrupt document is moved to `quarantine/<filename>/original` during a
locked read. The quarantine directory blocks further mutations so the
original can be inspected and recovered. A truncated final journal line
is repaired on the next append. The store caps configuration at 16 KiB,
definitions at 1 MiB and the journal at 16 MiB. The capped journal requires
manual recovery or a future archival mechanism once full.

`install --directory <existing-directory>` stages the timer definition.
It records the opt-in in dispatch configuration. The timer calls
`axio-dispatch tick` with the absolute Axio home. This command stages files
only. `uninstall --directory <same-directory>` turns dispatch off and
removes matching artifacts. Both commands preserve jobs and history.
`status` reports the switch, staged timer and next job.

## Integration

- After [#261](https://github.com/axio-sh/axio/pull/261) merges, route
  `axio schedule …`, `axio runs …` and `axio dispatch …` through the
  handoff. Forward the command name for `runs` so zero arguments and
  `--json` remain distinguishable. Until then, use the standalone binary.
- The binary selects `UnattendedModelGate`, which keeps model firing off.
  The test runner exercises lifecycle and permissions with fake children.
  A future production adapter needs the owner's go, workspace hooks and
  MCP integration, and confinement that prevents a child from modifying
  the dispatch store. The proposed child specification offers read-only
  tools in this slice.
- The GUI link, workflow driver, timed workflow waits and webhook listener
  are separate integrations. The current tick records that a due workflow
  could not start because its driver is unavailable.
