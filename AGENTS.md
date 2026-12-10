# Axio

Axio is a minimal coding agent harness: one Rust binary, four tools (read,
write, edit, bash), streaming providers, JSONL sessions and AGENTS.md context.
Its desktop app is `axio-sh/desktop`; see "With the desktop" below.

## Rules

- Keep it small. A feature earns its place only when it cannot live in a
  prompt, an AGENTS.md file or a shell command. Prefer deleting code to adding
  options.
- Dependencies: serde, serde_json and ureq only. Adding a crate needs the
  owner's approval and a line in README.md saying why.
- No async runtime. Blocking I/O and threads are enough for one agent.
- Never edit history in place: Anthropic binds thinking blocks to the exact
  prefix. Append, or compact between prompts through `compact::apply`.
- Every behaviour change starts with a failing test. Provider streams are
  tested from recorded SSE text, never from live calls.
- Live provider runs spend the owner's money: ask first.
- Pull request titles are Conventional Commits. CHANGELOG.md is generated
  from them at release with git-cliff, then edited (`docs/releasing.md`).

## With the desktop

`axio` and the Axio desktop app (`axio-sh/desktop`) are made together.
Each works alone, and together they share `~/.axio`.
- **Shared state:** sessions, sign-ins, settings, plugins and MCP servers.
- **Sessions both ways:** the desktop resumes terminal sessions over ACP
  (`session/list`, `session/load`), and `/resume` continues desktop
  threads. Keep both working.
- **Features:** a desktop feature that makes sense here comes here too,
  in the same slice or a named follow-up, within the rule above to keep
  `axio` small (a command or a skill rather than a screen).
- **Releases:** a desktop release pins a matching `axio` release, tagged
  first.

The rule and its backlog are in the [desktop roadmap](https://github.com/axio-sh/docs/blob/main/plans/axio-desktop-roadmap.md).

## Checks

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

For changes to the terminal, keys or the turn loop, also run the terminal
checks (no model is called): `cargo build --release --locked && sh e2e/all.sh
target/release/axio`. `sh e2e/linux.sh` repeats everything on Linux in a
disposable container. See `e2e/README.md`.

## Layout

- `src/main.rs`: arguments, terminal output, interactive loop
- `src/term.rs`, `src/editor.rs`: raw keys through `stty`, the prompt editor and its slash-command menu
- `src/ui.rs`, `src/markdown.rs`: drawing turns, tool calls and the recap; markdown in the terminal
- `src/menu.rs`: pickers, the model browser (providers and their models) and the effort slider
- `src/interactive.rs`: `/model`, `/login`, `/logout`, `/effort` and `/resume`
- `src/import.rs`, `src/toml_lite.rs`: offers from other harnesses, and the TOML subset they need
- `src/plugin_cli.rs`: `axio plugin install | list | update | remove`
- `src/profile.rs`, `src/plugins.rs`: profiles and plugin folders
- `src/search.rs`, `src/plan.rs`, `src/background.rs`, `src/web.rs`, `src/sandbox.rs`: the built-in modules
- `src/skills.rs`: skills, slash commands and the small frontmatter reader
- `src/auth.rs`: `auth.json` keys and tokens, `axio auth`
- `src/oauth.rs`, `src/crypto.rs`: MCP sign-in, and the SHA-256/base64url/random it needs
- `src/chatgpt.rs`: Sign in with ChatGPT (agent sign-in, token refresh under a lock, model list)
- `src/mcp.rs`: MCP stdio client (tests run the test binary as a stub server)
- `src/hooks.rs`: hook loading, matching, running and merging replies
- `src/settings.rs`: settings files and project trust
- `src/compact.rs`: compaction to recent user requests plus a summary
- `src/agent.rs`: the turn loop (model, tools, repeat), tool lists and the turn limit
- `src/acp.rs`: `axio acp`, the Agent Client Protocol on stdin and stdout
- `src/print.rs`: `axio -p --output-format json|stream-json`, a turn as JSON on stdout
- `src/child.rs`: `axio agent`, a sub-agent's process (JSON spec on stdin, JSON lines on stdout)
- `src/subagent.rs`, `src/roles.rs`, `agents/`: the Agent tool, role files and the four built-in roles
- `src/provider.rs`: model names, what model lists report (context, effort levels), retries
- `src/provider/`: Anthropic Messages, OpenAI-compatible chat completions, and the Responses API for ChatGPT sign-ins
- `src/message.rs`, `src/sse.rs`: message and block types; the server-sent events reader
- `src/tools.rs`: read, write, edit, bash
- `src/session.rs`: append-only JSONL transcripts
- `src/export.rs`: `axio export`, a saved session as Markdown
- `src/context.rs`: system prompt and AGENTS.md discovery

## Docs

This repository's notes are in the Umbral vault (`~/umbral/vault`), not in
this repository. Start at its component note, then the brand's home note:

1. `~/umbral/vault/axio/components/axio-core/Axio harness.md`: what this
   repository is, where it runs and how it's released.
2. `~/umbral/vault/axio/Axio.md`: the brand and its other components.

Without the vault on this machine, the same paths are in
[axio-sh/docs](https://github.com/axio-sh/docs). Find any note with
`python3 ~/umbral/vault/handbook/tools/find-note.py <component-id or name>`.
