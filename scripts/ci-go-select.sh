#!/usr/bin/env bash
# Decides which Go test jobs a run needs, from scripts/go-test-select, and writes daemon,
# surfaces, packages, skippable, selected (every selected package and suite) and go to
# GITHUB_OUTPUT. A push, a merge-train branch and a stack whose base is unknown select
# everything. go=false when a pull request changes nothing outside bake/, the app, which
# the app jobs check, so the jobs that check the Go code and its tools skip. With
# TESTED=true a pull request already tested this tree, so nothing is selected. base
# is the commit the selection compares with, or "-" when it selected everything:
# GitHub leaves an empty output out of toJSON(needs).
# Needs EVENT, HEAD_REF, BASE, STACKED and STACK_BASE_REF.
set -euo pipefail

if [ "${TESTED:-}" = true ]; then
	echo "a pull request already ran the Go checks on this tree"
	{
		echo "daemon=false"
		echo "surfaces=false"
		echo 'skippable=["verify-linux-daemon","verify-linux-surfaces","verify-linux-rest"]'
		echo "go=false"
	} >>"$GITHUB_OUTPUT"
	exit 0
fi
if [ "$EVENT" != pull_request ] || [[ "$HEAD_REF" == train/* ]]; then
	args=(-all)
elif [ "$STACKED" = true ]; then
	if [ -z "$STACK_BASE_REF" ]; then
		args=(-all)
	else
		git fetch --no-tags origin "+refs/heads/$STACK_BASE_REF:refs/remotes/origin/$STACK_BASE_REF"
		args=(-base "origin/$STACK_BASE_REF")
	fi
else
	args=(-base "$BASE")
fi
go=true base=""
if [ "${args[0]}" = -base ]; then
	base="$(git merge-base "${args[1]}" HEAD)"
fi
if [ -n "$base" ] && git diff --quiet "$base" HEAD -- . ':(exclude)bake/**'; then
	go=false
fi
module="$(go list -m)"
selected="$(go run ./scripts/go-test-select "${args[@]}")"
if [ -n "$base" ] && [ "$selected" = "$(go run ./scripts/go-test-select -all)" ]; then
	base=""
fi
daemon=false surfaces=false packages=()
while read -r line; do
	case "$line" in
	"") ;;
	"$module/internal/daemon") daemon=true ;;
	"$module/internal/surface/claudesurface" | "$module/internal/surface/codexsurface" | suite:node-hosts) surfaces=true ;;
	suite:*) ;;
	*) packages+=("$line") ;;
	esac
done <<<"$selected"
skippable=()
[ "$daemon" = true ] || skippable+=('"verify-linux-daemon"')
[ "$surfaces" = true ] || skippable+=('"verify-linux-surfaces"')
[ "$go" = true ] || skippable+=('"verify-linux-rest"')
echo "internal/daemon: $daemon; surfaces and Node hosts: $surfaces; other packages: ${#packages[@]}; Go checks: $go"
{
	echo "daemon=$daemon"
	echo "surfaces=$surfaces"
	echo "packages=${packages[*]+"${packages[*]}"}"
	echo "skippable=[$(IFS=,; echo "${skippable[*]+"${skippable[*]}"}")]"
	echo "selected=$(tr '\n' ' ' <<<"$selected" | sed 's/ *$//')"
	echo "go=$go"
	echo "base=${base:--}"
} >>"$GITHUB_OUTPUT"
