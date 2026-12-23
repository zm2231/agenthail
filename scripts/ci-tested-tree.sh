#!/usr/bin/env bash
# Usage: ci-tested-tree.sh <tree sha>
# Prints "<run url> <base>" for a pull request's CI run that passed on exactly
# this tree, from the record scripts/ci-tested-record.sh left. The base is the
# commit its Go tests were selected against, or "-" when every test ran.
# Exits 1 when there is none, and 2 when GitHub can't be asked or a record
# can't be read.
# Needs GH_TOKEN and GITHUB_REPOSITORY.
set -euo pipefail

tree="${1:?usage: $0 <tree sha>}"
work="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/ci-tested-tree.XXXXXX")"
trap 'rm -f "$work/record.zip"; rmdir "$work"' EXIT

records="$(gh api "repos/$GITHUB_REPOSITORY/actions/artifacts?name=tested-$tree&per_page=100" --jq '.artifacts[] | select(.expired == false) | "\(.id) \(.workflow_run.id)"')" || exit 2
while read -r id run; do
	[ -n "$id" ] || continue
	url="$(gh api "repos/$GITHUB_REPOSITORY/actions/runs/$run" --jq '. as $run | select(.event == "pull_request" and .status == "completed" and .conclusion == "success" and (.path | split("@")[0]) == ".github/workflows/ci.yml" and .head_repository.id == .repository.id) | $run.html_url')" || exit 2
	[ -n "$url" ] || continue
	gh api "repos/$GITHUB_REPOSITORY/actions/artifacts/$id/zip" >"$work/record.zip" || exit 2
	base="$(unzip -p "$work/record.zip" tested.json | jq -er --arg tree "$tree" 'select(.tree == $tree and (.base == "" or (.base | test("^[0-9a-f]{40}$")))) | if .base == "" then "-" else .base end')" || exit 2
	echo "$url $base"
	exit 0
done <<<"$records"
exit 1
