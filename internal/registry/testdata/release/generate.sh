#!/bin/sh
# Usage: generate.sh [tag]. Without a tag it takes the newest v* tag reachable from HEAD;
# pass the last release that was installed when a newer tag never was.
set -eu

repo=$(git rev-parse --show-toplevel)
out="$repo/internal/registry/testdata/release"
tag=${1:-$(git -C "$repo" describe --tags --abbrev=0 --match 'v*' HEAD)}
fixture="$out/$tag.sql"
git -C "$repo" show "$tag:internal/registry/testdata/schema.sql" >"$fixture.tmp"
for old in "$out"/*.sql; do
	[ "$old" = "$fixture" ] || rm -f "$old"
done
mv "$fixture.tmp" "$fixture"
echo "$fixture"
