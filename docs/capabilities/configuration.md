# Configuration

This area covers settings files and their precedence, environment
variables, which settings a project may supply, first-run setup and
health checks. The layering and write rules are set out in
[configuration](../target-architecture.md#configuration). Where settings
live is part of the open data-location decision under
[sessions and persistence](../target-architecture.md#sessions-and-persistence).

| ID | Capability | Core | Stage | Status |
| --- | --- | :---: | --- | --- |
| CFG-001 | Layered settings with clear precedence | ✓ | 04 | Implemented |
| CFG-002 | Project settings limited to safe keys | ✓ | 07 | Partially implemented |
| CFG-003 | Relocatable user directory |  | 06 | Planned |
| CFG-004 | Platform-conventional data locations |  | 06 | Planned |
| CFG-005 | Environment variable overrides | ✓ | 04 | Partially implemented |
| CFG-006 | Settings validation with suggestions | ✓ | 04 | Partially implemented |
| CFG-007 | Published settings schema |  | 12 | Planned |
| CFG-008 | Read and change settings from the command line | ✓ | 07 | Partially implemented |
| CFG-009 | Safe concurrent settings writes | ✓ | 07 | Partially implemented |
| CFG-010 | Settings file permission hardening |  | 09 | Partially implemented |
| CFG-011 | Experimental feature switches |  | 13 | Deferred |
| CFG-012 | Settings stored per session |  | 06 | Planned |
| CFG-013 | Additional workspace directories |  | 09 | Planned |
| CFG-014 | Offline mode and disclosed network activity |  | 08 | Planned |
| CFG-015 | Guided first-run setup | ✓ | 07 | Partially implemented |
| CFG-016 | Health checks | ✓ | 12 | Partially implemented |
| CFG-017 | Declared project checks |  | 14 | Planned |
| CFG-018 | One project identity across worktrees and links |  | 09 | Planned |

## CFG-001 · Layered settings with clear precedence

- **Need.** Users must be able to predict which value applies when it is
  set in several places.
- **Behaviour.** Settings combine, from lowest to highest: built-in
  defaults, user settings, project settings, local untracked overrides,
  environment variables and command-line flags. Objects merge key by
  key, and lists of resources combine and keep their origin. The home
  folder is never treated as a project.
- **Scope.** Every setting. (Not included: which project keys are
  allowed, CFG-002.)
- **Depends on.** —
- **Acceptance.**
  1. With a value at every layer, the flag wins, and removing layers from
     the top reveals each lower layer in order.
  2. Objects merge key by key; resource lists combine, and each entry
     keeps the layer it came from.
  3. Running in the home folder reads no project settings from it.
  4. Help and version read no settings files.
- **Verification.** Unit test
- **Stage.** 04 · **Status.** Implemented for the settings that exist:
  the model, the reasoning level, the allow, ask and deny rules, the two
  instruction limits, the user's model endpoints, compaction
  thresholds and the turn step limit. The user file, the project file
  and its local overrides are JSON with working names; `AXIO_MODEL` is
  the environment layer, and `--model`, `--reasoning`, `--allow`,
  `--ask`, `--deny` and `axio ask --max-steps` are the flags. The project
  is the repository root or the working directory, never the home
  folder. Evidence: `crates/axio-runtime/src/settings/tests.rs`
  `a_value_at_every_layer_gives_way_from_the_top_in_order`,
  `files_the_environment_and_flags_layer_in_order`,
  `objects_merge_key_by_key_and_rule_lists_combine_with_their_layer`
  and `the_home_folder_is_never_treated_as_a_project`;
  `crates/axio-runtime/src/places/tests.rs`
  `the_project_is_the_repository_root_or_the_folder_but_never_home`;
  `tests/cli/settings.rs` `help_and_version_read_no_settings_files`,
  `the_model_comes_from_the_highest_layer_that_sets_it` and
  `the_home_folder_is_never_a_project`; `tests/cli/reasoning.rs`
  `the_setting_chooses_a_level_and_the_flag_wins` ·
  **Docs.** [Settings and trust](../architecture.md#settings-and-trust)

## CFG-002 · Project settings limited to safe keys

- **Need.** Cloning a repository must not change how much authority
  Axio has.
- **Behaviour.** Project settings may set only an allowlist of keys that
  are safe to share. Permission mode, approval rules, proxies, trust
  defaults and credentials are honoured only from user scope. Project
  settings apply only after the folder is trusted, and can narrow
  permissions but never widen them.
- **Scope.** Shareable project settings and local overrides.
- **Depends on.** CFG-001, SEC-016
- **Acceptance.**
  1. A project file that sets the permission mode, a proxy or an approval
     rule has those keys ignored, with one notice naming them.
  2. Before the folder is trusted, its settings are listed but not
     applied.
  3. A project setting that would widen a permission has no effect; one
     that narrows it applies.
- **Verification.** Unit test; PTY script
- **Stage.** 07 · **Status.** Partially implemented: statements 2 and 3
  hold, and statement 1 holds for approval rules that widen. A project's
  `permissions.allow` and the instruction limits are ignored with one
  notice naming each file that sets them; its ask and deny rules only
  narrow, so they apply once the folder is trusted. The permission mode and proxies are not settings
  yet, so a project file that names them gets the unknown-key notice
  and they have no effect. Model endpoints, with the variables their
  keys come from, are the user's alone: a project's `endpoints` are
  ignored with the same notice, and keys stay in the environment. So
  are compaction thresholds, since a low one would compact before every
  request at the cost of a summary request each time, and the turn step
  limit, since it bounds how many requests one turn may cost. A trusted project
  may choose the reasoning level, as it may the model: it sets what
  requests cost, within the levels the model accepts, and cannot widen
  permissions, route requests elsewhere or move a key.
  Evidence: `crates/axio-runtime/src/settings/tests.rs`
  `a_project_cannot_set_user_only_keys_and_one_notice_names_them`,
  `a_project_cannot_set_instruction_limits`,
  `before_trust_project_settings_are_listed_but_not_applied` and
  `project_rules_can_narrow_permissions_but_never_widen_them`;
  `tests/cli/settings.rs`
  `an_untrusted_folder_lists_its_settings_and_a_trusted_one_only_narrows`;
  `tests/cli/interactive/trust.rs`
  `trusting_a_folder_lists_what_would_apply_and_applies_only_what_narrows`;
  `crates/axio-runtime/src/settings/tests.rs`
  `only_the_user_defines_endpoints_and_a_project_may_choose_among_them`
  `only_the_user_sets_compaction_thresholds_for_each_model`,
  `a_project_cannot_set_the_step_limit` and
  `a_project_may_choose_the_reasoning_level_once_trusted`;
  `tests/cli/compaction.rs` `a_project_cannot_set_a_threshold` ·
  **Docs.** [Settings and trust](../architecture.md#settings-and-trust)

## CFG-003 · Relocatable user directory

- **Need.** Tests, portable setups and separate profiles need Axio's data
  somewhere other than the default.
- **Behaviour.** One environment variable moves the user directory that
  holds settings, credentials, sessions and caches. Axio passes it on to
  the child processes and agents it starts. Its name is a working name
  other than `AXIO_HOME`
  ([decision 8](../decisions.md#8--data-location-and-earlier-data)).
- **Scope.** Everything Axio stores for the user.
- **Depends on.** —
- **Acceptance.**
  1. With the variable set to a temporary directory, a scripted run
     writes nothing elsewhere in the home folder.
  2. Child processes and delegated agents receive the same value.
  3. Local commands honour it without creating the directory.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 06 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## CFG-004 · Platform-conventional data locations

- **Need.** Users expect configuration, data, state and caches where
  their platform keeps them, for backups and cleanup.
- **Behaviour.** Axio uses each platform's locations:
  `$XDG_CONFIG_HOME/axio`, `$XDG_DATA_HOME/axio` and
  `$XDG_CACHE_HOME/axio`, with their standard defaults, on Linux and
  macOS, and `%APPDATA%\axio` and `%LOCALAPPDATA%\axio` on Windows. The
  locations are documented per platform.
- **Scope.** Settings, credentials, sessions and caches.
- **Depends on.** CFG-003
- **Acceptance.**
  1. Each platform's locations are documented and reported by the health
     check.
  2. Deleting the cache loses no settings, credentials or sessions.
- **Verification.** Unit test; manual check
- **Stage.** 06 · **Status.** Planned · **Docs.** [Data location](../decisions.md#8--data-location-and-earlier-data)

## CFG-005 · Environment variable overrides

- **Need.** Scripts and CI set options per process without editing
  files.
- **Behaviour.** Documented environment variables override the model,
  provider, permission mode, limits and display settings for one
  process. An invalid value stops start-up with exit code 2 and a
  message naming the variable, the rejected value and the accepted values.
- **Scope.** The documented variables, generated from the settings
  schema.
- **Depends on.** CFG-001
- **Acceptance.**
  1. Each documented variable overrides its setting for one process only.
  2. An invalid value exits with status 2 and names the variable and the
     expected form.
  3. Every variable appears in the reference generated from the schema.
- **Verification.** Unit test
- **Stage.** 04 · **Status.** Partially implemented: statement 2 holds
  for the eight variables `axio ask` reads, all working names. A relative
  `AXIO_DIR`, an `AXIO_DEV_SCRIPT` that does not name a readable script,
  an `AXIO_MODEL` that is not a model id, with or without a provider
  prefix, an `AXIO_DEV_OPENAI_ENDPOINT`, `AXIO_DEV_ANTHROPIC_ENDPOINT` or
  `AXIO_DEV_OPENCODE_GO_ENDPOINT` the provider refuses, a missing or
  unusable `AXIO_DEV_KEY` beside
  one, and an `AXIO_DEV_MODELS` that does not name a model catalogue
  this version can read, when a built-in provider's model needs it, each
  stop the run with exit code 2 and a message naming the
  variable and the expected form. Statement 1 holds for
  `AXIO_MODEL`, which chooses the model for one process over every
  settings file when no `--model` flag does. A reference generated from
  the settings schema (statement 3) is later work. Evidence:
  `tests/cli/settings.rs`
  `the_model_comes_from_the_highest_layer_that_sets_it`; `tests/cli.rs`
  `invalid_settings_from_the_environment_exit_2_and_name_the_variable`,
  `invalid_provider_settings_exit_2_and_name_the_setting`,
  `an_anthropic_model_needs_its_own_key_and_valid_settings` and
  `the_json_result_names_the_model_and_sums_its_usage`;
  `tests/cli/endpoints.rs`
  `a_go_development_endpoint_gets_the_development_key_and_never_the_go_key`;
  `tests/cli/usage.rs` `local_commands_never_load_the_model_catalogue` ·
  **Docs.** [Headless tasks](../architecture.md#headless-tasks)

## CFG-006 · Settings validation with suggestions

- **Need.** A typo in a settings file should be caught, not ignored.
- **Behaviour.** An unknown key is reported with its file, line and the
  closest valid key, and has no effect. An invalid value is reported and
  the default stays. Retired keys are accepted with a notice naming
  their replacement. A file that does not parse is reported and never
  overwritten.
- **Scope.** User and project settings.
- **Depends on.** CFG-001
- **Acceptance.**
  1. A misspelt key is reported with file, line and the closest key.
  2. An invalid value is reported and the default applies.
  3. A retired key works and names its replacement.
  4. Format migrations change only files Axio wrote and keep a backup;
     otherwise Axio reports the change needed.
- **Verification.** Unit test
- **Stage.** 04 · **Status.** Partially implemented: statements 1 and 2
  hold for the user file, the project file and its local overrides. One
  schema checks every file, variable and flag. An unknown key names its
  file, line and closest setting when one is close, shown with control
  characters escaped; an invalid value or rule is reported without
  repeating it, and the layer below applies. At most 20 mistakes are
  listed for each file. No key has been
  retired and no format has changed, so statements 3 and 4 are later
  work. Evidence: `crates/axio-runtime/src/settings/tests.rs`
  `unknown_keys_name_the_closest_setting_with_their_file_and_line`,
  `an_unknown_key_names_the_closest_setting_only_when_one_is_close`,
  `names_from_a_file_are_shown_without_control_characters`,
  `a_file_of_many_mistakes_lists_a_bounded_number_of_them`,
  `invalid_values_are_reported_and_the_layer_below_applies`,
  `rules_and_models_are_checked_the_same_way_everywhere`,
  `a_reasoning_level_is_one_of_the_scale` and
  `an_endpoint_may_list_the_reasoning_levels_it_accepts`;
  `tests/cli/settings.rs`
  `a_mistake_in_a_settings_file_is_reported_and_the_run_goes_on` and
  `an_untrusted_project_cannot_write_control_characters_to_the_terminal`;
  `tests/cli/reasoning.rs` `an_invalid_level_exits_2_without_echoing_it` ·
  **Docs.** [Settings and trust](../architecture.md#settings-and-trust)

## CFG-007 · Published settings schema

- **Need.** Editors can validate and complete settings files when given
  a schema.
- **Behaviour.** JSON Schemas for user and project settings are generated
  from the same definition that drives validation, and published with
  each release.
- **Scope.** User and project settings.
- **Depends on.** CFG-006
- **Acceptance.**
  1. CI fails if the published schema differs from the one generated.
  2. Every settings example in the documentation validates against it.
- **Verification.** Unit test
- **Stage.** 12 · **Status.** Planned · **Docs.** [Configuration](../target-architecture.md#configuration)

## CFG-008 · Read and change settings from the command line

- **Need.** Users and scripts should change settings without editing
  files by hand.
- **Behaviour.** A command gets, sets, unsets and lists settings, showing
  each value's origin and scope. It works offline.
- **Scope.** User, project and local scopes.
- **Depends on.** CFG-001, CFG-009
- **Acceptance.**
  1. Getting a value shows the effective value and the layer and file it
     came from.
  2. Setting a value writes only the named scope and keeps every other
     key.
  3. An unknown key or invalid value is refused with the closest valid
     key.
  4. The command meets the local command launch budget and opens no
     connection.
- **Verification.** Unit test; hosted benchmark
- **Stage.** 07 · **Status.** Partially implemented.
  `axio config [--json]` lists every supported setting that applies in
  the folder with its layer and file, the order of the layers, the
  settings files found and whether the project's files apply, and
  `axio config get NAME [--json]` shows one setting. Both read what a run
  loads, write nothing, read no key and open no connection. The settings
  listed, and the names `get` accepts, come from the same definition
  that settings files are checked against, so they cannot drift apart.
  Endpoints and approval rules, like compaction thresholds, are shown as
  counts with their layers, never their URLs, key variables or patterns.
  An unknown name is refused with the closest setting and is not echoed.
  `config set --user NAME VALUE` and `config unset --user NAME` cover
  `model`, `reasoning` and `turn.max_steps`. They print the effective
  value after the edit, including overrides. Editing other keys, writing
  project or local files and measuring launch time remain open. See
  `explicit_user_writes_keep_other_settings_and_report_the_effective_value`,
  `invalid_user_writes_never_echo_input_or_overwrite_a_damaged_section`,
  `step_writes_respect_an_existing_dotted_key_and_other_turn_settings`,
  `a_user_model_must_be_listed_by_a_configured_endpoint` and
  `a_write_explains_which_scope_changed_even_when_another_value_applies`
  in `tests/cli/config.rs`. Read tests include
  `config_lists_each_setting_with_its_origin_and_the_project_trust`,
  `config_json_and_get_report_the_same_settings`,
  `config_and_get_report_every_supported_setting_in_its_shape` and
  `config_refuses_unknown_settings_and_arguments_without_echoing_them`;
  `src/config.rs` `a_misspelt_setting_names_the_closest`.
  The session view includes model changes. See
  `setup_config_shows_the_current_session_override_without_a_request`. ·
  **Docs.** [Configuration](../target-architecture.md#configuration)

## CFG-009 · Safe concurrent settings writes

- **Need.** Several sessions may save settings, credentials or trust
  decisions at the same moment.
- **Behaviour.** Writes take a lock across processes, keep unrelated
  keys, and replace the file through a temporary file and rename with
  private permissions. A file that does not parse is refused rather than
  overwritten.
- **Scope.** Settings, credentials and trust records.
- **Depends on.** —
- **Acceptance.**
  1. Two processes setting different keys at once both persist.
  2. A crash during a write leaves either the old or the new file.
  3. New files are 0600 in a 0700 directory on Unix.
  4. A file that does not parse is left untouched and reported.
- **Verification.** Unit test
- **Stage.** 07 · **Status.** Partially implemented. The trust
  record and user defaults have write protection. The model picker
  and `config` use the same lock and replace the file by rename. Both
  preserve other keys and refuse unreadable files or changes that would
  exceed the settings size limit. See
  `saving_the_model_keeps_every_other_setting_and_writes_privately`,
  `saving_the_model_refuses_a_file_it_cannot_keep_whole` and
  `saving_the_model_cannot_make_the_settings_too_large_to_read` in
  `crates/axio-runtime/src/settings/tests.rs`. Three CLI processes
  editing different user defaults retain all three values
  (`tests/cli/config.rs`, `concurrent_user_edits_preserve_all_keys_and_leave_no_temporary_files`).
  Crash tests for settings saves and credential writes remain open.

  For trust records, eight writers, each with its own
  lock handle, record different folders at once and every decision
  persists. A write stopped after half the temporary file, after the
  synced temporary file and after the rename leaves the old record or
  the new one, whole. A failed write removes its temporary file, and the
  next writer removes one a crash left. The record is 0600 in a 0700
  folder on Unix, and one that does not parse, in seven malformed forms
  and as a folder, is left untouched and reported, and the folder
  counts as untrusted. Evidence: `crates/axio-runtime/src/settings/tests.rs`
  `concurrent_trust_decisions_all_persist`,
  `an_interrupted_write_leaves_the_old_or_the_new_record_and_no_temporary_file`,
  `the_trust_record_is_private` and
  `a_trust_record_that_does_not_parse_is_refused_and_left_alone`;
  `tests/cli/settings.rs`
  `an_unusable_trust_record_leaves_the_folder_untrusted_with_a_notice` ·
  **Docs.** [Settings and trust](../architecture.md#settings-and-trust)

## CFG-010 · Settings file permission hardening

- **Need.** Settings that other users can write could change Axio's
  authority.
- **Behaviour.** If other users can write Axio's settings directory or
  files, Axio removes that access and warns. If it cannot, it refuses
  security-sensitive settings from those files.
- **Scope.** The user directory.
- **Depends on.** CFG-009
- **Acceptance.**
  1. A group-writable settings file becomes owner-only, with a notice
     naming it.
  2. A file Axio cannot correct has its permission and trust keys
     ignored, with a warning.
- **Verification.** Unit test; manual check
- **Stage.** 09 · **Status.** Partially implemented: statement 2 holds
  for trust decisions. On Unix, a trust record or data folder that
  belongs to another user or is writable by group or others is not used:
  the folder counts as untrusted, with a notice naming the path and the
  `chmod` that fixes it, and the session store refuses the same data
  folder. Axio does not yet correct the access itself (statement 1) or
  check `user-settings.json`. Outstanding for Windows parity: access
  control lists on the trust record, data folder, sessions folder and
  settings files are not checked; Unix permission checks cover them. Evidence: `crates/axio-runtime/src/settings/tests.rs`
  `trust_is_refused_from_a_record_or_folder_that_others_can_write` and
  `a_file_or_folder_of_another_user_is_refused`;
  `crates/axio-runtime/src/session/tests.rs`
  `the_store_is_refused_in_a_data_folder_that_others_can_write`;
  `tests/cli/settings.rs`
  `a_trust_record_others_can_write_is_not_honoured` ·
  **Docs.** [Settings and trust](../architecture.md#settings-and-trust),
  [Permissions and containment](../target-architecture.md#permissions-and-containment)

## CFG-011 · Experimental feature switches

- **Need.** Unfinished features may need testing by willing users.
- **Behaviour.** Named switches would enable unfinished features
  explicitly, hidden from normal help.
- **Scope.** Unfinished features.
- **Depends on.** CFG-001
- **Acceptance.**
  1. A switched-off feature is unreachable.
  2. Each switch is listed by a dedicated command.
- **Verification.** Unit test
- **Stage.** 13 · **Status.** Deferred: unfinished features stay out of
  the default build, and protocol methods have their own opt-in.
  Revisit when a feature needs field testing before it becomes the
  default. · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## CFG-012 · Settings stored per session

- **Need.** Resuming a session should continue with the same setup, even
  if defaults changed.
- **Behaviour.** Each session records its model, reasoning level, tools,
  extensions, instructions and working directory. Resuming uses the
  session's values.
- **Scope.** Recorded as session log records.
- **Depends on.** SES-001
- **Acceptance.**
  1. Resuming uses the session's model and reasoning level after the
     default has changed.
  2. Each change is a record in the session log.
  3. Resuming from another directory says so.
- **Verification.** Unit test; PTY script
- **Stage.** 06 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## CFG-013 · Additional workspace directories

- **Need.** Tasks sometimes span a sibling repository or a shared folder.
- **Behaviour.** Extra directories can be added, listed and removed for
  file access. Their instructions and settings are not loaded.
- **Scope.** File tools and containment roots.
- **Depends on.** SEC-013
- **Acceptance.**
  1. An added directory is readable by tools, and writable under
     workspace-write containment; removing it revokes both.
  2. Its `AGENTS.md` and settings files are not loaded.
  3. Added directories are listed in the status and context views.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 09 · **Status.** Planned · **Docs.** [Permissions and containment](../target-architecture.md#permissions-and-containment)

## CFG-014 · Offline mode and disclosed network activity

- **Need.** Users must know every network contact Axio makes and be able
  to stop the ones they did not ask for.
- **Behaviour.** By default Axio makes no background network contact. A
  flag or variable also turns off update checks, catalogue refreshes and
  downloads. Every network contact Axio can make is documented.
- **Scope.** Every request through the network door.
- **Depends on.** —
- **Acceptance.**
  1. In offline mode, a scripted session against a loopback provider
     makes no other connection.
  2. Each network door call declares a purpose, and a test fails if a
     purpose is missing from the documented list.
  3. With default settings and no prompt sent, Axio opens no connection.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Planned · **Docs.** [Principles](../vision.md#principles)

## CFG-015 · Guided first-run setup

- **Need.** A new user should get from install to a first answer without
  reading documentation.
- **Behaviour.** With no model configured, the first frame shows an
  inline setup: provider, model, then sign-in or key. Each answer is
  saved when given, so an interrupted setup resumes where it stopped.
  The setup can be run again later.
- **Scope.** Interactive mode. Without a terminal Axio never prompts.
- **Depends on.** PRV-043
- **Acceptance.**
  1. With no model configured, the first frame shows the setup, and
     secrets are never echoed.
  2. Ctrl+C at the key question and a relaunch resume at that question.
  3. Without a terminal, Axio prints one stderr line naming the setup
     command and exits with status 2.
  4. A command reopens the setup later.
- **Verification.** PTY script; unit test
- **Stage.** 07 · **Status.** Partially implemented. The first frame
  points to model selection and hidden key entry in the shell
  (`tests/cli/interactive.rs`, `first_run_leads_with_model_selection_and_hidden_key_setup`).
  A resumable setup flow and its headless behaviour remain open.
  · **Docs.** [Launch and first run](../interaction.md#launch-and-first-run)

## CFG-016 · Health checks

- **Need.** When something is wrong, users need to find out what and how
  to fix it.
- **Behaviour.** `axio doctor` checks installation, configuration,
  credentials without printing them, sandbox availability, tool servers,
  sessions, git, skills, themes and terminal capabilities. Each finding
  has a fix. JSON output is available.
- **Scope.** Local checks; provider calls only on request.
- **Depends on.** CFG-006
- **Acceptance.**
  1. Each check reports pass, warning or failure, with a fix for every
     non-pass.
  2. No credential value appears in any output.
  3. JSON output has one object per finding.
  4. No provider is contacted unless the user asks.
- **Verification.** Unit test; manual check
- **Stage.** 12 · **Status.** Partially implemented: `axio doctor`
  checks the settings and data folders, the model catalogue, the
  settings files, the project's trust, the default model, whether its
  endpoint lists it and a key is available, and each endpoint's key
  variable. Missing built-in keys get an `auth set` hint
  (`tests/cli/help.rs`, `doctor_suggests_saving_a_missing_key`). Statements 1 to 4 hold for these checks: each passes,
  warns or fails with a fix, no key value or endpoint URL is printed,
  `--json` writes one object per finding and nothing is contacted or
  written ([setup tests](../../tests/cli/setup.rs)). Installation,
  sandbox, tool servers, sessions, Git, skills, themes and terminal
  capabilities are not checked yet. · **Docs.** [Diagnostics](../target-architecture.md#diagnostics)

## CFG-017 · Declared project checks

- **Need.** To verify a change, Axio must know which commands check the
  code and which files each covers.
- **Behaviour.** Project settings can name check commands, such as build,
  test and lint, with the paths they cover and a time limit. Because they
  are repository-supplied commands, they apply only after the folder is
  trusted. They run through the normal permission gate, and each result
  is recorded.
- **Scope.** Declaration and recording. (Not included: the fix loop,
  RUN-050.)
- **Depends on.** CFG-002, SEC-016, TOOL-014
- **Acceptance.**
  1. Declared checks are ignored until the folder is trusted.
  2. A check runs through the process door and permission rules like any
     command, and its command, exit code, duration and output digest are
     recorded.
  3. Axio reports which declared checks cover a set of changed files.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 14 · **Status.** Planned · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## CFG-018 · One project identity across worktrees and links

- **Need.** The same repository reached through a symbolic link or a
  linked worktree must find the right settings and trust, and a trust
  decision must not leak to another folder.
- **Behaviour.** Project roots, trust records and per-project state are
  resolved from canonical paths. A linked worktree is recognised as part
  of its repository. Axio never assumes the working directory is the
  main checkout.
- **Scope.** Project discovery, trust lookup and history.
- **Depends on.** SEC-016
- **Acceptance.**
  1. Opening a repository through a symbolic link finds the same trust
     record as its canonical path.
  2. A linked worktree is listed under its repository, and trust is still
     decided per path.
  3. Paths in tool results and events are canonical.
- **Verification.** Unit test
- **Stage.** 09 · **Status.** Planned · **Docs.** [Permissions and containment](../target-architecture.md#permissions-and-containment)
