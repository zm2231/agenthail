#!/usr/bin/env bash
# Writes tested=true when a pull request's CI run already passed on the tree
# just pushed to main, else tested=false. While the merged pull request's run
# is still going it waits, for POLL_LIMIT checks POLL_SECONDS apart.
# Needs GH_TOKEN, GITHUB_REPOSITORY and GITHUB_OUTPUT.
set -euo pipefail

poll="${POLL_SECONDS:-15}" limit="${POLL_LIMIT:-10}"
tree="$(git rev-parse "HEAD^{tree}")"
merged="$(git rev-parse --verify --quiet HEAD^2 || true)"

tested=false
for ((attempt = 1; ; attempt++)); do
	status=0
	found="$("$(dirname "$0")/ci-tested-tree.sh" "$tree")" || status=$?
	if [ "$status" -eq 0 ]; then
		tested=true
		echo "${found% *} passed on tree $tree"
		break
	fi
	if [ "$status" -ne 1 ] || [ -z "$merged" ] || [ "$attempt" -ge "$limit" ]; then
		break
	fi
	going="$(gh api "repos/$GITHUB_REPOSITORY/actions/workflows/ci.yml/runs?head_sha=$merged&event=pull_request&per_page=1" --jq '[.workflow_runs[] | select(.status != "completed")] | length')" || break
	[ "$going" != 0 ] || break
	sleep "$poll"
done
echo "tested=$tested" >>"$GITHUB_OUTPUT"
echo "a pull request already tested this tree: $tested"
