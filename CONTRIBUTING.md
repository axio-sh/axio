# Contributing to Axio

We welcome contributions. While the repository is private, you need an
invitation. Once it is public, outside contributors can use a fork and
the same review process.

## Choosing a change

- Open a focused PR directly for a documentation correction or a small,
  reproducible bug fix. Include the steps that demonstrate the problem.
- For a larger fix, new command, feature, runtime dependency or change to
  a default, open an issue first. Wait for a maintainer to agree on the
  scope before building it.
- For a sensitive issue, follow the [private reporting guide](SECURITY.md).

Base a short-lived branch on current `main`. Keep one outcome per PR,
including its tests and documentation. Start with a draft while the work
is in progress. Use a Conventional Commit title such as
`fix(cli): explain unsupported arguments`. Describe how a reviewer can
verify the change and flag any compatibility risks.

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

GitHub Actions checks formatting, lint and tests on hosted runners.
Lint and test commands must include `--workspace` so the engine’s tests
run alongside the root CLI tests. Keep local work to editing, reviewing
diffs and Git operations. For behaviour changes,
show the failing regression on the draft before pushing its fix. The CI
workflow reads repository contents and requires no provider credentials.

Tests own their temporary files, listeners and child processes. Clean
them up on success, failure and early return. Use a private temporary
directory per fixture and wait for child processes to exit. CI also
checks that the test run leaves its temporary directory empty.

## Merging

Maintainers may merge their own routine changes. A maintainer reviews
outside contributions before merging. Get a second review for changes
to authentication, data access, workflow permissions or publishing.

1. Check the final diff and resolve blocking feedback. Confirm the branch
   still integrates with the current base.
2. Verify successful Linux, macOS and Windows jobs for the latest PR
   revision. Rerun interrupted jobs and investigate failures. A missing
   result needs verification.
3. Squash with the reviewed PR title. Check the resulting commit on
   `main` and its hosted results before removing the temporary branch.

Maintainers verify these conditions manually while the private repository
lacks enforced branch protection. Dependency updates follow the same
process. Merging does not publish a release.
