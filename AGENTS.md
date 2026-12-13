# Axio

Read [CONTRIBUTING.md](CONTRIBUTING.md) before editing. This standalone
Rust workspace contains the root `axio` CLI and the dependency-free
`crates/axio-core` engine. See [architecture](docs/architecture.md)
for ownership and interruption limits. CLI tests are in `tests/cli.rs`.

- Keep changes focused. Check Git status first and preserve unrelated work.
- For fast feedback, run `just check` (`scripts/check.sh`). It runs CI's
  formatting, lint and test commands for the whole workspace with the
  pinned toolchain. GitHub Actions remains authoritative for
  cross-platform verification and merging, so inspect its results for
  the exact commit. Keep benchmarks and release builds on hosted runners.
- `just` lists helpers for status, review, local checks, worktrees and
  pull requests, described in the
  [development setup](CONTRIBUTING.md#development-setup).
- Use synthetic inputs and clean up resources on every exit path. Keep
  personal identifiers and machine paths out of files and commit metadata.
- Get approval before adding runtime dependencies or calling live providers.
- Commit, push, merge, tag or publish only within the owner's authorization.
