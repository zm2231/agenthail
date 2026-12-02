#!/usr/bin/env bash
set -euo pipefail

INSTALL_SKILL="${AGENTHAIL_INSTALL_SKILL:-1}"
for arg in "$@"; do
	case "$arg" in
		--no-skill) INSTALL_SKILL=0 ;;
		--with-skill) INSTALL_SKILL=1 ;;
		-h|--help)
			cat <<'USAGE'
usage: ./install.sh [--no-skill]

  --no-skill   do not link the agenthail-operations skill into the skills
               directory of $CLAUDE_CONFIG_DIR (~/.claude), $CODEX_HOME
               (~/.codex), or ~/.hermes
               (they are only touched if they already exist)

environment:
  AGENTHAIL_INSTALL_DIR   directory for the agenthail wrapper
  AGENTHAIL_DATA_DIR      directory for the binary and sidecar
  AGENTHAIL_PYTHON        absolute path to a Python 3.10+ interpreter
  AGENTHAIL_VERSION       override the stamped version string
  AGENTHAIL_SKIP_MAC_APP_LAUNCH  leave the menu bar app alone: don't quit it,
               register its login item or reopen it
USAGE
			exit 0
			;;
		*)
			echo "error: unknown argument $arg (try --help)" >&2
			exit 1
			;;
	esac
done

DEFAULT_INSTALL_DIR="$HOME/.local/bin"
if [ -d /opt/homebrew/bin ] && [ -w /opt/homebrew/bin ]; then
	DEFAULT_INSTALL_DIR=/opt/homebrew/bin
elif [ -d /usr/local/bin ] && [ -w /usr/local/bin ]; then
	DEFAULT_INSTALL_DIR=/usr/local/bin
fi
INSTALL_DIR="${AGENTHAIL_INSTALL_DIR:-$DEFAULT_INSTALL_DIR}"
DATA_DIR="${AGENTHAIL_DATA_DIR:-$HOME/.local/share/agenthail}"
REPO_DIR="$(cd "$(dirname "$0")" && pwd)"
RESTART_DAEMON=0
REINSTALL_SERVICE=0
RUNTIME_STOPPED=0
SERVICE_INSTALLED=0
ACTIVATED=0
INSTALL_SUCCEEDED=0
FRESH_INSTALL=0
SERVICE_PLIST="$HOME/Library/LaunchAgents/com.agenthail.daemon.plist"
LEGACY_MENUBAR_PLIST="$HOME/Library/LaunchAgents/com.agenthail.menubar.plist"
PARENT_DIR="$(dirname "$DATA_DIR")"
mkdir -p "$PARENT_DIR"
STAGE_DIR="$(mktemp -d "$PARENT_DIR/.agenthail-stage.XXXXXX")"
NEXT_DIR="$DATA_DIR.next"
PREVIOUS_DIR="$DATA_DIR.previous"
TARGET_WRAPPER="$INSTALL_DIR/agenthail"
TARGET_WRAPPER_OWNED=0
TARGET_WRAPPER_EXISTED=0
TARGET_WRAPPER_TOUCHED=0
TARGET_WRAPPER_BACKUP=""
printf -v DATA_BINARY_SHELL '%q' "$DATA_DIR/agenthail"
OWNED_WRAPPERS=()
for candidate in "$INSTALL_DIR/agenthail" "$HOME/.local/bin/agenthail" /opt/homebrew/bin/agenthail /usr/local/bin/agenthail; do
	if [ ! -f "$candidate" ]; then
		continue
	fi
	if ! grep -Fq "exec \"$DATA_DIR/agenthail\"" "$candidate" 2>/dev/null && \
	   ! grep -Fq "exec $DATA_BINARY_SHELL " "$candidate" 2>/dev/null; then
		continue
	fi
	duplicate=0
	if [ "${#OWNED_WRAPPERS[@]}" -gt 0 ]; then
		for wrapper in "${OWNED_WRAPPERS[@]}"; do
			if [ "$wrapper" = "$candidate" ]; then
				duplicate=1
				break
			fi
		done
	fi
	if [ "$duplicate" -eq 0 ]; then
		OWNED_WRAPPERS+=("$candidate")
	fi
	if [ "$candidate" = "$TARGET_WRAPPER" ]; then
		TARGET_WRAPPER_OWNED=1
	fi
