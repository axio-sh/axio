# Releasing axio

## Versions

axio uses [Semantic Versioning](https://semver.org) and stays on `0.x` while
the interface is still settling:

- a `fix:` change raises the patch number (0.1.0 → 0.1.1);
- a `feat:` change, or a breaking one, raises the minor number (0.1.1 →
  0.2.0); a breaking change is marked `!` (`feat!:`) and listed under
  **Changed**, starting **Breaking:**;
- a version with a suffix (`0.2.0-beta.1`) is a prerelease: GitHub marks it
  so, and `axio update` skips it.

`CHANGELOG.md` follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and is generated, not written by hand: at release,
[git-cliff](https://git-cliff.org) turns the titles of the pull requests
merged since the last full release tag into the release's section, one line
per PR with its number (`cliff.toml` says how). `feat` is Added. Changed covers
`refactor`, `perf` and breaking changes. `fix` is Fixed. A title that mentions
security is Security, and one that removes or drops something is Removed. `chore`, `docs`,
`test`, `ci`, `build` and `style` are left out unless breaking.

## Cutting a release

1. Write the release's section from the pull requests:

   ```sh
   git cliff --unreleased --tag vX.Y.Z --strip all
   ```

   Put what it prints under `## Unreleased`, leaving that heading empty
   above it, and set the date to the release's. Then edit it: reword a line
   that reads badly, drop one a user would not notice, sort or drop any
   under "Untitled pull requests", and fold in anything still listed by hand
   under Unreleased. Add nothing the pull requests do not say.
2. Set `version = "X.Y.Z"` in the workspace `Cargo.toml`, under
   `[workspace.package]`, and run `cargo build --offline`
   so `Cargo.lock` follows (`--locked` refuses to write the new version).
3. Check that the notes come out: `sh scripts/release-notes.sh X.Y.Z`.
4. Merge that as `chore(release): X.Y.Z`, then tag the merge commit and push
   the tag:

   ```sh
   git tag -a vX.Y.Z -m "axio X.Y.Z" && git push origin vX.Y.Z
   ```

`.github/workflows/release.yml` then builds one binary per platform, checks
that the tag matches `Cargo.toml`, and publishes a GitHub release with the
changelog section and `SHA256SUMS`:

| Asset | Platform |
| --- | --- |
| `axio-aarch64-apple-darwin` | macOS, Apple silicon |
| `axio-x86_64-apple-darwin` | macOS, Intel |
| `axio-x86_64-unknown-linux-musl` | Linux x86_64 (static) |
| `axio-aarch64-unknown-linux-musl` | Linux arm64 (static) |
| `axio-x86_64-pc-windows-msvc.exe` | Windows x86_64 |

`axio update` downloads the asset for its platform from the latest release
and refuses it unless its SHA-256 matches `SHA256SUMS`.
`scripts/get.sh` and `scripts/get.ps1` do the same check before they install
anything.

## After the release

Run the bench on the tag (Actions → bench → Run workflow, with the tag
selected) and lower each `held` in `bench/ratchet.json` that its Ratchets
table marks "lower held to this", in a pull request. The ratchets only go
down (`bench/README.md`, "Ratchets").

Update the Homebrew formula from the published `SHA256SUMS` and merge it as
`chore(release): homebrew formula for X.Y.Z`:

```sh
sh scripts/formula.sh X.Y.Z
```

The formula cannot ship in the release commit itself, because the sums exist
only once the release workflow has built the binaries.

`https://axio.sh/install` and `https://axio.sh/install.ps1` serve copies of
`scripts/get.sh` and `scripts/get.ps1`. When either script changed in this
release, update the copies in the site's own repository and merge that
there. axio.sh is built from `sites/axio` in `umbral-au/web` (each change
there adds a changeset); until its cutover, production still ships from
`axio-sh/site`, and a change that must go live before then goes to both:

```sh
node scripts/sync-installers.mjs ../axio
```

The site's docs pages and changelog are copies of this repository's
`README.md` and `CHANGELOG.md` as the release tagged them. After every
release, from the same checkout, move `AXIO_VERSION` in
`src/lib/products.ts` and copy them again; the site's tests fail until the
two agree:

```sh
node scripts/sync-docs.mjs ../axio vX.Y.Z
```
