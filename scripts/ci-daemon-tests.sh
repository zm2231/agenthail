#!/usr/bin/env bash
# Usage: ci-daemon-tests.sh <job> <jobs>
# Runs one of <jobs> jobs of internal/daemon's tests: PROCESSES shards of
# <jobs> x PROCESSES, at once, from one test binary, in race mode with
# RACE=true. CI and the release both call it, so they split the package the
# same way. Job 0 first fails if the shards together miss any test the binary
# lists.
set -euo pipefail

# The tests run one at a time and mostly wait, so two processes share a runner.
PROCESSES=2
# Below every caller's job timeout, so a hung test fails with the stacks of
# its goroutines instead of the runner killing the job.
TEST_TIMEOUT=15m

job="${1:-}" jobs="${2:-}"
if ! [[ "$job" =~ ^[0-9]+$ && "$jobs" =~ ^[1-9][0-9]*$ ]] || [ "$job" -ge "$jobs" ]; then
	echo "usage: $0 <job> <jobs>, a job from 0 to <jobs> - 1" >&2
	exit 2
fi

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
work="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/ci-daemon-tests.XXXXXX")"
trap 'rm -rf "$work"' EXIT

shards=$((jobs * PROCESSES))
bin="$work/daemon.test"
if [ "${RACE:-}" = true ]; then
	seconds=scripts/go-test-shard/seconds/internal-daemon-race.tsv
	# No workflow race-instruments sqlite's generated C; plain go test -race does.
	set -- -race -gcflags='modernc.org/...=-d=checkptr=0 -race=false'
else
	seconds=scripts/go-test-shard/seconds/internal-daemon.tsv
	set --
fi
go test -c -o "$bin" ./internal/daemon "$@"

if [ "$job" -eq 0 ]; then
	"$bin" -test.list '.*' | grep -E '^(Test|Example|Fuzz)' | sort >"$work/listed"
	for ((shard = 0; shard < shards; shard++)); do
		go run ./scripts/go-test-shard -names -seconds "$seconds" "$shard" "$shards" ./internal/daemon ${1+"$1"}
	done | sort >"$work/sharded"
	diff "$work/listed" "$work/sharded"
fi

run=()
for ((part = 0; part < PROCESSES; part++)); do
	shard=$((job * PROCESSES + part))
	go run ./scripts/go-test-shard -seconds "$seconds" "$shard" "$shards" ./internal/daemon ${1+"$1"} >"$work/shard-$shard"
	run+=("internal/daemon shard $shard of $shards" "cd internal/daemon && '$bin' -test.run \"\$(cat '$work/shard-$shard')\" -test.count=1 -test.timeout $TEST_TIMEOUT")
done
scripts/ci-concurrently.sh "${run[@]}"
