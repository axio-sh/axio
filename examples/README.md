# Examples

Two plugins to copy from. Each is a folder in the Claude Code plugin layout,
so it also works in the other harnesses that read that layout.

| Plugin | Shows | Gives you |
| --- | --- | --- |
| [`plugins/guard`](plugins/guard) | A `PreToolUse` hook in plain `sh` | Destructive commands refused, and a question before `git push` |
| [`plugins/review`](plugins/review) | A command, a skill and a sub-agent role | `/review [branch]`, `/commit-message`, and a `tester` role |

```sh
axio plugin install ./examples/plugins/guard
axio plugin install ./examples/plugins/review
axio plugin list
```

Installing runs nothing. It copies the folder to `~/.axio/agent/plugins/`
and lists what the plugin will run from the next session. `--project`
installs into the project's `.axio/plugins/` instead.

## What goes where

```
my-plugin/
  hooks/hooks.json      hooks, by event; ${CLAUDE_PLUGIN_ROOT} is this folder
  commands/<name>.md    /name: the body is sent as your prompt
  skills/<name>/SKILL.md  instructions the model reads when a task matches
  agents/<name>.md      a sub-agent role
  .mcp.json             MCP servers to start
```

Every part is optional. The [README](../README.md) describes each format:
hooks and plugins, skills and commands, sub-agents and MCP servers.
