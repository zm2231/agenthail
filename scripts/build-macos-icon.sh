#!/bin/sh
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUTPUT="${1:?usage: build-macos-icon.sh <Agenthail.icns>}"
ICON_SOURCE="${AGENTHAIL_ICON_SOURCE:-$ROOT/docs/brand/logo-512.png}"

ICON_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/agenthail-icons.XXXXXX")"
trap 'rm -rf "$ICON_ROOT"' EXIT
ICONSET="$ICON_ROOT/Agenthail.iconset"
mkdir -p "$ICONSET"
if [ ! -f "$ICON_SOURCE" ]; then
	ICON_SOURCE="$ICON_ROOT/icon-master.png"
	/usr/bin/swift "$ROOT/native/GenerateIcon.swift" "$ICON_SOURCE"
fi
for spec in "16:icon_16x16.png" "32:icon_16x16@2x.png" "32:icon_32x32.png" "64:icon_32x32@2x.png" "128:icon_128x128.png" "256:icon_128x128@2x.png" "256:icon_256x256.png" "512:icon_256x256@2x.png" "512:icon_512x512.png" "1024:icon_512x512@2x.png"; do
	dimension="${spec%%:*}"
	filename="${spec#*:}"
	/usr/bin/sips -z "$dimension" "$dimension" "$ICON_SOURCE" --out "$ICONSET/$filename" >/dev/null
done
/usr/bin/iconutil -c icns "$ICONSET" -o "$OUTPUT"
