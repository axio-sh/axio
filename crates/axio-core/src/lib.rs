//! The core of axio: everything that does not draw, read keys or talk to the
//! terminal. The binary crate holds the front end; this crate holds the
//! harness underneath it, so a second front end can reuse it.
//!
//! The modules here are the leaves the binary still calls by their old
//! paths: the binary re-exports them, so `crate::message` in the binary is
//! `axio_core::message` here. The modules with a command-line half — `auth`,
//! `export`, `oauth`, `update` — keep that half in the binary.

/// The credential store: `auth.json` keys and tokens, written under a lock.
/// The `axio auth` command, which reads secrets from the terminal, is the
/// binary's.
pub mod auth;
/// One line per ChatGPT sign-in failure: `logs/auth.log`, no token values.
pub mod authlog;
/// Background commands that outlive the call that started them.
pub mod background;
/// Sign in with ChatGPT: the token, its refresh and the model list.
pub mod chatgpt;
/// The task spec a sub-agent's process reads on stdin.
pub mod child;
/// Compaction of a conversation into the user's recent requests and a summary.
pub mod compact;
/// The context axio gives the model: the project, its files and its rules.
pub mod context;
/// What a session has cost: the provider's report, or published prices.
pub mod cost;
/// The SHA-256, base64url and random bytes OAuth's PKCE needs.
pub mod crypto;
/// A saved session as Markdown. The `axio export` command — argument parsing
/// and where the text goes — is the binary's.
pub mod export;
/// Blocking adapter callbacks for turn events and questions.
pub mod front_end;
/// Hooks: commands run at fixed points, in the wire format other harnesses share.
pub mod hooks;
/// Offers from other harnesses: hooks, plugins, MCP servers and skills.
pub mod import;
/// The MCP stdio client: `mcp__<server>__<tool>` tools from configured
/// servers, over a process's stdin and stdout.
pub mod mcp;
/// The messages of a conversation, and the blocks they are made of.
pub mod message;
/// OAuth sign-in for remote MCP servers. Opening the user's browser is the
/// binary's.
pub mod oauth;
/// Tool output too long to hand over whole.
pub mod output;
/// Paths the tools and the modules resolve.
pub mod path;
/// The plan tool: the short task list the model keeps.
pub mod plan;
/// Plugin management: installing, updating and removing plugins. The
/// `axio plugin` command is the binary's.
pub mod plugin_cli;
/// Plugin folders and the plugins in them.
pub mod plugins;
/// Files only this user can read: transcripts, history and tool output.
pub mod private;
/// Ending the processes the tools and the hooks start.
pub mod process;
/// Profiles: named starting points that pick modules, plugins and defaults.
pub mod profile;
/// Model names and lists, requests to the providers, and their streams.
pub mod provider;
/// Sub-agent roles: the markdown files that describe them.
pub mod roles;
/// The sandbox: where commands may write and which network they may reach.
pub mod sandbox;
/// The search module: the Grep and Glob tools.
pub mod search;
/// Sessions: the append-only JSONL transcripts of a conversation.
pub mod session;
/// Settings files, project trust and the profiles they point at.
pub mod settings;
/// Skills and slash commands, and the small frontmatter reader.
pub mod skills;
/// Reading server-sent events.
pub mod sse;
/// Text from outside axio, made safe to print.
pub mod text;
/// The TOML subset other harnesses' configs use.
pub mod toml_lite;
/// The tool types the harness and its modules share.
pub mod tool_types;
/// Replacing the running binary with the latest release, once its checksum
/// matches. Finding the binary, `--check`, the messages and the exit code
/// are the binary's.
pub mod update;
/// The `web` module's WebFetch tool.
pub mod web;

/// A loopback HTTP server the tests serve recorded replies from.
#[cfg(test)]
mod testserve;
