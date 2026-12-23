#!/usr/bin/env bash
# Usage: release-source-proof.sh <commit sha>
# Decides whether CI already ran every source test on a commit's code. A CI
# run of a push to main proves it when it ran every test. So does a nightly
# that passed there. A pull request's run on the same tree tested only what its
# change can reach, so it proves the commit only when the commit it selected
# its tests against is proven too, and so on, for at most MAX_STEPS commits.
# Anything missing, unreadable or failed proves nothing.
# Needs GH_TOKEN and GITHUB_REPOSITORY. POLL_SECONDS and POLL_LIMIT bound the
# wait for the required jobs of a CI run that is still going.
set -euo pipefail

SUMMARY="${GITHUB_STEP_SUMMARY:-/dev/null}"
OUTPUT="${GITHUB_OUTPUT:-/dev/null}"
SCRIPTS="$(cd "$(dirname "$0")" && pwd)"
REQUIRED=(verify verify-linux-rest verify-linux)
SHARDS='verify-linux-daemon ('
MAX_STEPS="${MAX_STEPS:-60}"

say() {
	printf '%s\n' "$1"
	printf '%s\n' "$1" >>"$SUMMARY"
}

finish() {
	{
		echo "proven=$1"
		echo "reason=$2"
	} >>"$OUTPUT"
	if [ "$1" = true ]; then
		say "Source proof: every source test passed on the code of $sha; the release skips its own source suites. Read from the tagged commit back:"
	else
		say "Source proof: $2; the release runs its own source suites."
		[ "${#chain[@]}" -eq 0 ] || say "Read from the tagged commit back until then:"
	fi
	local step
	for step in ${chain[@]+"${chain[@]}"}; do say "- $step"; done
	exit 0
}

sha="${1:?usage: $0 <commit sha>}"
poll="${POLL_SECONDS:-30}" limit="${POLL_LIMIT:-60}"
chain=()

# Sets state to passed, failed, going, skipped (it left the tests to a pull request's run) or none, and url and detail.
main_run() {
	local run id status jobs names name result
	state=none url="" detail=""
	run="$(gh api "repos/$GITHUB_REPOSITORY/actions/workflows/ci.yml/runs?head_sha=$1&event=push&branch=main&per_page=1" --jq '.workflow_runs[0] // empty | "\(.id) \(.status) \(.html_url)"')" || return 1
	[ -n "$run" ] || return 0
	read -r id status url <<<"$run"
	jobs="$(gh api "repos/$GITHUB_REPOSITORY/actions/runs/$id/jobs?per_page=100" --jq '.jobs[] | "\(.status)\t\(.conclusion // "")\t\(.name)"')" || return 1
	names="$(awk -F'\t' -v prefix="$SHARDS" -v required="${REQUIRED[*]}" '
		BEGIN { n = split(required, list, " "); for (i = 1; i <= n; i++) want[list[i]] = 1 }
		want[$3] || index($3, prefix) == 1' <<<"$jobs")"
	detail="$(awk -F'\t' '$1 == "completed" && $2 != "success" && $2 != "skipped" {print $3 " " $2}' <<<"$names")"
	if [ -n "$detail" ]; then
		detail="${detail//$'\n'/, }"
		state=failed
		return 0
	fi
	for name in "${REQUIRED[@]}" "$SHARDS"; do
		result="$(awk -F'\t' -v name="$name" -v prefix="$SHARDS" '$3 == name || (name == prefix && index($3, prefix) == 1) {print ($1 == "completed" ? $2 : "going"); exit}' <<<"$names")"
		case "$result" in
		success) ;;
		skipped)
			state=skipped
			return 0
			;;
		*)
			detail="${name% (} ${result:-missing}"
			state=failed
			[ "$status" = completed ] || state=going
			return 0
			;;
		esac
	done
	if awk -F'\t' '$1 != "completed" {going = 1} END {exit !going}' <<<"$names"; then
		state=going detail="a daemon shard going"
		return 0
	fi
	state=passed
}

nightly_failed="$(gh api "repos/$GITHUB_REPOSITORY/actions/workflows/nightly.yml/runs?branch=main&status=completed&per_page=20" --jq '[.workflow_runs[] | select(.conclusion != "cancelled" and .conclusion != "skipped")][0] // empty | select(.conclusion != "success") | .html_url')" ||
	finish false "GitHub did not say whether the last nightly passed"
[ -z "$nightly_failed" ] || finish false "the last nightly failed ($nightly_failed)"

commit="$sha" attempt=1
while true; do
	[ "${#chain[@]}" -lt "$MAX_STEPS" ] || finish false "no run of every test within $MAX_STEPS commits"
	tree="$(gh api "repos/$GITHUB_REPOSITORY/git/commits/$commit" --jq .tree.sha)" && [ -n "$tree" ] || finish false "GitHub did not give the tree of $commit"
	at="$commit, tree $tree"

	main_run "$commit" || finish false "GitHub did not give the CI run of $commit"
	case "$state" in
	passed)
		chain+=("$at: CI run $url ran every test and passed")
		finish true ""
		;;
	failed) finish false "CI run $url at $commit has $detail" ;;
	esac

	status=0
	run="$("$SCRIPTS/ci-nightly-passed.sh" "$commit")" || status=$?
	case "$status" in
	0)
		chain+=("$at: nightly $run ran every test and passed")
		finish true ""
		;;
	1) ;;
	*) finish false "GitHub did not say whether a nightly passed at $commit" ;;
	esac

	status=0
	record="$("$SCRIPTS/ci-tested-tree.sh" "$tree")" || status=$?
	case "$status" in
	0)
		read -r run base <<<"$record"
		if [ "$base" = - ]; then
			chain+=("$at: pull request run $run ran every test and passed")
			finish true ""
		fi
		chain+=("$at: pull request run $run passed what its change from $base can reach")
		commit="$base"
		continue
		;;
	1) ;;
	*) finish false "the record of tree $tree could not be read" ;;
	esac

	if [ "$state" != going ]; then
		finish false "no run tested $commit${url:+; CI run $url left its tests to a pull request run with no record}"
	fi
	if [ "$commit" != "$sha" ] || [ "$attempt" -ge "$limit" ]; then
		finish false "CI run $url at $commit was still running ($detail) after $attempt checks"
	fi
	attempt=$((attempt + 1))
	sleep "$poll"
done
