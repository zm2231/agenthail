#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

fail() {
	echo "FAIL: $*" >&2
	exit 1
}

repo="$work/repo"
mkdir -p "$repo/scripts" "$repo/.github/workflows" "$repo/bake/app" "$repo/bake/assets" "$work/bin"
cp "$ROOT/scripts/release-iphone-proof.sh" "$ROOT/scripts/app-inputs.txt" "$repo/scripts/"
cp "$ROOT/.github/workflows/iphone-app.yml" "$repo/.github/workflows/"
commit() {
	git -C "$repo" add -A
	git -C "$repo" -c user.name=t -c user.email=t@example.test commit -qm "$1"
	git -C "$repo" rev-parse HEAD
}
cat >"$repo/scripts/ci-tested-tree.sh" <<'SH'
#!/usr/bin/env bash
[ "$1" = "$TREE" ] && [ -n "$TREE_TEST" ] || exit 1
echo "https://example.test/3 -"
SH
chmod +x "$repo/scripts/ci-tested-tree.sh"
git -C "$repo" init -q -b main
echo a >"$repo/bake/app/main.rs"
app="$(commit app)"
echo docs >"$repo/README.md"
docs="$(commit docs)"

cat >"$work/bin/gh" <<'SH'
#!/usr/bin/env bash
[ "$1" = api ] && [ "$3" = --jq ] || { echo "unexpected gh $*" >&2; exit 1; }
echo "$2" >>"$CALLS"
run() { jq -n --arg status "$2" --argjson id "$1" '{workflow_runs: [{id: $id, status: $status, html_url: "https://example.test/\($id)"}]}'; }
jobs() {
	local entry
	for entry in "$@"; do
		jq -n --arg name "${entry%%=*}" --arg state "${entry#*=}" '($state | split("/")) as $s | {name: $name, status: $s[0], conclusion: $s[1]}'
	done | jq -s '{jobs: .}'
}
turn() {
	local n
	local -a list
	n="$(grep -c "$2" "$CALLS")"
	read -ra list <<<"$1"
	if [ "$n" -gt "${#list[@]}" ]; then n="${#list[@]}"; fi
	echo "${list[n - 1]}"
}
body='{"workflow_runs":[]}'
case "$2" in
*"workflows/ci.yml/runs?head_sha=$CI_SHA&event=push&branch=main&"*) [ -z "$TEST" ] || body="$(run 1 completed)" ;;
*"workflows/iphone-app.yml/runs?head_sha=$APP_SHA&event=push&branch=main&"*)
	[ "$PHONE" != error ] || exit 1
	[ -z "$PHONE" ] || body="$(run 2 "$APP_RUN")"
	;;
*"/runs?head_sha="*) ;;
*"actions/runs/1/jobs"*) body="$(jobs "app-test=$TEST")" ;;
*"actions/runs/3/jobs"*) body="$(jobs "app-test=$TREE_TEST")" ;;
*"actions/runs/2/jobs"*)
	if [ "$PHONE" = unbuilt ]; then
		body="$(jobs "launch=completed/skipped")"
	else
		body="$(jobs "launch (iPhone)=$(turn "$PHONE" runs/2/jobs)" "launch (iPad)=$PAD")"
	fi
	;;
*) echo "unexpected gh $*" >&2; exit 1 ;;
esac
jq -r "$4" <<<"$body"
SH
chmod +x "$work/bin/gh"

pass=completed/success
find_proof() {
	: >"$work/output"
	: >"$work/calls"
	PATH="$work/bin:$PATH" CALLS="$work/calls" GITHUB_REPOSITORY=owner/repo GITHUB_OUTPUT="$work/output" GITHUB_STEP_SUMMARY="$work/summary" \
		CI_SHA="${CI_SHA-$app}" APP_SHA="${APP_SHA-$app}" APP_RUN="${APP_RUN-completed}" \
		TEST="${TEST-$pass}" PHONE="${PHONE-$pass}" PAD="${PAD-$pass}" \
		TREE="$(git -C "$repo" rev-parse "${CI_SHA-$app}^{tree}")" TREE_TEST="${TREE_TEST-}" POLL_SECONDS=0 POLL_LIMIT=4 \
		"$repo/scripts/release-iphone-proof.sh" find "$1" >"$work/log" 2>&1 || fail "find failed instead of leaving the check to the release: $(cat "$work/log")"
}
expect() {
	[ "$(cat "$work/output")" = "tested=$2"$'\n'"launched=$3" ] || fail "$1: $(cat "$work/output" "$work/log")"
}

find_proof "$docs"
expect "a docs commit is covered by the tests and launches of the last app change" true true
grep -q "https://example.test/2" "$work/log" || fail "the run that opened the app is not named: $(cat "$work/log")"

for state in completed/failure completed/cancelled completed/skipped; do
	PAD="$state" find_proof "$docs"
	expect "an iPad launch that ended $state proves nothing" true false
	TEST="$state" find_proof "$docs"
	expect "app tests that ended $state prove nothing" false true
done

