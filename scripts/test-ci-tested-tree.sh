#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/agenthail-tested-tree.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/bin" "$WORK/repo"

failures=0
fail() {
	echo "FAIL: $*"
	failures=$((failures + 1))
}

BASE=1111111111111111111111111111111111111111
repo() { git -C "$WORK/repo" -c user.name=t -c user.email=t@t "$@"; }
repo init -q -b main
repo commit -q --allow-empty -m base
repo checkout -q -b feature
echo change >"$WORK/repo/file"
repo add file
repo commit -q -m change
merged="$(repo rev-parse HEAD)"
repo checkout -q main
repo merge -q --no-ff -m merge feature
tree="$(repo rev-parse 'HEAD^{tree}')"

# needs [<jq change>]: a run of a Go pull request that passed, with the change applied.
needs() {
	jq -c "${1:-.}" <<<"{\"gate\":{\"result\":\"success\",\"outputs\":{\"package\":\"false\",\"app\":\"false\"}},\"select\":{\"result\":\"success\",\"outputs\":{\"go\":\"true\",\"base\":\"$BASE\"}},\"verify\":{\"result\":\"success\"},\"verify-linux\":{\"result\":\"success\"},\"app-test\":{\"result\":\"skipped\"},\"app-build\":{\"result\":\"skipped\"},\"package\":{\"result\":\"skipped\"}}"
}
record() {
	: >"$WORK/output"
	rm -f "$WORK/repo/tested.json"
	(cd "$WORK/repo" && GITHUB_OUTPUT="$WORK/output" bash "$ROOT/scripts/ci-tested-record.sh" "$1" >/dev/null) || fail "$2: the script failed"
}
records() {
	record "$(needs "$2")" "$1"
	[ "$(cat "$WORK/output")" = "name=tested-$tree" ] || fail "$1: output '$(cat "$WORK/output")', want the tree's record"
	[ "$(jq -r '"\(.tree) \(.base)"' "$WORK/repo/tested.json" 2>/dev/null)" = "$tree ${3-$BASE}" ] || fail "$1: recorded $(cat "$WORK/repo/tested.json" 2>&1)"
}
refuses() {
	record "$(needs "$2")" "$1"
	[ ! -s "$WORK/output" ] && [ ! -e "$WORK/repo/tested.json" ] || fail "$1: wrote a record"
}

records "a Go change whose jobs passed" .
records "a run that selected every test" '.select.outputs.base = "-"' -
records "an app-only change that skips the Go jobs by choice" '.select.outputs.go = "false" | .verify.result = "skipped" | .gate.outputs.app = "true" | .["app-test"].result = "success" | .["app-build"].result = "success"'
records "a packaging change whose package stands in for the app build" '.gate.outputs.app = "true" | .gate.outputs.package = "true" | .["app-test"].result = "success" | .package.result = "success"'
for job in gate select verify verify-linux; do
	for result in failure cancelled skipped; do
		refuses "$job $result" ".[\"$job\"].result = \"$result\""
	done
done
for job in app-test app-build package; do
	for result in failure cancelled; do
		refuses "$job $result though nothing asked for it" ".[\"$job\"].result = \"$result\""
		refuses "$job $result" ".gate.outputs.app = \"true\" | .[\"app-test\"].result = \"success\" | .[\"app-build\"].result = \"success\" | .[\"$job\"].result = \"$result\""
	done
done
refuses "app jobs skipped because their gate said nothing" '.gate.outputs = {}'
refuses "app-test skipped although the app changed" '.gate.outputs.app = "true" | .["app-build"].result = "success"'
refuses "app-build skipped although the app changed" '.gate.outputs.app = "true" | .["app-test"].result = "success"'
refuses "package skipped although packaging changed" '.gate.outputs.package = "true"'
refuses "a selection that names no base" 'del(.select.outputs.base)'
refuses "a selection whose base is empty" '.select.outputs.base = ""'

cat >"$WORK/bin/gh" <<'SH'
#!/usr/bin/env bash
[ "$1" = api ] || exit 2
echo "$2" >>"$WORK/calls"
case "$2" in
*"/actions/artifacts?name=tested-$TREE&"*) file=artifacts ;;
*/actions/artifacts/5/zip) cat "$WORK/zip"; exit ;;
*/actions/runs/7) file=run ;;
*"/workflows/ci.yml/runs?head_sha=$MERGED&event=pull_request&"*) file=going ;;
*) exit 2 ;;
esac
polls="$(grep -c 'artifacts?name' "$WORK/calls")"
[ ! -f "$WORK/$file.$polls" ] || file="$file.$polls"
[ -f "$WORK/$file" ] || exit 1
jq -r "$4" "$WORK/$file"
SH
chmod +x "$WORK/bin/gh"

