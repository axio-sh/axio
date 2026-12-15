# Contributing to Axio

We welcome contributions. Outside contributors work from a fork and
follow the same review process. A maintainer approves the workflow runs
for their pull requests before CI starts.

## Choosing a change

- Open a focused PR directly for a documentation correction or a small,
  reproducible bug fix. Include the steps that demonstrate the problem.
- For a larger fix, new command, feature, runtime dependency or change to
  a default, open an issue first. Wait for a maintainer to agree on the
  scope before building it.
- For a sensitive issue, follow the [private reporting guide](SECURITY.md).

## Pull requests

Start a short-lived branch from current `main` and open a PR against
`main`. Keep each PR focused on one outcome, including its tests and
documentation. Split unrelated changes into separate PRs. Open a draft
only when you want early feedback, since CI runs on every push to it.

Use a Conventional Commit title such as `fix(cli): explain unsupported arguments`.
Keep it within 72 characters and use a lowercase imperative subject
without a trailing period. The title becomes the squash commit subject.

If users can notice the change, add an entry under Unreleased in
[CHANGELOG.md](CHANGELOG.md), with breaking changes in their own
section.

Every push to an open PR runs CI again, on all three platforms unless
the PR changes only documentation, and macOS runners can wait several
minutes for a machine. Finish the work before the PR opens, so CI runs
once per PR:

- Write the CHANGELOG entry and make the other follow-up edits you can
  predict, such as links and documentation, before opening the PR.
- Issues and PRs share one sequence of numbers, so the new PR's number
  is the latest issue or PR number plus 1. Use it for the CHANGELOG
  link, and check it again just before the final commit:
  `gh api 'repos/axio-sh/axio/issues?state=all&per_page=1' --jq '.[0].number'`.
- Before handing back or opening, merge current `origin/main` into the
  branch if it is behind, then run `just check` again. Check with
  `git merge-base --is-ancestor origin/main HEAD`, since
  `git log origin/main..HEAD` hides an old base. Merge rather than
  rebase or force-push. A branch that conflicts with `main` gets no CI
  run at all.
- Where the `x86_64-pc-windows-msvc` target is installed, also lint for
  Windows, since Windows-only lints otherwise fail only on its runner:
  `cargo clippy --locked --workspace --all-targets --target x86_64-pc-windows-msvc -- -D warnings`.
  A Linux lint from macOS fails on `openssl-sys`, so leave that to CI.
- Pushing a branch starts no CI. An agent pushes its finished branch
  and hands it back. The lead or owner reviews it and opens the PR.

Use the [PR template](.github/pull_request_template.md) to explain what
changed and why. Give a reviewer a way to reproduce the result. List the
checks you ran, their results and any gaps. Flag compatibility risks or
required migration steps. Request review when the diff is ready and
local checks pass.

## Development setup

