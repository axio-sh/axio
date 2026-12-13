# Extensions

Skills, prompt templates, hooks, tool servers, extension processes and
the plugin bundles that carry them. Extensions come in four tiers, and
third-party code never runs inside the engine; see
[target architecture](../target-architecture.md#extensions).

| ID | Capability | Core | Stage | Status |
| --- | --- | :---: | --- | --- |
| EXT-001 | Skills in the Agent Skills format | | 08 | Planned |
| EXT-002 | Skill discovery | | 08 | Planned |
| EXT-003 | Invoke a skill by name | | 08 | Planned |
| EXT-004 | Install skills | | 13 | Planned |
| EXT-005 | Browse and create skills | | 13 | Planned |
| EXT-006 | Prompt templates as commands | | 08 | Planned |
| EXT-007 | Command output in prompts | | 13 | Deferred |
| EXT-008 | Model Context Protocol client | ✓ | 10 | Planned |
| EXT-009 | Protocol revision negotiation | | 10 | Planned |
| EXT-010 | Sign-in to remote tool servers | | 13 | Planned |
| EXT-011 | Server requests for input | | 13 | Planned |
| EXT-012 | Tool server resources and rich results | | 13 | Planned |
| EXT-013 | Tool list changes | | 13 | Planned |
| EXT-014 | Bounds on schemas and results | | 10 | Planned |
| EXT-015 | Choose how server tools are exposed | | 13 | Planned |
| EXT-016 | Minimal environment for tool servers | | 10 | Planned |
| EXT-017 | Tool server lifecycle | | 10 | Planned |
| EXT-018 | Shared tool server process | | 13 | Deferred |
| EXT-019 | Manage tool servers | | 10 | Planned |
| EXT-020 | Tool server presets | | 13 | Deferred |
| EXT-021 | Tool server calls from shell commands | | 13 | Deferred |
| EXT-022 | Tool servers registered by extensions | | 13 | Planned |
| EXT-023 | Tool servers on another machine | | 13 | Deferred |
| EXT-024 | Axio as a tool server | | 13 | Deferred |
| EXT-025 | Lifecycle hooks | | 10 | Planned |
| EXT-026 | Hook definitions in settings |  | 10 | Planned |
| EXT-027 | Hooks that gate and rewrite tool calls | | 10 | Planned |
| EXT-028 | Hooks that continue a turn | | 13 | Planned |
| EXT-029 | Order and composition of hooks | | 10 | Planned |
| EXT-030 | Manage hooks | | 13 | Planned |
| EXT-031 | In-process script extensions | | 14 | Deferred |
| EXT-032 | Custom tools | | 10 | Planned |
| EXT-033 | Replace built-in tools | | 13 | Deferred |
| EXT-034 | Enable and disable tools during a session | | 13 | Planned |
| EXT-035 | Extension commands, keys and flags | | 13 | Planned |
| EXT-036 | Messages from extensions | | 13 | Planned |
| EXT-037 | Session control from extensions | | 13 | Planned |
| EXT-038 | Compaction summaries from extensions | | 13 | Planned |
| EXT-039 | Handle submitted input | | 13 | Planned |
| EXT-040 | Provider request and response hooks | | 13 | Deferred |
| EXT-041 | Providers from extensions | | 13 | Planned |
| EXT-042 | Events between extensions | | 13 | Deferred |
| EXT-043 | Extension failures stay contained | | 10 | Planned |
| EXT-044 | Reload customisations | | 13 | Planned |
| EXT-045 | Dialogs and status from extensions | | 10 | Planned |
| EXT-046 | Custom interface components | | 14 | Deferred |
| EXT-047 | Resources from plugin bundles | | 10 | Planned |
| EXT-048 | Extension state in the session | | 13 | Planned |
| EXT-049 | Versioned extension protocol | | 10 | Planned |
| EXT-050 | Plugin bundles | | 10 | Planned |
| EXT-051 | Try a plugin bundle for one run | | 13 | Planned |
| EXT-052 | Choose what a bundle loads | | 13 | Planned |
| EXT-053 | Public plugin gallery | | 14 | Deferred |
| EXT-054 | Bundled optional extensions | | 13 | Deferred |
| EXT-055 | Agent profiles | | 11 | Planned |
| EXT-056 | File change triggers | | 13 | Deferred |
| EXT-057 | Import instructions and skills from other tools | | 13 | Planned |
| EXT-058 | External subcommands | | 13 | Deferred |
| EXT-059 | Extension processes | | 10 | Planned |
| EXT-060 | Contained hooks and extensions | | 10 | Planned |
| EXT-061 | Hook filters with rule patterns | | 10 | Planned |
| EXT-062 | Tool servers supplied by a client | | 10 | Planned |
| EXT-063 | Language servers from plugin bundles | | 13 | Planned |
| EXT-064 | Plugin sources from git | | 13 | Planned |
| EXT-065 | Parameterised task recipes | | 13 | Planned |
| EXT-066 | Extension conformance kit | | 10 | Planned |

## EXT-001 · Skills in the Agent Skills format

- **Need.** Reusable know-how should be available to the model without
  paying for every skill's full text in each request.
- **Behaviour.** Axio reads skills in the open Agent Skills format. The
  prompt lists each skill's name and description. The body is read when
  the model or the user selects the skill and is recorded in the turn
  that used it, so earlier requests keep their cached prefix.
- **Scope.** Skill folders with supporting files. Not included:
  installing skills (EXT-004).
- **Depends on.** CTX-005
- **Acceptance.**
  1. With 50 skills present, the request contains only names and
     descriptions until one is selected.
  2. Selecting a skill adds its body to the current turn and leaves the
     prompt prefix of earlier requests byte-identical.
  3. A skill with a missing or invalid header is skipped with a notice
     naming the file.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 08 · **Status.** Planned · **Docs.** [Context](../target-architecture.md#context)

## EXT-002 · Skill discovery

- **Need.** Skills live in several places, and users should not copy
  them into one folder for Axio to see them.
- **Behaviour.** Axio looks for skills in the user directory, the
  project and any folders listed in settings. Ignore files are honoured.
  A symbolic link is followed only when its target is inside an allowed
  location. Project skills load only after the folder is trusted.
- **Scope.** Discovery and listing. Not included: authoring (EXT-005).
- **Depends on.** EXT-001, SEC-016
- **Acceptance.**
  1. Skills in user, project and configured folders all appear, each
     with its source.
  2. A skill inside an ignored path is not loaded.
  3. A link pointing outside the allowed locations is refused with a
     notice.
  4. Discovery runs after the first frame and does not delay the
     editable prompt beyond its budget.
- **Verification.** Unit test; pseudo-terminal script.
- **Stage.** 08 · **Status.** Planned · **Docs.** [Launch and first run](../interaction.md#launch-and-first-run)

## EXT-003 · Invoke a skill by name

- **Need.** Users sometimes know which skill they want and should not
  rely on the model choosing it.
- **Behaviour.** A command or a picker invokes a skill with optional
  arguments. A skill can declare that the model may not select it on its
  own, so it runs only when the user asks.
- **Scope.** Interactive and headless invocation.
- **Depends on.** EXT-001, TUI-024
- **Acceptance.**
  1. Invoking a skill with arguments places its body and the arguments
     in the turn.
  2. A skill marked user-only never appears in the model's skill list.
  3. Completion offers skill names after the command prefix.
- **Verification.** Unit test; pseudo-terminal script.
- **Stage.** 08 · **Status.** Planned · **Docs.** [The prompt editor](../interaction.md#the-prompt-editor)

## EXT-004 · Install skills

- **Need.** Adding a skill from a repository should not mean copying
  folders by hand.
- **Behaviour.** A command installs skills from a git repository or a
  local path, using the plugin bundle machinery. The model may request an
  installation through a tool, which always needs approval. Installing
  runs nothing.
- **Scope.** Git and local sources. Not included: a hosted registry.
- **Depends on.** EXT-001, EXT-050
- **Acceptance.**
  1. Installing from a local path or git URL records the source and
     revision.
  2. A model-requested installation waits for approval and does nothing
     when declined.
  3. No script from the installed content runs during installation.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-005 · Browse and create skills

- **Need.** Users need to see which skills are active, where they come
  from and how to add their own.
- **Behaviour.** A view lists skills by source and lets the user open,
  create from a template or remove one. Changes apply from the next
  prompt.
- **Scope.** Local skills only.
- **Depends on.** EXT-001, EXT-002
- **Acceptance.**
  1. The list shows every loaded skill with its source path.
  2. A skill created from the template is listed on the next prompt.
  3. Removing an installed skill asks for confirmation and never removes
     a project file without it.
- **Verification.** Pseudo-terminal script.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-006 · Prompt templates as commands

- **Need.** Repeated prompts should be one short command.
- **Behaviour.** A Markdown file becomes a command. Its header gives a
  description and argument hints. Positional arguments and defaults are
  substituted before the prompt is sent.
- **Scope.** User and trusted project templates.
- **Depends on.** TUI-024, SEC-016
- **Acceptance.**
  1. A template appears in command completion with its description.
  2. Positional arguments and defaults are substituted exactly.
  3. Missing required arguments produce a message and send nothing.
- **Verification.** Unit test; pseudo-terminal script.
- **Stage.** 08 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-007 · Command output in prompts

- **Need.** Some templates want current output, such as a diff, inside
  the prompt.
- **Behaviour.** Deferred. Running commands while expanding a template
  would bypass the visible tool call, the process door and approval.
  The model can run the same command as a tool.
- **Scope.** —
- **Depends on.** EXT-006
- **Acceptance.**
  1. Reconsider when expansion can run through the process door with the
     same containment, approval and event reporting as a tool call.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation)

## EXT-008 · Model Context Protocol client

- **Need.** Many services already offer tools over the Model Context
  Protocol, and users expect to connect them.
- **Behaviour.** Axio connects to tool servers over stdio and streamable
  HTTP. It lists tools page by page, calls them with progress and
  cancellation, and validates server settings before starting anything.
  A local server is started through the process door and stopped with
  its whole process group.
- **Scope.** Tools. Not included: resources and server requests (EXT-011,
  EXT-012).
- **Depends on.** EXT-016, TOOL-015, SEC-016
- **Acceptance.**
  1. Tools from a stdio and an HTTP test server appear in the tool
     registry and pass the same permission gate as built-in tools.
  2. Cancelling a call sends a cancellation to the server and the call
     ends as cancelled.
  3. Closing the session leaves no server process running.
  4. Invalid server settings are reported with the setting name before
     any process starts.
- **Verification.** Unit test; scripted provider fixture against local
  test servers.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## EXT-009 · Protocol revision negotiation

- **Need.** Tool servers support different revisions of the protocol,
  and Axio should work with each of them.
- **Behaviour.** Axio offers its newest supported revision and accepts
  an older one the server chooses, adjusting the features it uses.
- **Scope.** Revisions published by the protocol's maintainers.
- **Depends on.** EXT-008
- **Acceptance.**
  1. A test server for each supported revision completes a tool call.
  2. An unsupported revision fails with a message naming both revisions.
- **Verification.** Unit test.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Roadmap stage 10](../roadmap.md#10--integrations)

## EXT-010 · Sign-in to remote tool servers

- **Need.** Remote tool servers usually require the user to sign in.
- **Behaviour.** Axio follows the protocol's authorisation flow:
  resource discovery, a code challenge, and client registration where the
  server allows it. Tokens are kept in the credential store, refreshed
  under its lock and removed on sign-out.
- **Scope.** Interactive sign-in. Headless runs use stored tokens only.
- **Depends on.** EXT-008, PRV-043
- **Acceptance.**
  1. Sign-in against a local test authorisation server stores a token
     that later calls use.
  2. Two sessions refreshing at once keep one valid token.
  3. Sign-out removes the token and the next call asks again.
  4. No token appears in logs or diagnostics.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## EXT-011 · Server requests for input

- **Need.** A tool server sometimes needs a value or a page visit from
  the user to continue.
- **Behaviour.** A server request for structured input becomes an
  engine-to-host request. The terminal shows a form, protocol clients
  receive it, and headless runs decline it.
- **Scope.** Forms and URL visits defined by the protocol.
- **Depends on.** EXT-008
- **Acceptance.**
  1. The terminal shows the requested fields and returns the answer.
  2. A headless run declines at once and the server receives the
     refusal.
  3. Cancelling the turn withdraws the open request.
- **Verification.** Unit test; pseudo-terminal script.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## EXT-012 · Tool server resources and rich results

- **Need.** Some servers return images or documents rather than text.
- **Behaviour.** Axio lists and reads server resources and templates.
  Images and embedded resources in results reach the model when the
  model accepts that input kind, and otherwise become a text notice.
- **Scope.** Reading resources. Not included: subscriptions.
- **Depends on.** EXT-008, PRV-001
- **Acceptance.**
  1. A resource from a test server can be listed and read.
  2. An image result reaches a model that accepts images.
  3. For a text-only model, the image is replaced by a notice.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## EXT-013 · Tool list changes

- **Need.** A server's tools can change while a session runs.
- **Behaviour.** Change notifications refresh the server's tools between
  turns, never within one. Additions go behind tool search so the
  declared list stays stable.
- **Scope.** Tool list changes only.
- **Depends on.** EXT-008, TOOL-029
- **Acceptance.**
  1. A tool added during a turn is available from the next turn.
  2. The declared tool list in requests within one turn does not change.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## EXT-014 · Bounds on schemas and results

- **Need.** A single server should not be able to fill the context with
  huge schemas or results.
- **Behaviour.** Schemas above a byte cap are skipped with a notice.
  Tool names are normalised to the provider's character set and length.
  Large results are cut to the output budget, and the full text is kept
  as a session blob the model can read in ranges.
- **Scope.** All tool servers.
- **Depends on.** EXT-008
- **Acceptance.**
  1. A schema over the cap is not declared and a notice names the tool.
  2. Two tools whose normalised names collide both remain callable under
     distinct names.
  3. A result over the budget shows head and tail and a handle to the
     rest.
- **Verification.** Unit test.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## EXT-015 · Choose how server tools are exposed

- **Need.** Some servers are used often, others rarely, and each costs
  context.
- **Behaviour.** Settings choose per server or per tool pattern whether
  a tool is declared directly, found through tool search or hidden.
- **Scope.** Direct, searchable and hidden.
- **Depends on.** EXT-008, TOOL-029
- **Acceptance.**
  1. A hidden tool is never declared or callable.
  2. A searchable tool is absent from the declaration list until found.
  3. A pattern override takes precedence over the server default.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Main risks as the product grows](../performance.md#main-risks-as-the-product-grows)

## EXT-016 · Minimal environment for tool servers

- **Need.** A local server should not receive every secret in the
  user's environment.
- **Behaviour.** Local servers start with a small fixed set of variables.
  Anything else is passed explicitly in the server's settings.
- **Scope.** Stdio servers.
- **Depends on.** SEC-023
- **Acceptance.**
  1. A test server sees only the fixed set plus the configured values.
  2. A provider key in Axio's environment is not visible to the server.
- **Verification.** Unit test.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation)

## EXT-017 · Tool server lifecycle

- **Need.** Slow servers should not delay the prompt, and a crashed one
  should not end the session.
- **Behaviour.** Servers connect on first use or after the first frame.
  Their state is shown in words. A crashed server restarts with backoff
  up to a limit. An idle local server can stop, keeping its tool list.
- **Scope.** Local and remote servers.
- **Depends on.** EXT-008
- **Acceptance.**
  1. With five slow test servers configured, the prompt is editable
     within the interactive launch budget.
  2. A server killed during a session restarts and the next call
     succeeds.
  3. After the restart limit, calls fail with an error naming the server
     and its last exit status, and the session continues.
- **Verification.** Unit test; hosted benchmark.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Performance targets](../performance.md#targets-for-the-agent)

## EXT-018 · Shared tool server process

- **Need.** Several sessions starting the same heavy server repeat the
  start-up cost.
- **Behaviour.** Deferred. Sharing needs a process that outlives the
  session, and Axio runs nothing in the background by default.
- **Scope.** —
- **Depends on.** EXT-017
- **Acceptance.**
  1. Reconsider when the optional background service exists and measured
     start-up cost of real servers justifies sharing.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Background service](../target-architecture.md#background-service-and-remote-clients)

## EXT-019 · Manage tool servers

- **Need.** Users need to add and inspect servers without editing files
  or starting them.
- **Behaviour.** Commands and an in-session view add, list, show,
  enable, disable, remove and sign in to servers. Listing reads settings
  only. A broken server gives a distinct exit status.
- **Scope.** User and project settings.
- **Depends on.** EXT-008, CFG-001
- **Acceptance.**
  1. Listing servers starts no process and opens no connection.
  2. A disabled server is never started.
  3. Checking a broken server exits non-zero and names the cause.
- **Verification.** Unit test; pseudo-terminal script.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Configuration](../target-architecture.md#configuration)

## EXT-020 · Tool server presets

- **Need.** Common servers need setup steps that users look up each time.
- **Behaviour.** Deferred. A list of known servers is a curated
  catalogue, which the vision leaves for later.
- **Scope.** —
- **Depends on.** EXT-019
- **Acceptance.**
  1. Reconsider together with a public extension catalogue.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Deliberately later](../vision.md#deliberately-later)

## EXT-021 · Tool server calls from shell commands

- **Need.** Scripts run by the agent could use server tools directly and
  receive large results without passing them through the model.
- **Behaviour.** Deferred. A local bridge would let a contained command
  reach outside its containment.
- **Scope.** —
- **Depends on.** EXT-008, SEC-013
- **Acceptance.**
  1. Reconsider when the network policy can admit one bridge endpoint per
     command, with each call gated and reported as a tool call.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Permissions and containment](../target-architecture.md#permissions-and-containment)

## EXT-022 · Tool servers registered by extensions

- **Need.** An extension may need to provide tool servers that exist only
  for one session.
- **Behaviour.** An extension process can register and remove a
  session-scoped server. It passes through the same trust and lifecycle
  rules as a configured server.
- **Scope.** Registration. Not included: replacing Axio's client.
- **Depends on.** EXT-008, EXT-059
- **Acceptance.**
  1. A server registered by a test extension appears for that session
     only.
  2. Closing the session stops the server.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-023 · Tool servers on another machine

- **Need.** A server may need to run where the data is.
- **Behaviour.** Deferred. A stdio server can already be started through
  a remote shell command, and streamable HTTP reaches remote servers.
- **Scope.** —
- **Depends on.** EXT-008
- **Acceptance.**
  1. Reconsider with remote tool execution (TOOL-035).
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Tools](../target-architecture.md#tools)

## EXT-024 · Axio as a tool server

- **Need.** Other programs may want to call Axio as a tool.
- **Behaviour.** Deferred. `axio rpc` and the Agent Client Protocol
  already let programs drive Axio with full events and approvals.
- **Scope.** —
- **Depends on.** AUT-012, AUT-018
- **Acceptance.**
  1. Reconsider when a concrete client can use only the Model Context
     Protocol.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## EXT-025 · Lifecycle hooks

- **Need.** Teams want their own checks and notifications around the
  agent's work.
- **Behaviour.** Hooks are external commands. They receive event data as
  JSON on stdin and may return a JSON decision on stdout. Events cover
  session start and end, prompt submission, before and after tool calls,
  permission requests, compaction, subagent completion and turn end.
- **Scope.** User hooks and hooks from trusted projects.
- **Depends on.** EXT-060, SEC-016
- **Acceptance.**
  1. Each event delivers its documented fields to a test hook.
  2. A hook exceeding its timeout is stopped and reported.
  3. Project hooks run only after the folder is trusted.
  4. With hooks disabled, no hook process starts.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-026 · Hook definitions in settings

- **Need.** Users want to attach their own scripts to Axio events
  without writing an extension.
- **Behaviour.** Hook definitions live in user and project settings.
  Each names an event, an optional matcher and a command. Event data and
  decisions use Axio's documented JSON contract. Project hooks run only
  in a trusted folder.
- **Scope.** Definitions in Axio's settings. Not included: reading other
  tools' settings files (EXT-057).
- **Depends on.** EXT-025, SEC-016
- **Acceptance.**
  1. A definition in user settings runs its command for the matching
     event.
  2. A test script receives the documented fields and its decision is
     applied.
  3. A project hook does not run until the folder is trusted.
  4. An unknown event name is reported once and ignored.
- **Verification.** Unit test
- **Stage.** 10 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-027 · Hooks that gate and rewrite tool calls

- **Need.** A team rule should be able to stop or adjust a tool call
  before it runs.
- **Behaviour.** A hook before a tool call can block it with a reason or
  rewrite its input. A hook after a call can replace the result the model
  sees. A hook that fails or times out blocks the call. A rewritten call
  is checked again by the permission gate.
- **Scope.** All tools in the registry.
- **Depends on.** EXT-025
- **Acceptance.**
  1. A blocking hook stops the call and the model receives the reason.
  2. A rewritten input is checked against the rules before it runs.
  3. A crashing or timed-out hook blocks the call.
  4. The session log records the original and rewritten input.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## EXT-028 · Hooks that continue a turn

- **Need.** A check at the end of a turn may find the work incomplete.
- **Behaviour.** A turn-end hook can return a reason to continue. Axio
  sends it to the model as a new step, up to a configured number of
  continuations per turn.
- **Scope.** Main sessions and subagents.
- **Depends on.** EXT-025
- **Acceptance.**
  1. A hook asking to continue produces one more step with its reason.
  2. After the limit, the turn ends and the event says why.
  3. Cancelling the turn stops further continuations.
- **Verification.** Scripted provider fixture.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-029 · Order and composition of hooks

- **Need.** With several hooks on one event, users need to know which
  runs first and whose decision wins.
- **Behaviour.** Hooks run in a documented order: user before project,
  then by position. Any block wins. Rewrites apply in order, each seeing
  the previous result. Observing hooks cannot change anything.
- **Scope.** Hooks and extension event handlers.
- **Depends on.** EXT-025
- **Acceptance.**
  1. Three hooks on one event run in the documented order.
  2. A block from any hook blocks the call, whatever the others return.
  3. Chained rewrites produce the same result on every run.
- **Verification.** Unit test.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-030 · Manage hooks

- **Need.** Users need to see which hooks are active and why one fired.
- **Behaviour.** Commands list, show, enable, disable and test hooks, and
  show recent runs with their decisions and timings.
- **Scope.** User and project hooks.
- **Depends on.** EXT-025
- **Acceptance.**
  1. The list shows each hook's source and trust state.
  2. Testing a hook runs it with sample data and shows its decision.
  3. Recent runs show redacted input, decision and duration.
- **Verification.** Unit test; pseudo-terminal script.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-031 · In-process script extensions

- **Need.** Extension authors want to write code that loads without a
  build step.
- **Behaviour.** Deferred. Third-party code never runs inside the
  engine. Extension processes (EXT-059) provide tools, commands, events
  and interface requests from any language.
- **Scope.** —
- **Depends on.** EXT-059
- **Acceptance.**
  1. Reconsider when a demonstrated need cannot be met by extension
     processes. It would then use a small interpreter with CPU and memory
     limits behind an optional feature.
- **Verification.** Manual check.
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-032 · Custom tools

- **Need.** Projects need tools that Axio does not ship.
- **Behaviour.** An extension process declares tools with a JSON schema,
  guidance for the model, whether the tool is read-only, and an optional
  output schema. Calls stream progress and pass through the same
  validation, permission gate, hooks and output budget as built-in tools.
- **Scope.** Tools from extension processes. Not included: custom
  rendering (EXT-046).
- **Depends on.** EXT-059, RUN-011
- **Acceptance.**
  1. A tool declared by a test extension can be called and returns a
     result.
  2. Arguments that fail the schema are rejected before the extension
     sees them.
  3. Progress updates appear as item deltas.
  4. A tool declared read-only may run in parallel with other read-only
     calls.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Tools](../target-architecture.md#tools)

## EXT-033 · Replace built-in tools

- **Need.** Some users want a different implementation of a built-in
  tool.
- **Behaviour.** Deferred. Built-in file tools carry the change ledger
  and stale-read guarantees, which a replacement could silently drop.
- **Scope.** —
- **Depends on.** EXT-032
- **Acceptance.**
  1. Reconsider with a replacement contract that keeps ledger entries,
     stale-read checks and containment.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Tools](../target-architecture.md#tools)

## EXT-034 · Enable and disable tools during a session

- **Need.** A task may need a tool only for part of a session.
- **Behaviour.** A command or an extension enables or disables tools.
  The change is recorded and applies from the next request.
- **Scope.** Built-in, server and extension tools.
- **Depends on.** RUN-017, TOOL-028
- **Acceptance.**
  1. A disabled tool is not declared in the next request and calls to it
     are refused.
  2. The change appears in the session log and survives resume.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## EXT-035 · Extension commands, keys and flags

- **Need.** Extensions need a way for users to reach them.
- **Behaviour.** An extension declares commands with argument
  completion, keyboard shortcuts and command-line flags. Reserved keys
  cannot be taken. Declared flags appear in help.
- **Scope.** Trusted extensions.
- **Depends on.** EXT-059, TUI-024
- **Acceptance.**
  1. An extension command appears in completion and runs.
  2. A shortcut on a reserved key is refused with a notice.
  3. Help lists extension flags under their extension.
- **Verification.** Unit test; pseudo-terminal script.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Control](../interaction.md#control)

## EXT-036 · Messages from extensions

- **Need.** An extension may need to tell the model something or start
  work.
- **Behaviour.** An extension sends a message through the command
  protocol as steering, a follow-up or a note. Each is labelled with its
  extension in the transcript and the log.
- **Scope.** Trusted extensions.
- **Depends on.** EXT-059
- **Acceptance.**
  1. A follow-up from a test extension starts a turn when idle.
  2. The message shows its origin in the transcript.
- **Verification.** Scripted provider fixture.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## EXT-037 · Session control from extensions

- **Need.** Workflow extensions need to start, fork or switch sessions.
- **Behaviour.** Extension commands can start, fork, switch and reload
  sessions. A handle to a replaced session fails with an error naming
  the session that replaced it.
- **Scope.** Commands the protocol already offers to hosts.
- **Depends on.** EXT-059
- **Acceptance.**
  1. A test extension forks a session and the fork is listed.
  2. A stale handle returns a typed error and changes nothing.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## EXT-038 · Compaction summaries from extensions

- **Need.** Some users want a different summary strategy or model for
  compaction.
- **Behaviour.** A compaction hook or extension can cancel a compaction
  or supply the summary. The ledger and retrievable history stay intact
  either way.
- **Scope.** Manual and automatic compaction.
- **Depends on.** EXT-059, SES-032
- **Acceptance.**
  1. A supplied summary is stored in the compaction checkpoint.
  2. A cancelled compaction leaves the context unchanged and says so.
  3. Compacted items remain retrievable.
- **Verification.** Scripted provider fixture.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Context](../target-architecture.md#context)

## EXT-039 · Handle submitted input

- **Need.** Some workflows want to transform or take over a prompt
  before the model sees it.
- **Behaviour.** A prompt-submission hook or extension can rewrite the
  prompt, handle it fully or let it pass. It runs after submission,
  never per keystroke.
- **Scope.** Prompts and user shell commands.
- **Depends on.** EXT-025
- **Acceptance.**
  1. A rewritten prompt is sent and both versions are logged.
  2. A fully handled prompt starts no model request.
  3. Key echo latency is unchanged with a hook installed.
- **Verification.** Unit test; pseudo-terminal script.
- **Stage.** 13 · **Status.** Planned · **Docs.** [The prompt editor](../interaction.md#the-prompt-editor)

## EXT-040 · Provider request and response hooks

- **Need.** Debugging or adapting a provider sometimes needs the raw
  request.
- **Behaviour.** Deferred. Handing payloads and headers to an extension
  exposes credentials and breaks the byte-stable request prefix. The
  local trace (OPS-025) covers debugging.
- **Scope.** —
- **Depends on.** EXT-059
- **Acceptance.**
  1. Reconsider with a redacted, read-only view that cannot change
     requests.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## EXT-041 · Providers from extensions

- **Need.** Users may need a provider Axio does not ship.
- **Behaviour.** An extension process registers a provider with its
  models, streaming, sign-in and refresh, and can remove it. Its models
  join the registry and follow the router's rules.
- **Scope.** Trusted extensions.
- **Depends on.** EXT-059, PRV-001
- **Acceptance.**
  1. A test extension provider streams a reply through the normal event
     path.
  2. Its models appear in the model list with their origin.
  3. Removing it makes its models unavailable without affecting others.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Providers and models](../target-architecture.md#providers-and-models)

## EXT-042 · Events between extensions

- **Need.** Extensions might coordinate with each other.
- **Behaviour.** Deferred. No use case yet requires it, and it would add
  hidden coupling between extensions.
- **Scope.** —
- **Depends on.** EXT-059
- **Acceptance.**
  1. Reconsider when two published extensions need to coordinate.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-043 · Extension failures stay contained

- **Need.** A broken extension should not end the session.
- **Behaviour.** An extension crash or protocol error is reported in
  words and the session continues. A failing tool call becomes an error
  result for the model. Repeated crashes disable the extension for the
  session.
- **Scope.** Hooks, tool servers and extension processes.
- **Depends on.** EXT-059
- **Acceptance.**
  1. Killing a test extension mid-call returns an error result and the
     turn continues.
  2. Malformed output is reported without crashing Axio.
  3. After the crash limit the extension is disabled with a notice.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Ownership and cancellation](../target-architecture.md#ownership-and-cancellation)

## EXT-044 · Reload customisations

- **Need.** Editing a skill or keybinding should not require a restart.
- **Behaviour.** A command reloads skills, templates, themes,
  keybindings, instruction files and extensions. Changes that affect the
  request take effect from the next turn.
- **Scope.** Declarative files and extension processes.
- **Depends on.** EXT-001, EXT-059
- **Acceptance.**
  1. An edited template is used after reload without a restart.
  2. Extension processes restart and re-register.
  3. A file that fails to parse keeps the previous version and reports
     the error.
- **Verification.** Unit test; pseudo-terminal script.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-045 · Dialogs and status from extensions

- **Need.** Extensions need to ask the user simple questions and show
  state.
- **Behaviour.** Extensions send interface requests: select, confirm,
  text input, notifications and status entries. Each host shows them in
  its own way. Headless runs decline questions.
- **Scope.** The request kinds above.
- **Depends on.** EXT-059
- **Acceptance.**
  1. A confirm request appears in the terminal and the answer returns.
  2. A protocol client receives the same request.
  3. A headless run declines immediately.
- **Verification.** Unit test; pseudo-terminal script.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## EXT-046 · Custom interface components

- **Need.** Some extensions want their own views or editor.
- **Behaviour.** Deferred. Custom components would put third-party code
  on the input path or require a widget protocol that every host
  implements.
- **Scope.** —
- **Depends on.** EXT-045
- **Acceptance.**
  1. Reconsider when graphical clients exist and a declarative component
     format can serve all hosts.
- **Verification.** Manual check.
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Terminal host](../target-architecture.md#terminal-host)

## EXT-047 · Resources from plugin bundles

- **Need.** A bundle should be able to provide skills, templates and
  themes as well as code.
- **Behaviour.** Skills, prompt templates, commands, agent definitions,
  themes and keybindings in an installed bundle load like the user's own,
  labelled with the bundle.
- **Scope.** Declarative resources.
- **Depends on.** EXT-050
- **Acceptance.**
  1. A bundle's skill and template are listed with the bundle as source.
  2. Disabling the bundle removes them from the next prompt.
- **Verification.** Unit test.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-048 · Extension state in the session

- **Need.** Extensions need state that survives resume and fork.
- **Behaviour.** An extension can append its own records to the session
  log. Records are labelled, replay on resume and follow forks. Usage an
  extension causes is attributed to it.
- **Scope.** Small records. Large data goes to blobs.
- **Depends on.** EXT-059, SES-001
- **Acceptance.**
  1. A record written by a test extension is delivered to it on resume.
  2. A fork carries the records up to the fork point only.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Sessions and persistence](../target-architecture.md#sessions-and-persistence)

## EXT-049 · Versioned extension protocol

- **Need.** Extension authors must learn about breaking changes at
  connection time, not through odd failures.
- **Behaviour.** The extension protocol carries a version. The handshake
  states which capabilities each side supports. Unknown fields are
  ignored, and experimental methods need an explicit opt-in.
- **Scope.** Extension processes.
- **Depends on.** EXT-059
- **Acceptance.**
  1. An extension asking for an unsupported major version is refused
     with both versions named.
  2. An unknown field is ignored.
  3. A call to an experimental method without opt-in is refused.
- **Verification.** Unit test.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## EXT-050 · Plugin bundles

- **Need.** Users need one unit to install, pin, update and remove a set
  of extensions.
- **Behaviour.** A plugin bundle is a manifest plus any of skills,
  templates, hooks, tool servers and extension processes. It installs
  from a git repository or a local folder, at user or project scope,
  pinned to a revision. Installing runs nothing. Project bundles need
  trust before anything in them runs.
- **Scope.** Install, list, update and remove. Not included: a hosted
  catalogue (EXT-053).
- **Depends on.** SEC-016
- **Acceptance.**
  1. Installing a test bundle records its source and revision and starts
     no process.
  2. Update moves to a new revision only on request and shows what
     changed.
  3. Removing a bundle removes its files and leaves user data in place.
  4. A project bundle's hooks stay off until the folder is trusted.
- **Verification.** Unit test.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-051 · Try a plugin bundle for one run

- **Need.** Users want to evaluate a bundle without changing settings.
- **Behaviour.** A flag loads a bundle for one run from a cache. Settings
  stay unchanged and trust is still required.
- **Scope.** Git and local sources.
- **Depends on.** EXT-050
- **Acceptance.**
  1. The bundle is available for that run only.
  2. Settings files are byte-identical afterwards.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-052 · Choose what a bundle loads

- **Need.** A user may want one skill from a bundle but not its hooks.
- **Behaviour.** Include and exclude patterns per bundle select which
  resources load. A view toggles resources at user or project scope.
- **Scope.** Installed bundles.
- **Depends on.** EXT-050
- **Acceptance.**
  1. An excluded hook never runs.
  2. The view shows each resource's state and scope.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-053 · Public plugin gallery

- **Need.** Users want to find bundles other people have published.
- **Behaviour.** Deferred. A public extension catalogue is deliberately
  later. The bundle manifest itself is part of EXT-050.
- **Scope.** —
- **Depends on.** EXT-050
- **Acceptance.**
  1. Reconsider when the terminal workflow is a reliable daily tool and
     users or partners ask for it.
- **Verification.** Manual check.
- **Stage.** 14 · **Status.** Deferred · **Docs.** [Deliberately later](../vision.md#deliberately-later)

## EXT-054 · Bundled optional extensions

- **Need.** Optional features could ship as replaceable extensions.
- **Behaviour.** Deferred. Until the extension protocol is stable,
  features belong in the engine or in separately installed bundles.
- **Scope.** —
- **Depends on.** EXT-049
- **Acceptance.**
  1. Reconsider once the extension protocol leaves experimental status.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-055 · Agent profiles

- **Need.** Users switch between setups, such as a careful review mode
  and a fast exploration mode.
- **Behaviour.** A profile is a declarative file naming a model,
  reasoning level, tools, tool servers, permission mode and prompt
  additions. A flag or command selects it. A project profile needs trust
  and can narrow authority but never widen it.
- **Scope.** User and project profiles.
- **Depends on.** CFG-001, SEC-016
- **Acceptance.**
  1. Selecting a profile applies each of its settings to the session.
  2. A project profile asking for broader permissions than the user's
     settings is refused with a notice.
  3. The active profile is shown in the status line.
- **Verification.** Unit test.
- **Stage.** 11 · **Status.** Planned · **Docs.** [Configuration](../target-architecture.md#configuration)

## EXT-056 · File change triggers

- **Need.** A changing file, such as a test log, could feed the session.
- **Behaviour.** Deferred. Unprompted context changes conflict with a
  stable request prefix and visible activity.
- **Scope.** —
- **Depends on.** —
- **Acceptance.**
  1. Reconsider with background work and a design that shows each
     injected change.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Context](../target-architecture.md#context)

## EXT-057 · Import instructions and skills from other tools

- **Need.** Users moving to Axio have instruction files and skills set
  up for other tools.
- **Behaviour.** Axio reads the open formats directly: Agent Skills and
  `AGENTS.md`. On explicit request, it copies other tools' instruction
  files and skill folders into Axio's own locations. It never reads them
  automatically and never writes to other tools' files.
- **Scope.** Instruction files and skill folders. Hooks and tool-server
  definitions use Axio's documented formats.
- **Depends on.** EXT-001, CTX-005, SEC-016
- **Acceptance.**
  1. Without an import request, no file outside Axio's locations and
     the project's `AGENTS.md` files is read as instructions.
  2. An import copies the selected files and leaves the originals'
     bytes and modification times unchanged.
  3. Imported project files take effect only after the project is
     trusted.
- **Verification.** Command test.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Files from other tools](../decisions.md#10--files-from-other-tools)

## EXT-058 · External subcommands

- **Need.** Third parties could add `axio` subcommands.
- **Behaviour.** Deferred. Bundle commands already cover the need, and
  dispatching unknown subcommands to executables would let a typo run
  unexpected code.
- **Scope.** —
- **Depends on.** EXT-050
- **Acceptance.**
  1. Reconsider when a published bundle needs a top-level command.
- **Verification.** Manual check.
- **Stage.** 13 · **Status.** Deferred · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-059 · Extension processes

- **Need.** Custom tools, commands and providers need a way to run that
  keeps third-party code out of the engine.
- **Behaviour.** An extension process speaks Axio's line-delimited JSON
  protocol on stdio. It starts on first use, registers what it offers
  and receives the events it subscribed to. It belongs to the session
  scope and stops with it.
- **Scope.** Tools, commands, providers, event subscriptions and
  interface requests.
- **Depends on.** EXT-049, AUT-012
- **Acceptance.**
  1. A test extension written without Axio's libraries registers a tool
     and handles a call.
  2. An extension that is never used is never started.
  3. Closing the session leaves no extension process running.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-060 · Contained hooks and extensions

- **Need.** Hooks and extensions are code the user did not write, and
  they should not get more authority than other commands.
- **Behaviour.** Hooks, local tool servers and extension processes start
  through the process door. The containment profile, environment rules,
  output limits and process-group cleanup apply as for any child. Where
  containment is unavailable, Axio says so when the item is enabled.
- **Scope.** All child processes started for extensions.
- **Depends on.** SEC-013, SEC-023
- **Acceptance.**
  1. A test hook trying to write outside the writable roots is blocked
     where containment is available.
  2. A timed-out hook's whole process group is terminated.
  3. On a platform without containment, enabling an extension shows that
     it runs uncontained.
- **Verification.** Unit test on each platform.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Permissions and containment](../target-architecture.md#permissions-and-containment)

## EXT-061 · Hook filters with rule patterns

- **Need.** Most hooks care about a few tools or arguments, and starting
  a process for every call wastes time.
- **Behaviour.** A hook definition can carry a filter in the same
  pattern language as permission rules. Axio evaluates it without
  starting the hook.
- **Scope.** Tool and argument patterns.
- **Depends on.** EXT-025, SEC-004
- **Acceptance.**
  1. A hook filtered to one command pattern starts only for calls that
     fit the pattern.
  2. An invalid filter is reported when the hook loads.
- **Verification.** Unit test.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Permissions and containment](../target-architecture.md#permissions-and-containment)

## EXT-062 · Tool servers supplied by a client

- **Need.** Editors and workbenches that drive Axio often provide their
  own tool servers for a session.
- **Behaviour.** A protocol client can pass tool server definitions when
  it opens a session. They apply to that session only, follow the same
  lifecycle and gate, and are listed with the client as their source.
- **Scope.** `axio rpc` and the Agent Client Protocol.
- **Depends on.** EXT-008, AUT-018
- **Acceptance.**
  1. A server supplied by a test client is available in that session and
     no other.
  2. Closing the session stops the server.
  3. Client-supplied servers pass the same permission gate as configured
     ones.
- **Verification.** Unit test.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Commands and events](../target-architecture.md#commands-and-events)

## EXT-063 · Language servers from plugin bundles

- **Need.** Diagnostics after an edit need a language server, and users
  need a simple way to provide one.
- **Behaviour.** A bundle can declare a language server for given file
  types. Axio starts it on first use through the process door, with
  trust required for project bundles.
- **Scope.** Declaring and starting servers. Diagnostics themselves are
  a tool capability.
- **Depends on.** EXT-050, EXT-060
- **Acceptance.**
  1. A declared test server starts only when a matching file is touched.
  2. The server stops when the session closes.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-064 · Plugin sources from git

- **Need.** Teams want to share a list of approved bundles without a
  hosted service.
- **Behaviour.** A source is a git repository holding a list of bundles.
  Users add sources and install from them by name. Axio runs no
  catalogue service.
- **Scope.** User-configured sources. Not included: a public gallery
  (EXT-053).
- **Depends on.** EXT-050
- **Acceptance.**
  1. Adding a test source lists its bundles without installing any.
  2. Installing by name records the source and revision.
  3. Listing sources makes no network request until the user refreshes.
- **Verification.** Unit test.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-065 · Parameterised task recipes

- **Need.** Repeated multi-step tasks need more than a prompt template:
  inputs, a profile and an expected result.
- **Behaviour.** A recipe is a versioned declarative file with named
  parameters, a prompt, an optional profile, success checks and an
  optional response schema. It runs interactively or headless and is
  validated before anything runs.
- **Scope.** Declarative recipes. Not included: scheduling.
- **Depends on.** EXT-006, EXT-055, AUT-001
- **Acceptance.**
  1. A recipe with a missing required parameter fails validation and
     sends nothing.
  2. A headless run returns output that validates against the schema or
     exits with a distinct status.
  3. Success checks run after the turn and their results are reported.
- **Verification.** Unit test; scripted provider fixture.
- **Stage.** 13 · **Status.** Planned · **Docs.** [Extensions](../target-architecture.md#extensions)

## EXT-066 · Extension conformance kit

- **Need.** Extension authors need to know their process follows the
  protocol before users find out.
- **Behaviour.** A published kit replays recorded protocol exchanges
  against an extension and reports each failure with the exchange that
  caused it. Axio runs the same kit against its own side.
- **Scope.** Extension processes and the hook contract.
- **Depends on.** EXT-049, EXT-059
- **Acceptance.**
  1. The kit passes against a reference test extension.
  2. A deliberately broken extension fails with the exchange named.
  3. Axio's own side passes the kit in routine CI.
- **Verification.** Unit test.
- **Stage.** 10 · **Status.** Planned · **Docs.** [Roadmap stage 10](../roadmap.md#10--integrations)
