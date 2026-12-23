#!/usr/bin/env bash
set -euo pipefail
gate="$(cd "$(dirname "$0")" && pwd)/ci-needs-passed.sh"
check() {
	local want="$1" needs="$2" skip="${3:-[]}"
	if "$gate" "$needs" "$skip" >/dev/null 2>&1; then got=pass; else got=fail; fi
	[ "$got" = "$want" ] || { echo "FAIL: $needs skipping $skip gave $got, want $want" >&2; exit 1; }
}
check pass '{"a":{"result":"success"},"b":{"result":"success"}}'
check fail '{"a":{"result":"success"},"b":{"result":"skipped"}}'
check pass '{"a":{"result":"success"},"b":{"result":"skipped"}}' '["b"]'
check fail '{"a":{"result":"skipped"},"b":{"result":"skipped"}}' '["b"]'
check fail '{"a":{"result":"success"},"b":{"result":"failure"}}' '["b"]'
check fail '{"a":{"result":"cancelled"},"b":{"result":"success"}}'
check fail '{}'

unguarded() {
	awk '
		function judge() { if (job != "" && needs && cond !~ /(cancelled|always)\(\)/) print job }
		/^jobs:/ { in_jobs = 1; next }
		in_jobs && /^  [a-z][a-z0-9-]*:$/ { judge(); job = substr($1, 1, length($1) - 1); needs = 0; cond = "" }
		/^    needs:/ { needs = 1 }
		/^    if:/ { cond = $0 }
		END { judge() }' "$1"
}
found="$(printf 'jobs:\n  a:\n    runs-on: x\n  b:\n    needs: a\n  c:\n    needs: a\n    if: needs.a.outputs.x\n  d:\n    needs: a\n    if: !cancelled() && needs.a.outputs.x\n  e:\n    needs: a\n    if: always()\n' | unguarded /dev/stdin | tr '\n' ' ')"
[ "$found" = "b c " ] || { echo "FAIL: found '$found' without a status function, want 'b c '" >&2; exit 1; }
found="$(unguarded "$(dirname "$gate")/../.github/workflows/ci.yml")"
[ -z "$found" ] || { echo "FAIL: these ci.yml jobs have needs but no !cancelled() or always() in their if:" $found >&2; exit 1; }
echo "ci-needs-passed tests passed"
