#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin"

fail() {
	echo "FAIL: $*" >&2
	exit 1
}

# commit() names a commit by one hex digit, and its tree by the same digit.
commit() { printf "%.0s$1" {1..40}; }
A="$(commit a)" B="$(commit b)" C="$(commit c)"

# The stub answers from $STATE: push-<commit>, jobs-<run>, tested-<commit> (the base its record names, or a word for a broken one),
# nightly-<commit> and nightlies. A push-<commit>.<n> or jobs-<run>.<n> file answers from the nth time on.
cat >"$work/bin/gh" <<'SH'
#!/usr/bin/env bash
[ "$1" = api ] || { echo "unexpected gh $*" >&2; exit 1; }
path="$2" filter="."
[ "${3:-}" != --jq ] || filter="$4"
echo "$path" >>"$STATE/calls"
value() { sed -E "s/.*$1.*/\\1/" <<<"$path"; }
polls="$(grep -c 'event=push' "$STATE/calls")"
latest() {
	local n
	for ((n = polls; n > 0; n--)); do
		if [ -f "$STATE/$1.$n" ]; then cat "$STATE/$1.$n"; return; fi
	done
	cat "$STATE/$1" 2>/dev/null || echo "$2"
}
[ ! -f "$STATE/down" ] || [[ "$path" != *$(cat "$STATE/down")* ]] || exit 1
case "$path" in
*/git/commits/*) body="{\"tree\":{\"sha\":\"tree-${path##*/}\"}}" ;;
*"workflows/ci.yml/runs?head_sha="*"&event=push&branch=main&"*)
	body="$(latest "push-$(value 'head_sha=([^&]*)')" '{"workflow_runs":[]}')" ;;
*"workflows/nightly.yml/runs?branch=main&status=completed&"*) body="$(latest nightlies '{"workflow_runs":[]}')" ;;
*"workflows/nightly.yml/runs?branch=main&head_sha="*) body="$(latest "nightly-$(value 'head_sha=([^&]*)')" '{"workflow_runs":[]}')" ;;
*"/actions/artifacts?name=tested-tree-"*)
	sha="$(value 'tested-tree-([^&]*)')"
	body='{"artifacts":[]}'
	[ ! -f "$STATE/tested-$sha" ] || body="{\"artifacts\":[{\"id\":\"$sha\",\"expired\":false,\"workflow_run\":{\"id\":\"pr-$sha\"}}]}" ;;
*/actions/artifacts/*/zip)
	sha="$(value 'artifacts\/([^/]*)')"
	base="$(cat "$STATE/tested-$sha")"
	[ "$base" != all ] || base=""
	python3 -I -c 'import sys, zipfile; zipfile.ZipFile(sys.argv[1], "w").writestr("tested.json", sys.argv[2])' "$STATE/zip" "{\"tree\":\"tree-$sha\",\"base\":\"$base\"}"
	cat "$STATE/zip"
	exit ;;
*/actions/runs/*/jobs*) body="$(latest "jobs-$(value 'runs\/([^/]*)')" '{"jobs":[]}')" ;;
*/actions/runs/pr-*) body="{\"html_url\":\"https://ci/${path##*/}\",\"event\":\"pull_request\",\"status\":\"completed\",\"conclusion\":\"success\",\"path\":\".github/workflows/ci.yml\",\"repository\":{\"id\":1},\"head_repository\":{\"id\":1}}" ;;
*) echo "unexpected gh $*" >&2; exit 1 ;;
esac
jq -r "$filter" <<<"$body"
SH
chmod +x "$work/bin/gh"

