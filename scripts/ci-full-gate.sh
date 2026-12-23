#!/usr/bin/env bash
# Decides whether a run includes the full macOS verify job: nightly, on a
# merge-train branch, or when the pull request carries the full-ci label. The
# labels are read now rather than from the event, because `gh pr create --label`
# opens the pull request before it adds the labels, so the opened event has none.
# Needs GH_TOKEN, GITHUB_REPOSITORY, GITHUB_OUTPUT, GITHUB_EVENT_NAME, HEAD_REF,
# PR_NUMBER and NIGHTLY.
set -euo pipefail

full=false
if [[ "${NIGHTLY:-}" == true || "$HEAD_REF" == train/* ]]; then
	full=true
elif [ "$GITHUB_EVENT_NAME" = pull_request ]; then
	labels="$(gh api "repos/$GITHUB_REPOSITORY/pulls/$PR_NUMBER" --jq '.labels[].name')"
	if grep -qx 'full-ci' <<<"$labels"; then
		full=true
	fi
fi
echo "full=$full" >>"$GITHUB_OUTPUT"
echo "full CI: $full"
