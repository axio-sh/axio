# Axio

Axio is a terminal coding agent in development at Umbral. The first
milestone is a small Rust executable with a predictable command line.
It currently supports help and version reporting. Model connections,
session storage and updates are still to come.

## Commands

| Command | Result |
| --- | --- |
| `axio` or `axio --help` | Show usage |
| `axio --version` | Print the package version |

`ax` is the intended shortcut. This repository does not install it or
replace an existing executable. There is no published build yet.

## Contributing

Contributions are welcome. Start with a [bug report](https://github.com/axio-sh/axio/issues/new/choose),
a documentation improvement or a small fix. For larger changes, discuss
the idea in an issue first. See [Contributing](CONTRIBUTING.md) for how
we review and merge changes.

Please report sensitive issues [privately](SECURITY.md).

## Development

The [entry point](src/main.rs) has no external dependencies. The
[command tests](tests/cli.rs) describe its behaviour. GitHub Actions runs
the [checks](.github/workflows/ci.yml) on Linux, macOS and Windows with
the [pinned Rust toolchain](rust-toolchain.toml).

## Licence

[Apache License 2.0](LICENSE)
