#!/usr/bin/env bash
# Checks which changes run the package, app and iPhone jobs, and that every packaging script the package job runs, every file the app jobs' scripts name, every file outside bake/ the app's Rust code names, and every file with iPhone-only code, is one of their inputs.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/agenthail-ci-inputs.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
failures=0
fail() {
	echo "FAIL: $*"
	failures=$((failures + 1))
}

repo="$WORK/repo"
git init -q -b main "$repo"
mkdir -p "$repo/scripts"
cp "$ROOT/scripts/ci-inputs.sh" "$ROOT/scripts/package-inputs.txt" "$ROOT/scripts/app-inputs.txt" "$ROOT/scripts/iphone-inputs.txt" "$repo/scripts/"
git -C "$repo" add -A
git -C "$repo" -c user.name=t -c user.email=t@t commit -q -m base
git clone -q --bare "$repo" "$WORK/origin"
git -C "$repo" remote add origin "$WORK/origin"
base="$(git -C "$repo" rev-parse HEAD)"

# check <job> <name> <want> <event> <head ref> <stacked> <stack base> <changed path>...
check() {
	local job="$1" name="$2" want="$3" event="$4" head="$5" stacked="$6" stack_base="$7"
	shift 7
	git -C "$repo" checkout -q --detach "$base"
	local path
	for path in "$@"; do
		mkdir -p "$repo/$(dirname "$path")"
		echo "$name" >>"$repo/$path"
	done
	git -C "$repo" add -A
	git -C "$repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "$name"
	rm -f "$WORK/out"
	(env GITHUB_OUTPUT="$WORK/out" EVENT="$event" HEAD_REF="$head" BASE="${BEFORE:-$base}" STACKED="$stacked" STACK_BASE_REF="$stack_base" bash "$repo/scripts/ci-inputs.sh" "$job" >/dev/null 2>&1) || fail "$job, $name: the script failed"
	local got
	got="$(cat "$WORK/out" 2>/dev/null || true)"
	[ "$got" = "$job=$want" ] || fail "$job, $name: got '$got', want $job=$want"
}

check package "a push that changes no packaging file skips it" false push "" false "" README.md internal/daemon/daemon.go
check package "a push that changes a packaging file runs it" true push "" false "" packaging/scripts/postinstall
BEFORE=0000000000000000000000000000000000000000 check package "a push whose previous commit is unknown runs it" true push "" false "" README.md
check package "a merge train runs it" true pull_request train/1 false "" README.md
check package "changes to what the package ships skip it" false pull_request feature false "" internal/registry/migrate.go cmd/agenthail/main.go bake/app/src/main.rs skills/x/SKILL.md claude-host/host.mjs THIRD_PARTY_NOTICES.md
check package "a packaging change runs it" true pull_request feature false "" packaging/scripts/postinstall
check package "a build script change runs it" true pull_request feature false "" scripts/build-pkg.sh
check package "the app's bundle script runs it" true pull_request feature false "" bake/scripts/release-bundle.sh
check package "a dependency the package ships runs it" true pull_request feature false "" claude-host/package-lock.json
check package "a change to the input list runs it" true pull_request feature false "" scripts/package-inputs.txt
check package "a stack with no base runs it" true pull_request feature true "" docs/guide.md
check package "a stack diffs against its base" false pull_request feature true main docs/guide.md
check app "a push that changes the app runs it" true push "" false "" bake/ui/src/lib.rs
check app "a push that leaves the app alone skips it" false push "" false "" README.md
check app "a merge train runs it" true pull_request train/1 false "" README.md
check app "an app change runs it" true pull_request feature false "" bake/app/src/main.rs
check app "a change to the app's library runs it" true pull_request feature false "" bake/feed/src/lib.rs
check app "a change to the app's shared screens runs it" true pull_request feature false "" bake/ui/src/lib.rs
check app "a toolchain change runs it" true pull_request feature false "" bake/rust-toolchain.toml
check app "a bundle script change runs it" true pull_request feature false "" bake/scripts/release-bundle.sh
check app "a change to the Mac shortcuts its tests read runs it" true pull_request feature false "" native/macOS/SharedAppShortcuts.swift
check app "a change to the background art its tests read runs it" true push "" false "" internal/uiconf/art/field-dark.jpg
check app "a Go change skips it" false pull_request feature false "" internal/daemon/daemon.go go.mod
check app "a change to the input list runs it" true pull_request feature false "" scripts/app-inputs.txt
check app "a stack diffs against its base" false pull_request feature true main internal/cli/run.go
check iphone "a merge train runs it" true pull_request train/1 false "" bake/app/src/main.rs
check iphone "a change to the phone's own code runs it" true pull_request feature false "" bake/app/src/device/phone.rs
check iphone "a change to the phone's bundle files runs it" true pull_request feature false "" bake/app/ios/Info.plist
check iphone "a dependency change runs it" true pull_request feature false "" bake/feed/Cargo.lock
check iphone "a signing script change runs it" true pull_request feature false "" scripts/iphone-app.sh
check iphone "a release workflow change skips it" false pull_request feature false "" .github/workflows/release.yml
check iphone "any other app change skips it" false pull_request feature false "" bake/app/src/main.rs bake/feed/src/lib.rs bake/ui/src/lib.rs
check iphone "a stack diffs against its base" false pull_request feature true main bake/app/src/main.rs

