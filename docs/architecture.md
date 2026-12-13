# One offline turn

The root `axio` package owns arguments, bounded stdin, output, signals
and exit codes. [axio-core](../crates/axio-core/src/lib.rs) owns the
turn, provider invocation, cancellation and outcome. The separate
[axio-openai](../crates/axio-openai/src/lib.rs) package owns offline
wire encoding and decoding, and
[axio-runtime](../crates/axio-runtime/src/lib.rs) owns the I/O thread,
the HTTPS transport and the built-in file tools. All four packages are
private and share one lockfile. Core depends only on `serde_json`, to check tool arguments.
The CLI does not depend on the codec or the runtime yet. This page
records what is built. The [target architecture](target-architecture.md)
describes the proposed direction.

## Data flow

1. [The CLI](../src/main.rs) handles help and version before setting up
   a turn. For `demo`, register Ctrl+C before reading the first byte. Read
   one bounded UTF-8 line, including the extra read for a possible CRLF
   at the 65,536-byte limit. Reject invalid input before provider entry.
2. Core calls the provider synchronously with a borrowed prompt. The
   provider starts items and sends their deltas through `Stream`, and
   Core reports each as an event keyed by item id. The CLI writes each
   assistant message delta in full and flushes it before returning.
3. The demo runs the [scripted provider](../crates/axio-core/src/script.rs).
   It waits on the turn's condition variable between the two counts.
   Cancellation wakes it. The one-second pause makes streaming visible
   and is excluded from Axio overhead.
4. The caller receives one result after the provider returns. Core
   creates no workers or queues. It keeps the content of open items until
   they complete and nothing after the turn. A slow writer holds up the
   provider, so pending fragments cannot accumulate.

## Tool steps

[`Turn::run_steps`](../crates/axio-core/src/step.rs) runs a turn across
several requests. Each request carries the prompt, the declared tools
and every finished item so far. When a reply ends, Core completes any
item the provider left open. A tool call among them was cut off and
never runs. Core then checks every call against its
[declaration](../crates/axio-core/src/tool.rs) before any runs, and
answers an unknown, invalid or cut-off call with an error result. Valid
calls go to an executor the host supplies, on the same thread: adjacent
read-only calls share a batch and each mutating call runs alone, in
reply order. Results take reply order, whatever order they finish in.
The turn ends when a reply calls no tools, when the reply to the last
request the step limit allows still calls some, or at the first stop.
However it ends, every call in the transcript is followed by exactly
one result, and Core writes the result for a call that was interrupted
or never ran. Unlike a plain turn, a turn with tools keeps its finished
items until it ends, because each request sends them again. The CLI
does not run tools yet.

## Offline Responses codec

