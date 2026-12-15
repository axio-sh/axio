# Responses stream fixtures

Synthetic server-sent event streams in the shape the Responses API
sends, for the codec's [item tests](../../src/tests/items.rs), the
runtime's [provider tests](../../../axio-runtime/src/provider/tests.rs)
and the [command tests](../../../../tests/cli.rs) of `axio ask`. The
last two serve them from a loopback server. They were written for these
tests, not captured from a live provider, and hold no real identifiers,
keys or output. Each event has its name line and consecutive sequence
numbers, and its fields include a few that the decoder ignores.

| File | Contents |
| --- | --- |
| `text.sse` | One message with three text deltas, one splitting a word, and usage |
| `reasoning.sse` | Reasoning with two summary parts and encrypted content, then a message |
| `read-call.sse` | Reasoning, then a `read_file` call whose arguments arrive in three pieces |
| `edit-call.sse` | Reasoning, a message, then an `edit_file` call in three pieces |
| `answer.sse` | A final message, the reply after the edit |
| `calls.sse` | A message and two `read_file` calls |
| `error.sse` | A message cut short by an `error` event |
| `incomplete.sse` | A message cut short by `response.incomplete` at the output limit |

`read-call.sse`, `edit-call.sse` and `answer.sse` are the three replies
of one task that reads `notes.txt`, changes `one` to `two` and answers.
Usage figures are consistent within each reply: cached and reasoning
tokens are subsets, and the total is input plus output.

## Chat Completions

[`chat/`](chat) holds synthetic streams in the shape a Chat
Completions-compatible server sends, for the
[chat codec tests](../../src/chat/tests.rs), the runtime's
[Chat provider tests](../../../axio-runtime/src/provider/tests/chat.rs)
and the [endpoint tests](../../../../tests/cli/endpoints.rs) of `axio
ask`. Each chunk is a `data:` line without an event name. The first
chunk of each reply carries the assistant role, usage arrives in a chunk with no choices after the
finish reason unless noted, and `data: [DONE]` ends the stream. Tool
arguments arrive in pieces that split JSON tokens.

| File | Contents |
| --- | --- |
| `text.sse` | A role chunk, a comment, three content deltas, one splitting a word, and usage |
| `reasoning.sse` | `reasoning_content` in two pieces, then a message |
| `reasoning-call.sse` | `reasoning_content` in two pieces, then a `read_file` call in three pieces |
| `read-call.sse` | A `read_file` call whose arguments arrive in three pieces |
| `edit-call.sse` | A message, then an `edit_file` call in three pieces |
| `answer.sse` | A final message, with usage in the finish chunk |
| `calls.sse` | A message and two `read_file` calls whose pieces interleave |
| `error.sse` | A message cut short by an `error` chunk, without `[DONE]` |
| `length.sse` | A message stopped at the output limit, finish reason `length` |

`read-call.sse`, `edit-call.sse` and `answer.sse` are the replies of the
same `notes.txt` task, with the same usage figures as the Responses
fixtures. `reasoning-call.sse` may stand in for `read-call.sse`, for a
model that reasons before its call.
