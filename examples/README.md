# Examples

Two plugins and a workflow to copy from. Each plugin is a folder in the
Claude Code plugin layout, so it also works in the other harnesses that
read that layout.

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

## In a workflow

[`workflows/review.yml`](workflows/review.yml) reviews a pull request with
`axio -p --output-format json` and posts the answer as a comment. Copy it to
`.github/workflows/` and add your provider's key as a secret. With `-p`
there is no one to ask, so axio can read the checkout and nothing else.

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