The adapter supports a narrow subset of the
[Responses stream](https://developers.openai.com/api/reference/resources/responses/streaming-events).
It has no endpoint, HTTP client, credential source or user command.
`request` encodes one nonblank UTF-8 prompt with streaming enabled,
storage disabled and a 1,024-token output limit. The caller must approve
the model. Model and response identifiers are nonempty, at most 256
visible ASCII bytes. Even at six escaped bytes per input byte, the
65,536-byte prompt, model and fixed JSON envelope fit within 512 KiB.

`decode` replays already available byte slices inside a synchronous
Core provider. It checks for a stop before reading another chunk, during
long chunks and at complete events. A blocked iterator cannot be
interrupted by these checks. A future transport must own its wake,
timeouts and shutdown separately.

- The [SSE framer](../crates/axio-openai/src/sse.rs) accepts a single
  initial BOM, LF, CR and CRLF, comments and joined data lines. It
  validates UTF-8 even on ignored lines. Limit each frame to 256 KiB
  including ignored input. A blank CR dispatches immediately. Its
  optional LF counts only against the 4 MiB consumed body limit.
- The [event reducer](../crates/axio-openai/src/events.rs) checks
  consecutive sequence numbers, matching event names when present,
  response and item identities, indexes and ordered transitions. It
  accepts one optional opaque reasoning item, then one assistant
  message with one output text part. Reasoning is never printed.
  Reject unsupported actions and unknown events. Ignore additive fields.
- Each admitted text delta goes directly to the fallible consumer.
  Bound cumulative output at 256 KiB. Compare repeated snapshots by
  byte count and an incremental, non-cryptographic fingerprint. This
  detects ordinary discrepancies without retaining or replaying a
  transcript. It cannot prove equality against a deliberate collision.
  Each snapshot still has to fit inside its own frame.
- Stop at the first valid `response.completed` with meaningful output.
  Do not read ahead for connection close. Optional usage is provisional
  until Core accepts the turn. Cached and reasoning tokens are subsets.
  Refusal, incomplete output, provider failure, invalid data and early
  EOF are distinct errors. They contain no raw payloads. Already
  delivered text cannot be withdrawn. Core still decides any race
  with cancellation or output failure.

The [offline tests](../crates/axio-openai/src/tests.rs) split a synthetic
stream at every byte boundary, exercise simultaneous failures and check
exact and excessive byte counts. Transport and terminal safety for
untrusted output must be verified before any real provider is connected.

## HTTPS transport

The runtime starts one `axio-io` thread with a current-thread Tokio
runtime. `fetch` sends one HTTP/1.1 request over TCP or the platform's
TLS and blocks the caller until the response head. The caller then
reads the body one chunk at a time, and the connection holds one chunk
for it, so a slow reader slows the connection instead of filling
memory. Redirects are never followed. Each exchange owns its
connection, so ending it closes the connection, and nothing it starts
outlives it except a name lookup.

A `Cancel` ends an exchange in any phase: lookup, connect, handshake,
waiting for the head, reading the body or waiting for the reader. The
caller returns once the cancellation is recorded, and the I/O thread
drops the connection on its next turn. Dropping a response does the
same. Name lookup uses the platform resolver on a thread of its own,
because some platforms cannot interrupt it. A cancelled lookup's answer
is discarded, and `shutdown` joins lookup threads within its grace
period or hands back those still running. Connecting, including lookup
and the handshake, has 10 seconds, the response head 30 seconds after
that, and each silence between body frames 30 seconds. Only `tls.rs`
names the TLS library, so the Linux backend can change after
measurement. The [tests](../crates/axio-runtime/src/tests.rs) run
loopback servers with a synthetic certificate authority and cancel
every phase.

## File tools

[`Files`](../crates/axio-runtime/src/files/mod.rs) in the runtime holds a
working directory and the change ledger. It declares three tools for
`Turn::run_steps` and is the executor for their calls. `read_file` is
read-only. `edit_file` and `write_file` are mutating, so Core runs them
one at a time in reply order. Relative paths resolve against the
working directory and absolute paths are taken as they are. Until the
permission gate exists, the host decides which directory to give.

- **Read.** A UTF-8 file without NUL bytes, from a line offset, as
  numbered lines. A read stops at 2,000 lines or 64 KiB, whichever comes
  first, shortens a line over 2,000 bytes and ends with the range shown
  and the offset to continue from. Nothing past the caps is kept, since
  there are no sessions to hold it, and the hint says so. Other files
  are refused with their size, without content.
- **Edit.** One exact replacement. The old text must occur exactly once,
  counting overlapping occurrences. A miss returns the closest run of
  current lines, scored by shared character pairs, with its line range.
  Old text that does not match as given is tried again with the file's
  line endings, and the new text takes the endings of the text it
  replaces. A byte-order mark is kept.
- **Write.** Creates a file and missing folders, or replaces a whole file
  with the old file's line endings and byte-order mark.
- **Results.** A change returns `+N -M`, the first changed line and one
  unified hunk around the changed lines, with three lines of context and
  at most 80 changed lines. A failure starts with its class, such as
  `not-found`, `several-matches`, `stale`, `unread`, `protected` or
  `link`. Files over 8 MiB are refused.

The [ledger](../crates/axio-runtime/src/files/ledger.rs) keeps the
SHA-256 of the content the model last read or wrote for each resolved
path, and records each change's hash before and after. A change applies
only while the file still has that hash. A file that exists but was
never read is refused, and a missing file can be created without a
read. The new content goes to a temporary file in the same folder,
which is synced, given the old file's permissions and renamed into
place. Just before the rename the file is read again, and a change made
since the first check makes the edit stale. Any failure removes the
temporary file. A refused change writes nothing, except that a write
that fails late may leave the folders it created.

Changes are refused for a symbolic link, for a file with more than one
hard link and for anything inside `.git`, `.hg`, `.jj` or `.svn`,
judged after resolving folder links. Reads may follow links. Stable
Rust has no link count on Windows, so hard links are only detected on
Linux and macOS. A killed process can leave a temporary file named
`.axio-<process>-<n>.tmp`. The [tests](../crates/axio-runtime/src/files/tests.rs)
use a private temporary folder per test, inject a change between the
temporary write and the rename, and run scripted turns that read and
edit a file, including one where the file changes between the two.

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
