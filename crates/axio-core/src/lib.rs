//! The core of axio: everything that does not draw, read keys or talk to the
//! terminal. The binary crate holds the front end; this crate holds the
//! harness underneath it, so a second front end can reuse it.
//!
//! The modules here are the leaves the binary still calls by their old
//! paths: the binary re-exports them, so `crate::message` in the binary is
//! `axio_core::message` here.

/// Background commands that outlive the call that started them.
pub mod background;
/// Compaction of a conversation into the user's recent requests and a summary.
pub mod compact;
/// The context axio gives the model: the project, its files and its rules.
pub mod context;
/// The SHA-256, base64url and random bytes OAuth's PKCE needs.
pub mod crypto;
/// Hooks: commands run at fixed points, in the wire format other harnesses share.
pub mod hooks;
/// Offers from other harnesses: hooks, plugins, MCP servers and skills.
pub mod import;
/// The messages of a conversation, and the blocks they are made of.
pub mod message;
/// Tool output too long to hand over whole.
pub mod output;
/// Paths the tools and the modules resolve.
pub mod path;
/// The plan tool: the short task list the model keeps.
pub mod plan;
/// Plugin folders and the plugins in them.
pub mod plugins;
/// Files only this user can read: transcripts, history and tool output.
pub mod private;
/// Ending the processes the tools and the hooks start.
pub mod process;
/// Profiles: named starting points that pick modules, plugins and defaults.
pub mod profile;
/// The sandbox: where commands may write and which network they may reach.
pub mod sandbox;
/// The search module: the Grep and Glob tools.
pub mod search;
/// Sessions: the append-only JSONL transcripts of a conversation.
pub mod session;
/// Settings files, project trust and the profiles they point at.
pub mod settings;
/// Reading server-sent events.
pub mod sse;
/// Text from outside axio, made safe to print.
pub mod text;
/// The TOML subset other harnesses' configs use.
pub mod toml_lite;
/// The tool types the harness and its modules share.
pub mod tool_types;