done
if [ -e "$TARGET_WRAPPER" ] && [ "$TARGET_WRAPPER_OWNED" -ne 1 ]; then
	rm -rf "$STAGE_DIR"
	echo "error: refusing to overwrite unmanaged executable $TARGET_WRAPPER; choose another AGENTHAIL_INSTALL_DIR or remove it explicitly" >&2
	exit 1
fi
EXISTING_WRAPPER=""
if [ "${#OWNED_WRAPPERS[@]}" -gt 0 ]; then
	EXISTING_WRAPPER="${OWNED_WRAPPERS[0]}"
elif [ ! -e "$DATA_DIR/agenthail" ]; then
	FRESH_INSTALL=1
fi
FRESH_MAC_APP=0
[ -e "$DATA_DIR/Agenthail.app" ] || FRESH_MAC_APP=1
# launchd starts the daemon only after bootstrap returns, so a rollback that
# loads the previous service waits for that daemon as an install does.
await_daemon() {
	local wrapper="$1"
	local deadline=$((SECONDS + 180))
	while [ "$SECONDS" -lt "$deadline" ]; do
		case "$("$wrapper" daemon status 2>/dev/null || true)" in
			*"daemon: running"*) return 0 ;;
		esac
		sleep 0.2
	done
	echo "warning: the previous daemon did not start again; see $HOME/.agenthail/daemon.log" >&2
}
cleanup() {
	exit_code=$?
	rm -rf "$STAGE_DIR" "$NEXT_DIR"
	if [ "$INSTALL_SUCCEEDED" -ne 1 ]; then
		if [ "$SERVICE_INSTALLED" -eq 1 ] && [ -x "$TARGET_WRAPPER" ]; then
			"$TARGET_WRAPPER" daemon uninstall >/dev/null 2>&1 || true
		fi
		if [ "$ACTIVATED" -eq 1 ]; then
			rm -rf "$DATA_DIR"
			if [ -e "$PREVIOUS_DIR" ]; then
				mv "$PREVIOUS_DIR" "$DATA_DIR"
			fi
		fi
		if [ "$TARGET_WRAPPER_TOUCHED" -eq 1 ]; then
			if [ "$TARGET_WRAPPER_EXISTED" -eq 1 ] && [ -f "$TARGET_WRAPPER_BACKUP" ]; then
				cp "$TARGET_WRAPPER_BACKUP" "$TARGET_WRAPPER"
				chmod +x "$TARGET_WRAPPER"
			else
				rm -f "$TARGET_WRAPPER"
			fi
		fi
		if [ "$RUNTIME_STOPPED" -eq 1 ]; then
			if [ "$REINSTALL_SERVICE" -eq 1 ] && [ -f "$SERVICE_PLIST" ]; then
				launchctl bootstrap "gui/$UID" "$SERVICE_PLIST" >/dev/null 2>&1 || true
				[ -x "$TARGET_WRAPPER" ] && await_daemon "$TARGET_WRAPPER"
			elif [ "$RESTART_DAEMON" -eq 1 ]; then
				control_wrapper="$INSTALL_DIR/agenthail"
				if [ ! -x "$control_wrapper" ] && [ -n "$EXISTING_WRAPPER" ]; then
					control_wrapper="$EXISTING_WRAPPER"
				fi
				[ -x "$control_wrapper" ] && "$control_wrapper" daemon start >/dev/null 2>&1 || true
			fi
		fi
	fi
	rm -f "$TARGET_WRAPPER_BACKUP"
	return "$exit_code"
}
trap cleanup EXIT

python_is_supported() {
	"$1" -c 'import sys; raise SystemExit(0 if sys.version_info >= (3, 10) else 1)' >/dev/null 2>&1
}

PYTHON_BIN=""
if [ -n "${AGENTHAIL_PYTHON:-}" ]; then
	if [ ! -x "$AGENTHAIL_PYTHON" ] || ! python_is_supported "$AGENTHAIL_PYTHON"; then
		echo "error: AGENTHAIL_PYTHON must point to Python 3.10+ (got $AGENTHAIL_PYTHON)" >&2
		exit 1
	fi
	PYTHON_BIN="$AGENTHAIL_PYTHON"
else
	for candidate in python3.14 python3.13 python3.12 python3.11 python3.10 python3; do
		candidate_path="$(command -v "$candidate" 2>/dev/null || true)"
		if [ -n "$candidate_path" ] && python_is_supported "$candidate_path"; then
			PYTHON_BIN="$candidate_path"
			break
		fi
	done
