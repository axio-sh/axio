# First alpha rehearsal

The candidate version is `0.1.0-alpha.1`. No release is implied by the
version in Cargo. The manual [workflow](../.github/workflows/rehearse.yml)
can read repository contents. Each hosted runner builds and tests an
unsigned archive locally. No archive or binary is uploaded. Only the
check results and build logs are visible on GitHub. The workflow cannot
tag or publish. A private candidate is separate from a public release.

## What remains for alpha.1

The source build and unsigned package rehearsal are available. Use the
[performance ledger](performance.md#ledger) for measurements tied to a
specific revision. A previous run cannot validate a later candidate.

On 15 December 2026 UTC, [rehearsal 49602696187, attempt 1](https://github.com/axio-sh/axio/actions/runs/49602696187/attempts/1)
passed on all three targets at `f6f2a77`. Each job tested the extracted
unsigned executable and recorded its digest. The runners discarded the
archives. Repeat the rehearsal on the commit selected for release.

| Area | Evidence still needed for publication |
| --- | --- |
| Candidate | All three jobs pass together on the chosen commit. Review release notes, migration steps and public guides at that revision. |
| Installation | Clean-host install, coexistence with earlier commands, interrupted update, rollback and removal on supported systems. |
| Daily use | Record real tasks with an approved provider and track the [Stage 07 evaluation](roadmap.md#07--first-usable). |
| Distribution | Approve signing identities, verify signed packages and the manifest, then approve the prerelease tag and publication. |

See [Before publication](#before-publication) for the checks and approvals.
The [longer roadmap](roadmap.md#current-position) also includes work for
later releases.

## Rehearse on main

1. Check that the intended features are merged. Run **Alpha rehearsal**
   manually on main. Verify the workflow SHA and require all three jobs
   to pass. Each platform runs full workspace checks before packaging.
   Linux also checks formatting, privacy and CI scripts.
   Optionally enable
   `terminal_latency` for [first frame and idle echo](performance.md#terminal-latency-of-a-prebuilt-binary)
   on Linux and macOS. The results go to the job log. Missing a timing
   target is advisory. Failure to complete the measurement fails the job.
2. The pinned Rust toolchain builds the locked ship profile for each
   native target. Each job extracts the archive into a temporary folder
   and checks the version, full revision, help and a scripted offline
   task with isolated settings. It then moves that executable to
   `axio-alpha` (with `.exe` on Windows) beside synthetic `axio` and
   `ax` files in the temporary home. Help must show `axio-alpha`.
   Help, setup and recovery commands follow the launcher name for
   `axio-alpha`, `axio-beta` and `axio-dev`. Other names use `axio`.
   The product name in `--version` and the settings paths stay the same.
   The renamed binary runs `config get model --json` with two different
   `AXIO_DIR` folders. Each must return the model in that folder's
   `user-settings.json` with the user layer as its source. A separate
   process runs `ask --continue` with the original project and data folder.
   The check removes the renamed binary, verifies the original archive
   again and extracts a fresh copy.
   That copy must report the same revision and continue the same session.
   It must still report the original model setting. Both settings files
   must remain byte-identical, and the second folder must contain only
   its settings file. This checks settings
   selection without saving keys or testing the native credential store.
   All three prompts must appear in order in one log under `AXIO_DIR`.
   Each continuation must preserve all previous log bytes. It
   checks that the synthetic command files and legacy fixtures in
   `~/.axio`, `AXIO_HOME` and the project's `.axio` stay byte-identical.
   This checks for changes on disk only. It cannot detect reads.
   All requests use a local script.
   No provider is contacted.
3. Each build job recomputes its archive digest and size after the
   smoke test and checks them against the packaging record. Both
   extracted executables must match the build output by SHA-256.
   The final JSON line of the packaging step records `status`
   (`unsigned-rehearsal`), `version`, `archive` and `executable`.
   Both objects include `bytes` and `sha256`. The archive also records
   its name, binary name, target and full commit. These measurements
   describe only that run and cannot authenticate downloads. Confirm
   all three jobs succeeded for the same commit and attempt. On
   failure, fix the cause and rerun all jobs on the intended commit.
   The runners discard the files. The optional local index command
   requires a complete set of archives and is not run by the workflow.

| Runner | Target | Contents |
| --- | --- | --- |
| macOS ARM64 | `aarch64-apple-darwin` | `axio` and LICENSE in tar.gz |
| Linux x86-64 | `x86_64-unknown-linux-gnu` | `axio` and LICENSE in tar.gz |
| Windows x86-64 | `x86_64-pc-windows-msvc` | `axio.exe` and LICENSE in zip |

Windows interactive use remains tier 2. The archived binary runs on the
build host during rehearsal. Clean-machine compatibility, installation,
uninstallation and recovery from an interrupted update need separate
evidence. The rehearsal changes PATH only for the temporary child processes.
It tests explicit executable paths and synthetic files. A separate
archive test checks that retrying an interrupted extraction leaves the
partial folder alone and succeeds in a fresh folder. These checks cover
same-version recovery only. They do not exercise a system installer,
cross-version rollback, a real earlier executable or shell aliases.

## Before publication

- Record clean-machine results, including a pre-existing `axio` and
  `ax`. Follow [decisions 8 and 15](decisions.md). Leave earlier data
  alone. Describe any executable replacement and obtain consent first.
- Record real-task acceptance separately after provider approval.
  Scripted results alone do not establish live reliability.
- Review the changelog section for this exact version with breaking
  changes first. Check the README, command help and migration notes
  against the release commit.
- Obtain owner approval for signing identities and the verification
  key distributed independently of the downloads. Sign and notarise the
  macOS build. Package the final signed executables, repeat the tests,
  recompute archive digests and verify a signed manifest. Do not promote
  a rehearsal checksum or claim a signature based on a hash alone.
- Obtain explicit approval for tagging and publishing a GitHub
  prerelease at `v0.1.0-alpha.1`. Keep Web promotion separate. Give Web
  the release ID, exact tag, commit, versioned release notes and verified
  asset list. On withdrawal remove download offers and leave earlier
  installations and data untouched. Never move the tag.
- Verify the [public content contract](public-docs.md) and every source
  in [the allowlist](public.json) at the exact release commit. Run
  `just check`, `python3 -B -m unittest discover -s .github/ci` and
  `python3 -B -m unittest discover -s scripts`.
  Check the guide on clean hosts, review migration and rollback steps
  and confirm the release channel and signed asset inventory. Keep
  prereleases out of stable feeds. Website rollout is a separate review.
