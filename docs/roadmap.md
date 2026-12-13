# Roadmap

| Stage | Evidence to move forward |
| --- | --- |
| 01 · Foundations | A standalone, private Rust workspace with hosted checks on three platforms. |
| 02 · Runtime | [One offline turn](architecture.md) streams a fragment, stops on interruption and releases its resources. |
| 02.1 · Measurements | [Hosted baselines](performance.md) cover launch, first output, interruption, idle CPU, memory, size and cleanup on three platforms. |
| 03.1 · Interruption | The [offline CLI](architecture.md#interruption) handles interrupted input and blocked output. |
| 03.2 · Dependencies | The [hosted comparison](https://github.com/axio-sh/axio/actions/runs/49039728787) measures two HTTPS candidates. Transport selection remains open. |
| 03.3 · Wire codec | The [private adapter](architecture.md#offline-responses-codec) encodes and replays one bounded text response offline. |
| 03 · Intelligence | Next, prove silent transport cancellation, trust handling and resource teardown before connecting one approved provider. |
| 04 · Tools | Read a selected file and show a proposed edit. Require approval for that exact diff and preserve changes on decline or a stale proposal. |
| 05 · Terminal | Verify keyboard input, resizing, long output, contrast and restoration. |
| 06 · Sessions | Resume without replaying actions or overwriting intervening edits. Make stored data inspectable and removable. |
| 07 · Extensions | Support one optional integration with a concrete use case. Keep the standalone path working. |
| 08 · Distribution | Verify installation, updates, rollback and shortcut migration before release approval. |

The current implementation ends at the offline turn. Retire the temporary
`demo` command when the real turn is available, before a public release.
Keep its deterministic provider as a regression fixture.