git -C "$repo" checkout -q --detach "$base"
mkdir -p "$repo/packaging" "$repo/bake/ui"
touch "$repo/packaging/replaced" "$repo/bake/ui/replaced"
git -C "$repo" add -A
git -C "$repo" -c user.name=t -c user.email=t@t commit -q -m replaced
replaced="$(git -C "$repo" rev-parse HEAD)"
BEFORE="$replaced" check package "a push that replaces history runs it for what the replaced commit had" true push "" false "" README.md
BEFORE="$replaced" check app "a push that replaces history runs it for what the replaced commit had" true push "" false "" README.md

NOT_PATHS="ci native"
git -C "$ROOT" ls-files >"$WORK/tracked"
refs() {
	sed -E 's/(^|[[:space:]])#.*$//' |
		{ grep -oE '[A-Za-z0-9_.${}/-]+' || true; } |
		sed -E -e 's#^.*\$\{?[A-Za-z_]*ROOT\}?/##' -e 's#^\./##' -e 's#[}/]+$##' |
		sort -u |
		awk -v words="$NOT_PATHS" 'NR == FNR { tracked[$0] = 1; files[++n] = $0; next }
			$0 == "" || $0 == "." || index(" " words " ", " " $0 " ") { next }
			$0 in tracked { print; next }
			{ prefix = $0 "/"; for (i = 1; i <= n; i++) if (index(files[i], prefix) == 1) print files[i] }' "$WORK/tracked" -
}

# covered <inputs list> <ci.yml job>...: every tracked file those jobs or a script they run names, transitively, must be an input
# or excluded by a ! line, unless ONLY is set and does not match it; a directory stands for its files, and NOT_PATHS lists words such as `npm ci` that only look like one.
covered() {
	local list="$1" spec=() excluded=() line job path queue=() seen=" " checked=0
	shift
	while read -r line; do
		[ -n "$line" ] || continue
		case "$line" in
		!*)
			spec+=(":(glob,exclude)${line#!}")
			excluded+=(":(glob)${line#!}")
			;;
		*) spec+=(":(glob)$line") ;;
		esac
	done <"$ROOT/scripts/$list"
	{
		git -C "$ROOT" ls-files -- "${spec[@]}"
		[ "${#excluded[@]}" -eq 0 ] || git -C "$ROOT" ls-files -- "${excluded[@]}"
	} >"$WORK/covered"
	for job in "$@"; do
		queue+=($(awk -v job="  $job:" '$0 == job {on=1; next} on && /^  [a-z]/ {exit} on' "$ROOT/.github/workflows/ci.yml" | refs))
	done
	[ "${#queue[@]}" -gt 0 ] || fail "found no files the $* jobs run"
	while [ "${#queue[@]}" -gt 0 ]; do
		path="${queue[0]}"
		queue=("${queue[@]:1}")
		case "$seen" in *" $path "*) continue ;; esac
		seen+="$path "
		[[ "$path" =~ ${ONLY:-.} ]] || continue
		checked=$((checked + 1))
		grep -qxF "$path" "$WORK/covered" || fail "the $* jobs read $path, which scripts/$list does not name"
		case "$path" in *.sh) queue+=($(refs <"$ROOT/$path")) ;; esac
	done
	[ "$checked" -gt 0 ] || fail "checked none of the files the $* jobs run"
}
ONLY='^(scripts|packaging|bake/scripts)/' covered package-inputs.txt package
covered app-inputs.txt app-test app-build
git -C "$ROOT" grep -hoE '(\.\./){2,}[A-Za-z0-9_][A-Za-z0-9_.{}/-]*' -- 'bake/*.rs' |
	sed -E -e 's#^(\.\./)+##' -e 's/\{[^}]*\}/*/g' | sort -u >"$WORK/outside"
found=0
while read -r pattern; do
	while read -r path; do
		found=$((found + 1))
		grep -qxF "$path" "$WORK/covered" || fail "the app's Rust code reads $path, which scripts/app-inputs.txt does not name"
	done < <(git -C "$ROOT" ls-files -- ":(glob)$pattern")
done <"$WORK/outside"
[ "$found" -gt 0 ] || fail "found no files outside bake/ that the app's Rust code reads"

# main.rs is exempt although it declares Apple-only modules (target_vendor): nearly every app change touches it.
git -C "$ROOT" ls-files -- $(sed 's/^/:(glob)/' "$ROOT/scripts/iphone-inputs.txt") >"$WORK/covered"
git -C "$ROOT" grep -l 'target_os = "ios"' -- bake >"$WORK/iphone-only" || fail "found no iPhone-only code to check"
while read -r path; do
	grep -qxF "$path" "$WORK/covered" || fail "$path has code only the iPhone build compiles, which scripts/iphone-inputs.txt does not name"
done <"$WORK/iphone-only"

[ "$failures" -eq 0 ] || exit 1
echo "ci-inputs ok"
