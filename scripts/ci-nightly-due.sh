#!/usr/bin/env bash
# Writes due=false when a nightly already passed at GITHUB_SHA, else due=true.
# Needs EVENT, GH_TOKEN, GITHUB_REPOSITORY, GITHUB_SHA and GITHUB_OUTPUT.
set -euo pipefail

due=true
if [ "$EVENT" = schedule ] && run="$("$(dirname "$0")/ci-nightly-passed.sh" "$GITHUB_SHA")"; then
	due=false
	echo "main has not moved since $run passed"
fi
echo "due=$due" >>"$GITHUB_OUTPUT"
echo "nightly due: $due"