fi
if [ -z "$PYTHON_BIN" ]; then
	echo "error: Python 3.10+ is required; set AGENTHAIL_PYTHON to its absolute path" >&2
	exit 1
fi
PYTHON_BIN="$(cd "$(dirname "$PYTHON_BIN")" && pwd)/$(basename "$PYTHON_BIN")"

echo "agenthail: building Go binary"
cd "$REPO_DIR"
if [ -n "${AGENTHAIL_PREBUILT_BINARY:-}" ]; then
	cp "$AGENTHAIL_PREBUILT_BINARY" "$STAGE_DIR/agenthail"
elif [ -d "$REPO_DIR/cmd/agenthail" ]; then
	BUILD_VERSION="${AGENTHAIL_VERSION:-source}"
	BUILD_REVISION="unknown"
	BUILD_AT=""
	if git -C "$REPO_DIR" rev-parse --git-dir >/dev/null 2>&1; then
		BUILD_REVISION="$(git -C "$REPO_DIR" rev-parse HEAD)"
		if [ -z "${AGENTHAIL_VERSION:-}" ]; then
			BUILD_VERSION="$(git -C "$REPO_DIR" describe --tags --always 2>/dev/null || echo source)"
		fi
		if [ -n "$(git -C "$REPO_DIR" status --porcelain 2>/dev/null)" ]; then
			BUILD_VERSION="$BUILD_VERSION-dirty"
		fi
		BUILD_AT="$(date -u -r "$(git -C "$REPO_DIR" show -s --format=%ct HEAD)" '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null || true)"
	fi
	BUILD_LDFLAGS="-s -w -X main.version=$BUILD_VERSION -X main.revision=$BUILD_REVISION -X main.builtAt=$BUILD_AT"
	if [ -n "${AGENTHAIL_PUSH_RELAY_URL:-}" ]; then
		BUILD_LDFLAGS="$BUILD_LDFLAGS -X github.com/zm2231/agenthail/internal/notify.bundledPushRelayURL=$AGENTHAIL_PUSH_RELAY_URL"
	fi
	go build -trimpath \
		-ldflags="$BUILD_LDFLAGS" \
		-o "$STAGE_DIR/agenthail" ./cmd/agenthail
elif [ -x "$REPO_DIR/agenthail" ]; then
	cp "$REPO_DIR/agenthail" "$STAGE_DIR/agenthail"
else
	echo "error: no Go source tree or prebuilt agenthail binary found" >&2
	exit 1
fi

echo "agenthail: preparing macOS companion"
if [ -n "${AGENTHAIL_PREBUILT_MAC_APP:-}" ]; then
	cp -R "$AGENTHAIL_PREBUILT_MAC_APP" "$STAGE_DIR/Agenthail.app"
elif [ -d "$REPO_DIR/Agenthail.app" ]; then
	cp -R "$REPO_DIR/Agenthail.app" "$STAGE_DIR/Agenthail.app"
elif [ -x "$REPO_DIR/bake/scripts/release-bundle.sh" ] && command -v cargo >/dev/null 2>&1; then
	AGENTHAIL_CLI_SOURCE="$STAGE_DIR/agenthail" "$REPO_DIR/bake/scripts/release-bundle.sh" "$STAGE_DIR/Agenthail.app" "$(uname -m)" >/dev/null
else
	echo "error: Agenthail.app is missing and cannot be built" >&2
	exit 1
fi
test -x "$STAGE_DIR/Agenthail.app/Contents/MacOS/Agenthail"

echo ""
echo "agenthail: installing sidecar deps (curl_cffi, sweet-cookie)"
echo "agenthail: Python runtime: $PYTHON_BIN ($("$PYTHON_BIN" --version 2>&1))"
cd "$REPO_DIR/sidecar"
npm ci --silent 2>/dev/null || npm ci

cd "$REPO_DIR"

echo ""
echo "agenthail: installing to $DATA_DIR"
chmod +x "$STAGE_DIR/agenthail"
codesign --verify "$STAGE_DIR/agenthail" 2>/dev/null || codesign --force --sign - "$STAGE_DIR/agenthail" 2>/dev/null || true
cp sidecar/sidecar.py "$STAGE_DIR/sidecar.py"
cp sidecar/cookie.mjs "$STAGE_DIR/cookie.mjs"
if [ -d "$REPO_DIR/skills" ]; then
	cp -R "$REPO_DIR/skills" "$STAGE_DIR/skills"