jobs() {
	local out="" name conclusion
	while [ $# -gt 0 ]; do
		name="$1" conclusion="$2"
		shift 2
		if [ "$conclusion" = running ]; then
			out="$out${out:+,}{\"name\":\"$name\",\"status\":\"in_progress\",\"conclusion\":null}"
		else
			out="$out${out:+,}{\"name\":\"$name\",\"status\":\"completed\",\"conclusion\":\"$conclusion\"}"
		fi
	done
	echo "{\"jobs\":[$out]}"
}
passing() {
	jobs gate success verify success verify-linux-rest success \
		"verify-linux-daemon (0)" success "verify-linux-daemon (1)" success verify-linux success package "${1:-success}"
}
building() {
	jobs gate success verify success verify-linux-rest success \
		"verify-linux-daemon (0)" success "verify-linux-daemon (1)" running verify-linux running package running
}
skipping() {
	jobs tested-tree success gate success verify skipped verify-linux-rest skipped verify-linux-daemon skipped verify-linux success package skipped
}

# pushed <commit> <jobs json> [status] [from nth look]
pushed() {
	echo "{\"workflow_runs\":[{\"id\":\"main-$1\",\"status\":\"${3:-completed}\",\"html_url\":\"https://ci/main-$1\"}]}" >"$state/push-$1${4:+.$4}"
	echo "$2" >"$state/jobs-main-$1${4:+.$4}"
}
nightly() {
	echo "{\"workflow_runs\":[{\"id\":\"night-$1\",\"html_url\":\"https://ci/night-$1\"}]}" >"$state/nightly-$1"
	jobs due success "tests / verify" "$2" "tests / verify-linux" "$2" >"$state/jobs-night-$1"
}
state="$work/state"
cases=0
start() {
	cases=$((cases + 1))
	state="$work/state-$cases"
	mkdir "$state"
}
expect() {
	local want="$1" reason="$2" name="$3" polls="${4:-}"
	: >"$work/output"
	: >"$work/summary"
	PATH="$work/bin:$PATH" STATE="$state" GITHUB_REPOSITORY=owner/repo GITHUB_OUTPUT="$work/output" GITHUB_STEP_SUMMARY="$work/summary" POLL_SECONDS=0 POLL_LIMIT=5 MAX_STEPS="${MAX_STEPS:-60}" \
		"$ROOT/scripts/release-source-proof.sh" "$A" >/dev/null 2>&1 || fail "$name: the script failed"
	[ "$(sed -n 's/^proven=//p' "$work/output")" = "$want" ] || fail "$name: want proven=$want: $(cat "$work/output" "$work/summary")"
	grep -q "^reason=.*$reason" "$work/output" || fail "$name: $(cat "$work/output") lacks '$reason'"
	[ -z "$polls" ] || [ "$(grep -c 'event=push' "$state/calls")" = "$polls" ] || fail "$name: looked at $(grep -c 'event=push' "$state/calls") runs, want $polls"
}
shows() { grep -qF -- "$1" "$work/summary" || fail "$2: the summary lacks '$1': $(cat "$work/summary")"; }

start && pushed "$A" "$(passing)"
expect true "" "main ran every test"
shows "- $A, tree tree-$A: CI run https://ci/main-$A ran every test and passed" "main ran every test"

start && pushed "$A" "$(passing failure)"
expect true "" "a failed job outside the required set does not count"

start && expect false "no run tested $A" "no run at all"

start && pushed "$A" "$(jobs verify cancelled verify-linux-rest cancelled verify-linux cancelled)"
expect false "verify cancelled" "a cancelled run"

start && pushed "$A" "$(jobs verify success verify-linux-rest success "verify-linux-daemon (0)" success "verify-linux-daemon (1)" failure verify-linux success)"
expect false "verify-linux-daemon (1) failure" "a failed shard"

start && pushed "$A" "$(jobs verify success verify-linux-rest success verify-linux success)"
expect false "verify-linux-daemon missing" "no shards"

start && pushed "$A" "$(jobs verify success "verify-linux-daemon (0)" success verify-linux success)"
expect false "verify-linux-rest missing" "a missing job"

start && pushed "$A" "$(passing)" in_progress
expect true "" "a run still going is not waited for once its required jobs passed" 1

start && pushed "$A" "$(jobs verify failure verify-linux-rest running verify-linux running)" in_progress
expect false "verify failure" "a required job that fails while the run goes on" 1

start && pushed "$A" "$(building)" in_progress && pushed "$A" "$(passing)" completed 3
expect true "" "required jobs still running are waited for" 3

start && pushed "$A" "$(building)" in_progress
expect false "still running" "required jobs that outlast the wait" 5

start && pushed "$A" "$(skipping)"
expect false "left its tests to a pull request run with no record" "a skipped main run with no record"

start && pushed "$A" "$(skipping)" && echo all >"$state/tested-$A"
expect true "" "a pull request run that ran every test"

start && pushed "$A" "$(skipping)" && echo "$B" >"$state/tested-$A"
expect false "no run tested $B" "a selection whose base nothing tested"
shows "- $A, tree tree-$A: pull request run https://ci/pr-$A passed what its change from $B can reach" "a broken chain"

start && pushed "$A" "$(skipping)" && echo "$B" >"$state/tested-$A" && pushed "$B" "$(skipping)" && echo "$C" >"$state/tested-$B" && pushed "$C" "$(passing)"
expect true "" "selections back to a full main run"
shows "- $A, tree tree-$A: pull request run https://ci/pr-$A" "a whole chain"
shows "- $B, tree tree-$B: pull request run https://ci/pr-$B" "a whole chain"
shows "- $C, tree tree-$C: CI run https://ci/main-$C ran every test and passed" "a whole chain"
MAX_STEPS=2 expect false "within 2 commits" "a chain longer than the cap"

start && echo "$B" >"$state/tested-$A" && pushed "$B" "$(jobs verify failure verify-linux success)"
expect false "verify failure" "a base main failed on"

start && echo "$B" >"$state/tested-$A" && pushed "$B" "$(building)" in_progress
expect false "still running" "a base main is still testing"

start && echo "$B" >"$state/tested-$A" && nightly "$B" success
expect true "" "a base a nightly passed on"
shows "- $B, tree tree-$B: nightly https://ci/night-$B ran every test and passed" "a nightly"

start && echo "$B" >"$state/tested-$A" && nightly "$B" skipped
expect false "no run tested $B" "a nightly that skipped its tests"

start && pushed "$A" "$(passing)" && echo '{"workflow_runs":[{"conclusion":"cancelled","html_url":"https://ci/n3"},{"conclusion":"failure","html_url":"https://ci/n2"},{"conclusion":"success","html_url":"https://ci/n1"}]}' >"$state/nightlies"
expect false "the last nightly failed (https://ci/n2)" "a failing nightly"

start && pushed "$A" "$(passing)" && echo '{"workflow_runs":[{"conclusion":"success","html_url":"https://ci/n2"},{"conclusion":"failure","html_url":"https://ci/n1"}]}' >"$state/nightlies"
expect true "" "a nightly that passes again"

start && echo not-a-commit >"$state/tested-$A"
expect false "could not be read" "a record with no usable base"

for call in "status=completed" "/git/commits/" "event=push" "/jobs" "nightly.yml/runs?branch=main&head_sha" "artifacts?name" "/zip" "runs/pr-"; do
	start && pushed "$A" "$(skipping)" && echo all >"$state/tested-$A" && echo "$call" >"$state/down"
	expect false "GitHub did not\|could not be read" "GitHub failing on $call"
done

echo "release source proof tests passed"
