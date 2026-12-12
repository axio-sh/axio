# One offline turn

The root `axio` package owns arguments, bounded stdin, output, signals
and exit codes. [axio-core](../crates/axio-core/src/lib.rs) owns the
turn, provider invocation, cancellation and outcome. Both packages
are private and share one lockfile. Keeping separate manifests lets a
headless caller build Core without a terminal or signal dependency.

## Data flow

1. [The CLI](../src/main.rs) handles help and version before setting up
   a turn. For `demo`, register Ctrl+C before reading the first byte. Read
   one bounded UTF-8 line, including the extra read for a possible CRLF
   at the 65,536-byte limit. Reject invalid input before provider entry.
2. Core calls the provider synchronously with a borrowed prompt. The
   provider sends valid text through `Stream::text`. The CLI writes each
   fragment in full and flushes it before returning.
3. The demo provider waits on the turn's condition variable between
   the two counts. Cancellation wakes it. The one-second pause makes
   streaming visible and is excluded from Axio overhead.
4. The caller receives one result after the provider returns. Core
   creates no workers, queues or transcript. A slow writer holds up the
   provider, so pending fragments cannot accumulate.

## Interruption

The first terminal result recorded under the turn mutex wins. Cancellation
is sticky and repeatable. The wait checks the same state before sleeping
and after each wake. Completion requires the provider to finish and all
admitted output to succeed. A failed write or flush ends delivery even if
a provider tries to continue.

Input rejection competes for the same result. A winning input error
keeps its exit code (1 for a read failure, 2 for invalid input). A winning
interrupt returns 130. A broken response pipe that wins first returns 1
quietly. Bytes accepted by the OS cannot be recalled.

The process-wide `ctrlc` dispatcher holds only a weak reference to the
turn. Before registration, Ctrl+C has native behavior. A weak observation
token lets the caller register one wake at a time. Registration and the
stop check share the outcome mutex. Cancellation takes the wake and
releases the mutex before calling it. Each guard owns its own callback.
Dropping an older guard cannot remove its replacement.

[Stdio](../src/stdio.rs) stays on the calling thread. Each transfer has
a fresh target. The dispatcher retries only after cancellation, covering
the gap between registration and syscall entry. A second, operation-local
mutex serializes each attempt with disarm, including during unwinding.
Once disarmed, even a late callback cannot signal the next operation.
Short writes and retries have to pass admission again. The sink reports
success only for a complete fragment. A failed fragment may already have
visible bytes and must never be replayed. Unbuffered writes leave nothing
to flush at shutdown.

- [Unix](../src/stdio/unix.rs) uses thread-directed SIGURG without syscall
  restart. Readiness alone can be lost to another reader or writer. A
  scoped guard restores the previous disposition and thread signal mask.
  An existing custom SIGURG handler prevents setup. An inherited
  nonblocking descriptor waits in poll on EAGAIN. Readiness returns to
  the cancellation or diagnostic deadline check before another syscall
  can transfer bytes. Descriptor flags and terminal modes stay unchanged.
- [Windows](../src/stdio/windows.rs) holds a real handle to the issuing
  thread and calls CancelSynchronousIo. Each console read returns to
  the stop check on an aborted operation. The CLI preserves console modes,
  split UTF-16 pairs and Ctrl+Z input. Console output tracks progress in
  UTF-16 units. Each retry checks cancellation or the diagnostic deadline
  before sending the remaining units, even after half a surrogate pair.
  It rejects redirected handles it cannot verify as synchronous before
  transferring data.

Diagnostics have an independent 100 ms budget. A scoped timer requests
cancellation at the deadline and joins before return. No second Ctrl+C
is required. This bounds the attempt on supported pipes. Scheduling and
kernel completion can add time. Uninterruptible devices, drivers and
filesystem stalls have no hard exit guarantee. No I/O worker is detached.
Transport cancellation before headers and during partial frames remains
future work.

## Verification

[Core tests](../crates/axio-core/src/tests.rs) exercise competing outcomes,
waits, blocked delivery and state release. The [interrupt fixture](../src/interrupt.rs)
runs the CLI adapter in an isolated test child, observes a fragment without
a newline and interrupts a provider with no deadline. Windows uses a
separate console. [Command tests](../tests/cli.rs) exercise the built binary.

[Stdio fixtures](../src/interrupt/stdio.rs) keep stdin open and the output
pipes full. They check exact input progress, unchanged queued byte counts,
a deliberately missed wake, terminal modes and the original diagnostic
or exit code. Unix checks readiness and descriptor flags. Windows checks
pending I/O and verifies the console has only the fixture process before
sending Ctrl+C. A watchdog kill fails the test.
