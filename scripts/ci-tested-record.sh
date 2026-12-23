#!/usr/bin/env bash
# Usage: ci-tested-record.sh '<toJSON(needs)>'
# Writes tested.json and the artifact name tested-<tree> for the tree this run
# tested, when every job the run asked for passed. A job may be skipped only
# when gate or select chose to skip it; any other skip, a cancel or a failure
# writes nothing. The record's base is the commit the Go tests were selected
# against, or "-" when every test ran.
# Needs GITHUB_OUTPUT.
set -euo pipefail

needs="${1:?usage: $0 '<toJSON(needs)>'}"
echo "needed jobs: $(jq -c 'map_values(.result)' <<<"$needs")"
if ! jq -e '
	def passed($job): .[$job].result == "success";
	def off($job; $chosen): .[$job].result == "skipped" and $chosen;
	passed("gate") and passed("select") and passed("verify-linux")
	and (.gate.outputs as $gate | .select.outputs as $select |
		(passed("verify") or off("verify"; $select.go == "false"))
		and (passed("package") or off("package"; $gate.package == "false"))
		and (passed("app-test") or off("app-test"; $gate.app == "false"))
		and (passed("app-build") or off("app-build"; $gate.app == "false" or $gate.package == "true"))
		and ($select.base // "" | test("^(-|[0-9a-f]{40})$")))' <<<"$needs" >/dev/null; then
	echo "not every job this run asked for passed; nothing recorded"
	exit 0
fi
tree="$(git rev-parse "HEAD^{tree}")"
jq -n --arg tree "$tree" --arg commit "$(git rev-parse HEAD)" --argjson needs "$needs" \
	'{tree: $tree, commit: $commit, base: $needs.select.outputs.base}' >tested.json
echo "name=tested-$tree" >>"$GITHUB_OUTPUT"
echo "recorded $(jq -c . tested.json)"
