#!/bin/sh
set -eu

BAKE="$(cd "$(dirname "$0")/.." && pwd)"
ROOT="$(cd "$BAKE/.." && pwd)"
OUTPUT="${1:-$ROOT/dist/Agenthail.app}"
ARCH="${2:-$(uname -m)}"
CLI_SOURCE="${AGENTHAIL_CLI_SOURCE:-}"
IDENTITY="${AGENTHAIL_CODESIGN_IDENTITY:--}"
ENTITLEMENTS="$BAKE/scripts/release-entitlements.plist"

case "$ARCH" in
	arm64 | aarch64) TRIPLE=aarch64-apple-darwin ;;
	x86_64 | amd64) TRIPLE=x86_64-apple-darwin ;;
	*) echo "error: unsupported architecture $ARCH" >&2; exit 1 ;;
esac
VERSION="${AGENTHAIL_VERSION:-${AGENTHAIL_APP_VERSION:-$(git -C "$ROOT" describe --tags --always)}}"
REVISION="${AGENTHAIL_REVISION:-$(git -C "$ROOT" rev-parse HEAD)}"

if [ -z "$CLI_SOURCE" ]; then
	CLI_DIR="$(mktemp -d "${TMPDIR:-/tmp}/agenthail-cli-build.XXXXXX")"
	trap 'rm -rf "$CLI_DIR"' EXIT
	CLI_SOURCE="$CLI_DIR/agenthail"
	case "$TRIPLE" in aarch64-*) GOARCH_VALUE=arm64 ;; *) GOARCH_VALUE=amd64 ;; esac
	BUILT_AT="$(date -u -r "$(git -C "$ROOT" show -s --format=%ct HEAD)" '+%Y-%m-%dT%H:%M:%SZ')"
	LDFLAGS="-X main.version=$VERSION -X main.revision=$REVISION -X main.builtAt=$BUILT_AT"
	if [ -n "${AGENTHAIL_PUSH_RELAY_URL:-}" ]; then
		LDFLAGS="$LDFLAGS -X github.com/zm2231/agenthail/internal/notify.bundledPushRelayURL=$AGENTHAIL_PUSH_RELAY_URL"
	fi
	(cd "$ROOT" && CGO_ENABLED=0 GOOS=darwin GOARCH="$GOARCH_VALUE" go build -trimpath -ldflags "$LDFLAGS" -o "$CLI_SOURCE" ./cmd/agenthail >&2)
fi
if [ ! -x "$CLI_SOURCE" ]; then
	echo "error: Agenthail CLI is unavailable at $CLI_SOURCE" >&2
	exit 1
fi

APP_VERSION="${AGENTHAIL_APP_VERSION:-$VERSION}"
APP_VERSION="${APP_VERSION#v}"
APP_VERSION="${APP_VERSION%%-*}"
APP_BUILD="${AGENTHAIL_APP_BUILD:-$(git -C "$ROOT" rev-list --count HEAD)}"
MODIFIED="${AGENTHAIL_REVISION_MODIFIED:-}"
if [ -z "$MODIFIED" ]; then
	CHANGED="$(cd "$BAKE/app" && git status --porcelain --untracked-files=no -- src build.rs Cargo.toml Cargo.lock ../feed/src ../feed/Cargo.toml ../feed/Cargo.lock)"
	if [ -n "$CHANGED" ]; then MODIFIED=true; else MODIFIED=false; fi
fi

TARGET="${CARGO_TARGET_DIR:-$BAKE/app/target}"
(cd "$BAKE/app" && AGENTHAIL_RELEASE=true AGENTHAIL_VERSION="$VERSION" AGENTHAIL_REVISION="$REVISION" AGENTHAIL_MODIFIED="$MODIFIED" CARGO_TARGET_DIR="$TARGET" cargo build --release --locked --target "$TRIPLE" >&2)
BINARY="$TARGET/$TRIPLE/release/agenthail-rune"
if [ "$("$BINARY" --link-scheme)" != agenthail ]; then
	echo "error: $BINARY is not a release build" >&2
	exit 1
fi

rm -rf "$OUTPUT"
mkdir -p "$OUTPUT/Contents/MacOS" "$OUTPUT/Contents/Resources"
cat >"$OUTPUT/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleDisplayName</key><string>Agenthail</string>
  <key>CFBundleExecutable</key><string>Agenthail</string>
  <key>CFBundleIdentifier</key><string>com.agenthail.app</string>
  <key>CFBundleIconFile</key><string>Agenthail</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Agenthail</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>APP_VERSION</string>
  <key>CFBundleVersion</key><string>APP_BUILD</string>
  <key>AgenthailRevision</key><string>APP_REVISION</string>
  <key>AgenthailRevisionModified</key><false/>
  <key>CFBundleURLTypes</key><array><dict>
    <key>CFBundleURLName</key><string>com.agenthail.app</string>
    <key>CFBundleURLSchemes</key><array><string>agenthail</string></array>
  </dict></array>
  <key>LSMinimumSystemVersion</key><string>15.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>Talk to your Agenthail orchestrator or a session by voice. Audio is sent to Codex, not transcribed on this Mac.</string>
  <key>NSUserNotificationAlertStyle</key><string>alert</string>
</dict></plist>
PLIST
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $APP_VERSION" "$OUTPUT/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $APP_BUILD" "$OUTPUT/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :AgenthailRevision $REVISION" "$OUTPUT/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :AgenthailRevisionModified $MODIFIED" "$OUTPUT/Contents/Info.plist"

"$ROOT/scripts/build-macos-icon.sh" "$OUTPUT/Contents/Resources/Agenthail.icns"
cp "$BINARY" "$OUTPUT/Contents/MacOS/Agenthail"
cp "$CLI_SOURCE" "$OUTPUT/Contents/Resources/agenthail"
"$ROOT/scripts/codesign-with-retry.sh" --force --options runtime --sign "$IDENTITY" "$OUTPUT/Contents/Resources/agenthail"
"$ROOT/scripts/codesign-with-retry.sh" --force --options runtime --entitlements "$ENTITLEMENTS" --sign "$IDENTITY" "$OUTPUT"
codesign --verify --deep --strict "$OUTPUT"
"$ROOT/scripts/test-macos-app-voice.sh" "$OUTPUT"
echo "$OUTPUT"
