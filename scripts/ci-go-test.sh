#!/usr/bin/env bash
# Usage: ci-go-test.sh <go test argument>...
# Runs go test, in race mode with RACE=true.
set -euo pipefail

if [ "${RACE:-}" = true ]; then
	# No workflow race-instruments sqlite's generated C; plain go test -race does.
	set -- -race -gcflags='modernc.org/...=-d=checkptr=0 -race=false' "$@"
fi
exec go test "$@"
