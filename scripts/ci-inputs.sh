#!/usr/bin/env bash
# Usage: ci-inputs.sh <job>
# Writes <job>=true|false: true unless a pull request changes nothing scripts/<job>-inputs.txt names.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
job="${1:?usage: scripts/ci-inputs.sh <job>}"

run=true
if [ "$EVENT" = pull_request ] && [[ "$HEAD_REF" != train/* ]]; then
	base="$BASE"
	if [ "$STACKED" = true ]; then
		base=""
		if [ -n "$STACK_BASE_REF" ]; then
			git fetch --no-tags origin "+refs/heads/$STACK_BASE_REF:refs/remotes/origin/$STACK_BASE_REF"
			base="origin/$STACK_BASE_REF"
		fi
	fi
	if [ -n "$base" ]; then
		spec=()
		while read -r line; do
			case "$line" in
			"") ;;
			!*) spec+=(":(glob,exclude)${line#!}") ;;
			*) spec+=(":(glob)$line") ;;
			esac
		done <"scripts/$job-inputs.txt"
		from="$(git merge-base "$base" HEAD)"
		if git diff --quiet "$from" HEAD -- "${spec[@]}"; then
			run=false
		fi
	fi
fi
echo "$job=$run" >>"$GITHUB_OUTPUT"
echo "$job job: $run"