fi

"$PYTHON_BIN" -m pip install --target "$STAGE_DIR/pydeps" --quiet "${AGENTHAIL_CURL_CFFI_SPEC:-curl_cffi==0.15.0}" 2>/dev/null || \
  "$PYTHON_BIN" -m pip install --target "$STAGE_DIR/pydeps" "${AGENTHAIL_CURL_CFFI_SPEC:-curl_cffi==0.15.0}"

if [ -d "$REPO_DIR/sidecar/node_modules" ]; then
	mkdir -p "$STAGE_DIR/node_modules"
	cp -R "$REPO_DIR/sidecar/node_modules/." "$STAGE_DIR/node_modules/"
fi

cp sidecar/package.json sidecar/package-lock.json "$STAGE_DIR/"
for host in claude-host browser-host extension-host; do
	if [ -f "$REPO_DIR/$host/host.mjs" ] && [ -f "$REPO_DIR/scripts/stage-node-host.sh" ]; then
		"$REPO_DIR/scripts/stage-node-host.sh" "$host" "$STAGE_DIR/$host"
	elif [ -d "$REPO_DIR/$host" ]; then
		cp -R "$REPO_DIR/$host" "$STAGE_DIR/$host"
	fi
	test -f "$STAGE_DIR/$host/host.mjs"
done
test -f "$STAGE_DIR/claude-host/node_modules/@anthropic-ai/claude-agent-sdk/package.json"
test -f "$STAGE_DIR/browser-host/node_modules/playwright-core/package.json"
if [ -f "$REPO_DIR/scripts/fetch-node.sh" ]; then
	"$REPO_DIR/scripts/fetch-node.sh" "$(uname -s | tr "[:upper:]" "[:lower:]")" "$(uname -m | sed "s/x86_64/amd64/;s/aarch64/arm64/")" "$STAGE_DIR"
elif [ -d "$REPO_DIR/runtime" ]; then
	cp -R "$REPO_DIR/runtime" "$STAGE_DIR/runtime"
fi
test -x "$STAGE_DIR/runtime/node/bin/node"

SERVICE_PROGRAM=""
SERVICE_MANAGED=0
if [ -f "$SERVICE_PLIST" ]; then
	SERVICE_PROGRAM="$(plutil -extract ProgramArguments.0 raw -o - "$SERVICE_PLIST" 2>/dev/null || true)"
fi
if [ -n "$SERVICE_PROGRAM" ]; then
	if [ "$SERVICE_PROGRAM" = "$DATA_DIR/agenthail" ]; then
		SERVICE_MANAGED=1
	else
		printf -v SERVICE_PROGRAM_SHELL '%q' "$SERVICE_PROGRAM"
		if [ "${#OWNED_WRAPPERS[@]}" -gt 0 ]; then
			for wrapper in "${OWNED_WRAPPERS[@]}"; do
				if grep -Fq "exec \"$SERVICE_PROGRAM\"" "$wrapper" 2>/dev/null || grep -Fq "exec $SERVICE_PROGRAM_SHELL " "$wrapper" 2>/dev/null; then
					SERVICE_MANAGED=1
					break
				fi
			done
		fi
	fi
fi
SERVICE_LOADED_PLIST="$(launchctl print "gui/$UID/com.agenthail.daemon" 2>/dev/null | awk '/^\tpath = /{sub(/^\tpath = /, ""); print; exit}' || true)"
SERVICE_OF_THIS_HOME=1
if [ -n "$SERVICE_LOADED_PLIST" ] && [ "$SERVICE_LOADED_PLIST" != "$SERVICE_PLIST" ] && ! [ "$SERVICE_LOADED_PLIST" -ef "$SERVICE_PLIST" ]; then
	echo "agenthail: leaving the supervised daemon loaded from $SERVICE_LOADED_PLIST unchanged"
	SERVICE_OF_THIS_HOME=0
fi
if [ "$SERVICE_OF_THIS_HOME" -eq 1 ] && [ -f "$SERVICE_PLIST" ] && [ "$SERVICE_MANAGED" -eq 1 ]; then
	echo "agenthail: stopping supervised daemon for upgrade"
	launchctl bootout "gui/$UID/com.agenthail.daemon" >/dev/null 2>&1 || true
	REINSTALL_SERVICE=1
	RUNTIME_STOPPED=1