TEST=completed/skipped TREE_TEST="$pass" find_proof "$docs"
expect "tests main skipped are proven by the pull request run on the same code" true true
grep -q "https://example.test/3" "$work/log" || fail "the pull request run that tested the app is not named: $(cat "$work/log")"
for state in completed/skipped completed/failure; do
	TEST=completed/skipped TREE_TEST="$state" find_proof "$docs"
	expect "a pull request run whose app tests ended $state proves nothing" false true
done
TEST=completed/failure TREE_TEST="$pass" find_proof "$docs"
expect "tests that failed on main are not excused by a pull request run" false true

PHONE='' find_proof "$docs"
expect "a missing iPhone run leaves the launches to the release" true false
TEST='' find_proof "$docs"
expect "a missing CI run leaves the tests to the release" false true
PHONE=unbuilt find_proof "$docs"
expect "a run whose simulator build failed never opened the app" true false
PHONE=error find_proof "$docs"
expect "an API error leaves the launches to the release" true false

APP_RUN=in_progress PHONE="queued in_progress $pass" find_proof "$docs"
expect "a run still going is waited for" true true
APP_RUN=in_progress PHONE=in_progress find_proof "$docs"
expect "the wait ends and leaves the launches to the release" true false
grep -q "the wait ran out" "$work/log" || fail "the timeout is not explained: $(cat "$work/log")"

echo b >"$repo/bake/app/main.rs"
newer="$(commit newer)"
find_proof "$newer"
expect "runs of an older app do not cover a newer one" false false
CI_SHA="$newer" APP_SHA="$newer" find_proof "$newer"
expect "runs of the newest app cover it" true true

echo c >"$repo/bake/assets/icon"
asset="$(commit asset)"
CI_SHA="$newer" APP_SHA="$asset" find_proof "$asset"
expect "each check is looked up at the last change to its own inputs" true true

allowed() {
	: >"$work/output"
	GITHUB_OUTPUT="$work/output" GITHUB_STEP_SUMMARY="$work/summary" TESTED="$1" TESTS="$2" LAUNCHED="$3" LAUNCHES="$4" \
		"$repo/scripts/release-iphone-proof.sh" require >"$work/log" 2>&1 && [ "$(cat "$work/output")" = checked=true ]
}
allowed true skipped true skipped || fail "an app proven on main is refused: $(cat "$work/log")"
allowed false success true skipped || fail "tests the release passed are refused: $(cat "$work/log")"
allowed true skipped false success || fail "launches the release passed are refused: $(cat "$work/log")"
allowed "" success "" success || fail "a release that made every check itself is refused: $(cat "$work/log")"
for bad in skipped failure cancelled ""; do
	if allowed false "$bad" true skipped; then fail "tests that ended '$bad' let the upload through"; fi
	if allowed true skipped "" "$bad"; then fail "launches that ended '$bad' let the upload through"; fi
	[ ! -s "$work/output" ] || fail "launches that ended '$bad' were recorded as checked"
done

app="$ROOT/.github/workflows/iphone-app.yml" release="$ROOT/.github/workflows/release.yml"
yq -o=json . "$app" >"$work/app.json"
yq -o=json . "$release" >"$work/release.json"
of_release() { jq -er "$1" "$work/release.json"; }
[ "$(of_release '.jobs["iphone-app"].uses')" = ./.github/workflows/iphone-app.yml ] || fail "the release does not call the iPhone app workflow"
[ "$(of_release '.jobs["iphone-app"].secrets')" = inherit ] || fail "the release does not pass its secrets to the iPhone app workflow"
missing="$(jq -r --slurpfile release "$work/release.json" '.on.workflow_call.inputs | to_entries[] | select(.value.required) | .key | select($release[0].jobs["iphone-app"].with[.] == null)' "$work/app.json")"
[ -z "$missing" ] || fail "the release calls the iPhone app workflow without $missing"
refused="$(jq -r --slurpfile release "$work/release.json" '
	{none: 0, read: 1, write: 2} as $level
	| $release[0].jobs["iphone-app"].permissions as $granted
	| .permissions as $default
	| .jobs | to_entries[] | .key as $job | (.value.permissions // $default) | to_entries[]
	| select($level[.value] > $level[$granted[.key] // "none"]) | "\($job) needs \(.key): \(.value)"' "$work/app.json")"
[ -z "$refused" ] || fail "GitHub refuses to start a release that grants the iPhone app workflow too little: $refused"
jq -e '.on.workflow_call.outputs | has("checked")' "$work/app.json" >/dev/null || fail "the iPhone app workflow does not say whether the app was checked"
of_release '.jobs.testflight.if' | grep -qF "needs.iphone-app.outputs.checked == 'true'" ||
	fail "the TestFlight upload does not require the app's checks"
ipa="$(of_release '.jobs.testflight.steps[] | select((.uses // "") | startswith("actions/download-artifact@")) | .with.name')"
jq -e --arg name "$ipa" 'any(.jobs.archive.steps[]; ((.uses // "") | startswith("actions/upload-artifact@")) and .with.name == $name)' "$work/app.json" >/dev/null ||
	fail "the TestFlight upload downloads $ipa, which the iPhone app workflow does not make"

echo "release iPhone proof tests passed"
