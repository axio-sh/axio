# Providers and models

This area covers the wire formats Axio speaks, the providers it connects
to, credentials and sign-in, the model registry, model selection and
reasoning levels. The layering of wire format, provider, registry and
router is set out in
[providers and models](../target-architecture.md#providers-and-models).

| ID | Capability | Core | Stage | Status |
| --- | --- | :---: | --- | --- |
| PRV-001 | Model registry with capability data | ✓ | 04 | Partially implemented |
| PRV-002 | Registry updates from a remote catalogue |  | 08 | Research required |
| PRV-003 | Live model lists from provider endpoints |  | 08 | Planned |
| PRV-004 | Interactive model picker | ✓ | 07 | Partially implemented |
| PRV-005 | Choose a model on the command line | ✓ | 07 | Partially implemented |
| PRV-006 | Saved default model | ✓ | 07 | Partially implemented |
| PRV-007 | Cycle through a short list of models |  | 13 | Planned |
| PRV-008 | List models on the command line | ✓ | 07 | Partially implemented |
| PRV-009 | Switch model mid-session | ✓ | 07 | Planned |
| PRV-010 | Models filtered by usable credentials |  | 13 | Planned |
| PRV-011 | Router models chosen per request |  | 13 | Research required |
| PRV-012 | Reasoning levels | ✓ | 08 | Implemented |
| PRV-013 | Faster service tier |  | 13 | Planned |
| PRV-014 | Tool choice on the first request |  | 14 | Deferred |
| PRV-015 | Side model for auxiliary jobs |  | 08 | Planned |
| PRV-016 | Anthropic Messages | ✓ | 07 | Partially implemented |
| PRV-017 | OpenAI Responses | ✓ | 03 | Partially implemented |
| PRV-018 | Chat Completions-compatible endpoints | ✓ | 08 | Implemented |
| PRV-019 | Per-vendor compatibility flags |  | 08 | Planned |
| PRV-020 | Gemini |  | 08 | Planned |
| PRV-021 | Google Interactions |  | 13 | Planned |
| PRV-022 | Gemini on Google Vertex AI |  | 13 | Planned |
| PRV-023 | Azure OpenAI Responses |  | 13 | Planned |
| PRV-024 | Amazon Bedrock Converse |  | 13 | Planned |
| PRV-025 | Mistral |  | 13 | Planned |
| PRV-026 | Hosted model gateways |  | 13 | Planned |
| PRV-027 | Upstream routing preferences for gateways |  | 13 | Planned |
| PRV-028 | Remote backends that speak normalised events |  | 14 | Deferred |
| PRV-029 | Preset providers |  | 13 | Planned |
| PRV-030 | User-defined model endpoints | ✓ | 08 | Partially implemented |
| PRV-031 | Per-model overrides |  | 08 | Planned |
| PRV-032 | Local llama.cpp servers |  | 08 | Partially implemented |
| PRV-033 | OpenRouter |  | 13 | Planned |
| PRV-034 | Ollama hosted models |  | 13 | Deferred |
| PRV-035 | Custom request headers |  | 08 | Planned |
| PRV-036 | Proxies and custom certificate authorities | ✓ | 07 | Planned |
| PRV-037 | Streaming through a credential-holding backend |  | 14 | Deferred |
| PRV-038 | Deferred provider responses |  | 14 | Deferred |
| PRV-039 | Image generation models |  | 14 | Deferred |
| PRV-040 | Classifier and decision models |  | 14 | Deferred |
| PRV-041 | API keys | ✓ | 07 | Partially implemented |
| PRV-042 | Credentials from environment references or helper commands |  | 08 | Planned |
| PRV-043 | Sign-in and sign-out | ✓ | 07 | Partially implemented |
| PRV-044 | Secure credential storage | ✓ | 07 | Partially implemented |
| PRV-045 | Credential source precedence |  | 08 | Partially implemented |
| PRV-046 | Safe token refresh | ✓ | 08 | Partially implemented |
| PRV-047 | Credential status |  | 08 | Partially implemented |
| PRV-048 | Ambient cloud credentials |  | 13 | Planned |
| PRV-049 | Sign-in through any host |  | 10 | Planned |
| PRV-050 | Account sign-in for a hosted gateway |  | 14 | Deferred |
| PRV-051 | Plan-aware model defaults |  | 14 | Deferred |
| PRV-052 | Sign in with an OpenAI subscription |  | 08 | Partially implemented |
| PRV-053 | Sign in with an OpenAI account for API access |  | 08 | Research required |
| PRV-054 | Sign in with an Anthropic subscription |  | 08 | Research required |
| PRV-055 | Sign in with a GitHub subscription |  | 13 | Research required |
| PRV-056 | Sign in with a Google subscription |  | 13 | Research required |
| PRV-057 | Sign in with a xAI subscription |  | 13 | Research required |
| PRV-058 | Sign in with a Moonshot AI subscription |  | 13 | Research required |
| PRV-059 | Sign in with a Meta subscription |  | 13 | Research required |
| PRV-060 | Coding-plan API keys |  | 13 | Partially implemented |
| PRV-061 | Subscription usage limits |  | 13 | Planned |
| PRV-062 | Retry without unsupported provider-hosted tools |  | 14 | Deferred |
| PRV-063 | Usage-limit errors with reset times |  | 08 | Planned |
| PRV-064 | Raw tool input for large bodies |  | 13 | Research required |
| PRV-065 | Disclosed local routing for cheap steps |  | 14 | Research required |

## PRV-001 · Model registry with capability data

- **Need.** Every part of Axio needs the same answer to what a model can
  do and what it costs.
- **Behaviour.** A versioned catalogue bundled with the binary records
  each model's provider, context window, output limit, input kinds,
  reasoning levels, cache lifetime, prices including cache reads and
  writes, and compatibility flags. All capability questions go through
  it. Users can override entries (PRV-031).
- **Scope.** Bundled data and lookups. (Not included: remote refresh,
  PRV-002.)
- **Depends on.** —
- **Acceptance.**
  1. Lookups make no network request, and help, version and other local
     commands do not load the registry.
  2. A question about images, context window or reasoning levels returns
     the registry's value or an explicit unknown.
  3. A catalogue with a newer format version is refused with a clear
     error.
  4. Every built-in provider's default model has a complete entry,
     checked by a unit test.
- **Verification.** Unit test
- **Stage.** 04 · **Status.** Partially implemented: a bundled catalogue
  in format 1 records, for verified OpenAI and Anthropic models, the
  context window, input and output limits, input kinds, prices per
  million tokens for input, output, cache reads and cache writes with
  tiered rates, the cache lifetime a write buys and the reasoning
  levels the model accepts, with its default level and, for Anthropic
  models, how it thinks, each with its official source page and the
  date it was checked. Statements 1 and 3 hold. Statement 2 holds for
  input kinds, the context window and reasoning levels, which
  `Provider::known` and the reasoning choice answer or leave unknown;
  compatibility flags are not recorded yet. Axio has no default model
  (PRV-006), so for statement 4 a unit test checks that every bundled
  entry is complete, with its sources. Overrides wait for PRV-031.
  Evidence: `crates/axio-runtime/src/models/tests.rs`
  `unknown_fields_and_prices_stay_unknown` and
  `reasoning_levels_are_listed_with_their_source` (statement 2),
  `a_newer_catalogue_format_is_refused` and
  `malformed_catalogues_are_refused` (3) and
  `every_bundled_entry_is_complete_with_its_sources` (4), and
  `tests/cli/usage.rs` `local_commands_never_load_the_model_catalogue`
  (1 and 3) · **Docs.** [Providers and models](../target-architecture.md#providers-and-models),
  [Model registry and usage](../architecture.md#model-registry-and-usage)

## PRV-002 · Registry updates from a remote catalogue

- **Need.** New models and price changes appear faster than releases.
- **Behaviour.** If adopted, the registry can be refreshed on request or
  on a schedule. Refresh is off by default. Updates are signed and carry
  a minimum client version, and they never change the model or price of
  a running session without notice.
- **Scope.** Registry data only, never code.
- **Depends on.** PRV-001, CFG-014
- **Acceptance.**
  1. With refresh off, Axio never contacts a catalogue host, checked
     with a fixture that denies network access.
  2. An update with a bad signature or a higher minimum client version is
     ignored with a notice.
  3. A refresh never changes the selected model of an open session.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Research required: should Axio fetch
  catalogue updates at all, and if so from which host, signed with which
  key, and how does the client-version gate work? ·
  **Docs.** [08 · Providers and context](../roadmap.md#08--providers-and-context)

## PRV-003 · Live model lists from provider endpoints

- **Need.** Local servers and aggregators serve models the bundled
  registry cannot know.
- **Behaviour.** For providers that publish a model list, Axio fetches
  it in the background and caches it. Lookups read the cache and never
  wait on the network.
- **Scope.** Local servers, aggregators and gateways.
- **Depends on.** PRV-001
- **Acceptance.**
  1. Launch sends no list request; the first is made when the picker
     opens or the list command runs.
  2. The picker opens from cached data without waiting for the request.
  3. A failed request keeps the last cached list and says so.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Planned · **Docs.** [Launch and first run](../interaction.md#launch-and-first-run)

## PRV-004 · Interactive model picker

- **Need.** Users choose models by name and capability, not by
  memorising identifiers.
- **Behaviour.** A searchable inline picker lists models by provider with
  context size, reasoning levels and labels such as local or needs
  sign-in. Choosing an unconfigured provider starts its key or sign-in
  prompt. The choice applies to the session.
- **Scope.** Terminal host; protocol clients use the same data.
- **Depends on.** PRV-001, PRV-043
- **Acceptance.**
  1. Typing filters a list of 500 models within 16 ms.
  2. A choice is recorded as a model change and the next request uses it.
  3. Choosing a provider without credentials opens its prompt inline and
     returns to the picker afterwards.
- **Verification.** Unit test; PTY script
- **Stage.** 07 · **Status.** Partially implemented: `/model` opens an
  inline picker of the registry's models for the built-in providers and
  the models of the user's endpoints, with the context window, prices
  and reasoning levels where known and `local` or the key variable a
  model still needs. The active model leads its provider even if
  unlisted. Typing filters both panes. The filter owns the cursor and
  a single arrow marks keyboard focus. See
  `the_filter_has_its_own_line_with_the_cursor_after_the_query` and
  `hidden_key_entry_has_no_filter_cursor` in the picker tests. For statement 2, the choice
  applies from the next request, for the session only, keeping the
  conversation, and requests and usage records name the new model
  (`tests/cli/interactive/commands.rs`
  `the_model_picker_changes_the_next_request_and_keeps_the_conversation`;
  `src/interactive/models/tests.rs`). The next prompt records the choice and
  carries a model update note without changing the original instructions. Statement 3 holds for built-in providers with `/provider`
  and `/model`. Custom endpoints use environment variables. See
  `browse_providers_add_a_hidden_key_and_select_a_model_without_sending`
  in the same CLI tests. Provider focus shows local key availability
  and leaves the default unchanged on Ctrl+S. Model focus shows the
  model details and enables saving. See
  `provider_focus_explains_key_source_without_replacing_model_details`
  and `save_requires_model_focus_even_when_the_preview_is_hidden`.
  Statement 1 is not measured.
  See `setup_recovers_a_missing_builtin_key_locally` and
  `setup_picker_error_keeps_the_draft` for initial setup and Ctrl+G. · **Docs.** [Providers and models](../target-architecture.md#providers-and-models),
  [Commands and keys](../interaction.md#the-prompt-editor)

## PRV-005 · Choose a model on the command line

- **Need.** Scripts and quick runs need a model without opening a picker.
- **Behaviour.** A launch flag accepts an exact id, a provider and id, a
  unique partial match, and an optional reasoning-level suffix. When an
  id exists at several providers, the one with usable credentials is
  preferred and named.
- **Scope.** Interactive and headless runs. The flag's name follows the
  Stage 03 interface design.
- **Depends on.** PRV-001
- **Acceptance.**
  1. An exact id selects that model.
  2. An ambiguous partial match exits with status 2 and lists the
     candidates.
  3. A reasoning suffix the model does not support is clamped to the
     nearest level with a notice.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 07 · **Status.** Partially implemented: statement 1 holds
  for `axio ask`, whose `--model` flag (a working name) passes an exact
  id to the Responses provider, and `AXIO_MODEL` (a working name) does
  the same without the flag. A provider and id are written
  `anthropic:ID` for the Messages provider or `openai:ID`, the default.
  Model choice does not consult the registry (PRV-001), so partial
  matches and other providers (statement 2) are not built. A level is
  chosen with `--reasoning` rather than a suffix, and a level the model
  lacks becomes the nearest with a notice (PRV-012), so statement 3
  holds for that flag. Evidence:
  `tests/cli.rs` `the_json_result_names_the_model_and_sums_its_usage`,
  `invalid_provider_settings_exit_2_and_name_the_setting`,
  `an_anthropic_model_edits_a_file_through_the_messages_provider` and
  `an_anthropic_model_needs_its_own_key_and_valid_settings`, and
  `tests/cli/reasoning.rs`
  `a_level_the_model_lacks_becomes_the_nearest_with_a_notice`. The
  interactive session takes the same `--model` flag
  (`tests/cli/interactive/commands.rs`
  `the_model_flag_chooses_the_interactive_model`). Inside a session,
  `/model ID` also takes a part of an id that only one known model has,
  and refuses an ambiguous one, naming the candidates (PRV-004). The
  flag, `AXIO_MODEL`, the model setting, `/model`, `axio models` and
  `axio doctor` read a provider and id the same way: `NAME:ID` whose
  `NAME` is neither built in nor an endpoint in the user's settings is
  refused before any key is read or request sent, with the same message
  naming its source and showing `openai:NAME:ID` for an OpenAI id that
  contains a colon. An id without a colon still runs on OpenAI.
  Evidence: `tests/cli/endpoints.rs`
  `an_unknown_provider_is_refused_alike_from_every_source_before_a_request`
  and `the_openai_prefix_keeps_a_model_id_that_contains_a_colon`,
  `tests/cli/setup.rs`
  `doctor_and_models_refuse_an_unknown_provider_without_a_lookup` and
  `src/interactive/models/tests.rs`
  `resolve_takes_exact_names_unique_parts_and_named_providers` ·
  **Docs.** [Providers and models](../target-architecture.md#providers-and-models),
  [Headless tasks](../architecture.md#headless-tasks)

## PRV-006 · Saved default model

- **Need.** Users should not choose a model every time.
- **Behaviour.** The chosen model is saved as the default, also per
  provider. A flag, an environment variable or a session-only choice
  overrides it for one run without changing it.
- **Scope.** User settings.
- **Depends on.** CFG-001
- **Acceptance.**
  1. A model chosen in the picker becomes the default for new sessions.
  2. A flag or environment override applies to one run and leaves the
     saved value unchanged.
  3. A resumed session keeps its own model, not the new default.
- **Verification.** Unit test; PTY script
- **Stage.** 07 · **Status.** Partially implemented: statement 1 holds:
  Ctrl+S in the `/model` picker saves the model as the `model` setting
  in `user-settings.json`, under a lock, through a private temporary
  file renamed over it, keeping every other setting and refusing a file
  that does not parse, is too large or is a symbolic link. It names the
  model variable or project settings that still override it
  (`tests/cli/interactive/commands.rs`
  `ctrl_s_saves_the_default_model_and_keeps_every_other_setting`;
  `crates/axio-runtime/src/settings/tests.rs`
  `saving_the_model_keeps_every_other_setting_and_writes_privately` and
  `saving_the_model_refuses_a_file_it_cannot_keep_whole`). Statement 2
  holds: `--model`, `AXIO_MODEL` and a session choice never write the
  file (`the_model_picker_changes_the_next_request_and_keeps_the_conversation`).
  Statement 3 is not built: a resumed session uses the model the
  settings choose, and the saved file's keys come back in sorted order
  · **Docs.** [Configuration](../target-architecture.md#configuration)

## PRV-007 · Cycle through a short list of models

- **Need.** Users who switch between a few models want one key, not a
  picker.
- **Behaviour.** A key steps through a user-defined list of models, each
  given as an exact id, a partial match or a pattern, with an optional
  reasoning level.
- **Scope.** Terminal host.
- **Depends on.** PRV-001
- **Acceptance.**
  1. With three entries, the key steps through them in order and wraps,
     recording each change.
  2. An entry that matches no model is reported when settings load.
- **Verification.** Unit test; PTY script
- **Stage.** 13 · **Status.** Planned · **Docs.** [The prompt editor](../interaction.md#the-prompt-editor)

## PRV-008 · List models on the command line

- **Need.** Scripts and users need to see which models are available.
- **Behaviour.** A command lists registry models with provider, context
  window and whether credentials are configured. It can filter and write
  JSON.
- **Scope.** Local data only, unless the user asks for live lists.
- **Depends on.** PRV-001
- **Acceptance.**
  1. The command makes no network request by default.
  2. A filter narrows the list, and JSON output has one object per model.
  3. It meets the local command launch budget of 20 ms at p95 on Linux
     and macOS.
- **Verification.** Unit test; hosted benchmark
- **Stage.** 07 · **Status.** Partially implemented: `axio models` lists
  the rows of the `/model` picker, the registry's models for the
  built-in providers and the models of the user's endpoints, with the
  context window, prices and reasoning levels where known and whether
  a key is available. The default leads even when unlisted. Statements
  1 and 2 hold. Local checks include saved keys. `axio providers` reports
  availability and model counts. Words, `--provider NAME` and `--ready`
  narrow the model list. `--json`
  writes one object per model
  ([setup tests](../../tests/cli/setup.rs)). Statement 3 has no hosted
  benchmark yet. · **Docs.** [Performance targets](../performance.md#targets-for-the-agent)

## PRV-009 · Switch model mid-session

- **Need.** A task may start on one model and finish better on another.
- **Behaviour.** The model or provider can change between turns. History
  is converted explicitly: reasoning from another model is dropped, tool
  call ids are rewritten and missing results are filled with a marker.
  The change is recorded.
- **Scope.** Every supported wire format.
- **Depends on.** PRV-001, PRV-016, PRV-017
- **Acceptance.**
  1. A switch between two wire formats produces a request that a scripted
     provider validating that format accepts.
  2. Another model's reasoning is absent from the new request, and tool
     call ids are valid for the new format.
  3. The log reproduces the requests before and after the switch.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 07 · **Status.** Planned. Until then, OpenCode Go is sent
  the reasoning of an earlier model of the session with the rest of the
  history (PRV-060). · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-010 · Models filtered by usable credentials

- **Need.** Long lists of models the user cannot use are noise.
- **Behaviour.** Lists can be limited to models whose provider has
  configured credentials or needs none.
- **Scope.** Picker and list command.
- **Depends on.** PRV-047
- **Acceptance.**
  1. With the filter on, only models from configured or keyless
     providers are listed.
  2. Filtering reads configuration only and makes no request.
- **Verification.** Unit test
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-011 · Router models chosen per request

- **Need.** Some users want a virtual model that picks a cheaper or
  stronger model per request.
- **Behaviour.** A selectable virtual model chooses a model and reasoning
  level for each request. Both the choice and the model actually used
  are recorded and shown.
- **Scope.** Never crosses a local-only setting.
- **Depends on.** PRV-001
- **Acceptance.**
  1. Every routed request records the router's choice and the model it
     was sent to.
  2. A session configured to stay local never routes to a hosted model.
- **Verification.** Unit test
- **Stage.** 13 · **Status.** Research required: how should a router
  choose per request, and how does Axio show each choice so routing is
  never silent? · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-012 · Reasoning levels

- **Need.** Users trade speed and cost against depth, with one scale
  whatever the provider.
- **Behaviour.** One scale from off to maximum is mapped to each
  provider's reasoning settings or token budget. The level is chosen by
  flag, command, key or setting and clamped to what the model supports.
- **Scope.** Every wire format with reasoning controls.
- **Depends on.** PRV-001
- **Acceptance.**
  1. Each level encodes to the documented field and value for each
     supported wire format.
  2. An unsupported level is clamped to the nearest supported one, and
     the status shows the level used.
  3. A change mid-session is recorded and applies from the next request.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Implemented for the flag, the command and
  the setting; no key is bound to the level yet. The scale is off,
  minimal, low, medium, high, xhigh and max. `axio ask --reasoning
  LEVEL`, the interactive `/reasoning LEVEL` and the `reasoning`
  setting choose a level, and `default` leaves the model's own. The
  model registry lists each model's levels, its default and, for
  Anthropic models, whether thinking is adaptive or takes a token
  budget, with the source page; an endpoint in the user's settings may
  list the levels it accepts. Responses requests carry
  `reasoning.effort`, Chat Completions requests `reasoning_effort`, and
  Messages requests `thinking` with `output_config.effort` or a budget
  below `max_tokens`; off is sent as `none` or as disabled thinking.
  xhigh and max raise the output limit to 65,536 tokens, within the
  model's own limit, and the compaction threshold leaves room for it.
  OpenCode Go's requests carry the usual limit as `max_tokens`, and Go
  records no levels; an endpoint the user defines is sent no limit. A
  compaction's summary request reasons at the turn's level up to high
  with the usual limit. A level the model lacks becomes the nearest it has,
  the higher on a tie, with a notice (statement 2); `/reasoning` and the
  JSON result's `reasoning` field show the level sent. Where the
  registry or the endpoint does not say which levels a model has,
  nothing is sent and a notice says so. A change is recorded in the
  session before the request it applies to (statement 3). Evidence: in
  `crates/axio-runtime/src/reasoning/tests.rs`,
  `levels_have_one_name_each_in_increasing_order`,
  `an_unsupported_level_becomes_the_nearest_supported_one` and
  `a_level_is_sent_only_where_the_levels_are_known`; in
  `crates/axio-openai/src/tests/transcript.rs`,
  `sends_the_reasoning_effort_with_the_settings_of_the_turn`; in
  `crates/axio-openai/src/chat/tests.rs`,
  `sends_the_reasoning_effort_before_the_tools_and_messages`; in
  `crates/axio-anthropic/src/tests/request.rs`,
  `sends_the_thinking_settings_after_the_output_limit`; in
  `crates/axio-runtime/src/session/tests.rs`,
  `a_change_of_reasoning_level_is_recorded_and_a_branch_keeps_its_latest`;
  in `tests/cli/reasoning.rs`,
  `each_level_reaches_the_responses_api_as_its_effort` and
  `each_level_reaches_the_messages_api_as_its_thinking` (statement 1),
  `a_level_the_model_lacks_becomes_the_nearest_with_a_notice`,
  `no_level_is_sent_where_the_levels_are_not_known`,
  `without_a_choice_requests_carry_no_level`,
  `the_setting_chooses_a_level_and_the_flag_wins`,
  `an_endpoint_gets_a_level_only_from_the_levels_it_lists` (2),
  `a_go_request_asks_for_the_usual_output_limit_at_every_level`,
  `the_session_records_each_change_of_level_before_the_prompt_it_applies_to`
  (3),
  `the_compaction_threshold_leaves_room_for_the_reply_the_level_allows`
  and `a_summary_request_reasons_at_most_at_high_with_the_usual_output_limit`;
  in `tests/cli/interactive.rs`,
  `reasoning_shows_the_levels_and_a_change_applies_from_the_next_request`,
  `reasoning_waits_for_the_turn_to_end` (2 and 3) and
  `a_level_chosen_mid_session_moves_the_compaction_threshold` ·
  **Docs.** [Reasoning levels](../architecture.md#reasoning-levels),
  [Model registry and usage](../architecture.md#model-registry-and-usage)

## PRV-013 · Faster service tier

- **Need.** Some providers offer a faster tier at a higher price.
- **Behaviour.** A toggle requests the faster tier for models that offer
  it. If the provider does not confirm the tier, Axio says so. If it
  refuses, Axio sends the request once at standard speed and says so.
- **Scope.** Providers that document a tier field.
- **Depends on.** PRV-001
- **Acceptance.**
  1. With the toggle on, requests to supported models carry the tier
     field, and other requests do not.
  2. An unconfirmed tier produces a notice; a refusal produces one
     standard-speed resend and a notice.
  3. Cost uses the tier's price.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-014 · Tool choice on the first request

- **Need.** Some workflows want the first step to call a tool, or not.
- **Behaviour.** A setting forces tool use on or off for the first
  request of a turn.
- **Scope.** Providers with a tool-choice field.
- **Depends on.** PRV-001
- **Acceptance.**
  1. The setting encodes into each wire format's tool-choice field.
  2. Later requests in the turn are unaffected.
- **Verification.** Unit test
- **Stage.** 14 · **Status.** Deferred: no planned feature needs it.
  Revisit if a mode such as read-only planning measurably benefits. ·
  **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-015 · Side model for auxiliary jobs

- **Need.** Titles, summaries and reviews do not need the main model.
- **Behaviour.** A configurable side model handles auxiliary jobs. With
  none configured, the main model is used. No model names are built in.
  Every side request is disclosed (RUN-053).
- **Scope.** Titles, summaries, compaction and reviews.
- **Depends on.** PRV-001, RUN-053
- **Acceptance.**
  1. With a side model set, title requests go to it and are labelled.
  2. Without one, the main model is used.
  3. A session configured to stay local never sends side jobs to a
     hosted model.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-016 · Anthropic Messages

- **Need.** Anthropic models are widely used for coding.
- **Behaviour.** Axio streams the Anthropic Messages API with tools,
  thinking blocks and their signatures, redacted thinking, cache control
  and effort settings.
- **Scope.** The wire format and the Anthropic provider. This is the
  second wire format for Stage 07; which provider comes first is a
  Stage 03 decision.
- **Depends on.** PRV-001
- **Acceptance.**
  1. A synthetic stream split at every byte boundary decodes to the same
     normalised events.
  2. Thinking blocks, signatures and redacted thinking are kept opaque
     and returned unchanged to the same model.
  3. Cache markers sit at stable prefix boundaries, and the prefix bytes
     are identical across requests in a session.
  4. Errors are classified from status codes and structured error types
     before message text.
- **Verification.** Unit test; scripted provider fixture; live run
- **Stage.** 07 · **Status.** Partially implemented: statements 1, 2
  and 4 hold against synthetic streams, for text, signed and redacted
  thinking and tool calls. Statement 3 holds for every request of a
  turn: the system prompt, which holds the request's standing
  instructions, or else the last tool, carries the fixed marker, the
  top-level automatic marker follows the conversation, and each request
  extends the one before byte for byte. A later turn sends the
  conversation before it first, compaction summaries as user text and
  earlier thinking left out, so its prefix matches the previous turn's
  requests only up to the first thinking block. A reasoning level
  (PRV-012) sends adaptive thinking with its effort, a thinking budget
  below the output limit, or disabled thinking, and no live run has
  been made
  ([decision 2](../decisions.md#2--first-provider-and-live-testing)).
  `axio ask` and the interactive session run the provider for a model id
  with the `anthropic:` prefix, and Ctrl+C during an interactive reply
  stops the turn and closes the connection. Evidence: in `crates/axio-anthropic/src/tests.rs`,
  `a_split_at_every_byte_boundary_reports_the_same_events`,
  `decodes_every_fixture_at_every_chunk_size`,
  `rejects_events_out_of_order_or_with_the_wrong_shape`,
  `rejects_inconsistent_calls_and_thinking`,
  `reports_errors_and_unfinished_replies_after_their_prefix` and
  `a_rate_limit_or_overload_before_any_block_is_busy`, which tells an
  overload or rate limit before any block, sent again under RUN-033,
  from a failure after one; in
  `crates/axio-anthropic/src/tests/request.rs`,
  `encodes_a_transcript_with_tools_in_order`,
  `the_system_prompt_ends_the_stable_prefix`,
  `a_longer_transcript_extends_the_earlier_request_byte_for_byte` and
  `sends_the_thinking_settings_after_the_output_limit`; in
  `crates/axio-runtime/src/provider/tests/anthropic.rs`,
  `runs_a_file_task_across_three_requests`,
  `classifies_failures_without_bodies_or_the_key`,
  `cancels_during_name_lookup`,
  `cancels_while_waiting_for_the_response_head`,
  `cancels_while_reading_the_body`,
  `a_later_turn_sends_the_earlier_turns_before_its_prompt` and
  `sends_the_instructions_and_a_compacted_conversation`; in
  `tests/cli.rs`, `an_anthropic_model_edits_a_file_through_the_messages_provider` and
  `anthropic_errors_are_reported_in_one_line_with_exit_code_1`; in
  `tests/cli/interactive.rs`,
  `ctrl_c_stops_a_streaming_messages_reply_and_the_session_goes_on` ·
  **Docs.** [Offline Messages codec](../architecture.md#offline-messages-codec),
  [Messages provider](../architecture.md#messages-provider),
  [Headless tasks](../architecture.md#headless-tasks)

## PRV-017 · OpenAI Responses

- **Need.** OpenAI models and many compatible servers use the Responses
  API.
- **Behaviour.** Axio streams the Responses API with reasoning summaries,
  encrypted reasoning replay, prompt cache keys and tool calls, against
  the official endpoint or a compatible server.
- **Scope.** The wire format and the OpenAI provider.
- **Depends on.** —
- **Acceptance.**
  1. A bounded text request is encoded with streaming on and storage off,
     and a streamed text response split at any byte boundary decodes,
     with optional usage.
  2. Unknown events, out-of-order events and malformed frames are
     rejected without exposing the raw payload. For additional
     notifications on ChatGPT plan streams, see PRV-052.
  3. Tool calls, reasoning summaries and encrypted reasoning replay are
     encoded and decoded.
  4. A prompt cache key is sent and the request prefix is byte-stable.
  5. Requests run over the transport and can be cancelled at every
     connection phase.
- **Verification.** Unit test; scripted provider fixture; live run
- **Stage.** 03 · **Status.** Partially implemented: statements 1 to 4
  hold against synthetic streams, and statement 5 holds at the provider
  for name lookup, the response head and the body, with connect and the
  TLS handshake covered by the transport's own tests. A reasoning level
  (PRV-012) is sent as `reasoning.effort`. No live run yet
  ([decision 2](../decisions.md#2--first-provider-and-live-testing)).
  Evidence: in `crates/axio-openai/src/tests.rs`, `bounded_text_request`,
  `split_unicode_deltas_and_optional_usage`,
  `rejects_wrong_identity_order_and_actions` and
  `rejects_malformed_frames_and_duplicate_sequence_numbers` and
  `a_rate_limit_before_any_item_is_busy`, a rate limit the stream
  reports first, which RUN-033 sends again; in
  `crates/axio-openai/src/tests/transcript.rs`,
  `encodes_a_transcript_with_tools_in_order`,
  `a_longer_transcript_extends_the_earlier_request_byte_for_byte` and
  `sends_the_reasoning_effort_with_the_settings_of_the_turn`; in
  `crates/axio-openai/src/tests/items.rs`,
  `decodes_every_fixture_at_every_chunk_size`,
  `tool_call_arguments_survive_every_split`,
  `rejects_inconsistent_calls_and_reasoning` and
  `the_reply_returns_opaque_reasoning_for_replay`; in
  `crates/axio-runtime/src/provider/tests.rs`,
  `runs_a_file_task_across_three_requests`,
  `cancels_during_name_lookup`,
  `cancels_while_waiting_for_the_response_head` and
  `cancels_while_reading_the_body`. `axio ask` runs the provider with a
  configured model, and its command tests replay the same fixtures from
  a loopback server: in `tests/cli.rs`,
  `ask_edits_a_file_through_the_responses_provider_under_its_rules`,
  `the_json_result_names_the_model_and_sums_its_usage`,
  `provider_errors_are_reported_in_one_line_with_exit_code_1` and, on
  Linux and macOS, `interrupting_a_streaming_reply_exits_130_with_a_result` ·
  **Docs.** [Offline Responses codec](../architecture.md#offline-responses-codec),
  [Responses provider](../architecture.md#responses-provider),
  [Headless tasks](../architecture.md#headless-tasks)

## PRV-018 · Chat Completions-compatible endpoints

- **Need.** Most third-party and local model servers speak a Chat
  Completions-compatible API.
- **Behaviour.** One adapter streams text and tool calls from any
  compatible endpoint. Differences between vendors are handled by flags
  (PRV-019).
- **Scope.** Hosted vendors, gateways and local servers.
- **Depends on.** PRV-001
- **Acceptance.**
  1. Text and tool calls stream from a scripted compatible server,
     including tool arguments split across chunks.
  2. A local server on a loopback address works without a key.
  3. Errors are classified into the shared failure classes.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Implemented for the subset compatible
  servers share, at endpoints the user defines (PRV-030). Text,
  reasoning content and tool calls stream from a loopback server
  replaying synthetic streams, with arguments split across chunks and
  calls interleaved; a local endpoint answers a three-request file task
  without a key; and statuses, error chunks and broken streams map to
  the shared failure classes. A reasoning level (PRV-012) is sent as
  `reasoning_effort` only from the levels the endpoint lists. Reasoning
  goes back, as `reasoning_content`, only to OpenCode Go (PRV-060); an
  endpoint the user defines is never sent the field. Vendor
  flags for differences beyond the subset are PRV-019. Evidence: in
  `crates/axio-openai/src/chat/tests.rs`,
  `decodes_every_fixture_at_every_chunk_size`,
  `a_split_at_every_byte_boundary_reports_the_same_events`,
  `reports_failures_after_what_they_follow`,
  `a_rate_limit_or_overload_before_any_delta_is_busy`, an error chunk
  before any delta that RUN-033 sends again, and
  `encodes_a_transcript_with_tools_in_order`,
  `sends_the_reasoning_effort_before_the_tools_and_messages` and
  `sends_reasoning_back_on_its_assistant_message_when_asked_and_with_tools`; in
  `crates/axio-runtime/src/provider/tests/chat.rs`,
  `a_keyless_local_server_runs_a_file_task_across_three_requests`,
  `other_endpoints_never_send_reasoning_back` and
  `classifies_failures_without_bodies_or_the_key`; in
  `tests/cli/endpoints.rs`,
  `a_keyless_local_endpoint_edits_a_file_without_any_key` ·
  **Docs.** [Offline Chat Completions codec](../architecture.md#offline-chat-completions-codec),
  [Chat Completions provider](../architecture.md#chat-completions-provider),
  [Providers and models](../target-architecture.md#providers-and-models)

## PRV-019 · Per-vendor compatibility flags

- **Need.** Near-compatible vendors differ in roles, field names,
  reasoning dialects, strict tools and caching.
- **Behaviour.** Typed flags per wire format override what Axio would
  otherwise detect, so a near-compatible vendor works without new code.
- **Scope.** Registry and user configuration.
- **Depends on.** PRV-018
- **Acceptance.**
  1. Each flag has a fixture showing its effect on the encoded request.
  2. An unknown flag is refused with the closest valid name.
- **Verification.** Unit test
- **Stage.** 08 · **Status.** Planned. The Chat Completions codec's
  `reasoning_content` option is the first such difference, set only for
  OpenCode Go (PRV-060) and not yet configurable. · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-020 · Gemini

- **Need.** Google's Gemini models are a major option.
- **Behaviour.** Axio streams the Gemini API with thinking budgets or
  levels, thought signatures and function calling.
- **Scope.** The wire format and the Google provider.
- **Depends on.** PRV-001
- **Acceptance.**
  1. A synthetic stream split at every byte boundary decodes to the same
     normalised events.
  2. Thought signatures are returned unchanged to the same model.
  3. Tool schemas are converted to what Gemini accepts, and unsupported
     schema features are reported when tools load, not at request time.
- **Verification.** Unit test; scripted provider fixture; live run
- **Stage.** 08 · **Status.** Planned · **Docs.** [08 · Providers and context](../roadmap.md#08--providers-and-context)

## PRV-021 · Google Interactions

- **Need.** Google offers a stateless Interactions API, also used by some
  plan sign-ins.
- **Behaviour.** Axio sends stateless Interactions requests and reduces
  the streamed events to normalised events.
- **Scope.** The wire format only.
- **Depends on.** PRV-001
- **Acceptance.**
  1. Each request carries the full context and no server-side state.
  2. A synthetic stream decodes to the same events at every byte split.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-022 · Gemini on Google Vertex AI

- **Need.** Organisations reach Gemini through Google Cloud.
- **Behaviour.** Gemini models are used on Vertex AI with an API key or
  application default credentials, plus a project and location.
- **Scope.** The provider; the wire format is PRV-020.
- **Depends on.** PRV-020, PRV-048
- **Acceptance.**
  1. The endpoint is derived from the configured project and location.
  2. Synthetic application default credentials sign requests with no key
     stored.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-023 · Azure OpenAI Responses

- **Need.** Organisations host OpenAI models on Azure.
- **Behaviour.** Axio calls the Responses API on Azure resources, with
  base URL normalisation, an API version and deployment names.
- **Scope.** The provider; the wire format is PRV-017.
- **Depends on.** PRV-017
- **Acceptance.**
  1. Each documented form of a resource URL normalises to the same
     endpoint.
  2. A model maps to its deployment name, and the API version is sent.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-024 · Amazon Bedrock Converse

- **Need.** Organisations reach models through Amazon Bedrock.
- **Behaviour.** Axio streams Bedrock ConverseStream with SigV4 signing,
  redacted reasoning and a fallback when strict tool schemas are refused.
- **Scope.** The wire format and provider.
- **Depends on.** PRV-048
- **Acceptance.**
  1. Request signatures match the published SigV4 test vectors.
  2. A synthetic event stream decodes to normalised events.
  3. When strict tools are refused, Axio resends once without them and
     says so.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-025 · Mistral

- **Need.** Mistral's models are a common European option.
- **Behaviour.** Axio streams Mistral's chat API with strict tool
  support, through the compatible adapter where it suffices.
- **Scope.** The provider and any flags it needs.
- **Depends on.** PRV-018, PRV-019
- **Acceptance.**
  1. A synthetic stream with text and two tool calls decodes into the
     same normalised text, tool-call and completion events as the
     equivalent Chat Completions stream.
  2. Strict tool schemas are sent when the model supports them.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-026 · Hosted model gateways

- **Need.** A hosted gateway lets one credential reach many providers'
  models.
- **Behaviour.** A gateway is configured as a provider over the wire
  format it speaks, including a gateway endpoint run locally. No gateway
  is a default.
- **Scope.** Gateways that speak a supported wire format.
- **Depends on.** PRV-030, PRV-003
- **Acceptance.**
  1. A gateway configured as an endpoint lists its models and streams a
     reply from a scripted gateway.
  2. The default configuration sends nothing to any gateway.
- **Verification.** Scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-027 · Upstream routing preferences for gateways

- **Need.** Gateway users may need to prefer or exclude upstream
  providers, for cost or data handling.
- **Behaviour.** Requests to an aggregating gateway can carry an ordered
  list of preferred upstream providers and forbid fallback.
- **Scope.** Gateways that document such fields.
- **Depends on.** PRV-026
- **Acceptance.**
  1. Preferences encode into the gateway's documented request fields.
  2. With fallback forbidden, a reply reported from an unlisted upstream
     is flagged.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-028 · Remote backends that speak normalised events

- **Need.** One backend could front any model if it accepted Axio's
  normalised context and streamed normalised events back.
- **Behaviour.** A provider would post the normalised context to a
  server and stream normalised events from it.
- **Scope.** Remote backends.
- **Depends on.** AUT-012
- **Acceptance.**
  1. The posted context equals what the log records.
  2. Streamed events pass the same validation as local ones.
- **Verification.** Scripted provider fixture
- **Stage.** 14 · **Status.** Deferred: in practice this serves one
  vendor's hosted service. Axio's own protocol covers remote hosts later.
  Revisit if an open specification for such backends appears. ·
  **Docs.** [Background service and remote clients](../target-architecture.md#background-service-and-remote-clients)

## PRV-029 · Preset providers

- **Need.** Users should only need a key to use a known provider.
- **Behaviour.** Known inference clouds, aggregators and regional
  providers come preconfigured with base URLs, the environment variable
  for their key and model lists, over the generic adapters.
- **Scope.** Data in the registry, added incrementally from Stage 08.
- **Depends on.** PRV-018, PRV-001
- **Acceptance.**
  1. Adding a key is the only step needed to use a preset provider.
  2. Each preset has a fixture that checks its encoded request.
  3. Presets are data, not code.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-030 · User-defined model endpoints

- **Need.** Users run their own servers and private deployments.
- **Behaviour.** Users define named endpoints that speak Chat
  Completions, Responses or Anthropic Messages at any base URL, with
  their own models and no key, a key, or a helper command.
- **Scope.** User settings. Project settings cannot add credentials.
- **Depends on.** PRV-018, PRV-017, PRV-016
- **Acceptance.**
  1. An endpoint in user settings appears in the picker with its models.
  2. A keyless endpoint on a loopback address answers a scripted turn.
  3. A key given as a reference resolves from the environment or a
     helper and is never written to project settings.
  4. A session configured to stay local uses only endpoints marked
     local.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Partially implemented: statement 2 holds,
  and statement 3 for keys from the environment. The user's settings
  define named endpoints that speak Chat Completions, each with a base
  URL, its models, an optional `key_variable`, whether it is local and
  the reasoning levels it accepts, if any; `--model NAME:ID` chooses
  one. Project files can never define an
  endpoint or name a key variable, and a trusted project may choose only
  among the user's endpoints and the models they list. Responses and
  Messages formats, helper commands for keys, the picker (statement 1)
  and sessions that stay local (statement 4) are later work. Evidence:
  in `crates/axio-runtime/src/settings/tests.rs`,
  `only_the_user_defines_endpoints_and_a_project_may_choose_among_them`,
  `an_endpoint_with_a_mistake_is_reported_and_still_claims_its_name`
  and `an_endpoint_may_list_the_reasoning_levels_it_accepts`;
  in `tests/cli/endpoints.rs`,
  `a_keyless_local_endpoint_edits_a_file_without_any_key`,
  `a_local_endpoint_sends_only_the_key_configured_for_it` and
  `a_trusted_project_chooses_among_the_user_endpoints_but_cannot_add_one` ·
  **Docs.** [Settings and trust](../architecture.md#settings-and-trust),
  [Providers and models](../target-architecture.md#providers-and-models)

## PRV-031 · Per-model overrides

- **Need.** Registry data can be wrong or missing for a model the user
  runs.
- **Behaviour.** Context window, output limit, tool and image support,
  reasoning levels and extra request fields can be set or overridden per
  model, including built-in ones.
- **Scope.** User settings.
- **Depends on.** PRV-001
- **Acceptance.**
  1. An override changes the registry answer and the encoded request.
  2. An override for an unknown field is refused with the closest name.
- **Verification.** Unit test
- **Stage.** 08 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-032 · Local llama.cpp servers

- **Need.** Local models should need no manual model list.
- **Behaviour.** Axio connects to a local llama.cpp server as a
  compatible endpoint, lists its loaded and cached models, and reads
  reasoning levels from the model's chat template where it can.
- **Scope.** Built on PRV-030 and PRV-003.
- **Depends on.** PRV-030, PRV-003
- **Acceptance.**
  1. Models reported by a scripted server appear in the picker.
  2. When the template gives no reasoning levels, reasoning is off.
  3. No request leaves the loopback address.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Partially implemented: statement 3 holds
  for every endpoint marked local, llama.cpp or not. The transport
  connects only when every address the name resolves to, and the
  connection's peer, is loopback, and refuses otherwise before sending
  anything. Listing models (statement 1) and reading reasoning levels
  (statement 2) are later work. Evidence: in
  `crates/axio-runtime/src/tests.rs`,
  `a_loopback_request_connects_only_to_loopback_addresses`; in
  `crates/axio-runtime/src/provider/tests/chat.rs`,
  `a_local_server_must_be_reached_on_a_loopback_address` ·
  **Docs.** [HTTPS transport](../architecture.md#https-transport),
  [08 · Providers and context](../roadmap.md#08--providers-and-context)

## PRV-033 · OpenRouter

- **Need.** OpenRouter gives access to many models with one account.
- **Behaviour.** Models are used through OpenRouter with the cost it
  reports per reply. A browser sign-in can create a key that the user
  controls.
- **Scope.** The provider and its sign-in.
- **Depends on.** PRV-018, PRV-043
- **Acceptance.**
  1. The reported cost replaces Axio's estimate (RUN-041).
  2. A scripted browser sign-in stores the created key in the credential
     store, and sign-out removes it locally.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-034 · Ollama hosted models

- **Need.** Ollama account holders want their hosted models listed.
- **Behaviour.** Models from an Ollama account would be listed live and
  used with the account key.
- **Scope.** The hosted service. Local Ollama servers already work as
  compatible endpoints.
- **Depends on.** PRV-030, PRV-003
- **Acceptance.**
  1. Models are listed from the account.
  2. Requests use the account key.
- **Verification.** Scripted provider fixture
- **Stage.** 13 · **Status.** Deferred: the hosted models are reachable
  as a compatible endpoint with a key (PRV-030). A dedicated provider
  waits for user demand. · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-035 · Custom request headers

- **Need.** Some deployments need extra headers for routing,
  attribution or access.
- **Behaviour.** Extra headers can be configured, with values taken from
  the environment. An extension can make a final change to headers
  before dispatch. Reserved headers, such as authorisation and Axio's
  client identity, cannot be overridden.
- **Scope.** Per provider and per endpoint.
- **Depends on.** PRV-030
- **Acceptance.**
  1. A configured header appears on requests, with its environment value
     read at request time.
  2. An attempt to set a reserved header is refused when settings load.
  3. Header values are redacted in diagnostics.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-036 · Proxies and custom certificate authorities

- **Need.** Corporate networks require proxies and their own certificate
  authorities.
- **Behaviour.** Every model and tool client honours HTTP and HTTPS
  proxy settings and their exclusions, and can trust additional or
  replacement certificate authorities. All of it goes through the
  network door.
- **Scope.** Model providers, web tools and tool servers over HTTP.
- **Depends on.** —
- **Acceptance.**
  1. With `HTTPS_PROXY` set to a loopback proxy, every provider request
     passes through it, and hosts in `NO_PROXY` do not.
  2. A loopback provider with a private certificate authority works when
     that authority is configured and fails with a certificate error
     when it is not.
  3. Proxy credentials never appear in logs or diagnostics.
- **Verification.** Scripted provider fixture
- **Stage.** 07 · **Status.** Planned · **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation)

## PRV-037 · Streaming through a credential-holding backend

- **Need.** A browser or thin client cannot hold provider keys.
- **Behaviour.** The client would stream model events through an
  application backend that holds the credentials.
- **Scope.** Remote clients.
- **Depends on.** AUT-024
- **Acceptance.**
  1. The client never receives a credential.
  2. Cancelling in the client cancels the backend request.
- **Verification.** Scripted provider fixture
- **Stage.** 14 · **Status.** Deferred: browser and thin clients come
  later. Revisit with remote clients. · **Docs.** [Deliberately later](../vision.md#deliberately-later)

## PRV-038 · Deferred provider responses

- **Need.** Some providers can run a request in the background and
  return the result later.
- **Behaviour.** Axio would start such a request, fetch it later and
  cancel it through a durable handle.
- **Scope.** Providers with background responses.
- **Depends on.** SES-001
- **Acceptance.**
  1. A handle survives a restart and fetches the result once.
  2. Cancelling the handle cancels the provider job.
- **Verification.** Scripted provider fixture
- **Stage.** 14 · **Status.** Deferred: no planned feature needs it.
  Revisit with the background service. · **Docs.** [Background service and remote clients](../target-architecture.md#background-service-and-remote-clients)

## PRV-039 · Image generation models

- **Need.** Some tasks need generated images.
- **Behaviour.** Scripts and tools would call image models as an
  operation separate from chat.
- **Scope.** Extensions.
- **Depends on.** —
- **Acceptance.**
  1. The call is disclosed and its cost counted.
  2. Images are written only where the user permits.
- **Verification.** Scripted provider fixture
- **Stage.** 14 · **Status.** Deferred: outside a coding agent's first
  releases. Revisit on user demand, through extensions. ·
  **Docs.** [Extensions](../target-architecture.md#extensions)

## PRV-040 · Classifier and decision models

- **Need.** Scripts may want a cheap yes, no or score from a model.
- **Behaviour.** Scripts would call a model that returns a choice, score
  or boolean with probabilities.
- **Scope.** Extensions and scripts.
- **Depends on.** —
- **Acceptance.**
  1. The result follows a declared schema.
  2. The call is disclosed and its cost counted.
- **Verification.** Scripted provider fixture
- **Stage.** 14 · **Status.** Deferred: no planned feature needs it.
  Revisit with scripted workflows. · **Docs.** [Extensions](../target-architecture.md#extensions)

## PRV-041 · API keys

- **Need.** Most providers authenticate with an API key.
- **Behaviour.** A key can be saved without echo, read from the
  provider's documented environment variable, or passed for one run
  without being stored. Stage 03 starts with the environment variable.
- **Scope.** Every key-based provider.
- **Depends on.** PRV-044
- **Acceptance.**
  1. Key entry never echoes, and a stalled paste is wiped.
  2. A key from the documented environment variable works with nothing
     stored.
  3. A key passed for one run is not found anywhere in the user
     directory afterwards.
  4. Keys never appear in logs, events or diagnostics.
- **Verification.** Unit test; PTY script
- **Stage.** 07 · **Status.** Partially implemented. OpenAI, Anthropic and
  OpenCode Go accept environment and saved keys. One-run key input
  remains open. See `tests/cli/auth.rs` and `tests/cli/setup.rs`.
  Evidence: `tests/cli.rs`
  `ask_without_an_api_key_exits_2_before_reading_anything`,
  `ask_edits_a_file_through_the_responses_provider_under_its_rules`,
  `provider_errors_are_reported_in_one_line_with_exit_code_1`,
  `an_anthropic_model_edits_a_file_through_the_messages_provider`,
  `an_anthropic_model_needs_its_own_key_and_valid_settings` and
  `anthropic_errors_are_reported_in_one_line_with_exit_code_1`, and
  `crates/axio-runtime/src/provider/tests.rs` and
  `crates/axio-runtime/src/provider/tests/anthropic.rs` · **Docs.**
  [Launch and first run](../interaction.md#launch-and-first-run),
  [Responses provider](../architecture.md#responses-provider),
  [Messages provider](../architecture.md#messages-provider)

## PRV-042 · Credentials from environment references or helper commands

- **Need.** Users keep secrets in password managers and the environment,
  not in Axio's files.
- **Behaviour.** A configured credential may be a literal, an
  environment reference, or the output of a helper command. Helpers run
  without a shell, through the process door, with a timeout. Their output
  is cached for a configured time and refreshed.
- **Scope.** Every provider credential.
- **Depends on.** PRV-044
- **Acceptance.**
  1. A helper's output is used as the key and the helper does not run
     again within its cache time.
  2. Arguments are passed as a list; shell metacharacters stay literal.
  3. A failing or slow helper fails the request with the authentication
     class, names the helper and does not print its output.
- **Verification.** Unit test
- **Stage.** 08 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-043 · Sign-in and sign-out

- **Need.** Users need one place to connect and disconnect providers.
- **Behaviour.** Commands sign in with a pasted key, a browser
  authorisation or a device code for machines without a browser, and
  sign out locally with optional revocation at the provider. Browser and
  device sign-in are used only where the provider permits third-party
  clients.
- **Scope.** Every provider Axio supports.
- **Depends on.** PRV-044
- **Acceptance.**
  1. A pasted key is stored; sign-out removes it, and status then
     reports the provider as not configured.
  2. A device-code sign-in shows the code and address and completes
     against a scripted authorisation server.
  3. Remote revocation is attempted only on request, and its failure
     never blocks local removal.
  4. Without a terminal, sign-in never prompts: it prints one line naming
     the setup command and exits with status 2.
- **Verification.** Unit test; PTY script; scripted provider fixture
- **Stage.** 07 · **Status.** Partially implemented. Hidden input, source listing and local removal are covered by `tests/cli/auth.rs`. In-session entry, cancellation and timeout use `tests/cli/interactive/commands.rs`. ChatGPT browser authorization, logout and revocation are covered under PRV-052. Device sign-in remains open. · **Docs.** [Launch and first run](../interaction.md#launch-and-first-run)

## PRV-044 · Secure credential storage

- **Need.** Stored credentials must be hard to read by others and safe
  from concurrent writers.
- **Behaviour.** API keys use the native credential store on macOS and
  Windows and a private file on Linux. On macOS, ChatGPT accounts in a
  data folder share one storage setting. The first sign-in defaults to
  file storage. Users can choose Keychain before sign-in or change the
  setting later with terminal confirmation. The data folder follows the
  [open data-location decision](../target-architecture.md#decisions).
- **Scope.** Keys and tokens for every provider.
- **Depends on.** —
- **Acceptance.**
  1. Existing accounts retain their storage setting. A failed unlock
     never automatically switches storage.
  2. On Unix, private files have mode 0600 in a 0700 directory. Account
     snapshots are replaced through a temporary file and rename.
  3. Two processes saving credentials for different providers at once
     both persist.
- **Verification.** Unit test; manual check
- **Stage.** 07 · **Status.** Partially implemented. `crates/axio-runtime/src/credentials.rs` tests file permissions, locking and native names. ChatGPT grants use an encrypted snapshot and a separate key in that store.
  `concurrent_chatgpt_sessions_rotate_expiring_credentials_once` in
  `crates/axio-runtime/src/provider/tests/plan.rs` checks private writes
  and refusal of damaged snapshots. In the same file,
  `chatgpt_unlocks_once_for_the_picker_selection_and_repeated_turns`
  simulates a single successful Keychain read and sign-out from another
  store. The `chatgpt_file_storage_` tests cover first sign-in without a
  working system store on macOS, restart, token rotation, switching back,
  conflicting files and refusal of damaged or exposed keys.
  `chatgpt_keychain_choice_before_first_login_keeps_unrelated_files`
  checks that selecting Keychain early persists. `src/auth/chatgpt.rs`
  tests the first sign-in notice. In `tests/cli/auth.rs`,
  `chatgpt_storage_requires_explicit_confirmation_and_can_be_reversed`
  checks the default, cancellation, switching both ways and preservation
  of a saved API key. On macOS, API key listings request item attributes.
  `tests/cli/auth.rs` and `tests/cli/interactive/commands.rs` check that
  filtering or explicitly selecting another provider skips the ChatGPT
  account store. Native prompts, round trips and separate API key writer
  processes need platform checks. · **Docs.** [ChatGPT plan access](../architecture.md#chatgpt-plan-access)

## PRV-045 · Credential source precedence

- **Need.** When a key exists in several places, users must know which
  one is used.
- **Behaviour.** A documented order applies per provider: a value for
  one run, then the environment, then the saved credential, then an
  ambient cloud chain. A failed refresh never falls back to another
  credential silently.
- **Scope.** Every provider.
- **Depends on.** PRV-041, PRV-044
- **Acceptance.**
  1. With both an environment key and a saved key, the environment key
     is used, and status names its source.
  2. A failed token refresh fails the request instead of switching to
     another key.
- **Verification.** Unit test
- **Stage.** 08 · **Status.** Partially implemented. `saved_keys_apply_only_to_the_matching_official_provider` in `tests/cli/setup.rs` covers environment precedence. Token refresh remains open. · **Docs.** [Configuration](../target-architecture.md#configuration)

## PRV-046 · Safe token refresh

- **Need.** Concurrent sessions refreshing one token can invalidate each
  other.
- **Behaviour.** A token near expiry is refreshed once, under a lock
  shared by every process. A rejected credential is refreshed once before
  the request fails.
- **Scope.** Every token-based credential.
- **Depends on.** PRV-044
- **Acceptance.**
  1. Two processes with an expiring token produce one refresh, and both
     use the new token.
  2. A 401 response leads to one refresh and one resend; a second 401
     fails with the authentication class.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Implemented for ChatGPT. Sessions share a
  file lock and reread the latest grant on refresh. In
  `crates/axio-runtime/src/provider/tests/plan.rs`,
  `two_chatgpt_processes_share_one_refresh` verifies that two processes
  both get the renewed credential after one refresh. The same suite
  covers rotation on 401, a second 401, loss of scope and rejection of
  a refresh token. · **Docs.** [Plan access](../architecture.md#chatgpt-plan-access)

## PRV-047 · Credential status

- **Need.** Users and scripts need to know whether a provider is ready
  without calling it.
- **Behaviour.** A command reports for each provider whether it is
  configured and from which source, without a network request. Its exit
  status distinguishes ready, not ready and invalid configuration. An
  explicit flag can print a fresh token for another tool.
- **Scope.** Every provider.
- **Depends on.** PRV-045
- **Acceptance.**
  1. The command makes no network request.
  2. Exit statuses for ready, not ready and invalid are distinct and
     documented.
  3. No secret is printed unless the token flag is given, and then only
     to stdout.
- **Verification.** Unit test
- **Stage.** 08 · **Status.** Partially implemented. `auth list` shows built-in
  key sources. The picker, `providers` and `doctor` distinguish key
  presence from verified access without contacting the provider.
  The JSON availability value `authenticated` means a key is present
  or a ChatGPT account is signed in. A custom endpoint named `chatgpt`
  is `unavailable` until renamed. See `tests/cli/setup.rs` and
  `src/interactive/models/tests.rs` for conflicts and plan labels.
  Separate readiness exit codes and token output remain open. See
  `providers_show_availability_model_count_and_default_without_secrets`,
  `doctor_checks_the_default_model_key_without_printing_it` and
  `saved_keys_apply_only_to_the_matching_official_provider`.
  · **Docs.** [Diagnostics](../target-architecture.md#diagnostics)

## PRV-048 · Ambient cloud credentials

- **Need.** Cloud users already have credentials on their machine.
- **Behaviour.** Cloud credential chains, such as AWS profiles, Google
  application default credentials and workload identity, are used for
  providers configured to use them, with no key stored.
- **Scope.** Bedrock, Vertex AI and similar providers.
- **Depends on.** PRV-045
- **Acceptance.**
  1. Synthetic profile and credential files sign requests with no stored
     key.
  2. Status names the ambient source.
  3. Ambient credentials are used only for providers configured to use
     them.
- **Verification.** Unit test
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-049 · Sign-in through any host

- **Need.** Editors and other clients must run sign-in in their own
  interface.
- **Behaviour.** Each sign-in step is an engine-to-host request: show a
  code, open an address, ask for a value. A host can also receive the
  authorisation redirect itself.
- **Scope.** Protocol clients.
- **Depends on.** PRV-043, AUT-014
- **Acceptance.**
  1. A protocol client completes a scripted device-code sign-in using
     only protocol requests.
  2. Withdrawing the request cancels the sign-in and stores nothing.
- **Verification.** Scripted provider fixture
- **Stage.** 10 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## PRV-050 · Account sign-in for a hosted gateway

- **Need.** A gateway vendor's account could supply the gateway
  credential, with team selection.
- **Behaviour.** A device-code or platform identity sign-in would supply
  the gateway credential.
- **Scope.** One vendor's gateway.
- **Depends on.** PRV-026, PRV-043
- **Acceptance.**
  1. Sign-in stores the credential in the credential store.
  2. Team choice is recorded per provider.
- **Verification.** Scripted provider fixture
- **Stage.** 14 · **Status.** Deferred: it only makes sense for a single
  vendor's service, and gateways remain usable with keys (PRV-026).
  Revisit if gateways adopt a shared sign-in standard. ·
  **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-051 · Plan-aware model defaults

- **Need.** Subscription users want defaults that their plan includes.
- **Behaviour.** Axio would detect the models included in the account's
  plan and default new sessions and side jobs to them.
- **Scope.** Subscription providers.
- **Depends on.** PRV-052, PRV-061
- **Acceptance.**
  1. The default model is one the plan includes.
  2. The choice is shown and can be changed.
- **Verification.** Scripted provider fixture
- **Stage.** 14 · **Status.** Deferred: it depends on subscription
  sign-in and a source of plan eligibility (PRV-052 to PRV-059). Revisit after
  that decision. · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-052 · Sign in with an OpenAI subscription

- **Need.** People who pay for a provider's subscription want to use it
  with Axio instead of a metered key.
- **Behaviour.** Only where the provider documents sign-in for
  third-party clients: Axio signs in through that documented flow,
  identifies itself as Axio, refreshes tokens safely and keeps the
  provider behind its own adapter.
- **Scope.** Sign-in, refresh and requests for that provider.
- **Depends on.** PRV-043, PRV-046
- **Acceptance.**
  1. The provider's published terms for third-party clients are recorded
     before any implementation starts.
  2. Sign-in completes against a scripted authorisation server.
  3. Every request carries Axio's own client identity.
- **Verification.** Scripted provider fixture; live run once authorised
- **Stage.** 08 · **Status.** Partially implemented. OpenAI documents
  [ChatGPT plan use for open-source and locally hosted apps](https://developers.openai.com/siwc/token-sharing-open-source).
  Axio must register under its own name and request explicit consent.
  Only eligible Responses requests can use the plan. Paid or remotely
  hosted distribution requires a separate application. See the
  [preview limits](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations)
  and [decision 9](../decisions.md#9--subscription-sign-in).
  `crates/axio-runtime/src/provider/tests/plan.rs` exercises a loopback
  callback, signed synthetic identity, account-specific model list,
  Axio user agent, renewal, logout, cancellation and a three-request
  edit. In the same suite,
  `chatgpt_streams_survive_different_success_headers_without_resending`
  checks that a split stream with generic or missing headers completes
  once. `chatgpt_reports_non_stream_success_without_exposing_headers_or_bodies`
  checks safe diagnostics and
  `chatgpt_callback_clears_the_query_without_claiming_success` checks
  the return page sent to the browser.
  `crates/axio-runtime/src/provider/tests/plan/completion.rs` covers a
  final event without repeated output, empty text deltas, annotations,
  repeated progress and extra metadata after text is visible. It checks
  that incomplete items, mismatched snapshots and altered tool arguments
  still fail. A plan limit after a pending edit leaves the file unchanged.
  `chatgpt_rejects_foreign_or_changing_tool_namespaces_before_editing`
  checks that only the initial read runs if the edit names a different
  tool group or its namespace changes between snapshots.
  `plan_notifications_still_require_an_ordered_terminal_event` checks
  split frames, sequence numbers, late errors and the stricter API key
  route.
  `crates/axio-openai/src/tests.rs` checks tool namespaces and
  separate request limits. `tests/cli/auth.rs` checks terminal-only
  login, setup hints and isolation from API keys. A manual macOS run
  completed two consecutive text turns with usage totals. The updated
  browser page, storage changes with native credentials and live edits
  still need verification outside the fixtures.
  · **Docs.** [Sign in with ChatGPT](../../README.md#sign-in-with-chatgpt)

## PRV-053 · Sign in with an OpenAI account for API access

- **Need.** People who pay for a provider's subscription want to use it
  with Axio instead of a metered key.
- **Behaviour.** Only where the provider documents sign-in for
  third-party clients: Axio signs in through that documented flow,
  identifies itself as Axio, refreshes tokens safely and keeps the
  provider behind its own adapter.
- **Scope.** Sign-in, refresh and requests for that provider.
- **Depends on.** PRV-043, PRV-046
- **Acceptance.**
  1. The provider's published terms for third-party clients are recorded
     before any implementation starts.
  2. Sign-in completes against a scripted authorisation server.
  3. Every request carries Axio's own client identity.
- **Verification.** Scripted provider fixture; live run once authorised
- **Stage.** 08 · **Status.** Research required. Open question: does the
  provider permit third-party clients? · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-054 · Sign in with an Anthropic subscription

- **Need.** People who pay for a provider's subscription want to use it
  with Axio instead of a metered key.
- **Behaviour.** Only where the provider documents sign-in for
  third-party clients: Axio signs in through that documented flow,
  identifies itself as Axio, refreshes tokens safely and keeps the
  provider behind its own adapter.
- **Scope.** Sign-in, refresh and requests for that provider.
- **Depends on.** PRV-043, PRV-046
- **Acceptance.**
  1. The provider's published terms for third-party clients are recorded
     before any implementation starts.
  2. Sign-in completes against a scripted authorisation server.
  3. Every request carries Axio's own client identity.
- **Verification.** Scripted provider fixture; live run once authorised
- **Stage.** 08 · **Status.** Research required. Open question: does the
  provider permit third-party clients? · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-055 · Sign in with a GitHub subscription

- **Need.** People who pay for a provider's subscription want to use it
  with Axio instead of a metered key.
- **Behaviour.** Only where the provider documents sign-in for
  third-party clients: Axio signs in through that documented flow,
  identifies itself as Axio, refreshes tokens safely and keeps the
  provider behind its own adapter.
- **Scope.** Sign-in, refresh and requests for that provider.
- **Depends on.** PRV-043, PRV-046
- **Acceptance.**
  1. The provider's published terms for third-party clients are recorded
     before any implementation starts.
  2. Sign-in completes against a scripted authorisation server.
  3. Every request carries Axio's own client identity.
- **Verification.** Scripted provider fixture; live run once authorised
- **Stage.** 13 · **Status.** Research required. Open question: does the
  provider permit third-party clients? · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-056 · Sign in with a Google subscription

- **Need.** People who pay for a provider's subscription want to use it
  with Axio instead of a metered key.
- **Behaviour.** Only where the provider documents sign-in for
  third-party clients: Axio signs in through that documented flow,
  identifies itself as Axio, refreshes tokens safely and keeps the
  provider behind its own adapter.
- **Scope.** Sign-in, refresh and requests for that provider.
- **Depends on.** PRV-043, PRV-046
- **Acceptance.**
  1. The provider's published terms for third-party clients are recorded
     before any implementation starts.
  2. Sign-in completes against a scripted authorisation server.
  3. Every request carries Axio's own client identity.
- **Verification.** Scripted provider fixture; live run once authorised
- **Stage.** 13 · **Status.** Research required. Open question: does the
  provider permit third-party clients? · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-057 · Sign in with a xAI subscription

- **Need.** People who pay for a provider's subscription want to use it
  with Axio instead of a metered key.
- **Behaviour.** Only where the provider documents sign-in for
  third-party clients: Axio signs in through that documented flow,
  identifies itself as Axio, refreshes tokens safely and keeps the
  provider behind its own adapter.
- **Scope.** Sign-in, refresh and requests for that provider.
- **Depends on.** PRV-043, PRV-046
- **Acceptance.**
  1. The provider's published terms for third-party clients are recorded
     before any implementation starts.
  2. Sign-in completes against a scripted authorisation server.
  3. Every request carries Axio's own client identity.
- **Verification.** Scripted provider fixture; live run once authorised
- **Stage.** 13 · **Status.** Research required. Open question: does the
  provider permit third-party clients? · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-058 · Sign in with a Moonshot AI subscription

- **Need.** People who pay for a provider's subscription want to use it
  with Axio instead of a metered key.
- **Behaviour.** Only where the provider documents sign-in for
  third-party clients: Axio signs in through that documented flow,
  identifies itself as Axio, refreshes tokens safely and keeps the
  provider behind its own adapter.
- **Scope.** Sign-in, refresh and requests for that provider.
- **Depends on.** PRV-043, PRV-046
- **Acceptance.**
  1. The provider's published terms for third-party clients are recorded
     before any implementation starts.
  2. Sign-in completes against a scripted authorisation server.
  3. Every request carries Axio's own client identity.
- **Verification.** Scripted provider fixture; live run once authorised
- **Stage.** 13 · **Status.** Research required. Open question: does the
  provider permit third-party clients? · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-059 · Sign in with a Meta subscription

- **Need.** People who pay for a provider's subscription want to use it
  with Axio instead of a metered key.
- **Behaviour.** Only where the provider documents sign-in for
  third-party clients: Axio signs in through that documented flow,
  identifies itself as Axio, refreshes tokens safely and keeps the
  provider behind its own adapter.
- **Scope.** Sign-in, refresh and requests for that provider.
- **Depends on.** PRV-043, PRV-046
- **Acceptance.**
  1. The provider's published terms for third-party clients are recorded
     before any implementation starts.
  2. Sign-in completes against a scripted authorisation server.
  3. Every request carries Axio's own client identity.
- **Verification.** Scripted provider fixture; live run once authorised
- **Stage.** 13 · **Status.** Research required. Open question: does the
  provider permit third-party clients? · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-060 · Coding-plan API keys

- **Need.** Several model vendors, such as Z.AI, Alibaba's Qwen and
  Xiaomi, sell coding plans as API keys with their own endpoints.
- **Behaviour.** These plans are presets with their endpoints and live
  model lists, so a key is the only setup.
- **Scope.** Presets over PRV-029.
- **Depends on.** PRV-029, PRV-003, PRV-041
- **Acceptance.**
  1. Each preset needs only a key to answer a scripted turn.
  2. Its model list comes from the vendor's list endpoint.
- **Verification.** Scripted provider fixture
- **Stage.** 13 · **Status.** Partially implemented. OpenCode Go has a fixed endpoint and session header covered by `crates/axio-runtime/src/provider/tests/chat.rs`. Its requests ask for Axio's usual output limit of 32,768 tokens as `max_tokens` (`opencode_go_asks_for_the_output_limit_and_other_endpoints_for_none`; `tests/cli/endpoints.rs` `a_go_request_asks_for_the_usual_output_limit_at_every_level`). Its requests send each assistant message's reasoning back as `reasoning_content` whenever they declare tools, from earlier turns and continued sessions too, as the thinking modes of DeepSeek and Kimi require, and requests without tools send none (`opencode_go_sends_a_tool_reply_reasoning_back_in_the_next_request`, `opencode_go_sends_earlier_reasoning_back_only_with_tools`; `tests/cli/endpoints.rs` `a_go_tool_turn_sends_its_reasoning_back_and_a_user_endpoint_does_not`). The picker includes `deepseek-v4.1-flash`, `deepseek-v4-pro` and `kimi-k3`
  (`the_picker_offers_the_checked_go_models_once`). Live model discovery remains open. · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## PRV-061 · Subscription usage limits

- **Need.** Subscription users want to know how much of their plan
  remains.
- **Behaviour.** A command shows remaining limits, allowances, credits
  and reset times for each signed-in subscription, from the provider's
  documented source.
- **Scope.** Subscription providers that Axio supports.
- **Depends on.** PRV-043
- **Acceptance.**
  1. Values from a scripted provider are shown with their reset times.
  2. Values the provider does not report are shown as unknown.
- **Verification.** Scripted provider fixture
- **Stage.** 13 · **Status.** Planned · **Docs.** [Directions beyond the baseline](../vision.md#directions-beyond-the-baseline)

## PRV-062 · Retry without unsupported provider-hosted tools

- **Need.** A provider may reject a tool it hosts, such as web search.
- **Behaviour.** The request would be resent without that tool.
- **Scope.** Provider-hosted tools.
- **Depends on.** RUN-033
- **Acceptance.**
  1. A rejection naming the tool leads to one resend without it.
  2. The resend is disclosed.
- **Verification.** Scripted provider fixture
- **Stage.** 14 · **Status.** Deferred: Axio does not send provider-hosted
  tools in its first releases; web access uses its own tools (TOOL-024,
  TOOL-025). Revisit if provider-hosted tools are adopted. ·
  **Docs.** [Tools](../target-architecture.md#tools)

## PRV-063 · Usage-limit errors with reset times

- **Need.** When a plan or rate limit is reached, users need to know when
  it resets.
- **Behaviour.** When a provider reports a usage limit with a reset time
  or retry hint, the error class keeps it. The wait or failure message
  names the reset time, and headless events include it.
- **Scope.** Every provider that reports reset information.
- **Depends on.** RUN-033, RUN-005
- **Acceptance.**
  1. A scripted 429 with a reset header produces a usage-limit class
     whose event carries the reset time.
  2. A limit that resets after the retry window ends is not retried, and
     the message says when it resets.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 08 · **Status.** Planned · **Docs.** [Showing work](../interaction.md#showing-work)

## PRV-064 · Raw tool input for large bodies

- **Need.** Code escaped inside JSON arguments is harder for models to
  write correctly than plain text.
- **Behaviour.** Where a provider supports free-form or grammar-bound
  tool input, large bodies such as edit text are sent as raw text rather
  than JSON strings.
- **Scope.** Edit and write tools on providers that offer it.
- **Depends on.** TOOL-006, TOOL-031
- **Acceptance.**
  1. Raw inputs pass the same validation and approval as JSON arguments.
  2. The default changes per model only after a recorded benchmark shows
     a gain.
- **Verification.** Unit test; live run
- **Stage.** 13 · **Status.** Research required: does raw tool input
  measurably improve edit success over JSON arguments on the fixed edit
  task set, for the models Axio supports? · **Docs.** [Early prototypes](../roadmap.md#plan)

## PRV-065 · Disclosed local routing for cheap steps

- **Need.** Titles and classification do not need a hosted model and
  could stay on the machine.
- **Behaviour.** A small local model takes cheap steps such as titles
  and classification, and Axio always says when it does.
- **Scope.** Side jobs only. Off unless a local model is configured.
- **Depends on.** PRV-015, RUN-053
- **Acceptance.**
  1. Every locally routed call is labelled in events and the transcript.
  2. With no local model configured, nothing is routed and nothing is
     downloaded.
- **Verification.** Unit test; scripted provider fixture
- **Stage.** 14 · **Status.** Research required: which steps can a local
  model take without lowering quality, and what does it cost in memory
  and start-up time? · **Docs.** [Principles](../vision.md#principles)