elif [ "$SERVICE_OF_THIS_HOME" -eq 1 ] && [ -f "$SERVICE_PLIST" ]; then
	echo "agenthail: leaving unrelated supervised daemon unchanged ($SERVICE_PROGRAM)"
elif [ -n "$EXISTING_WRAPPER" ] && [ -x "$EXISTING_WRAPPER" ]; then
	DAEMON_STATUS="$("$EXISTING_WRAPPER" daemon status 2>/dev/null || true)"
	case "$DAEMON_STATUS" in
		*"daemon: running"*)
			echo "agenthail: stopping running daemon for upgrade"
			"$EXISTING_WRAPPER" daemon stop
			RESTART_DAEMON=1
			RUNTIME_STOPPED=1
			;;
	esac
fi

rm -rf "$NEXT_DIR" "$PREVIOUS_DIR"
mv "$STAGE_DIR" "$NEXT_DIR"
ACTIVATED=1
if [ -e "$DATA_DIR" ]; then
	mv "$DATA_DIR" "$PREVIOUS_DIR"
fi
mv "$NEXT_DIR" "$DATA_DIR"

echo ""
echo "creating wrapper at $INSTALL_DIR/agenthail"

# Create a wrapper in the selected command directory that sets env vars and execs the binary.
# Both the binary and all sidecar files live in $DATA_DIR, so sibling lookup works.
mkdir -p "$INSTALL_DIR"
if [ -e "$TARGET_WRAPPER" ]; then
	TARGET_WRAPPER_EXISTED=1
	TARGET_WRAPPER_BACKUP="$(mktemp "$PARENT_DIR/.agenthail-wrapper.XXXXXX")"
	cp "$TARGET_WRAPPER" "$TARGET_WRAPPER_BACKUP"
fi
TARGET_WRAPPER_TOUCHED=1
printf -v SIDECAR_SHELL '%q' "$DATA_DIR/sidecar.py"
printf -v COOKIE_BRIDGE_SHELL '%q' "$DATA_DIR/cookie.mjs"
printf -v PYTHON_SHELL '%q' "$PYTHON_BIN"
printf -v PYDEPS_SHELL '%q' "$DATA_DIR/pydeps"
printf -v MAC_APP_SHELL '%q' "$DATA_DIR/Agenthail.app/Contents/MacOS/Agenthail"
cat >"$INSTALL_DIR/agenthail" <<EOF
#!/usr/bin/env bash
# agenthail-managed-wrapper-v1
export AGENTHAIL_SIDECAR=$SIDECAR_SHELL
export AGENTHAIL_COOKIE_BRIDGE=$COOKIE_BRIDGE_SHELL
export AGENTHAIL_PYTHON=$PYTHON_SHELL
export AGENTHAIL_MAC_APP=$MAC_APP_SHELL
export PYTHONPATH=$PYDEPS_SHELL:\${PYTHONPATH:-}
exec $DATA_BINARY_SHELL "\$@"
EOF
chmod +x "$INSTALL_DIR/agenthail"

if [ ! -f "$HOME/.agenthail/dashboard.json" ]; then
	"$INSTALL_DIR/agenthail" dashboard enable --no-open
fi
if [ "$FRESH_INSTALL" -eq 1 ]; then
	echo "agenthail: installing supervised daemon"
	SERVICE_INSTALLED=1
	"$INSTALL_DIR/agenthail" daemon install
fi

if [ "${AGENTHAIL_INSTALL_TEST_FAIL_AFTER_ACTIVATION:-0}" = "1" ]; then
	echo "error: injected post-activation failure" >&2
	false
fi

if [ "$REINSTALL_SERVICE" -eq 1 ]; then
	echo "agenthail: reinstalling supervised daemon"
	"$INSTALL_DIR/agenthail" daemon install
elif [ "$RESTART_DAEMON" -eq 1 ]; then
	echo "agenthail: restarting daemon with the upgraded binary"
	"$INSTALL_DIR/agenthail" daemon start
fi

if [ "${#OWNED_WRAPPERS[@]}" -gt 0 ]; then
	for wrapper in "${OWNED_WRAPPERS[@]}"; do
		if [ "$wrapper" != "$INSTALL_DIR/agenthail" ]; then
			rm -f "$wrapper"
		fi
	done
fi

