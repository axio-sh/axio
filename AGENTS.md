# Axio

Read [CONTRIBUTING.md](CONTRIBUTING.md) before editing. This standalone
Rust workspace contains the root `axio` CLI and the engine, runtime,
terminal renderer and provider codecs under `crates/`. See
[architecture](docs/architecture.md) for ownership and interruption
limits. CLI tests are in `tests/cli.rs`.

- Keep changes focused. Check Git status first and preserve unrelated work.
- For fast feedback, run `just check` (`scripts/check.sh`). It runs CI's
  formatting, lint and test commands for the whole workspace with the
  pinned toolchain and names the commit it checks. It refuses a build
  folder outside the checkout, since a shared one can test another
  checkout's code, and fails if `HEAD` moves during the run. Run
  `cargo clean` once a checkout's work is handed off. GitHub Actions
  remains authoritative for cross-platform verification and merging, so
  inspect its results for the exact commit. Keep benchmarks and release
  builds on hosted runners.
- Use synthetic inputs and clean up resources on every exit path. Keep
  personal identifiers and machine paths out of files and commit metadata.
- Get approval before adding runtime dependencies outside the
  [approved set](docs/decisions.md#1--foundation-dependencies-and-size-budget)
  or calling live providers.
- Plan against the [capability specification](docs/capabilities/README.md)
  and [target architecture](docs/target-architecture.md). A change to a
  capability's behaviour updates its status and evidence in the same PR.
- Describe Axio in its own terms. Do not compare Axio with other coding
  agents or cite them as design references in the repository. Open
  protocols and formats that Axio implements, and development tools the
  project uses, are fine to name.

## Orchestration and pull requests

- For solo work, reuse the assigned worktree or start a branch from
  current `main`. Own the change through verification and handoff.
- For coordinated work, the orchestrator assigns each agent a scope,
  base revision and expected checks. Give concurrent writers separate
  worktrees. Sequence overlapping edits and keep reviews read-only.
- Each agent hands back its branch and commit or pending diff, check
  results, blockers and next step. Keep worktrees available until the
  handoff is complete and the work is recoverable.
- CI runs on every push to an open PR, and macOS runners can queue for
  minutes. Finish the CHANGELOG entry and other predictable follow-up
  edits before the PR opens, so CI runs once per PR. Link the entry to
  the latest issue or PR number plus 1, checked just before the final
  commit.
- Before handing back, merge current `origin/main` if
  `git merge-base --is-ancestor origin/main HEAD` fails, never rebase or
  force-push, and run `just check` again. Where the Windows target is
  installed, also run
  `cargo clippy --locked --workspace --all-targets --target x86_64-pc-windows-msvc -- -D warnings`.
  A branch that conflicts with `main` gets no CI run.
- Agents push their finished branch, which starts no CI, and do not
  open the PR. The lead or owner reviews the branch and opens it.
- Linux and Windows are required for code changes. Investigate macOS
  failures even while that PR check is advisory. Release rehearsal needs
  all three platforms. Performance reports run nightly and on demand.
- The orchestrator reviews and integrates related changes on one branch,
  runs `just check` on the combined result and owns the PR and final
  handoff. Share the PR link when open. Use one PR per outcome, even
  when several agents contribute.
- Use a [pull request](CONTRIBUTING.md#pull-requests) for changes to
  `main`. Never push directly to `main`. Commit, push, open a PR, merge,
  tag or publish only with the owner's authorization.
