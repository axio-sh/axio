# Axio

Read [CONTRIBUTING.md](CONTRIBUTING.md) before editing. This standalone
Rust package has no parent workspace dependency. The executable is
`axio`. Its entry point is `src/main.rs` and its CLI tests are in
`tests/cli.rs`.

- Keep changes focused. Check Git status first and preserve unrelated work.
- Use GitHub-hosted Actions for builds, formatting checks, lint, tests and
  benchmarks. Inspect the results for the exact commit. Do not run local CI.
- Use synthetic inputs and clean up resources on every exit path. Keep
  personal identifiers and machine paths out of files and commit metadata.
- Get approval before adding runtime dependencies or calling live providers.
- Commit, push, merge, tag or publish only within the owner's authorization.
