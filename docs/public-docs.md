# Public documentation and release handoff

This is an integration contract for maintainers. Only the sources in
[the manifest](public.json) are intended for public documentation import.
Axio owns supported behaviour, guides, validation, examples and distribution
evidence. Web owns rendering, routes, search, builder UI, playback, download
presentation and deployment. Reusable UI and visual exploration stay with
their respective design projects. No consumer is a build dependency.

## Snapshot format 1

Read `docs/public.json` from a full reviewed commit of `umbral-au/axio`.
The UTF-8 JSON object has integer `format` and a `sources` object mapping
stable, untranslated ids to exact repository-relative paths. A source
snapshot can exist before a release and confers no distribution status.

| Id | Input and use |
| --- | --- |
| `overview` | README Markdown, including model, configuration, usage and automation sections |
| `changes` | Changelog Markdown. Select the exact published version heading |
| `first-task` | Source build, first task, approvals, continuation and earlier installs |
| `troubleshooting` | Symptom, diagnostic and recovery guide |
| `commands` | UTF-8 text. Display as written. The command registry test checks it against local help |
| `settings-examples` | JSON array of `{id,layer,valid,settings}`. Only `settings` is a configuration |

Keep ids stable across moves, languages and title changes. Additions
require review at both ends. Reject unknown formats, duplicate ids,
missing sources, absolute or traversing paths, symlinks and non-file
entries. Import only the intersection with the consumer's reviewed
allowlist. Hash original bytes with SHA-256 and retain path, digest and
commit in the consumer snapshot. Resolve relative links against that
commit. Link out to the pinned repository for other files, never import
transitive links, internal plans, test trees or archived sessions.
Render inert content with sanitised links. Preserve raw Markdown for
copying, offline readers, indexing and future local help.

## Verified sources and gaps

The original two-file snapshot at `84e7b57` predates multi-edit,
saved output, live activity and multiline print mode. Only describe
commands present at the chosen revision. Plain Cargo builds can print
a version without a commit. Record `git rev-parse HEAD` separately.
Do not infer shipped targets from CI or enable alpha downloads with a
stable-only importer.

| Product fact | Authority at the same commit | Next step |
| --- | --- | --- |
| Flags, arguments, exit codes | `src/help.rs`, `src/main.rs` dispatch, `src/ask.rs`, CLI tests and README | Derive reference rows from shared option definitions as parsers converge. Check examples against the binary |
| Local commands and keys | `src/interactive/commands.rs`, `docs/commands.txt` and terminal input tests | Export bindings by editor mode, including approval keys |
| Models and credentials | Bundled catalogue, `src/provider.rs`, `src/models.rs`, `src/interactive/models.rs` and `src/auth.rs` | Export only bundled capabilities. Never snapshot a user’s `providers --json`, `models --json` or doctor output |
| Settings, environment and permissions | `crates/axio-runtime/src/settings/mod.rs`, `places.rs` in that crate, `src/settings.rs` and `crates/axio-core/src/permission.rs` | Generate field and environment references from the owning definitions |
| Sessions, usage and failures | `src/sessions.rs`, `src/sessions/pages.rs`, `src/ask/json.rs` and CLI tests | Keep experimental JSON Lines version 1 separate from the storage format. Document event variants and error categories before treating them as stable |

The [Desktop guide](../desktop/README.md) remains a repository link from
the overview. A source build includes a matching CLI helper. A published
CLI archive does not include the Desktop app. Keep Desktop's private
review messages out of public API examples.

A future export is a checked-in UTF-8 JSON document with an independent
format number, stable ids, sorted records, LF endings and no absolute
paths, timestamps or host state. Regenerate twice offline and compare
bytes, then compare with the checked-in copy. Only add it to the
manifest after review. Avoid scraping prose to reconstruct validators.

## Configuration builder

Format 1 supplies parser-tested examples, not a complete schema. A valid
case has no parser problems or user-only settings at the stated layer.
Validity does not imply project trust, credentials or a reachable server.
Project grants can parse yet be ignored. Show an explanation rather than
silently moving a field into user settings. Emit ordinary settings JSON
without metadata or secret values. No machine inspection is needed.

