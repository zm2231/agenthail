#!/usr/bin/env bash
# Usage: ci-darwin-tests.sh
# The macOS verify job's tests, run concurrently: the packages with macOS code
# paths, internal/daemon as SHARDS shards of one test binary, the dashboard
# readability guard. With FULL=true, every internal/daemon test runs, and the
# native helper tests and the macOS Textual table tests; otherwise the daemon
# tests scripts/go-darwin-packages/same/internal-daemon.txt names, which run no
# code that differs on macOS, are left out.
# With SELECT_RESULT=success, only what SELECTED names runs: the packages it
# lists, the daemon shards and guard when it lists internal/daemon, and the
# suites suite:native-helpers and suite:textual. Otherwise everything runs.
# GUARD_CACHE is where the guard keeps Chrome for Testing. TEST_TIMEOUT, such as
# 15m, must end before the job does: only then does a stuck test print its name.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
shards="${SHARDS:-3}"
: "${TEST_TIMEOUT:?}"
work="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/ci-darwin-tests.XXXXXX")"
trap 'rm -rf "$work"' EXIT

module="$(go list -m)"
if [ "${SELECT_RESULT:-}" = success ]; then
	tr ' ' '\n' <<<"${SELECTED:-}" >"$work/selected"
else
	echo "the selection did not run, so everything runs"
	echo all >"$work/selected"
fi
selected() {
	grep -qxF -e all -e "$1" "$work/selected"
}

set --
packages="$(go run ./scripts/go-darwin-packages ./... | grep -vx "$module/internal/daemon" | while read -r package; do
	if selected "$package"; then echo "$package"; fi
done | tr '\n' ' ')"
if [ -n "$packages" ]; then
	set -- "packages other than internal/daemon" "go test $packages -count=1 -timeout $TEST_TIMEOUT"
fi

if selected "$module/internal/daemon"; then
	seconds=scripts/go-test-shard/seconds/internal-daemon.tsv
	same=scripts/go-darwin-packages/same/internal-daemon.txt
	[ "${FULL:-}" != true ] || same=/dev/null
	bin="$work/daemon.test"
	go test -c -o "$bin" ./internal/daemon
	"$bin" -test.list '.*' | grep -E '^(Test|Example|Fuzz)' | { grep -vxFf "$same" || true; } | sort >"$work/listed"
	for ((shard = 0; shard < shards; shard++)); do
		go run ./scripts/go-test-shard -seconds "$seconds" -skip "$same" "$shard" "$shards" ./internal/daemon >"$work/shard-$shard"
		go run ./scripts/go-test-shard -names -seconds "$seconds" -skip "$same" "$shard" "$shards" ./internal/daemon
	done | sort >"$work/sharded"
	diff "$work/listed" "$work/sharded"
	for ((shard = 0; shard < shards; shard++)); do
		set -- "$@" "internal/daemon shard $shard" "cd internal/daemon && '$bin' -test.run \"\$(cat '$work/shard-$shard')\" -test.count=1 -test.timeout $TEST_TIMEOUT"
	done
	set -- "$@" "dashboard readability guard" \
		"cd internal/daemon && AGENTHAIL_BROWSER_GUARD=1 AGENTHAIL_BROWSER_CACHE='${GUARD_CACHE:?}' '$bin' -test.run '^TestDashboardTextIsReadableOverEveryBackground\$' -test.count=1 -test.timeout $TEST_TIMEOUT -test.v"
fi

if [ "${FULL:-}" = true ]; then
	if selected suite:native-helpers; then
		set -- "$@" "native helper tests" "scripts/test-native-helpers.sh"
	fi
	if selected suite:textual; then
		set -- "$@" "Textual table tests" "swift test --package-path native/Packages/Textual --scratch-path '$work/textual' --filter WholeWordTableTests"
	fi
fi

if [ $# -eq 0 ]; then
	echo "nothing this change can reach runs here"
	exit 0
fi
scripts/ci-concurrently.sh "$@"