run() {
	jq -n "{html_url:\"https://ci/7\",event:\"pull_request\",status:\"completed\",conclusion:\"success\",path:\".github/workflows/ci.yml\",repository:{id:1},head_repository:{id:1}} | ${1:-.}"
}
zipped() {
	python3 -I -c 'import sys, zipfile; zipfile.ZipFile(sys.argv[1], "w").writestr("tested.json", sys.argv[2])' "$WORK/zip" "$1"
}
found='{"artifacts":[{"id":5,"expired":false,"workflow_run":{"id":7}}]}'
none='{"artifacts":[]}'
# answers <artifacts> <run> <merged run's status>: what GitHub says from now on.
answers() {
	rm -f "$WORK"/artifacts* "$WORK"/run* "$WORK"/going* "$WORK/calls"
	echo "$1" >"$WORK/artifacts"
	echo "$2" >"$WORK/run"
	echo "{\"workflow_runs\":[{\"status\":\"${3:-completed}\"}]}" >"$WORK/going"
	zipped "{\"tree\":\"$tree\",\"base\":\"$BASE\"}"
}
stubbed() {
	(cd "$WORK/repo" && env PATH="$WORK/bin:$PATH" WORK="$WORK" TREE="$tree" MERGED="$merged" GITHUB_REPOSITORY=owner/repo GITHUB_OUTPUT="$WORK/output" POLL_SECONDS=0 POLL_LIMIT=4 "$@" 2>/dev/null)
}
lookup() {
	local got status=0
	got="$(stubbed bash "$ROOT/scripts/ci-tested-tree.sh" "$tree")" || status=$?
	[ "$status:$got" = "$2" ] || fail "$1: '$status:$got', want '$2'"
}

answers "$found" "$(run)"
lookup "a passed pull request run" "0:https://ci/7 $BASE"
zipped "{\"tree\":\"$tree\",\"base\":\"-\"}"
lookup "a run that selected every test" "0:https://ci/7 -"
zipped "{\"tree\":\"$merged\",\"base\":\"$BASE\"}"
lookup "a record of another tree" "2:"
echo broken >"$WORK/zip"
lookup "a record that cannot be read" "2:"
answers "$none" "$(run)"
lookup "no record" "1:"
answers '{"artifacts":[{"id":5,"expired":true,"workflow_run":{"id":7}}]}' "$(run)"
lookup "an expired record" "1:"
answers "$found" "$(run)"
rm "$WORK/artifacts"
lookup "GitHub does not answer" "2:"
for change in '.conclusion = "failure"' '.conclusion = "cancelled"' '.status = "in_progress" | .conclusion = null' \
	'.event = "push"' '.path = ".github/workflows/other.yml"' '.head_repository.id = 2'; do
	answers "$found" "$(run "$change")"
	lookup "a run with $change" "1:"
done

main() {
	: >"$WORK/output"
	stubbed bash "$ROOT/scripts/ci-main-tested.sh" >/dev/null || fail "$1: the script failed"
	[ "$(cat "$WORK/output")" = "tested=$2" ] || fail "$1: $(cat "$WORK/output"), want tested=$2"
	[ "$(grep -c 'artifacts?name' "$WORK/calls")" = "$3" ] || fail "$1: looked $(grep -c 'artifacts?name' "$WORK/calls") times, want $3"
}
answers "$found" "$(run)"
main "a tree a pull request tested" true 1
answers "$none" "$(run)"
main "a tree no run tested" false 1
answers "$none" "$(run)" in_progress
main "a pull request run that outlasts the wait" false 4
answers "$none" "$(run)" in_progress
echo "$found" >"$WORK/artifacts.3"
main "a pull request run that passes during the wait" true 3
answers "$none" "$(run)" in_progress
rm "$WORK/going"
main "GitHub does not say whether the run is going" false 1
rm "$WORK/artifacts" "$WORK/calls"
main "GitHub does not list the records" false 1

[ "$failures" -eq 0 ] || exit 1
echo "ci-tested-tree ok"