launchctl bootout "gui/$UID/com.agenthail.menubar" >/dev/null 2>&1 || true
rm -f "$LEGACY_MENUBAR_PLIST"
if [ "${AGENTHAIL_SKIP_MAC_APP_LAUNCH:-0}" != "1" ]; then
	QUIT_MAC_APPS="$("$REPO_DIR/packaging/scripts/quit-agenthail-apps" || true)"
	SERVICE_OUTPUT="$($DATA_DIR/Agenthail.app/Contents/MacOS/Agenthail service enable 2>&1 || true)"
	if [ "$SERVICE_OUTPUT" = "requiresApproval" ]; then
		echo "agenthail: menu bar login item needs approval in System Settings"
	fi
	if [ -n "$QUIT_MAC_APPS" ]; then
		open -gj --env MAC_APP_QUIET=1 -a "$DATA_DIR/Agenthail.app" || true
	elif [ "$FRESH_MAC_APP" -eq 1 ]; then
		open -a "$DATA_DIR/Agenthail.app" || true
	fi
fi

INSTALL_SUCCEEDED=1
rm -rf "$PREVIOUS_DIR"
rm -f "$TARGET_WRAPPER_BACKUP"
trap - EXIT

# Remove old claude-worker wrapper if present
rm -f "$INSTALL_DIR/claude-worker" 2>/dev/null || true

SKILL_SOURCE="$DATA_DIR/skills/agenthail-operations"
SKILL_LINKS=()
if [ "$INSTALL_SKILL" -eq 1 ] && [ -f "$SKILL_SOURCE/SKILL.md" ]; then
	for runtime_dir in "${CLAUDE_CONFIG_DIR:-$HOME/.claude}" "${CODEX_HOME:-$HOME/.codex}" "$HOME/.hermes"; do
		[ -d "$runtime_dir" ] || continue
		link="$runtime_dir/skills/agenthail-operations"
		if [ -e "$link" ] && [ "$(readlink "$link" 2>/dev/null)" != "$SKILL_SOURCE" ]; then
			echo "warning: $link exists and is not an agenthail symlink; leaving it alone" >&2
			continue
		fi
		mkdir -p "$runtime_dir/skills"
		ln -sfn "$SKILL_SOURCE" "$link"
		SKILL_LINKS+=("$link")
	done
fi

echo ""
echo "installed: agenthail $INSTALL_DIR/agenthail"
echo "  sidecar:  $DATA_DIR/sidecar.py"
echo "  python:   $PYTHON_BIN"
echo "  cookies:  $DATA_DIR/cookie.mjs"
echo "  mac app:  $DATA_DIR/Agenthail.app"
if [ -f "$SKILL_SOURCE/SKILL.md" ]; then
  echo "  skill:    $SKILL_SOURCE/SKILL.md"
fi
if [ "${#SKILL_LINKS[@]}" -gt 0 ]; then
  for link in "${SKILL_LINKS[@]}"; do
    echo "  linked:   $link"
  done
fi
echo ""
echo "verify:    agenthail doctor"
echo ""
echo "Claude Code:"
CLAUDE_REMOTE_CONTROL=""
CLAUDE_SETTINGS="${CLAUDE_CONFIG_DIR:-$HOME/.claude}/settings.json"
if [ -f "$CLAUDE_SETTINGS" ]; then
	CLAUDE_REMOTE_CONTROL="$("$PYTHON_BIN" - "$CLAUDE_SETTINGS" <<'PY' 2>/dev/null || true
import json
import sys

try:
    with open(sys.argv[1], encoding="utf-8") as handle:
        enabled = json.load(handle).get("remoteControlAtStartup") is True
except (OSError, ValueError, TypeError):
    enabled = False
print("enabled" if enabled else "disabled")
PY
)"
fi
if [ "$CLAUDE_REMOTE_CONTROL" = "enabled" ]; then
	echo "  Remote Control is enabled for all sessions."
else
	echo "  Open Claude Code, run /config, and enable Remote Control for all sessions."
fi
echo "Codex Desktop:"
echo "  agenthail launch codex       # launch with the local control bridge"
echo "Codex without Desktop:"
echo "  agenthail thread create codex \"task\" --json   # runs on Codex's app-server daemon"
echo "  agenthail codex              # interactive terminal on the daemon"
echo ""
echo "data dir:  ~/.agenthail/ (registry.db, daemon.pid, daemon.log)"

if [[ ":$PATH:" != *":$INSTALL_DIR:"* ]]; then
  echo ""
  echo "NOTE: $INSTALL_DIR is not on your PATH. Add it:"
  echo "  export PATH=\"$INSTALL_DIR:\$PATH\""
fi
