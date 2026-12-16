# First alpha

The first alpha is `0.1.0-alpha.1`. It ships as an opt-in GitHub
prerelease of unsigned archives with published SHA-256 checksums
([decision 28](decisions.md#28--stage-07-acceptance-and-the-unsigned-alpha)).
[`v0.1.0-alpha.1`](https://github.com/umbral-au/axio/releases/tag/v0.1.0-alpha.1)
was published on 16 December 2026 from `581fc33`, after the rehearsal
and the release run passed on all three platforms.
Signing and notarisation follow in a [later release](#later-releases).
The version in Cargo implies no release. Only the owner publishes one.

Two manual workflows build the same archives with the same checks.
[Alpha rehearsal](../.github/workflows/rehearse.yml) can only read
repository contents. Each hosted runner builds and tests an unsigned
archive locally, then discards it. Only the check results and build
logs are visible on GitHub, and the workflow cannot tag or publish.
[Alpha release](../.github/workflows/release.yml) repeats those builds
and checks and keeps each archive as a workflow artifact for seven
days. Anyone signed in to GitHub can download those from the run until
they expire. Its final job, the only one that can write to the
repository, creates a draft prerelease from them. It never tags or
publishes. The owner publishes the draft by hand.

## What remains for alpha.1

The source build, the unsigned package rehearsal and the release
workflow are available. Use the
[performance ledger](performance.md#ledger) for measurements tied to a
specific revision. A previous run cannot validate a later candidate.

On 15 December 2026 UTC, [rehearsal 49602696187, attempt 1](https://github.com/axio-sh/axio/actions/runs/49602696187/attempts/1)
passed on all three targets at `f6f2a77`. Each job tested the extracted
unsigned executable and recorded its digest. The runners discarded the
archives. The release run repeats the rehearsal on the commit selected
for release.

| Area | Evidence still needed for publication |
| --- | --- |
| Candidate | All three jobs pass together on the chosen commit. Review release notes, migration steps and public guides at that revision. |
| Installation | Clean-host install, coexistence with earlier commands, interrupted update, rollback and removal on supported systems. |
| Daily use | Record [Stage 07](roadmap.md#07--first-usable) acceptance on the evidence [decision 28](decisions.md#28--stage-07-acceptance-and-the-unsigned-alpha) sets out. |
| Distribution | Run **Alpha release** on the chosen commit, review the draft, its notes and checksums, and publish it with the owner's approval. Signing and notarisation follow in a later release. |

See [Before publication](#before-publication) for the checks and approvals.
The [longer roadmap](roadmap.md#current-position) also includes work for
later releases.

## Rehearse on main

1. Check that the intended features are merged. Run **Alpha rehearsal**
   manually on main. Verify the workflow SHA and require all three jobs
   to pass. Each platform runs full workspace checks before packaging.
   Linux also checks formatting, privacy and CI scripts.
   Optionally enable
   `terminal_latency` for [first frame, idle echo and streaming echo](performance.md#terminal-latency-of-a-prebuilt-binary)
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
   The rehearsal's runners discard the files. The release workflow
   keeps them and runs the index command, which requires a complete
   set of archives ([release a draft](#release-a-draft)).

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

Publish `v0.1.0-alpha.1` only when all of these hold:

- The release run's three build jobs, which run the rehearsal's checks,
  pass together in one attempt on the commit the draft targets. Publish
  only the checksums that run computed from its own archives, never
  those of an earlier rehearsal, and never claim a signature based on a
  hash alone.
- `CHANGELOG.md` has a finished section for this exact version, with
  breaking changes first. The release workflow refuses a section whose
  heading still says unreleased.
- The README, command help and migration notes match the release
  commit, including [Install the alpha](../README.md#install-the-alpha).
- Clean-machine results are recorded. For alpha.1 these are the
  release run's own build jobs: each starts on a fresh hosted runner
  and tests the extracted executable as `axio-alpha` beside synthetic
  `axio` and `ax` files, which stay byte-identical. Installation on a
  physical machine, upgrades and removal are tested before a later
  release. Follow [decisions 8 and 15](decisions.md). Leave earlier
  data alone. The alpha installs as `axio-alpha` and replaces nothing.
- [Stage 07](roadmap.md#07--first-usable) acceptance is recorded on the
  evidence [decision 28](decisions.md#28--stage-07-acceptance-and-the-unsigned-alpha)
  sets out. Scripted results alone do not establish live reliability.
- The [public content contract](public-docs.md) and every source in
  [the allowlist](public.json) are verified at the exact release
  commit. Run `just check`,
  `python3 -B -m unittest discover -s .github/ci` and
  `python3 -B -m unittest discover -s scripts`. Check the guide on clean
  hosts, review migration and rollback steps and confirm the release
  channel and asset inventory. Keep prereleases out of stable feeds.
- The owner explicitly approves publishing the draft, at the time.
  Never move the tag.

Keep Web promotion separate. [Web's release review](public-docs.md#release-review)
requires signature evidence for each asset it offers, so it does not
offer the unsigned alpha. Give Web the release ID, exact tag, commit,
versioned release notes and verified asset list. On withdrawal remove
download offers and leave earlier installations and data untouched.
Website rollout is a separate review.

## Release a draft

1. Run **Alpha release** from main with the tag `v0.1.0-alpha.1`, from
   the Actions tab or with
   `gh workflow run release.yml --ref main -f tag=v0.1.0-alpha.1`.
   Running a workflow needs write access to the repository.
2. The first job checks the request before anything is built. It
   refuses a run from any other branch or tag, a tag other than `v`
   followed by the version in Cargo, a checkout that is not the
   dispatched commit, a changelog section that is missing, empty,
   marked unreleased or without breaking changes first, and a tag or
   release that already exists. Its token can only read, so it cannot
   see drafts.
3. The three build jobs are the rehearsal's, step for step. Each also
   keeps its archive and build record as the artifact
   `axio-TARGET-attempt-N`.
4. The final job runs only once all three have passed. It downloads the
   artifacts from its own attempt, recomputes each archive's size and
   SHA-256 against its build record, which must name the same commit,
   and writes `SHA256SUMS` in the format `sha256sum --check` reads. It
   repeats the first job's checks with write access, which also finds
   drafts. It then creates a draft prerelease that targets the full
   commit, with the three archives and `SHA256SUMS`. The notes are the
   changelog section, with repository links pinned to that commit,
   followed by a short section that says the archives are unsigned and
   what the checksums show.
5. Review the draft. Its target is the run's commit and it has four
   assets. Download them, check them as [Verify a download](#verify-a-download)
   describes, and compare each archive's SHA-256 with the last line of
   its build job's packaging step. Read the notes.
6. With the owner's explicit approval, publish the draft as a
   prerelease, not as the latest release. Publishing creates the tag at
   the draft's commit.

If a job fails, fix the cause and run all jobs again, never only the
failed ones: the final job accepts archives only from its own attempt.
If the run created a draft, delete it before running the workflow
again, since the check refuses any existing release, draft or not.
Never move or reuse a published tag.

## Verify a download

The alpha's archives are unsigned. The macOS build has no Developer ID
signature and is not notarised, and the Windows build has no
Authenticode signature. Each release lists the SHA-256 of every archive
in `SHA256SUMS`. A matching checksum shows that your download is the
file the release published, undamaged. It does not show who built it:
the checksums come from the same release page as the archives, so
anyone able to replace one could replace the other.

Download your platform's archive and `SHA256SUMS` into one folder and
check them there. On Linux:

```sh
sha256sum --check --ignore-missing SHA256SUMS
```

On macOS:

```sh
shasum -a 256 --check --ignore-missing SHA256SUMS
```

Each prints `OK` beside the archive and exits 0 when it matches. On
Windows, in PowerShell, this prints `True` when it matches:

```powershell
$name = "axio-0.1.0-alpha.1-x86_64-pc-windows-msvc.zip"
$expected = (Select-String -Path SHA256SUMS -SimpleMatch "  $name").Line.Split(" ")[0]
(Get-FileHash $name -Algorithm SHA256).Hash -eq $expected
```

### The macOS quarantine flag

A browser marks what it downloads with the `com.apple.quarantine` flag,
and extracting the archive can carry the flag over to `axio`.
Gatekeeper then refuses to open the unsigned binary. Files downloaded
with `curl` have no flag. If macOS refuses to open the alpha, check its
checksum first, then clear the flag from that one installed file:

```sh
xattr -d com.apple.quarantine ~/.local/bin/axio-alpha
```

This switches off macOS's own check for that file, so the checksum is
the only check left, and it shows only that the file is the one the
release published, not who built it. Never clear the flag recursively
or from a file whose checksum you have not checked. `xattr -l FILE`
lists a file's flags. `xattr -d` reports `No such xattr` when the flag
is absent.

## Later releases

Signing and notarisation move to a later release. Before the first
signed release:

- Obtain owner approval for signing identities and the verification key
  distributed independently of the downloads
  ([DST-017](capabilities/distribution.md#dst-017--verified-updates)).
- Sign and notarise the macOS build
  ([DST-018](capabilities/distribution.md#dst-018--signed-and-notarised-macos-builds)).
  Package the final signed executables, repeat the tests, recompute
  archive digests and verify a signed manifest.
- Do not promote a rehearsal checksum or claim a signature based on a
  hash alone.
