#!/usr/bin/env bash
# Usage: go-test-all.sh [shards]
# Runs every Go package's tests at once: the packages other than
# internal/daemon in one go test, and internal/daemon as <shards> shards of one
# test binary, split by go-test-shard with the seconds CI records, as CI splits
# it. The daemon's tests run one at a time, so its shards are what make the
# whole suite fit a 25-minute run. Shards default to half the CPUs this process
# may use, at least 1 and at most 8.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
if [ $# -gt 1 ] || { [ $# -eq 1 ] && ! [[ "$1" =~ ^[1-9][0-9]*$ ]]; }; then
	echo "usage: $0 [shards], a whole number of shards from 1" >&2
	exit 2
fi
cpus="$(nproc 2>/dev/null || sysctl -n hw.ncpu)"
shards="${1:-$((cpus / 2))}"
shards=$((shards < 1 ? 1 : shards > 8 ? 8 : shards))
work="$(mktemp -d "${TMPDIR:-/tmp}/go-test-all.XXXXXX")"
trap 'rm -rf "$work"' EXIT

module="$(go list -m)"
seconds=scripts/go-test-shard/seconds/internal-daemon.tsv
bin="$work/daemon.test"
go test -c -o "$bin" ./internal/daemon
"$bin" -test.list '.*' | grep -E '^(Test|Example|Fuzz)' | sort >"$work/listed"
for ((shard = 0; shard < shards; shard++)); do
	go run ./scripts/go-test-shard -seconds "$seconds" "$shard" "$shards" ./internal/daemon >"$work/shard-$shard"
	go run ./scripts/go-test-shard -names -seconds "$seconds" "$shard" "$shards" ./internal/daemon
done | sort >"$work/sharded"
diff "$work/listed" "$work/sharded"

set -- "packages other than internal/daemon" "go test $(go list ./... | grep -vx "$module/internal/daemon" | tr '\n' ' ') -count=1 -timeout 25m"
for ((shard = 0; shard < shards; shard++)); do
	set -- "$@" "internal/daemon shard $shard of $shards" "cd internal/daemon && '$bin' -test.run \"\$(cat '$work/shard-$shard')\" -test.count=1 -test.timeout 25m"
done
scripts/ci-concurrently.sh "$@"
