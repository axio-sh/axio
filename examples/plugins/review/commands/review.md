---
description: Review this branch's changes before you push them
---
Review the changes on the current branch.

Compare against: $ARGUMENTS
When nothing is named on the line above, compare against the repository's
default branch.

Read the change with `git diff` and `git log`, then hand it to the `review`
sub-agent with one sentence on what the change is meant to do. Report its
findings most serious first, each with its file and line. Change nothing.
