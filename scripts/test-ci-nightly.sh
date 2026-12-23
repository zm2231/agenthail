#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/agenthail-ci-nightly.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/bin"
cat >"$WORK/bin/gh" <<'SH'
#!/usr/bin/env bash
[ "$1" = api ] && [ "$3" = --jq ] || exit 2
case "$2" in
*"workflows/nightly.yml/runs?branch=main&head_sha=abc&status=success&"*) printf '%s' "$RUNS" | jq -r "$4" ;;
*/actions/runs/*/jobs*)
	id="${2#*/runs/}"
	[ -s "$WORK/jobs-${id%%/*}" ] && jq -r "$4" "$WORK/jobs-${id%%/*}"
	;;
*) exit 2 ;;
esac
SH
chmod +x "$WORK/bin/gh"

failures=0
due() {
	: >"$WORK/out"
	env PATH="$WORK/bin:$PATH" WORK="$WORK" RUNS="$4" EVENT="$3" GITHUB_REPOSITORY=owner/repo GITHUB_SHA=abc GITHUB_OUTPUT="$WORK/out" bash "$ROOT/scripts/ci-nightly-due.sh" >/dev/null 2>&1 || true
	[ "$(cat "$WORK/out")" = "due=$1" ] || {
		echo "FAIL: $2: $(cat "$WORK/out"), want due=$1"
		failures=$((failures + 1))
	}
}
jobs() {
	printf '{"jobs":[{"name":"due","conclusion":"success"},{"name":"tests / verify","conclusion":"%s"},{"name":"tests / verify-linux","conclusion":"%s"}]}' "$2" "$3" >"$WORK/jobs-$1"
}
runs() {
	local list="" id
	for id in "$@"; do list+="${list:+,}{\"id\":$id,\"html_url\":\"https://ci/$id\"}"; done
	echo "{\"workflow_runs\":[$list]}"
}
jobs 1 success success
jobs 2 success skipped
jobs 3 cancelled success
echo '{"jobs":[{"name":"due","conclusion":"success"},{"name":"tests","conclusion":"skipped"}]}' >"$WORK/jobs-4"

due false "a nightly that passed at this commit" schedule "$(runs 1)"
due true "no nightly passed at this commit" schedule "$(runs)"
due true "a nightly that skipped its tests" schedule "$(runs 4)"
due true "nightlies with a skipped or cancelled part" schedule "$(runs 2 3)"
due false "a passed nightly behind one that skipped" schedule "$(runs 4 1)"
due true "GitHub does not answer" schedule "not json"
due true "a run whose jobs cannot be read" schedule "$(runs 9)"
due true "one started by hand" workflow_dispatch "$(runs 1)"

[ "$failures" -eq 0 ] || exit 1
echo "ci-nightly ok"
