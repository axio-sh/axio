# Axio

Axio is a terminal coding agent in development at Umbral. This first version
provides the command line entry point, help and version reporting. It has no
model connection, session storage or update service.

| Command | Result |
| --- | --- |
| `axio` or `axio --help` | Show usage |
| `axio --version` | Print the package version |

`ax` is the intended shortcut. This repository does not install it or
replace an existing executable. There is no published build yet.

## Development

The repository contains one Rust binary with no external crates. The
[command tests](tests/cli.rs) describe the public behaviour. GitHub Actions
runs the [checks](.github/workflows/ci.yml) on Linux, macOS and Windows.
See [Contributing](CONTRIBUTING.md) for the development process.

## Licence

[Apache License 2.0](LICENSE)
