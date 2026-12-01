---
name: commit-message
description: Words a commit message for the staged changes as a Conventional Commit. Use when asked to commit, or to write or fix a commit message.
user-invocable: true
---
# Commit message

1. Read the staged change with `git diff --staged`. If nothing is staged,
   say so and stop: do not stage files yourself.
2. Read the last ten subjects with `git log --oneline -10` and follow the
   scopes and wording the repository already uses.
3. Write the subject as `type(scope): summary`: imperative, lower case, no
   full stop, 72 characters at most. The type is one of `feat`, `fix`,
   `docs`, `refactor`, `test`, `chore`, `perf`, `build` or `ci`.
4. Add a body only when the reason is not plain from the subject. It says
   why the change was made, wrapped at 72 characters. Never restate the
   diff.
5. Show the message and ask before you run `git commit`.
