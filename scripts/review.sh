#!/usr/bin/env bash
# Mask Git's angle-bracketed email fields. Free-form text can still
# include personal details.
set -euo pipefail

base=${1:-main}
git log --reverse --format='%h %s%n  author %an <%ae>, committer %cn <%ce>%n%(trailers:only,unfold)' "$base..HEAD" \
    | sed -E -e 's/<([^<> ]+@users\.noreply\.github\.com|noreply@github\.com)>/(no-reply)/g' \
        -e 's/<[^<> ]+@[^<> ]+>/(not a no-reply address)/g'
echo "Changed since the fork point with $base:"
git diff --stat --merge-base "$base"
echo "Untracked:"
git ls-files --others --exclude-standard
