//! The task spec a sub-agent's process reads on stdin. The process itself
//! — the agent, the drive and the JSON lines — is the binary's for now.

use serde::Deserialize;
use std::path::PathBuf;

#[derive(Clone, Deserialize, serde::Serialize, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Spec {
    /// The brief: everything the sub-agent knows about its work.
    pub task: String,
    pub tools: Vec<String>,
    /// The role's instructions.
    #[serde(default)]
    pub instructions: String,
    pub cwd: Option<PathBuf>,
    pub model: Option<String>,
    pub effort: Option<String>,
    #[serde(default)]
    pub context: Sees,
    pub max_turns: Option<usize>,
    /// Characters of the final answer returned; the session keeps it all.
    pub result_limit: Option<usize>,
    pub session_dir: Option<PathBuf>,
    /// Limits on the child's commands, tighter than none.
    pub sandbox: Option<Confine>,
    /// For `context: fork`, a transcript of the main agent's conversation.
    pub history: Option<String>,
    /// MCP tools the main agent runs for this child, which asks for each
    /// call on stdout and reads the result on stdin.
    #[serde(default)]
    pub mcp: Vec<crate::tool_types::ToolSpec>,
    /// Continue this saved session instead of starting a new one.
    pub resume: Option<PathBuf>,
    /// Fast mode, on models that have it.
    #[serde(default)]
    pub fast: bool,
    /// The main agent's permission mode and rules; none means never ask.
    pub permissions: Option<PermSpec>,
    /// Whether the main agent can put a question to a person.
    #[serde(default)]
    pub can_ask: bool,
}

#[derive(Clone, Deserialize, serde::Serialize, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PermSpec {
    pub mode: String,
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
}

/// A sandbox for a sub-agent's Bash, Write and Edit.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Confine {
    /// Writes only in temporary folders, no network.
    ReadOnly,
    /// Writes in the project and temporary folders, no network.
    Project,
}

/// What the sub-agent sees besides its brief.
#[derive(Clone, Copy, Deserialize, serde::Serialize, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Sees {
    #[default]
    Brief,
    /// The brief plus AGENTS.md / CLAUDE.md.
    Rules,
    /// The rules plus a copy of the main agent's conversation.
    Fork,
}
