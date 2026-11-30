#!/usr/bin/env bash
set -euo pipefail

pkg="${1:?usage: scripts/test-pkg-artifact.sh <Agenthail.pkg>}"
pkg="$(cd "$(dirname "$pkg")" && pwd)/$(basename "$pkg")"
checksum="$pkg.sha256"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

if [ -f "$checksum" ]; then
	checksum_name="$(awk 'NF {print $2; exit}' "$checksum")"
	checksum_name="${checksum_name#\*}"
	if [ "$checksum_name" != "$(basename "$pkg")" ]; then
		echo "error: package checksum must name $(basename "$pkg"), not $checksum_name" >&2
		exit 1
	fi
	(cd "$(dirname "$pkg")" && shasum -a 256 -c "$(basename "$checksum")")
fi

pkgutil --check-signature "$pkg" || [ "${AGENTHAIL_ALLOW_UNNOTARIZED:-0}" = "1" ]
pkgutil --expand-full "$pkg" "$work/expanded"
component="$work/expanded/Agenthail-component.pkg"
payload="$component/Payload"
root="$payload/Library/Application Support/Agenthail"
app="$payload/Applications/Agenthail.app"
package_info="$component/PackageInfo"

daemon_bundle="$root/.staged.noindex/Agenthail Daemon.app"
test ! -e "$root/agenthail"
test -x "$daemon_bundle/Contents/MacOS/agenthail"
test -x "$daemon_bundle/Contents/MacOS/agenthail-permissions"
test "$(plutil -extract CFBundleIdentifier raw -o - "$daemon_bundle/Contents/Info.plist")" = com.agenthail.daemon
test "$(plutil -extract CFBundleExecutable raw -o - "$daemon_bundle/Contents/Info.plist")" = agenthail
test -x "$root/runtime/python/bin/python3"
test -x "$root/runtime/node/bin/node"
test -f "$root/pydeps/curl_cffi/__init__.py"
test -f "$root/node_modules/@steipete/sweet-cookie/package.json"
test -f "$root/claude-host/host.mjs"
test -f "$root/claude-host/checker.mjs"
test ! -e "$root/claude-host/node_modules/@anthropic-ai/claude-agent-sdk-darwin-arm64"
test -f "$root/browser-host/host.mjs"
test -f "$root/browser-host/browser.mjs"
test -f "$root/extension-host/host.mjs"
test -f "$root/skills/agenthail-operations/SKILL.md"
test -x "$payload/usr/local/bin/agenthail"
test -x "$payload/usr/local/bin/agenthail-uninstall"
test -x "$app/Contents/MacOS/Agenthail"
test "$(plutil -extract CFBundleIdentifier raw -o - "$app/Contents/Info.plist")" = com.agenthail.app
test "$(plutil -extract CFBundleExecutable raw -o - "$app/Contents/Info.plist")" = Agenthail
for key in LSUIElement NSServices; do
	if plutil -extract "$key" raw -o - "$app/Contents/Info.plist" >/dev/null 2>&1; then
		echo "error: the app's Info.plist sets $key" >&2
		exit 1
	fi
done
test "$(lipo -archs "$app/Contents/MacOS/Agenthail")" = arm64
test "$(otool -l "$app/Contents/MacOS/Agenthail" | awk '/LC_BUILD_VERSION/ {found=1} found && $1 == "minos" {print $2; exit}')" = 15.0
test "$("$app/Contents/MacOS/Agenthail" --link-scheme)" = agenthail
test -x "$app/Contents/Resources/agenthail"
if [ "$(xmllint --xpath 'count(/pkg-info/relocate/bundle)' "$package_info")" != "0" ]; then
	echo "error: a bundle in the package is relocatable" >&2
	exit 1
fi

if find "$payload" -name '._*' -print -quit | grep -q .; then
	echo "error: package contains AppleDouble metadata" >&2
	exit 1
fi

test -x "$component/Scripts/quit-agenthail-apps"
bash -n "$payload/usr/local/bin/agenthail" "$payload/usr/local/bin/agenthail-uninstall" "$component/Scripts/preinstall" "$component/Scripts/postinstall" "$component/Scripts/quit-agenthail-apps"
codesign --verify --deep --strict --verbose=2 "$app"
"$(dirname "$0")/test-macos-app-voice.sh" "$app"
if grep -q '^Authority=Developer ID Application' <<<"$(codesign -d --verbose=2 "$app" 2>&1)"; then
	grep -q 'designated => identifier "com.agenthail.app" and anchor apple generic and .*certificate leaf\[subject.OU\] = ' <<<"$(codesign -d -r- "$app" 2>&1)"
