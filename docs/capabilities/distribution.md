# Distribution

How Axio is built, installed, updated, removed and supported on each
platform. Axio ships one executable per platform, and installers and the
updater check a signature from a key independent of the download host;
see [target architecture](../target-architecture.md#distribution).

| ID | Capability | Core | Stage | Status |
| --- | --- | :---: | --- | --- |
| DST-001 | Script installer | ✓ | 12 | Planned |
| DST-002 | One standalone executable | ✓ | 12 | Planned |
| DST-003 | Executable size budget | | 03 | In progress |
| DST-004 | Install from the Rust package registry | | 12 | Planned |
| DST-005 | Nix package | | 13 | Planned |
| DST-006 | Homebrew formula | | 13 | Planned |
| DST-007 | Install from source | | 12 | Partially implemented |
| DST-008 | Build without the terminal interface | | 13 | Planned |
| DST-009 | Uninstall | ✓ | 12 | Planned |
| DST-010 | Shell completions | | 12 | Planned |
| DST-011 | macOS and Linux | ✓ | 07 | Partially implemented |
| DST-012 | Native Windows | ✓ | 07 | Partially implemented |
| DST-013 | Android terminal environments | | 13 | Deferred |
| DST-014 | Background updates | | 13 | Deferred |
| DST-015 | Update command | ✓ | 12 | Planned |
| DST-016 | Release channels | | 13 | Planned |
| DST-017 | Verified updates | ✓ | 12 | Planned |
| DST-018 | Signed and notarised macOS builds | | 12 | Planned |
| DST-019 | Releases from a changelog | | 12 | Partially implemented |
| DST-020 | What changed after an update | | 13 | Planned |
| DST-021 | Nightly release rehearsal | | 12 | Partially implemented |
| DST-022 | One version for all packages | | 12 | Partially implemented |
| DST-023 | Supply-chain safeguards | | 12 | Partially implemented |
| DST-024 | Try Axio in a browser | | 14 | Deferred |
| DST-025 | `ax` as a second name | | 12 | Planned |
| DST-026 | Roll back an update | | 12 | Planned |
| DST-027 | Helpers from the same executable | | 09 | Planned |
| DST-028 | Earlier installations | | 12 | Planned |

## DST-001 · Script installer

- **Need.** A developer should be able to install Axio with one command
  and no toolchain.
- **Behaviour.** A shell script for macOS and Linux and a PowerShell
  script for Windows download the build for the platform, verify its
  signature and checksum, and install it. Options pin a version or a
  directory. The script says how to add the directory to `PATH` and
  changes no shell file without asking.
- **Scope.** Release builds for supported platforms.
- **Depends on.** DST-002, DST-017
- **Acceptance.**
  1. On each supported platform the script installs a working `axio` and
     `ax`.
  2. A build with a bad signature or checksum is refused and nothing is
     installed.
  3. A pinned version installs exactly that version.
  4. The script records what it installed so uninstall can remove it.
- **Verification.** Manual check of hosted installs on three platforms.
- **Stage.** 12 · **Status.** Planned · **Docs.** [Roadmap stage 12](../roadmap.md#12--distribution)

## DST-002 · One standalone executable

- **Need.** Installing Axio should not require a language runtime or
  shared libraries beyond the operating system's.
- **Behaviour.** Each release ships one self-contained executable per
  platform. Helpers that need their own process are the same executable
  under another name (DST-027).
- **Scope.** Release builds.
- **Depends on.** —
- **Acceptance.**
  1. The release executable runs on a clean system image with no extra
     packages.
  2. The linked libraries of each release build are limited to a
     recorded list per platform.
- **Verification.** Manual check on clean hosted images; hosted
  benchmark records linked libraries.
- **Stage.** 12 · **Status.** Planned · **Docs.** [Distribution](../target-architecture.md#distribution)

## DST-003 · Executable size budget

- **Need.** A small executable downloads quickly and starts fast, and
  growth should be a decision rather than drift.
- **Behaviour.** Each build records its stripped size against the budgets
  in the [performance plan](../performance.md#targets-for-the-agent):
  3 / 1.5 MiB for a headless agent with one provider and 8 / 5 MiB for
  the full interactive agent. The release pipeline fails when a budget is
  exceeded.
- **Scope.** Release executables on every platform.
- **Depends on.** OPS-023
- **Acceptance.**
  1. Every release build reports its stripped size per platform.
  2. A release over its starting budget fails until the budget is
     changed with owner approval.
- **Verification.** Hosted benchmark.
- **Stage.** 03 · **Status.** In progress. The `ship` profile in the
  root `Cargo.toml` is the size-optimised shipping profile, and OPS-023
  reports its stripped size nightly and on demand on three platforms
  ([#14](https://github.com/axio-sh/axio/pull/14)). The unsigned
  [rehearsal](../alpha.md) records executable bytes. The size reports
  are separate and no release budget is enforced. The `stream` example in
  `crates/axio-runtime`, which links the HTTPS transport, measured
  624,032 bytes with that profile on macOS arm64, against 286,272 bytes
  for a matched program without it. · **Docs.** [How these are measured](../performance.md#how-these-are-measured)

## DST-004 · Install from the Rust package registry

- **Need.** Rust developers expect to install command-line tools with
  their own package manager.
- **Behaviour.** When Axio is public, its packages are published to the
  Rust package registry and install with the lockfile. No build script
  downloads anything.
- **Scope.** The `axio` package and the libraries it needs.
- **Depends on.** DST-022
- **Acceptance.**
  1. Installing the published package with the lockfile produces a
     working `axio`.
  2. The build succeeds with network access limited to the registry.
- **Verification.** Manual check.
- **Stage.** 12 · **Status.** Planned · **Docs.** [Roadmap stage 12](../roadmap.md#12--distribution)

## DST-005 · Nix package

- **Need.** Nix users want to build and run Axio reproducibly.
- **Behaviour.** A flake builds Axio from source with pinned inputs and
  runs it. Bundled model data is part of the source, so the build needs
  no network.
- **Scope.** Linux and macOS.
- **Depends on.** DST-007
- **Acceptance.**
  1. The flake builds and runs `axio --version` on Linux and macOS.
  2. The build succeeds in a sandbox without network access.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Distribution](../target-architecture.md#distribution)

## DST-006 · Homebrew formula

- **Need.** Many macOS and Linux users install tools through Homebrew.
- **Behaviour.** A formula installs the release executable and its
  completions. Other package managers such as Scoop and winget follow
  when users ask.
- **Scope.** Homebrew first.
- **Depends on.** DST-002, DST-010
- **Acceptance.**
  1. Installing the formula provides `axio`, `ax` and completions.
  2. `axio update` detects the package manager and defers to it
     (DST-015).
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Distribution](../target-architecture.md#distribution)

## DST-007 · Install from source

- **Need.** Contributors and cautious users build from a checkout.
- **Behaviour.** A documented command builds and installs Axio from a
  checkout with the pinned toolchain and the lockfile.
- **Scope.** All supported platforms.
- **Depends on.** —
- **Acceptance.**
  1. A locked build from a clean checkout with the pinned toolchain
     succeeds on Linux, macOS and Windows.
  2. The documented install command puts `axio` on the user's path.
  3. A build that would change the lockfile fails.
- **Verification.** Manual check of the hosted CI run; manual check.
- **Stage.** 12 · **Status.** Partially implemented. Statements 1 and 3
  hold. The platform jobs in `.github/workflows/ci.yml` use
  `.github/ci/verify.py` to run
  `cargo test --locked --workspace` on three platforms with the
  toolchain pinned in `rust-toolchain.toml` on code PRs and nightly on
  main. Documentation-only PRs skip the build. No install
  command is documented. · **Docs.** [Development setup](../../CONTRIBUTING.md#development-setup)

## DST-008 · Build without the terminal interface

- **Need.** Headless, protocol and worker uses do not need the terminal
  host, and a smaller build suits them.
- **Behaviour.** A build option leaves out the interactive terminal. The
  result keeps print, JSON events, `axio rpc` and the Agent Client
  Protocol.
- **Scope.** Build-time option.
- **Depends on.** AUT-001
- **Acceptance.**
  1. The headless build passes the headless fixture suite.
  2. Its stripped size is within the headless budget of 3 MiB.
  3. Starting it without arguments in a terminal prints usage and exits.
- **Verification.** Scripted provider fixture; hosted benchmark.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Performance targets](../performance.md#targets-for-the-agent)

## DST-009 · Uninstall

- **Need.** Removing Axio should remove exactly what was installed and
  keep the user's work.
- **Behaviour.** An uninstall command removes the executable, its second
  name, completions and anything the installer recorded. Sessions,
  settings and credentials stay, and Axio says where they are. A separate
  option removes user data after confirmation.
- **Scope.** Installs made by the script installer. Package-manager
  installs are removed by their package manager.
- **Depends on.** DST-001
- **Acceptance.**
  1. After uninstall, every file the installer recorded is gone.
  2. User data remains and its location is printed.
  3. Removing user data needs an explicit option and a confirmation, and
     removes credentials from the OS keychain too.
  4. Uninstall from a package-manager install points to that manager and
     removes nothing.
- **Verification.** Manual check on three platforms.
- **Stage.** 12 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## DST-010 · Shell completions

- **Need.** Commands, flags and setting names should complete in the
  user's shell.
- **Behaviour.** `axio` prints completion scripts for bash, zsh, fish and
  PowerShell, generated from the same schema as help and settings.
  Completing never starts a session or touches the network.
- **Scope.** Commands, flags, setting keys and enumerated values.
- **Depends on.** CFG-007
- **Acceptance.**
  1. Each script loads in its shell without errors.
  2. Completing a setting key offers only valid keys.
  3. Completing makes no network request and opens no session.
- **Verification.** Unit test; pseudo-terminal script.
- **Stage.** 12 · **Status.** Planned · **Docs.** [Configuration](../target-architecture.md#configuration)

## DST-011 · macOS and Linux

- **Need.** Most terminal developers work on macOS or Linux, on x86-64
  or arm64.
- **Behaviour.** Axio is built, tested and released for macOS and Linux
  on x86-64 and arm64. Linux builds are statically linked where the TLS
  choice allows.
- **Scope.** Current macOS releases; Linux distributions of the last
  several years.
- **Depends on.** —
- **Acceptance.**
  1. Routine CI builds and tests on Linux x86-64 and macOS arm64.
  2. Release builds exist for all four platform and architecture pairs.
  3. The Linux release runs on an older distribution image without extra
     libraries.
- **Verification.** Manual check of the hosted CI run; manual check.
- **Stage.** 07 · **Status.** Partially implemented. Statement 1 holds:
  `.github/workflows/ci.yml` runs on `ubuntu-latest` (x86-64) and
  `macos-latest` (arm64) for code PRs and nightly on main. Both run
  in [rehearsal](../alpha.md). Linux arm64, Intel macOS and older Linux
  compatibility still need verification. · **Docs.** [Baseline](../performance.md#baseline--12-december-2026-utc)

## DST-012 · Native Windows

- **Need.** Windows developers should get the same agent without a Linux
  layer.
- **Behaviour.** Axio runs natively in Windows Terminal and the console,
  and inside WSL as a Linux program. Windows is tier 1 for headless use
  and tier 2 for the interactive terminal until its Stage 05 suite passes
  ([decision 12](../decisions.md#12--platform-tiers)).
- **Scope.** Current Windows releases on x86-64; arm64 when hosted
  runners allow.
- **Depends on.** —
- **Acceptance.**
  1. Routine CI builds and tests on Windows.
  2. Console input and interruption leave the console mode unchanged.
  3. The interactive terminal passes its pseudo-terminal suite in Windows
     Terminal and the console.
  4. The Linux build passes its suite under WSL.
- **Verification.** Manual check of the hosted CI run; pseudo-terminal
  script; manual check.
- **Stage.** 07 · **Status.** Partially implemented. Statements 1 and 2
  hold: `.github/workflows/ci.yml` runs on `windows-latest` for code
  PRs and nightly on main, and
  `interrupt_terminal_without_another_key_or_mode_change` in
  `src/interrupt/stdio.rs` checks the console mode, using
  `src/stdio/windows.rs`. · **Docs.** [Accessibility and terminal compatibility](../interaction.md#accessibility-and-terminal-compatibility)

## DST-013 · Android terminal environments

- **Need.** Some developers work from a phone or tablet terminal.
- **Behaviour.** Deferred. Mobile is deliberately later, and no hosted
  runner covers Android terminal environments.
- **Scope.** —
- **Depends on.** DST-011
- **Acceptance.**
  1. Reconsider when users ask and a hosted way to test exists.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Deliberately later](../vision.md#deliberately-later)

## DST-014 · Background updates

- **Need.** Users may want updates without running a command.
- **Behaviour.** Deferred. Launch makes no network request, and every
  background request must be visible. An automatic download conflicts
  with both by default.
- **Scope.** —
- **Depends on.** DST-015, DST-017
- **Acceptance.**
  1. Reconsider as an opt-in setting once verified updates and rollback
     exist, with each check shown in the status line.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Launch and first run](../interaction.md#launch-and-first-run)

## DST-015 · Update command

- **Need.** Users need a safe way to move to a new version.
- **Behaviour.** `axio update` checks for a newer release, downloads it,
  verifies it and replaces the executable. A check-only option reports
  without changing anything. When a package manager owns the install,
  the command names that manager and does nothing.
- **Scope.** Script-installed executables.
- **Depends on.** DST-017, DST-026
- **Acceptance.**
  1. The check-only option changes no file.
  2. An update replaces the executable atomically, so an interrupted
     update leaves the old version working.
  3. A package-manager install is detected and left alone.
  4. A running session keeps working until it exits.
- **Verification.** Unit test; manual check on three platforms.
- **Stage.** 12 · **Status.** Planned · **Docs.** [Roadmap stage 12](../roadmap.md#12--distribution)

## DST-016 · Release channels

- **Need.** Some users want new builds sooner and accept more risk.
- **Behaviour.** Users choose a stable or a development channel.
  Development builds come only from commits that passed CI. A
  development install can sit beside a stable one with its own settings
  directory.
- **Scope.** Two channels.
- **Depends on.** DST-015, CFG-003
- **Acceptance.**
  1. Each build reports its channel and commit.
  2. Stable and development installs run side by side without sharing
     settings.
  3. No development build is published from a commit whose CI failed.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Distribution](../target-architecture.md#distribution)

## DST-017 · Verified updates

- **Need.** A compromised download host must not be able to ship code to
  users.
- **Behaviour.** Installers and the updater accept a build only if its
  checksum is correct and its signature verifies against a public key
  shipped with Axio, held separately from the download host.
- **Scope.** Script installer and update command.
- **Depends on.** —
- **Acceptance.**
  1. A build with a valid checksum but no valid signature is refused.
  2. A build signed with another key is refused.
  3. A refusal leaves the installed version untouched and says why.
- **Verification.** Unit test.
- **Stage.** 12 · **Status.** Planned · **Docs.** [Distribution](../target-architecture.md#distribution)

## DST-018 · Signed and notarised macOS builds

- **Need.** macOS warns about or blocks unsigned programs.
- **Behaviour.** macOS release executables are code-signed and notarised
  in a release job that needs maintainer approval.
- **Scope.** macOS releases.
- **Depends on.** DST-019
- **Acceptance.**
  1. The system's signature check accepts each macOS release.
  2. The signing job cannot run without approval.
- **Verification.** Manual check.
- **Stage.** 12 · **Status.** Planned. `v0.1.0-alpha.1` ships unsigned
  ([decision 28](../decisions.md#28--stage-07-acceptance-and-the-unsigned-alpha)).
  · **Docs.** [Roadmap stage 12](../roadmap.md#12--distribution)

## DST-019 · Releases from a changelog

- **Need.** Users need to know what changed and what might break.
- **Behaviour.** A version change produces a tagged release whose notes
  come from the maintained changelog, with breaking changes listed first.
- **Scope.** All releases.
- **Depends on.** —
- **Acceptance.**
  1. A release cannot be tagged without a changelog entry for its
     version.
  2. Breaking changes appear in their own section.
- **Verification.** Unit test of the release script; manual check.
- **Stage.** 12 · **Status.** Partially implemented. Statement 1 holds
  for the [release workflow](../alpha.md#release-a-draft), which creates
  a draft only from a finished changelog section for the Cargo version.
  The tag follows when the owner publishes the draft. `scripts/release.py`
  refuses a missing, repeated, empty or unreleased section and a
  Breaking section that is not first. See
  `test_a_missing_unreleased_repeated_or_empty_section_is_refused` in
  `scripts/test_release.py`. Nothing yet checks that every breaking
  change is listed under Breaking. · **Docs.** [Changelog](../../CHANGELOG.md), [Pull requests](../../CONTRIBUTING.md#pull-requests)

## DST-020 · What changed after an update

- **Need.** After updating, users should learn about new behaviour
  without searching.
- **Behaviour.** The first launch after an update shows a one-line
  notice with a command that displays the new changelog entries. The
  notes ship inside the executable, so this makes no network request.
- **Scope.** Axio's own changelog. Bundle changes appear on update
  (EXT-050).
- **Depends on.** DST-019
- **Acceptance.**
  1. The first launch after an update shows the notice once.
  2. The command shows entries between the old and new versions.
  3. Neither makes a network request.
- **Verification.** Pseudo-terminal script.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Launch and first run](../interaction.md#launch-and-first-run)

## DST-021 · Nightly release rehearsal

- **Need.** Release problems should surface before release day.
- **Behaviour.** Each night the release pipeline runs on main without
  publishing. A failure opens an issue.
- **Scope.** Build, sign with a test key, package and verify.
- **Depends on.** DST-019
- **Acceptance.**
  1. The rehearsal produces every release artefact and publishes none.
  2. A failure opens one issue with a link to the run.
- **Verification.** Manual check.
- **Stage.** 12 · **Status.** Partially implemented. The manual
  [rehearsal](../alpha.md) packages and checks unsigned builds on three
  hosted runners. The renamed candidate must name its launcher in help.
  `the_alpha_launcher_keeps_help_and_setup_on_that_channel` and
  `setup_uses_the_alpha_launcher_in_the_terminal` cover command hints.
  `changing_providers_keeps_the_conversation_and_sends_only_the_next_prompt`
  uses the printed alpha resume command to check the selected provider,
  the original session and a single model update across both runs.
  It must select the user model from each of two isolated settings
  folders and preserve both files through recovery. See
  `test_rehearsal_detects_wrong_or_modified_user_settings`.
  The renamed candidate must continue one scripted
  session without changing synthetic command files or legacy fixtures. A fresh copy from the verified
  archive must resume that log after the renamed executable is removed.
  The job compares both copies with the build and logs the size and
  SHA-256 of the executable and archive.
  See `test_interrupted_extraction_is_left_alone_and_a_fresh_retry_works`,
  `test_renamed_candidate_continues_beside_existing_commands` and
  `test_rehearsal_rejects_replacement_data_changes_and_split_sessions`
  in `scripts/test_rehearse.py`. It has no nightly schedule, signing step
  or issue writer. · **Docs.** [Roadmap stage 12](../roadmap.md#12--distribution)

## DST-022 · One version for all packages

- **Need.** Mixed versions of Axio's packages cause hard-to-explain
  failures.
- **Behaviour.** All published workspace packages share one version, and
  internal dependencies are pinned to it exactly.
- **Scope.** Published packages.
- **Depends on.** —
- **Acceptance.**
  1. A check fails when two workspace packages have different versions.
  2. Internal dependencies use an exact version requirement.
- **Verification.** Unit test.
- **Stage.** 12 · **Status.** Partially implemented. `test_each_workspace_member_has_the_release_version` in `scripts/test_rehearse.py` checks version agreement. Internal dependencies still use local paths and no crate is published. · **Docs.** [Packages](../target-architecture.md#packages)

## DST-023 · Supply-chain safeguards

- **Need.** Users must be able to trust that a release contains only
  reviewed code and dependencies.
- **Behaviour.** Builds use the lockfile. CI actions are pinned by
  commit. Dependency licences and advisories are checked. Releases carry
  build provenance that users can verify.
- **Scope.** CI and release pipelines.
- **Depends on.** OPS-003
- **Acceptance.**
  1. Every CI build uses the lockfile.
  2. Every third-party CI action is pinned to a full commit.
  3. A dependency with a known advisory or a disallowed licence fails
     CI.
  4. Each release artefact has verifiable provenance.
- **Verification.** Manual check of the hosted CI run; manual check.
- **Stage.** 12 · **Status.** Partially implemented. Statements 1 and 2
  hold. `.github/ci/verify.py` passes `--locked` to Clippy and tests.
  Every workflow pins each action to a full commit: `actions/checkout`
  in all four, and `actions/upload-artifact` and
  `actions/download-artifact` in the release workflow. See
  `test_workflows_are_pinned_uncached_and_only_the_release_job_writes`
  in `.github/ci/test_workflows.py`. Dependabot proposes weekly updates as configured in
  `.github/dependabot.yml`. · **Docs.** [Verification](../../CONTRIBUTING.md#verification)

## DST-024 · Try Axio in a browser

- **Need.** People may want to try Axio before installing it.
- **Behaviour.** Deferred. Hosted services are deliberately later, and a
  browser demo would run code and models on infrastructure Axio does not
  operate.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider with hosted services.
- **Verification.** Manual check.
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Deliberately later](../vision.md#deliberately-later)

## DST-025 · `ax` as a second name

- **Need.** A coding agent is typed many times a day, and a short name
  saves effort.
- **Behaviour.** Installers add `ax` as a second name for the same
  executable: a link where the platform allows, otherwise a copy that
  updates and uninstalls with `axio`. If another `ax` is already on the
  path, the installer asks before adding it and never replaces it.
- **Scope.** Script installer and package-manager formulas.
- **Depends on.** DST-001
- **Acceptance.**
  1. `ax --version` and `axio --version` print the same output.
  2. An existing `ax` on the path is left untouched unless the user
     agrees.
  3. Update and uninstall handle both names.
- **Verification.** Manual check on three platforms.
- **Stage.** 12 · **Status.** Planned · **Docs.** [Distribution](../target-architecture.md#distribution)

## DST-026 · Roll back an update

- **Need.** A bad release should not stop a developer working.
- **Behaviour.** The updater keeps the previous executable. A rollback
  command restores it and verifies its signature again. Session and
  settings formats are readable by the previous version or open
  read-only.
- **Scope.** The previous installed version.
- **Depends on.** DST-015, DST-017
- **Acceptance.**
  1. After an update, rollback restores the previous version.
  2. The restored executable passes signature verification.
  3. Sessions written by the newer version open read-only in the older
     one rather than failing or being changed.
- **Verification.** Unit test; manual check on three platforms.
- **Stage.** 12 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## DST-027 · Helpers from the same executable

- **Need.** A sandbox launcher must run as a separate process, and a
  second executable complicates installation and updates.
- **Behaviour.** Axio chooses its role from the name it was started
  under or a private entry argument. Helpers such as the sandbox launcher
  are the same file, so they always have the same version and signature.
- **Scope.** Helpers that need their own process.
- **Depends on.** SEC-013
- **Acceptance.**
  1. The sandbox launcher role runs from the installed executable with
     no extra file.
  2. A helper role is never reachable from normal command-line parsing.
- **Verification.** Unit test.
- **Stage.** 09 · **Status.** Planned · **Docs.** [Distribution](../target-architecture.md#distribution)

## DST-028 · Earlier installations

- **Need.** Users of earlier Axio releases have an existing executable
  and data in another format.
- **Behaviour.** The installer detects an earlier installation and tells
  the user what it found. It replaces the earlier `axio` and `ax`
  executables, with migration notes. Axio never reads, migrates or
  modifies earlier data, and `axio doctor` reports it.
- **Scope.** Earlier Axio releases only.
- **Depends on.** CFG-004
- **Acceptance.**
  1. The installer reports an earlier installation and leaves its data
     unchanged.
  2. After installation, `axio` and `ax` run the new executable, and the
     migration notes say what changed.
  3. Axio never modifies files it did not write.
- **Verification.** Manual check.
- **Stage.** 12 · **Status.** Planned · **Docs.** [Decisions 8 and 15](../decisions.md#8--data-location-and-earlier-data)
