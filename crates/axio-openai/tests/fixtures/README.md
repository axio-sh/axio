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
