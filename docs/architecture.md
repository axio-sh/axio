# One offline turn

The root `axio` package owns arguments, bounded stdin, output, signals
and exit codes. [axio-core](../crates/axio-core/src/lib.rs) owns the
turn, provider invocation, cancellation and outcome. Both packages
are private and share one lockfile. Keeping separate manifests lets a
headless caller build Core without a terminal or signal dependency.

## Data flow

1. [The CLI](../src/main.rs) handles help and version before setting up
   a turn. For `demo`, validate one line before registering Ctrl+C.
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

The mutex is released before I/O. Cancellation prevents admission of
another fragment. An already admitted write and flush may still run, and
bytes accepted by the OS cannot be recalled. A closed pipe is detected on
a write. An open, full pipe can block until the reader drains or closes it.

The CLI registers `ctrlc` once after input validation. Its dispatcher
lives until process exit and holds only a weak reference to the turn
state. Before registration, Ctrl+C has native behavior and the platform
determines the exit status. The CLI never switches terminal modes.

Revisit stdin interruption and blocked output before enabling long-running
provider streams. Real transport waits must also wake on cancellation,
including before headers and in the middle of a frame.

## Verification

[Core tests](../crates/axio-core/src/tests.rs) exercise competing outcomes,
waits, blocked delivery and state release. The [interrupt fixture](../src/interrupt.rs)
runs the CLI adapter in an isolated test child, observes a fragment without
a newline and interrupts a provider with no deadline. Windows uses a
separate console. [Command tests](../tests/cli.rs) exercise the built binary.