You need Git. The [GitHub CLI](https://cli.github.com), signed in with
`gh auth login`, shows pull requests and their checks. Local checks need
[rustup](https://rustup.rs) with the toolchain pinned in
[rust-toolchain.toml](rust-toolchain.toml), including rustfmt and clippy.

[just](https://just.systems) is optional. The [Justfile](Justfile) holds
shortcuts, tested with just 1.59. Each recipe prints the `git`, `gh` or
[script](scripts) command it runs, so you can run that directly. Only
`check` and `live` build, and only `live` calls paid providers; the
others only read.
`doctor` hides account details. `review` masks standard Git email fields.
Check commit subjects and trailers for personal details before sharing.

| Command | Shows | Exit status |
| --- | --- | --- |
| `just` | The available recipes | 0 |
| `just doctor` | Tool versions, GitHub sign-in and whether the commit email is a no-reply address | 1 only without Git |
| `just status` | This checkout, its branch and local changes | Git's |
| `just review [base]` | Commits, names, trailers and files changed since the branch split from the base (default `main`) | Git's |
| `just worktrees` | Every worktree of the repository | Git's |
| `just check` | The commit, then formatting, lint and tests for the whole workspace, stopping at the first failure | The failing command's, or 1 for a build folder outside the checkout or a moved `HEAD` |
| `just pr` | `gh pr view` and `gh pr checks` for the branch, in the terminal | gh's |
| `just docs [term]` | The Markdown files, or lines that mention a term | 1 without a match |
| `just live [options]` | A [live check](#live-checks) of the paid providers within the monthly spending cap; `--dry-run` spends nothing | 0 when every run passed |

Run the CLI with `cargo run` or from `target/`. Do not run
`cargo install --path .`, which would replace an `axio` or `ax` installed
by an earlier release
([decision 15](docs/decisions.md#15--earlier-executables)).

### Worktrees

Use the worktree your tool created for the task. If you need to create
one manually, start from the latest remote branch.

```sh
git fetch origin
git worktree add --no-track -b fix-help ../axio-fix-help origin/main
```

A new worktree needs no setup. It builds into its own ignored `target`
folder; do not share one build folder between checkouts (see
[local checks](#local-checks)). Let the tool that created it handle
cleanup. Once its work is handed off or its pull request merges, run
`cargo clean` in the worktree: each checkout's build output can take
gigabytes, and as ignored local files it can stop the tool from
removing the worktree. For a manual worktree, follow the
[merge checks](#merging) and confirm no one is using it and no local
work remains, including ignored files, before running
`git worktree remove ../axio-fix-help`.

### Local checks

`just check` runs the formatting, lint and test commands from CI in
order, with the pinned toolchain, and stops at the first failure:

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

It exits with the failing command's status. It never rewrites files or
installs a toolchain; run `cargo fmt --all` yourself to apply formatting.
It uses at most four build jobs and test threads.

Before building, it asks `cargo metadata` where Cargo will build, which
accounts for `CARGO_TARGET_DIR`, `CARGO_BUILD_TARGET_DIR`,
`CARGO_BUILD_BUILD_DIR` and every Cargo configuration file. It stops if
that folder is outside the checkout, even through a symbolic link:
Cargo judges freshness by file times, so in a folder shared with
another checkout, this checkout's older sources can look fresh against
the other's outputs, and the tests would run the other checkout's code.
Each worktree therefore keeps its own build cache in its ignored
`target` folder. The script prints the commit it checks and whether
tracked files have uncommitted changes, and fails if `HEAD` moves
during the run. At the end it prints the build folder's size as a
reminder to run `cargo clean` once the work is handed off.

The script runs on macOS and Linux. It compares POSIX paths, so under
Git Bash on Windows it refuses every build folder; on Windows, run the
three commands above directly from the checkout.

Local checks are fast feedback on one platform. GitHub Actions remains
authoritative: it runs on Linux, macOS and Windows, checks privacy and
catches leftover temporary files. CI runs for each pull request
revision and each push to `main`, and `just pr` shows the latest
checks. Uncommitted work has no hosted result. [Merging](#merging) lists
what must pass.

### T3 Code

[t3.json](t3.json) starts new T3 Code threads in their own worktree and
declares six actions for these recipes. In the thread details
panel, open the project actions menu. Under **From t3.json**, select
each action you want to import. Actions run in the thread's checkout
and use `just -f Justfile` to avoid picking up a parent directory's
justfile. None runs automatically.

Imported actions are copies, so later changes to `t3.json` do not
update them. The menu offers an entry only while no imported action
shares its name or command. To update an action, delete the old copy
in its editor, then import the entry again.

## Before pushing

Review `git diff --cached` and the author and committer shown by
`git log -1 --format=fuller`. Use your GitHub username and
[GitHub no-reply address](https://docs.github.com/en/account-and-profile/how-tos/email-preferences/setting-your-commit-email-address).
Inspect any trailers and the final squash message too. Hosted checks
run after a push, so they cannot prevent the first disclosure.

Use synthetic examples. Keep credentials, local paths, real sessions,
personal data, build output and generated caches out of commits. CI
checks commit metadata and tracked files for machine-local addresses
and common home paths. It also flags tracked files matching the root
`.gitignore`. These checks cover only those patterns.

## Verification

GitHub Actions checks formatting, lint and tests on hosted runners and
is authoritative for merging. Lint and test commands must include
`--workspace` so the engine’s tests run alongside the root CLI tests.
Run [local checks](#local-checks) for fast feedback before pushing.
Keep benchmarks and release builds on hosted runners. The CI workflow
reads repository contents and requires no provider credentials.

Behaviour changes are test-driven. Write the regression test first, run
it against the unchanged code and see it fail, then make it pass. Show
that evidence under "How to verify" in the PR description: the test's
name, the command and the failing result before the fix. The regression
test stays in the final change. CI then runs once, on the finished
change, so a PR needs no failing draft run.

Verification is [tiered](docs/decisions.md#4--verification-weight).
Routine CI runs for every change. The
[size ledger](docs/performance.md#how-these-are-measured) and allocation
counters run for every pull request that changes more than
documentation. Give a reason in the PR for an
executable that grows by more than 50 KB; growth above 5% fails until an
owner adds the `size-approved` label. An allocation count or byte total
that rises above 5% for any workload fails until an owner adds the
`allocations-approved` label. Only the owner adds or removes these
labels. Either change judges the sizes and counts that the latest full
run saved for the PR's head commit again, without rebuilding: each
platform's check reruns on Linux in about a minute, after any full run
still measuring that platform finishes. The labels are read when the
gates are judged, so one added during a full run counts too. Other
labels start no job.
Performance jobs run only when a measured path changes, and a full
hosted record is made when a stage completes. Record new performance results as rows in the
[ledger](docs/performance.md#ledger).

The [Resume timing](.github/workflows/resume.yml) workflow times a
1,000-turn resume on all three platforms and fails past the 50 ms
target ([decision 23](docs/decisions.md#23--resume-timing-schedule)).
It runs nightly against `main` and when started by hand. It also runs
after a push to `main` that changes `axio-runtime` or a crate it links,
any Cargo manifest, the lockfile, the toolchain, Cargo configuration or
the timing itself, and on any doubt. A push it skips says why in the
run's summary. Pull requests never time a resume, since wall time on
shared runners is too noisy to gate them, and its jobs are not
required checks.

A pull request that changes only documentation gets a shorter check
([decision 22](docs/decisions.md#22--documentation-only-pull-requests)).
A first job, `classify`, compares the PR's merge commit with its base
in Git. Documentation means regular Markdown files, added, changed,
deleted or renamed, outside any `.github`, `crates`, `src`, `tests`,
`test`, `scripts`, `benches`, `examples` or fixture folder, and not
named `AGENTS.md`, which Axio reads. When every changed file is
documentation, each `check (…)` job runs on Linux under its usual name.
It checks privacy, runs the CI scripts' tests and lists in its job
summary the files and every step it skipped, with the reason. Anything
else, including an empty diff or any doubt or error, runs full CI.
`main` checks a documentation-only change in full once it merges, on
the push or in the nightly run, which catches a change classified
wrongly. A test in
[test_changes.py](.github/ci/test_changes.py) fails if a Rust or Python
source in a skipped step starts reading Markdown. The public guide
checks run in the privacy step even for documentation-only changes.
Update [the public sources](docs/public-docs.md) with supported behaviour. An approval label on a
documentation-only PR repeats these checks, since nothing was measured
for it to approve.

A push to `main` reuses full platform evidence instead of rebuilding
when Git and the Actions API show that its tree already passed full CI
([decision 24](docs/decisions.md#24--equivalent-runs-on-main)). The
`classify` job looks for the last full run of the pull request that
merged as the commit, or of an earlier commit on `main` with a
byte-identical tree. A push whose every change since the nearest earlier
commit with such a run is documentation, by the rules above, reuses that
commit's run instead. Its summary says so and never calls it evidence
for the push's own tree, and a later push compares with that commit, not
with the push. Only a run of this repository's `ci.yml` whose three
`check (…)` jobs ran in full on their own hosted runners and passed
every step counts. Documentation-only checks, approval-label
rejudgements and runs that reused evidence never do, and a push that
changes anything under `.github/` never reuses. Each `check (…)` job
still starts on its own platform and skips the build and tests only if
its runner image is the one the evidence recorded. Linux still checks
privacy and the CI scripts. Any doubt or error runs full CI, and each
run's summary says which case applied and why. A nightly run verifies
`main`'s head in full unless the head has a full run of its own.
[evidence.py](.github/ci/evidence.py) holds the rules, and its tests
cover them.

A job that no hosted runner acquires, as happens while GitHub's macOS
runners are short of capacity, fails its run without running a step.
The [Re-run unacquired jobs](.github/workflows/rerun.yml) workflow
re-runs such jobs once
([decision 26](docs/decisions.md#26--re-runs-after-runner-shortages)):
only for the first attempt of a failed CI or Resume timing run, only
when every job that did not pass has no runner, no steps and GitHub's
annotation that no runner acquired it, and, for CI, only while the run
still has its pull request's or `main`'s head. A job that started, a
later attempt, a run started by hand or any doubt re-runs nothing, and
the workflow's summary says why. If no runner acquires the re-run job
either, re-run it by hand. [rerun.py](.github/ci/rerun.py) holds the
rules, and its tests cover them.

Live provider runs are [live checks](#live-checks): a maintainer starts
them by hand from their own terminal, within the owner's monthly
spending cap. Routine CI never calls a paid provider.

Tests own their temporary files, listeners and child processes. Clean
them up on success, failure and early return. Use a private temporary
directory per fixture and wait for child processes to exit. CI also
checks that the test run leaves its temporary directory empty.

## Live checks

A live check runs Axio against the paid providers, OpenAI and
Anthropic, on a small synthetic task. Every check shares one cap of
US$10 a calendar month (UTC) across all providers
([decision 18](docs/decisions.md#18--live-check-budget)). Only a
maintainer starts one, by hand, from their own terminal, with keys from
their own environment. No workflow runs it, GitHub holds no provider
key, and routine CI never calls a paid provider.

```sh
just live --dry-run   # the worst case and the month's budget; spends nothing
just live             # every provider
just live --provider openai --openai-model gpt-5.4-mini
```

`just live` builds `axio` from the checkout with `cargo build --locked`,
then runs [`scripts/live.py`](scripts/live.py), which needs only
Python 3. Each run takes its key from its own provider's variable,
`OPENAI_API_KEY` or `ANTHROPIC_API_KEY`, and receives no other key. The
default models are the cheapest suitable ones in the catalogue,
`gpt-5.4-nano` and `claude-haiku-5-5`. A model whose catalogue entry
lacks prices or a context window is refused, since its cost is unknown.

Before anything starts, the check prints the most each run could cost,
what the month has spent and what is left. It refuses to start when the
worst case is more than what is left. A run stops once its requests
cost its allowance, US$0.05 unless `--allowance` sets another. Replies,
automatic compaction's summary requests included, count at their
estimated cost. A request Axio sent again after a failure that may have
been billed, and a summary request that failed, count at a request's
worst case.
[Live checks](docs/architecture.md#live-checks) explains the bound.

The spending record is `live-spending.json` in Axio's data folder:
`$XDG_DATA_HOME/axio`, or `~/.local/share/axio`, on Linux and macOS, and
`%LOCALAPPDATA%\axio` on Windows. `AXIO_LIVE_RECORD` names another
file. Totals are per machine. Each run is recorded at its worst case
before it starts and settled at its estimated cost when it ends, so a
check that crashes leaves its run counted at the worst case. When a
stage completes, summarise its live runs in the docs. The check refuses
a record in `~/.axio` or `~/.config/axio`, which an earlier, separate
Axio install uses, and points Axio's own folders at a temporary folder
for each run, so neither it nor its tests touch anything there.

The check's own tests run offline in CI with
`python -B -m unittest discover -s scripts`. They drive a fake `axio`,
and the built one against loopback servers, with synthetic keys and a
temporary record.

## Merging

Maintainers may merge their own routine changes. A maintainer reviews
outside contributions before merging. Get a second review for changes
to authentication, data access, workflow permissions or publishing.

1. Check the final diff and resolve blocking feedback. Confirm the branch
   still integrates with the current base.
2. Verify successful Linux, macOS and Windows jobs for the latest PR
   revision. For a documentation-only PR all three run on Linux, and
   their summaries list what they skipped. Jobs that no runner acquired
   on the first attempt are re-run once automatically. Rerun other
   interrupted jobs and investigate failures. A missing result needs
   verification.
3. Squash with the reviewed PR title. Check the resulting commit on
   `main` and its hosted results before removing the temporary branch.

A ruleset on `main` enforces part of this: every change arrives through
a pull request, needs successful Linux, macOS and Windows checks and
merges by squash, and force-pushes and deletion are refused. Maintainers
check the rest by hand. Dependency updates follow the same process.
Merging does not publish a release.
