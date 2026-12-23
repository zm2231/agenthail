#!/usr/bin/env bash
# Usage: release-iphone-proof.sh find <commit> | require
# find writes launched=true and tested=true for what earlier runs already passed
# on the app a release of <commit> ships. It always exits 0: anything it can't
# tell stays false, and the release then makes that check itself.
# require passes only when each check has a pass, from main or from this release.
# Needs GH_TOKEN and GITHUB_REPOSITORY. POLL_SECONDS and POLL_LIMIT bound the wait.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SUMMARY="${GITHUB_STEP_SUMMARY:-/dev/null}"
OUTPUT="${GITHUB_OUTPUT:-/dev/null}"
poll="${POLL_SECONDS:-30}" limit="${POLL_LIMIT:-100}"
checks=0
reason=""
ended=""
covering=""

usage() {
	echo "usage: $0 find <commit> | require" >&2
	exit 2
}

say() {
	printf '%s\n' "$1"
	printf '%s\n' "$1" >>"$SUMMARY"
}

api() {
	local attempt
	for attempt in 1 2 3; do
		if gh api "repos/$GITHUB_REPOSITORY/$1" --jq "$2"; then return 0; fi
		if [ "$attempt" -lt 3 ]; then sleep "$poll"; fi
	done
	return 1
}

passed_on_main() {
	local workflow="$1" sha="$2" run id status jobs name state waiting
	shift 2
	while :; do
		if ! run="$(api "actions/workflows/$workflow/runs?head_sha=$sha&event=push&branch=main&per_page=1" '.workflow_runs[0] // empty | "\(.id) \(.status) \(.html_url)"')"; then
			reason="GitHub did not list the $workflow runs of $sha"
			return 1
		fi
		if [ -z "$run" ]; then
			reason="there is no $workflow run for a push of $sha to main"
			return 1
		fi
		read -r id status url <<<"$run"
		if ! jobs="$(api "actions/runs/$id/jobs?per_page=100" '.jobs[] | "\(.name)\t\(.status)/\(.conclusion // "")"')"; then
			reason="GitHub did not list the jobs of $url"
			return 1
		fi
		waiting=""
		for name in "$@"; do
			state="$(awk -F'\t' -v name="$name" '$1 == name {print $2; exit}' <<<"$jobs")"
			case "$state" in
			completed/success) ;;
			completed/*)
				ended="${state#completed/}"
				reason="$name ended $ended in $url"
				return 1
				;;
			*) waiting="$name" ;;
			esac
		done
		if [ -z "$waiting" ]; then return 0; fi
		if [ "$status" = completed ]; then
			reason="$url ended without running $waiting"
			return 1
		fi
		checks=$((checks + 1))
		if [ "$checks" -ge "$limit" ]; then
			reason="$waiting had not finished in $url when the wait ran out"
			return 1
		fi
		sleep "$poll"
	done
}

covered_on_main() {
	local sha="$1" paths="$2" workflow="$3" commit path
	local -a inputs=()
	shift 3
	while IFS= read -r path; do
		case "$path" in
		"") ;;
		!*) inputs+=(":(top,glob,exclude)${path#!}") ;;
		*) inputs+=(":(top,glob)$path") ;;
		esac
	done <<<"$paths"
	if [ "${#inputs[@]}" -eq 0 ]; then
		reason="no paths say what a $workflow run covers"
		return 1
	fi
	if ! commit="$(git -C "$ROOT" log -1 --first-parent --format=%H "$sha" -- "${inputs[@]}")" || [ -z "$commit" ]; then
		reason="no commit up to $sha changed what $workflow checks"
		return 1
	fi
	if ! git -C "$ROOT" diff --quiet "$commit" "$sha" -- "${inputs[@]}"; then
		reason="what $workflow checks differs between $commit and $sha"
		return 1
	fi
	covering="$commit"
	passed_on_main "$workflow" "$commit" "$@"
}

# CI on main skips the app tests when a pull request's run already passed on the same tree.
tested_on_main() {
	local tree found conclusion
	ended=""
	if covered_on_main "$1" "$(cat "$ROOT/scripts/app-inputs.txt")" ci.yml app-test; then return 0; fi
	if [ "$ended" != skipped ]; then return 1; fi
	if ! tree="$(git -C "$ROOT" rev-parse "$covering^{tree}")" || ! found="$("$ROOT/scripts/ci-tested-tree.sh" "$tree")"; then
		reason="$reason, and no pull request run is known to have passed on that code"
		return 1
	fi
	url="${found%% *}"
	if ! conclusion="$(api "actions/runs/${url##*/}/jobs?per_page=100" '.jobs[] | select(.name == "app-test") | .conclusion // ""')"; then
		reason="GitHub did not list the jobs of $url"
		return 1
	fi
	if [ "$conclusion" != success ]; then
		reason="app-test ended ${conclusion:-without a result} in $url"
		return 1
	fi
}

launched_on_main() {
	covered_on_main "$1" "$(yq '.on.push.paths[]' "$ROOT/.github/workflows/iphone-app.yml")" iphone-app.yml "launch (iPhone)" "launch (iPad)"
}

record() {
	local key="$1" what="$2" fallback="$3"
	shift 3
	if "$@"; then
		echo "$key=true" >>"$OUTPUT"
		say "iPhone app: $what in $url."
	else
		echo "$key=false" >>"$OUTPUT"
		say "iPhone app: $reason; the release $fallback itself."
	fi
}

find_proof() {
	local sha="${1:?}" url=""
	record tested "its tests passed" "runs its tests" tested_on_main "$sha"
	record launched "it opened on an iPhone and an iPad simulator" "opens it on simulators" launched_on_main "$sha"
}

require_proof() {
	local ok=true
	if [ "${TESTED:-}" != true ] && [ "${TESTS:-}" != success ]; then
		echo "::error::The iPhone app's tests did not pass: no earlier run passed them, and this release's ended '${TESTS:-not run}'."
		ok=false
	fi
	if [ "${LAUNCHED:-}" != true ] && [ "${LAUNCHES:-}" != success ]; then
		echo "::error::The iPhone app was not opened on both simulators: not on main, and this release's launches ended '${LAUNCHES:-not run}'."
		ok=false
	fi
	if [ "$ok" != true ]; then
		say "The iPhone app is not uploaded to TestFlight: a check it needs did not pass."
		exit 1
	fi
	echo "checked=true" >>"$OUTPUT"
	say "iPhone app: its tests passed and it opened on both simulators."
}

case "${1:-}" in
find) shift && find_proof "$@" ;;
require) require_proof ;;
*) usage ;;
esac
