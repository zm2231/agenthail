#!/usr/bin/env bash
# Usage: ci-daemon-race.sh <job>
# Runs one of JOBS jobs of internal/daemon's race tests: PROCESSES shards of
# JOBS x PROCESSES, at once, from one race test binary. CI and the release
# both call it, so they split the package the same way. Job 0 first fails if
# the shards together miss any test the binary lists.
set -euo pipefail

JOBS=4
# The tests run one at a time and mostly wait, so two processes share a runner.
PROCESSES=2
# Below every caller's job timeout, so a hung test fails with the stacks of
# its goroutines instead of the runner killing the job.
TEST_TIMEOUT=15m

job="${1:-}"
if ! [[ "$job" =~ ^[0-9]+$ ]] || [ "$job" -ge "$JOBS" ]; then
	echo "usage: $0 <job>, a job from 0 to $((JOBS - 1))" >&2
	exit 2
fi

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
work="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/ci-daemon-race.XXXXXX")"
trap 'rm -rf "$work"' EXIT

seconds=scripts/go-test-shard/seconds/internal-daemon-race.tsv
shards=$((JOBS * PROCESSES))
bin="$work/daemon.test"
# No workflow race-instruments sqlite's generated C; plain go test -race does.
go test -c -o "$bin" ./internal/daemon -race -gcflags='modernc.org/...=-d=checkptr=0 -race=false'

if [ "$job" -eq 0 ]; then
	"$bin" -test.list '.*' | grep -E '^(Test|Example|Fuzz)' | sort >"$work/listed"
	for ((shard = 0; shard < shards; shard++)); do
		go run ./scripts/go-test-shard -names -seconds "$seconds" "$shard" "$shards" ./internal/daemon -race
	done | sort >"$work/sharded"
	diff "$work/listed" "$work/sharded"
fi

set --
for ((part = 0; part < PROCESSES; part++)); do
	shard=$((job * PROCESSES + part))
	go run ./scripts/go-test-shard -seconds "$seconds" "$shard" "$shards" ./internal/daemon -race >"$work/shard-$shard"
	set -- "$@" "internal/daemon shard $shard of $shards" "cd internal/daemon && '$bin' -test.run \"\$(cat '$work/shard-$shard')\" -test.count=1 -test.timeout $TEST_TIMEOUT"
done
scripts/ci-concurrently.sh "$@"
