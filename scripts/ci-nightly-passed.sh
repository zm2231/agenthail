#!/usr/bin/env bash
# Usage: ci-nightly-passed.sh <commit sha>
# Prints the URL of a nightly run on main that tested the commit and passed.
# Exits 1 when there is none, and 2 when GitHub can't be asked. A nightly that
# had nothing to do also ends in success, so a run counts only when its macOS
# and Linux tests each passed in it.
# Needs GH_TOKEN and GITHUB_REPOSITORY.
set -euo pipefail

sha="${1:?usage: $0 <commit sha>}"
runs="$(gh api "repos/$GITHUB_REPOSITORY/actions/workflows/nightly.yml/runs?branch=main&head_sha=$sha&status=success&per_page=100" --jq '.workflow_runs[] | "\(.id) \(.html_url)"')" || exit 2
while read -r id url; do
	[ -n "$id" ] || continue
	passed="$(gh api "repos/$GITHUB_REPOSITORY/actions/runs/$id/jobs?per_page=100" --jq '[.jobs[] | select((.name == "tests / verify" or .name == "tests / verify-linux") and .conclusion == "success") | .name] | unique | length')" || exit 2
	if [ "$passed" = 2 ]; then
		echo "$url"
		exit 0
	fi
done <<<"$runs"
exit 1