Build the next schema from `SCHEMA`, `Kind`, the endpoint and rule
validators and the real layer restrictions. Generate JSON Schema
2020-12 for structure plus versioned annotations for effective defaults,
allowed layers, dependencies, platform paths, deprecated names and
migration. Cover the ten current keys including both instruction byte
limits, model, reasoning, endpoints, three permission groups,
compaction thresholds and the turn step limit. Include reasoning enums, per-model windows,
loopback and key-variable restrictions. Check valid and invalid cases
against `File::parse` and the effective settings resolver. Keep semantic
checks that JSON Schema cannot express in the runtime.

For scalar overrides, flags precede environment, trusted local project,
trusted shared project and user settings. Permission decisions use deny,
ask, then allow. Project files cannot add grants or endpoints. Credential
variables precede saved keys. See [the overview](../README.md) for paths
and the separate roles of personal and project instructions.

## Demonstration evidence

These are internal test inputs for a future sanitised export. None are
public playback assets. No browser scenario may run a command, contact
a model, inspect a filesystem or render hidden reasoning.

| Proposed id | Evidence | Sequence and state |
| --- | --- | --- |
| `first-edit` | `tests/fixtures/ask/task.json` and `tests/cli/interactive.rs` | Start with draft in notes.txt, read, propose draft to final, show diff. Approval writes, refusal leaves bytes unchanged. Review the subsequent echo separately |
| `stale-edit` | `a_file_that_changes_while_its_edit_waits_withdraws_the_approval` in the same test | Change during review, withdraw, reread before proposing another edit |
| `model-switch` | `tests/cli/interactive/commands.rs` | Pick another provider, preserve history, send only on the next prompt |
| `resume-branch` | `tests/cli/interactive/resume.rs` | Resume, select an earlier prompt, revise it and retain the original branch |
| `context-cost` | `tests/cli/compaction.rs` and `tests/cli/usage.rs` | Cross the threshold, summarise, continue and show usage. Keep estimated or unknown costs distinct from zero |
| `project-trust` | `tests/cli/interactive/trust.rs` and `permissions.rs` | Review settings, accept or decline, show effective limits and ask again on relevant changes |
| `one-task` | `tests/fixtures/ask/answer.json` and `tests/cli.rs` | Submit one prompt, show the scripted reply and final result. Keep diagnostics off answer stdout |

Derive ordered frames from synthetic tests with input, visible output,
choice, successor and state change. Normalize variable ids, paths and
timing. Keep alternatives tied to tested branches. Recheck fixtures on
behaviour changes. Never copy raw test scripts into a browser executor.

## Release review

GitHub Releases for repository id `1494306701` are the distribution
authority. Start review on `release.published` or a manual reconciliation.
Re-read the release and repository identity before import and approval.
Skip drafts, unpublished, deleted or withdrawn releases. Require exact
`v<SemVer>` matching Cargo, the published notes and channel. A prerelease
suffix requires the prerelease flag and explicit preview selection.
Stable requires neither. Reject inconsistent metadata. Reconcile edits
and promotions separately. A push, tag or candidate heading is insufficient.

Pin repository id, release id, tag, peeled full commit, channel, source
hashes and the actual asset inventory. Reject a moved tag or mutated
asset. Recover the manifest and notes from that exact commit, never
main. Include breaking changes and migration first. Require platform,
architecture, binary name, size, SHA-256 and independently verified
signature evidence for each offered asset. Record installer origin and
verification separately. No legacy installer, guessed filename, source
archive or rehearsal checksum qualifies. See [alpha gates](alpha.md).

Prepare a reviewed Web PR keyed by release id and commit. A repeat with
the same evidence produces the same bytes. Retry failed reads or review
manually with the same pin. Keep the last verified snapshot on import
failure. On withdrawal disable affected offers, preserve a withdrawn
notice and revert to a still-verified release in that channel or show no
download. Never retag or silently replace installations. Publication
does not deploy Web. Cross-repository automation or credentials require
separate owner approval.

## Maintenance

Update public behaviour, guides, examples, references and matching tests
in the same change. Run `just check` and
`python3 -B -m unittest discover -s .github/ci` and
`python3 -B -m unittest discover -s scripts`. The current checks cover
allowlist drift, guide file links, candidate heading, parser examples and
command equality. Review anchors, installation steps, availability claims,
migration and version identity manually until dedicated checks exist.
Before the first public release require a reviewed snapshot and the
[publication checklist](alpha.md). Generated schema, richer references,
playback bundles, localisation and automated Web PRs can follow it.
