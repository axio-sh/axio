# Contributing to Axio

Work from this repository on a short-lived branch based on `origin/main`.
Use a focused draft pull request with a Conventional Commit title.

## Before pushing

Review the staged diff and commit metadata. Use your GitHub username and
GitHub no-reply address. Check co-author trailers and the final squash
message too. A hosted check runs after a push, so it cannot prevent the
first disclosure.

Use synthetic examples. Keep credentials, local paths, real sessions,
personal data, build output and generated caches out of commits.

## Verification

GitHub Actions handles formatting, linting and tests. Keep local work to
editing, reading diffs and Git operations. For behaviour changes, show
the regression on the draft before pushing its fix. Review the latest
commit's results on Linux, macOS and Windows before merging.

Tests own their temporary files, listeners and child processes. Clean
them up on success, failure and early return. Use a private temporary
directory per fixture and wait for child processes to exit. CI also
checks that the test run leaves its temporary directory empty.

The package version describes the source. Merging changes does not
publish a release.
