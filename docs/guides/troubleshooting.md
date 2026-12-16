# Troubleshooting

Use the same executable and `AXIO_DIR` as your session. Start with
`axio --version` and `axio doctor`. The latter checks local
setup. It cannot confirm service access, network reachability or billing.

| Symptom | What to check | Recovery |
| --- | --- | --- |
| Unexpected version or unknown command | An older executable may come first on PATH. Compare the absolute path with [the build instructions](first-task.md). | Invoke the build directly. Keep the previous install in place. |
| Missing key or rejected request | Check provider spelling, `axio auth list` and the `AXIO_DIR` you used for `auth set`. An environment key overrides the saved one. | Correct the variable or remove the override and use `axio auth set PROVIDER`. Verify account access with the provider. |
| Model missing or unsupported | Compare `axio models --provider NAME` with the selected provider, endpoint model list and account access. | Pick an available provider-qualified id with `/model`. A catalogue entry alone does not grant access. |
| Settings ignored | Run `axio doctor` for JSON errors and `axio config get model` for the winning layer. Compare with `/config` inside the session. | Fix any diagnostics first. `axio config set --user model ID` saves a user default and reports any higher-priority override. Compare the [example cases](settings-examples.json). Use only the inner `settings` object from a valid case. |
| Project settings inactive or call refused | Check project trust and `/permissions`. Deny wins over ask, then allow. Headless runs cannot approve prompts. | Inspect the project settings and request a narrower action. Use an interactive terminal for approval. |
| No interactive editor | Check that input and output are terminals on a supported host. | Run in a terminal or use `axio ask "Summarise notes.txt"`. |
| Context still too long | A large prompt or attachment may not fit even after one recovery attempt. | Reduce input, use a line range, try `/compact` on older work or start `/new`. |
| Session missing, damaged or busy | Check the original working folder, `AXIO_DIR` and `axio sessions`. Another process may own the session. | Close its writer normally. Preserve damaged logs and use a compatible build for newer formats. Start a fresh session if needed. |
| An answer printed but `--strict` exited 1 | A failed, refused or unfinished tool call still counts after a successful retry. Command cleanup may also be incomplete. | Inspect stderr or the final JSON fields `turn_outcome`, `tool_calls`, `refusals` and `cleanup`. Check completed edits before retrying. |
| Undo keeps a file or stops at a command | Open `/undo list` to see which changes remain. A manual edit, a newer change to the same path or an incomplete command scan can prevent a restore. | Press Esc to leave files untouched. Review an independent set with Enter. If the review offers `d`, use it to inspect conflicts. Shell changes require manual review. |
| Endpoint or connection failed | Check the configured URL, HTTPS certificate, service availability and loopback restriction for local endpoints. | Correct the endpoint or restart the local server. Inspect prior effects before retrying commands. |

When reporting a problem, include the version, revision, OS, terminal,
a minimal synthetic input, expected result and sanitised error.
Exclude keys, account details, private paths, source, settings, raw
session logs and tool output. Review even redacted exports before sharing.