fi
codesign --verify --deep --strict --verbose=2 "$daemon_bundle"
daemon_entitlements="$(codesign -d --entitlements - --xml "$daemon_bundle" 2>/dev/null)"
grep -q com.apple.security.automation.apple-events <<<"$daemon_entitlements"
daemon_signature="$(codesign -d --verbose=2 "$daemon_bundle" 2>&1)"
grep -Eq 'flags=0x[0-9a-f]+\([^)]*runtime' <<<"$daemon_signature"
# A Developer ID build keeps its grants across updates only if its requirement
# names the bundle and team rather than the build.
if grep -q '^Authority=Developer ID Application' <<<"$daemon_signature"; then
	grep -q 'designated => identifier "com.agenthail.daemon" and anchor apple generic and .*certificate leaf\[subject.OU\] = ' <<<"$(codesign -d -r- "$daemon_bundle" 2>&1)"
fi

test ! -e "$root/Agenthail Daemon.app"
"$daemon_bundle/Contents/MacOS/agenthail" package-swap-bundle "$daemon_bundle" "$root/Agenthail Daemon.app"
test ! -e "$daemon_bundle"
codesign --verify --deep --strict "$root/Agenthail Daemon.app"
mkdir -p "$work/version-home"
bundled_cli_revision="$(env -i HOME="$work/version-home" PATH=/usr/bin:/bin "$app/Contents/Resources/agenthail" version --json | jq -r .revision)"
test "$bundled_cli_revision" = "$(env -i HOME="$work/version-home" PATH=/usr/bin:/bin "$root/Agenthail Daemon.app/Contents/MacOS/agenthail" version --json | jq -r .revision)"

mkdir -p "$work/home/.claude/skills" "$work/home/.codex"
mkdir -p "$work/checkout/skills/agenthail-operations"
ln -s "$work/checkout/skills/agenthail-operations" "$work/home/.claude/skills/agenthail-operations"
mkdir -p "$work/home/.hermes/skills"
ln -s "$work/removed-install/skills/agenthail-operations" "$work/home/.hermes/skills/agenthail-operations"
env -i HOME="$work/home" AGENTHAIL_ROOT="$root" AGENTHAIL_MAC_APP="$app/Contents/MacOS/Agenthail" PATH=/usr/bin:/bin "$payload/usr/local/bin/agenthail" version --json | jq -e '.version and .revision'
env -i HOME="$work/home" AGENTHAIL_ROOT="$root" AGENTHAIL_MAC_APP="$app/Contents/MacOS/Agenthail" PATH=/usr/bin:/bin "$payload/usr/local/bin/agenthail" update --help | grep -q 'agenthail update'
test -L "$work/home/.codex/skills/agenthail-operations"
test "$(readlink "$work/home/.codex/skills/agenthail-operations")" = "$root/skills/agenthail-operations"
test "$(readlink "$work/home/.claude/skills/agenthail-operations")" = "$work/checkout/skills/agenthail-operations"
test "$(readlink "$work/home/.hermes/skills/agenthail-operations")" = "$root/skills/agenthail-operations"
env -i HOME="$work/home" PATH=/usr/bin:/bin PYTHONPATH="$root/pydeps" PYTHONDONTWRITEBYTECODE=1 "$root/runtime/python/bin/python3" -c 'from curl_cffi import requests; assert requests'
(cd "$root" && env -i HOME="$work/home" PATH="$root/runtime/node/bin:/usr/bin:/bin" "$root/runtime/node/bin/node" -e "import('@steipete/sweet-cookie').then(module => { if (!module.getCookies) process.exit(1) })")
"$root/runtime/node/bin/node" "$(dirname "$0")/test-staged-hosts.mjs" "$root"

# Thin and universal Mach-O magic numbers in both byte orders: the files file(1) reports as Mach-O.
machos="$work/macho.txt"
python3 -I - "$root" "$app" >"$machos" <<'PY'
import os
import sys

magics = {bytes.fromhex(m) for m in ("feedface", "cefaedfe", "feedfacf", "cffaedfe", "cafebabe", "bebafeca", "cafebabf", "bfbafeca")}
for tree in sys.argv[1:]:
    for top, _, names in os.walk(tree):
        for name in names:
            path = os.path.join(top, name)
            if not os.path.islink(path):
                with open(path, "rb") as f:
                    if f.read(4) in magics:
                        print(path)
PY
grep -qxF "$root/runtime/node/bin/node" "$machos" || { echo "error: the Mach-O scan missed the bundled node" >&2; exit 1; }
grep -qxF "$app/Contents/MacOS/Agenthail" "$machos" || { echo "error: the Mach-O scan missed the app" >&2; exit 1; }
linkage="$work/linkage.txt"
: >"$linkage"
while IFS= read -r path; do
	otool -L "$path" >> "$linkage" 2>/dev/null || true
done <"$machos"
if grep -En '/opt/homebrew|/usr/local/Cellar' "$linkage"; then
	echo "error: package has a Homebrew runtime linkage" >&2
	exit 1
fi

echo "package artifact verified: $pkg"
