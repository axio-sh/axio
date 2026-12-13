# Axio

Axio is a terminal coding agent in development at Umbral. The current
build can stream one offline response and interrupt it with Ctrl+C.
The demo counts bytes and words locally. It uses no model, credentials,
project files or session storage.

## Try a turn

Run `axio demo`, type `one two` and press Enter. Axio displays `bytes=7`
immediately, pauses for one second, then finishes the line.

```text
bytes=7 words=2
```

Press Ctrl+C to stop while reading, waiting or writing, including when
a pipe is full. Output already written cannot be recalled.
The command also accepts piped input. It reads only the first
UTF-8 line, up to 65,536 bytes excluding LF or CRLF. EOF can end the
line. Empty and whitespace-only prompts are invalid. Words are separated
by Unicode whitespace.

| Command | Result |
| --- | --- |
| `axio`, `axio --help` or `axio -h` | Show usage |
| `axio --version` or `axio -V` | Print the package version |
| `axio demo` | Stream counts for one line of stdin |

Response text goes to stdout, diagnostics to stderr. Exit codes are
0 for success, 1 for a failed operation, 2 for invalid input or arguments
and 130 for an interrupted active turn. A closed pipe fails quietly.
A blocked diagnostic may be cut short or omitted.
See [interruption limits](docs/architecture.md#interruption).

`demo` is temporary and will be removed before the first public release.
`ax` is the intended shortcut. This repository does not install it or
replace an existing executable. There is no published build yet.

## Development

Start with the [architecture](docs/architecture.md), [roadmap](docs/roadmap.md)
and [performance plan](docs/performance.md). The [vision](docs/vision.md),
[capability specification](docs/capabilities/README.md),
[target architecture](docs/target-architecture.md) and
[interaction design](docs/interaction.md) describe where Axio is going.
The owner's [decisions](docs/decisions.md) settle the choices they left
open.
The standalone Rust workspace
has a [CLI](src/main.rs), a [dependency-free engine](crates/axio-core/src/lib.rs)
and a private [offline Responses codec](docs/architecture.md#offline-responses-codec).
The codec is tested separately and is not linked into the CLI.
GitHub Actions runs the [checks](.github/workflows/ci.yml) on Linux,
macOS and Windows with the [pinned Rust toolchain](rust-toolchain.toml).
The [development setup](CONTRIBUTING.md#development-setup) covers
prerequisites, the optional `just` helpers, local checks, worktrees and
T3 Code.

Contributions are welcome. Start with a [bug report](https://github.com/axio-sh/axio/issues/new/choose),
a documentation improvement or a small fix. For larger changes, discuss
the idea in an issue first. See [Contributing](CONTRIBUTING.md) for how
we review and merge changes.

Please report sensitive issues [privately](SECURITY.md).

## Licence

[Apache License 2.0](LICENSE)
