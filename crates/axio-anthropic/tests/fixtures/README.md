# Messages stream fixtures

Synthetic server-sent event streams in the shape the Anthropic Messages
API sends when `stream` is on, written by hand from its public
[streaming documentation](https://platform.claude.com/docs/en/build-with-claude/streaming).
The codec's [tests](../../src/tests.rs), the runtime's
[provider tests](../../../axio-runtime/src/provider/tests/anthropic.rs)
and the [command tests](../../../../tests/cli.rs) of `axio ask` use them;
the last two serve them from a loopback server. None was captured from a
live provider, and they hold no real identifiers, keys, signatures or
output. Each event has its name line, and some carry fields the decoder
ignores.

| File | Contents |
| --- | --- |
| `text.sse` | One text block in three deltas, one splitting a word, a `ping` and usage |
| `thinking.sse` | A signed thinking block in two deltas, a redacted thinking block, then text |
| `read-call.sse` | Signed thinking, then a `read_file` call whose input arrives in four pieces, the first empty |
| `edit-call.sse` | Signed thinking, text, then an `edit_file` call in three pieces |
| `answer.sse` | A final text block, the reply after the edit, with full usage in `message_delta` |
| `calls.sse` | Text and two `read_file` calls |
| `error.sse` | Text cut short by an `error` event |
| `max-tokens.sse` | Text that stops at the output limit |

`read-call.sse`, `edit-call.sse` and `answer.sse` are the three replies
of one task that reads `notes.txt`, changes `one` to `two` and answers.
Input tokens in each reply add up as the API reports them: uncached
input, cache writes and cache reads are separate counts.
