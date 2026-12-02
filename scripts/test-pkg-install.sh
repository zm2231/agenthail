#!/usr/bin/env bash
set -Eeuo pipefail
report_failure() {
	status=$?
	echo "error: package install test failed at line $1: $2" >&2
	tail -n 120 /var/log/install.log >&2 2>/dev/null || true
	tail -n 120 "${TMPDIR:-/tmp}/agenthail-pkg-menu.log" >&2 2>/dev/null || true
	for report in "$HOME"/Library/Logs/DiagnosticReports/Agenthail*.ips; do
		[ ! -f "$report" ] || cat "$report" >&2
	done
	exit "$status"
}
trap 'report_failure "$LINENO" "$BASH_COMMAND"' ERR

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
daemon_bundle="/Library/Application Support/Agenthail/Agenthail Daemon.app"
daemon_exe="$daemon_bundle/Contents/MacOS/agenthail"
pkg="${1:?usage: scripts/test-pkg-install.sh <Agenthail.pkg>}"
pkg="$(cd "$(dirname "$pkg")" && pwd)/$(basename "$pkg")"
expected_revision="${AGENTHAIL_EXPECTED_REVISION:-$(git rev-parse HEAD)}"
legacy_app=""
unrelated_app=""
legacy_pid=""
unrelated_pid=""
stale_app=""
stale_pid=""
legacy_marker="$HOME/.agenthail/legacy-fixture-started"
unrelated_marker="$HOME/.agenthail/unrelated-fixture-started"
fixture_is_running() {
	local pid="$1"
	local executable="$2"
	[[ "$pid" =~ ^[0-9]+$ ]] || return 1
	kill -0 "$pid" 2>/dev/null || return 1
	lsof -a -p "$pid" -d txt -Fn 2>/dev/null | grep -Fqx "n$executable"
}
is_alive() {
	local state
	state="$(ps -p "$1" -o stat= 2>/dev/null | tr -d ' ')"
	[ -n "$state" ] && [ "${state#Z}" = "$state" ]
}
front_bundle() {
	lsappinfo info -only bundleid "$(lsappinfo front)" 2>/dev/null | sed -n 's/^"CFBundleIdentifier"="\(.*\)"$/\1/p'
}
service_daemon_pid() {
	launchctl print "gui/$UID/com.agenthail.daemon" | awk '/^[[:space:]]*pid = [0-9]+/{print $3; exit}'
}
assert_supervised_daemon() {
	local pid
	pid="$(service_daemon_pid)"
	[[ "$pid" =~ ^[0-9]+$ ]]
	test "$(cat "$HOME/.agenthail/daemon.pid")" = "$pid"
	ps -p "$pid" -o command= | grep -Fq "$daemon_exe daemon-run"
	test "$({ pgrep -u "$UID" -fx "$daemon_exe daemon-run" || true; } | wc -l | tr -d ' ')" = 1
}
cleanup_fixtures() {
	[ -z "$legacy_pid" ] || ! fixture_is_running "$legacy_pid" "$legacy_app/Contents/MacOS/Agenthail" || kill -TERM "$legacy_pid" >/dev/null 2>&1 || true
	[ -z "$unrelated_pid" ] || ! fixture_is_running "$unrelated_pid" "$unrelated_app/Contents/MacOS/Agenthail" || kill -TERM "$unrelated_pid" >/dev/null 2>&1 || true
	[ -z "$stale_pid" ] || ! fixture_is_running "$stale_pid" "$stale_app/Contents/MacOS/Agenthail" || kill -TERM "$stale_pid" >/dev/null 2>&1 || true
	rm -f "$legacy_marker" "$unrelated_marker"
}
trap cleanup_fixtures EXIT

mkdir -p "$HOME/.codex"
# A package from before the daemon bundle left a bare executable and a
# LaunchAgent that runs it; this one replaces both.
legacy_daemon="/Library/Application Support/Agenthail/agenthail"
plist="$HOME/Library/LaunchAgents/com.agenthail.daemon.plist"
sudo mkdir -p "/Library/Application Support/Agenthail"
sudo cp /usr/bin/true "$legacy_daemon"
mkdir -p "$HOME/Library/LaunchAgents"
plutil -create xml1 "$plist"
plutil -insert Label -string com.agenthail.daemon "$plist"
plutil -insert ProgramArguments -json "[\"$legacy_daemon\",\"daemon-run\"]" "$plist"
# The native app it replaces is running and holds the app lock, which the new
# app would otherwise find and exit on.
legacy_app=/Applications/Agenthail.app
mkdir -p "$legacy_app/Contents/MacOS"
plutil -create xml1 "$legacy_app/Contents/Info.plist"
plutil -insert CFBundleIdentifier -string com.agenthail.app "$legacy_app/Contents/Info.plist"
plutil -insert CFBundleExecutable -string Agenthail "$legacy_app/Contents/Info.plist"
plutil -insert CFBundlePackageType -string APPL "$legacy_app/Contents/Info.plist"
swiftc "$ROOT/scripts/fixtures/native-app.swift" -o "$legacy_app/Contents/MacOS/Agenthail"
rm -f "$legacy_marker"
open -g -j "$legacy_app"
for _ in {1..30}; do
	[ -s "$legacy_marker" ] && break
	sleep 1
done
test -s "$legacy_marker"
legacy_pid="$(tr -d '[:space:]' <"$legacy_marker")"
fixture_is_running "$legacy_pid" "$legacy_app/Contents/MacOS/Agenthail"
test "$(tr -d '[:space:]' <"$HOME/.agenthail/menu-app.lock")" = "$legacy_pid"
sudo installer -pkg "$pkg" -target /
test ! -e "/Library/Application Support/Agenthail/.staged.noindex"
codesign --verify --strict "$daemon_bundle"
test ! -e "$legacy_daemon"
test "$(plutil -extract ProgramArguments.0 raw -o - "$plist")" = "$daemon_exe"

test -x /usr/local/bin/agenthail
test -x /usr/local/bin/agenthail-uninstall
test -x "/Library/Application Support/Agenthail/runtime/python/bin/python3"
test -x "/Library/Application Support/Agenthail/runtime/node/bin/node"
test -f "/Library/Application Support/Agenthail/claude-host/host.mjs"
test -f "/Library/Application Support/Agenthail/claude-host/checker.mjs"
test -f "/Library/Application Support/Agenthail/browser-host/host.mjs"
test -f "/Library/Application Support/Agenthail/extension-host/host.mjs"
test -x /Applications/Agenthail.app/Contents/MacOS/Agenthail
for _ in {1..5}; do
	menu_count="$({ pgrep -u "$UID" -f '^/Applications/Agenthail.app/Contents/MacOS/Agenthail$' || true; } | wc -l | tr -d ' ')"
	[ "$menu_count" = 1 ] && break
	sleep 1
done
if [ "$menu_count" = 0 ]; then
	/Applications/Agenthail.app/Contents/MacOS/Agenthail >"$TMPDIR/agenthail-pkg-menu.log" 2>&1 &
fi
for _ in {1..30}; do
	menu_count="$({ pgrep -u "$UID" -f '^/Applications/Agenthail.app/Contents/MacOS/Agenthail$' || true; } | wc -l | tr -d ' ')"
	[ "$menu_count" = 1 ] && break
	sleep 1
done
if [ "$menu_count" != 1 ]; then
	cat "$TMPDIR/agenthail-pkg-menu.log" 2>/dev/null || true
	ps -axo pid=,command= | grep 'Agenthail.app/Contents/MacOS/Agenthail' || true
fi
test "$menu_count" = 1
menu_pid="$(pgrep -u "$UID" -f '^/Applications/Agenthail.app/Contents/MacOS/Agenthail$')"
if is_alive "$legacy_pid"; then
	echo "error: the native app ($legacy_pid) was still running after the package replaced it" >&2
	exit 1
fi
test "$menu_pid" != "$legacy_pid"
test "$(tr -d '[:space:]' <"$HOME/.agenthail/menu-app.lock")" = "$menu_pid"
legacy_pid=""
rm -f "$legacy_marker"
/Applications/Agenthail.app/Contents/MacOS/Agenthail >"$TMPDIR/agenthail-pkg-second.log" 2>&1 &
second_pid=$!
for _ in {1..30}; do
	is_alive "$second_pid" || break
	sleep 1
done
if is_alive "$second_pid"; then
	echo "error: a second launch ($second_pid) kept running beside the app ($menu_pid)" >&2
	kill -TERM "$second_pid" >/dev/null 2>&1 || true
	exit 1
fi
second_status=0
wait "$second_pid" || second_status=$?
test "$second_status" = 0
is_alive "$menu_pid"
test "$({ pgrep -u "$UID" -f '^/Applications/Agenthail.app/Contents/MacOS/Agenthail$' || true; } | wc -l | tr -d ' ')" = 1
unrelated_app="$TMPDIR/AgenthailUnrelated.app"
mkdir -p "$unrelated_app/Contents/MacOS"
unrelated_app="$(cd "$unrelated_app" && pwd -P)"
cp /Applications/Agenthail.app/Contents/Info.plist "$unrelated_app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c 'Set :CFBundleIdentifier com.agenthail.unrelated-fixture' "$unrelated_app/Contents/Info.plist"
swiftc "$ROOT/scripts/fixtures/native-app.swift" -o "$unrelated_app/Contents/MacOS/Agenthail"
rm -f "$unrelated_marker"
open -g -j -n "$unrelated_app"
for _ in {1..30}; do
	[ -s "$unrelated_marker" ] && break
	sleep 1
done
test -s "$unrelated_marker"
sleep 2
unrelated_pid="$(tr -d '[:space:]' <"$unrelated_marker")"
fixture_is_running "$unrelated_pid" "$unrelated_app/Contents/MacOS/Agenthail"
test "$(/usr/local/bin/agenthail version --json | jq -r .revision)" = "$expected_revision"
test -L "$HOME/.codex/skills/agenthail-operations"

if ! /usr/local/bin/agenthail daemon status >/dev/null 2>&1; then
	/usr/local/bin/agenthail daemon install
fi
/usr/local/bin/agenthail daemon status
/usr/local/bin/agenthail dashboard status
test "$(jq -r .enabled "$HOME/.agenthail/dashboard.json")" = "true"
assert_supervised_daemon
menu_pid="$(pgrep -u "$UID" -f '^/Applications/Agenthail.app/Contents/MacOS/Agenthail$')"
daemon_pid_before_menu_relaunch="$(cat "$HOME/.agenthail/daemon.pid")"
kill -TERM "$menu_pid"
for _ in {1..30}; do
	kill -0 "$menu_pid" 2>/dev/null || break
	sleep 1
done
if kill -0 "$menu_pid" 2>/dev/null; then
	echo "error: the menu app ($menu_pid) was still running 30s after TERM" >&2
	exit 1
fi
# Nothing relaunches the menu app once it quits: it has no LaunchAgent, and its
# login item runs only at login. So the test starts the next copy itself.
/Applications/Agenthail.app/Contents/MacOS/Agenthail >"$TMPDIR/agenthail-pkg-menu.log" 2>&1 &
relaunched_pid=$!
for _ in {1..30}; do
	menu_pids="$({ pgrep -u "$UID" -f '^/Applications/Agenthail.app/Contents/MacOS/Agenthail$' || true; } | xargs)"
	[ "$menu_pids" = "$relaunched_pid" ] && break
	kill -0 "$relaunched_pid" 2>/dev/null || break
	sleep 1
done
if [ "$menu_pids" != "$relaunched_pid" ]; then
	if kill -0 "$relaunched_pid" 2>/dev/null; then
		echo "error: the relaunched menu app ($relaunched_pid) is running alongside [$menu_pids]" >&2
	else
		relaunched_status=0
		wait "$relaunched_pid" || relaunched_status=$?
		echo "error: the relaunched menu app exited with status $relaunched_status; running: [$menu_pids]" >&2
	fi
	ps -axo pid=,ppid=,stat=,command= | grep -i '[A]genthail' >&2 || true
	lsof "$HOME/.agenthail/menu-app.lock" >&2 2>/dev/null || true
	cat "$TMPDIR/agenthail-pkg-menu.log" >&2 2>/dev/null || true
	exit 1
fi
menu_pid="$relaunched_pid"
assert_supervised_daemon
test "$(cat "$HOME/.agenthail/daemon.pid")" = "$daemon_pid_before_menu_relaunch"
dashboard_token="$HOME/.agenthail/dashboard.token"
old_token_hash="$(shasum -a 256 "$dashboard_token" | awk '{print $1}')"
mv "$dashboard_token" "$TMPDIR/dashboard.token.before-rotation"
/usr/local/bin/agenthail daemon restart
for _ in {1..30}; do
	[ -s "$dashboard_token" ] && [ "$(shasum -a 256 "$dashboard_token" | awk '{print $1}')" != "$old_token_hash" ] && break
	sleep 1
done
test -s "$dashboard_token"
test "$(shasum -a 256 "$dashboard_token" | awk '{print $1}')" != "$old_token_hash"
dashboard_port="$(jq -r '.listen | split(":") | last' "$HOME/.agenthail/dashboard.json")"
# Between reconnect steps the app can briefly hold no connection, so it must stay connected.
held=0
for _ in {1..30}; do
	if lsof -nP -a -p "$menu_pid" -iTCP:"$dashboard_port" -sTCP:ESTABLISHED >/dev/null 2>&1; then
		held=$((held + 1))
		[ "$held" -ge 3 ] && break
	else
		held=0
	fi
	sleep 1
done
test "$held" -ge 3
assert_supervised_daemon
first_pid="$(cat "$HOME/.agenthail/daemon.pid")"
# The runner has neither Codex, Claude Code nor Devin, and nothing signed into
# Notion. Sign-in off and an agent not installed are each a stated limit, so
# doctor is healthy; only an agent turned on and missing fails it.
/usr/local/bin/agenthail signin use notion none >/dev/null
/usr/local/bin/agenthail signin use claude none >/dev/null
doctor_json="$(/usr/local/bin/agenthail doctor --json)"
jq -e '.ok and all(.surfaces[]; .ok and .error == null) and ((["codex", "claude", "devin", "notion"] - [.surfaces[].surface]) == [])' <<<"$doctor_json" >/dev/null
jq -e '[.surfaces[] | select(.surface == "codex" or .surface == "devin") | select((.agentUnavailable // "") != "")] | length == 2' <<<"$doctor_json" >/dev/null
/usr/local/bin/agenthail agents use codex off >/dev/null
jq -e '.ok and any(.surfaces[]; .surface == "codex" and .ok and (.agentOff // "") != "")' <<<"$(/usr/local/bin/agenthail doctor --json)" >/dev/null
/usr/local/bin/agenthail agents use codex on >/dev/null
if missing_json="$(/usr/local/bin/agenthail doctor --json)"; then
	echo "error: doctor stayed healthy with Codex turned on and not installed" >&2
	exit 1
fi
jq -e '(.ok | not) and any(.surfaces[]; .surface == "codex" and (.ok | not))' <<<"$missing_json" >/dev/null
jq -e 'any(.agents[]; .id == "codex" and .mode == "on" and .state == "missing")' <<<"$(/usr/local/bin/agenthail agents --json)" >/dev/null
/usr/local/bin/agenthail agents use codex auto >/dev/null
# launchd runs the daemon from its bundle, so the grants it reads are the
# bundle's, whichever of them this machine has.
jq -e --arg holder "$daemon_bundle" '.permissions.holder == $holder and .permissions.problem == null and (.permissions.grants | length == 3) and all(.permissions.grants[]; .state != "unknown")' <<<"$doctor_json" >/dev/null
test "$(plutil -extract EnvironmentVariables.AGENTHAIL_PYTHON raw -o - "$plist")" = "/Library/Application Support/Agenthail/runtime/python/bin/python3"
test "$(plutil -extract EnvironmentVariables.AGENTHAIL_SIDECAR raw -o - "$plist")" = "/Library/Application Support/Agenthail/sidecar.py"
launchctl bootout "gui/$UID/com.agenthail.daemon" >/dev/null 2>&1 || true
# A registry at version 10 had none of the presentation triggers, and SQLite
# will not drop a column a trigger names, so remove them before faking it.
sqlite3 "$HOME/.agenthail/registry.db" "SELECT 'DROP TRIGGER \"' || name || '\";' FROM sqlite_schema WHERE type='trigger' AND name LIKE 'catalog_presentation_version_%'" | sqlite3 "$HOME/.agenthail/registry.db"
sqlite3 "$HOME/.agenthail/registry.db" <<'SQL'
ALTER TABLE routes DROP COLUMN active;
ALTER TABLE routes DROP COLUMN once_only;
ALTER TABLE message_queue DROP COLUMN evidence;
ALTER TABLE message_queue DROP COLUMN operation;
ALTER TABLE session_journal_state DROP COLUMN seed_status;
ALTER TABLE session_journal_state DROP COLUMN seed_seq;
PRAGMA user_version=10;
SQL
# A copy run from another path holds the app lock when the upgrade starts.
kill -TERM "$menu_pid"
for _ in {1..30}; do
	is_alive "$menu_pid" || break
	sleep 1
done
if is_alive "$menu_pid"; then
	echo "error: the app ($menu_pid) was still running 30s after TERM" >&2
	exit 1
fi
stale_app="$TMPDIR/Stale Copy/Agenthail.app"
rm -rf "$(dirname "$stale_app")"
mkdir -p "$(dirname "$stale_app")"
ditto /Applications/Agenthail.app "$stale_app"
"$stale_app/Contents/MacOS/Agenthail" >"$TMPDIR/agenthail-pkg-stale.log" 2>&1 &
stale_pid=$!
for _ in {1..30}; do
	[ "$(tr -d '[:space:]' <"$HOME/.agenthail/menu-app.lock" 2>/dev/null)" = "$stale_pid" ] && break
	sleep 1
done
test "$(tr -d '[:space:]' <"$HOME/.agenthail/menu-app.lock")" = "$stale_pid"
# Launched from a shell, the stale copy activates itself; put Finder in front
# so the upgrade has something other than Agenthail to stay behind.
open -a Finder
for _ in {1..30}; do
	[ "$(front_bundle)" = com.apple.finder ] && break
	sleep 1
done
front_before_upgrade="$(front_bundle)"
if [ "$front_before_upgrade" != com.apple.finder ]; then
	echo "error: Finder did not come to the front before the upgrade: [$front_before_upgrade]" >&2
	exit 1
fi
before_upgrade="$(stat -f %i "$daemon_exe")"
sudo installer -pkg "$pkg" -target /
test ! -e "/Library/Application Support/Agenthail/.staged.noindex"
codesign --verify --strict "$daemon_bundle"
test "$(stat -f %i "$daemon_exe")" != "$before_upgrade"
/usr/local/bin/agenthail daemon status
/usr/local/bin/agenthail queue list --all --json >/dev/null
test "$(sqlite3 "$HOME/.agenthail/registry.db" "SELECT COUNT(*) FROM pragma_table_info('routes') WHERE name='active'")" = "1"
test "$(sqlite3 "$HOME/.agenthail/registry.db" "SELECT COUNT(*) FROM pragma_table_info('routes') WHERE name='once_only'")" = "1"
test "$(sqlite3 "$HOME/.agenthail/registry.db" "SELECT COUNT(*) FROM pragma_table_info('message_queue') WHERE name='evidence'")" = "1"
test "$(sqlite3 "$HOME/.agenthail/registry.db" "SELECT COUNT(*) FROM pragma_table_info('message_queue') WHERE name='operation'")" = "1"
test "$(sqlite3 "$HOME/.agenthail/registry.db" 'PRAGMA user_version')" = "$(/usr/local/bin/agenthail version --json | jq -r .schemaVersion)"
test "$(sqlite3 "$HOME/.agenthail/registry.db" "SELECT COUNT(*) FROM pragma_table_info('session_journal_state') WHERE name='seed_status'")" = "1"
test "$(sqlite3 "$HOME/.agenthail/registry.db" "SELECT COUNT(*) FROM pragma_table_info('session_journal_state') WHERE name='seed_seq'")" = "1"
test "$(sqlite3 "$HOME/.agenthail/registry.db" "SELECT COUNT(*) FROM pragma_table_info('session_journal_state') WHERE name='seed_identity'")" = "1"
test "$(sqlite3 "$HOME/.agenthail/registry.db" "SELECT COUNT(*) FROM pragma_table_info('catalog_sessions') WHERE name='discovery_failures'")" = "1"
test "$(sqlite3 "$HOME/.agenthail/registry.db" "SELECT COUNT(*) FROM pragma_table_info('launcher_pending') WHERE name='alias'")" = "1"
sleep 2
test "$({ pgrep -u "$UID" -f '^/Applications/Agenthail.app/Contents/MacOS/Agenthail$' || true; } | wc -l | tr -d ' ')" = 1
upgraded_menu_pid="$(pgrep -u "$UID" -f '^/Applications/Agenthail.app/Contents/MacOS/Agenthail$')"
test "$menu_pid" != "$upgraded_menu_pid"
test "$(tr -d '[:space:]' <"$HOME/.agenthail/menu-app.lock")" = "$upgraded_menu_pid"
# The reopened app comes back behind the app in front: it shows its window
# without activating once it has been hidden, or within 5 seconds.
sleep 6
front_after_upgrade="$(front_bundle)"
if [ "$front_after_upgrade" != "$front_before_upgrade" ]; then
	echo "error: the frontmost app was [$front_before_upgrade] before the upgrade and [$front_after_upgrade] after" >&2
	exit 1
fi
if is_alive "$stale_pid"; then
	echo "error: the copy run from $stale_app ($stale_pid) was still running after the upgrade" >&2
	exit 1
fi
stale_pid=""
rm -rf "$(dirname "$stale_app")"
second_pid="$(cat "$HOME/.agenthail/daemon.pid")"
test "$first_pid" != "$second_pid"
test "$(/usr/local/bin/agenthail version --json | jq -r .revision)" = "$expected_revision"
fixture_is_running "$unrelated_pid" "$unrelated_app/Contents/MacOS/Agenthail"

custom_claude="$HOME/.agenthail-pkg-claude"
custom_codex="$HOME/.agenthail-pkg-codex"
rm -rf "$custom_claude" "$custom_codex"
mkdir -p "$custom_claude" "$custom_codex/skills/unrelated"
ln -s "$custom_codex/skills/unrelated" "$custom_codex/skills/agenthail-other"
CLAUDE_CONFIG_DIR="$custom_claude" CODEX_HOME="$custom_codex" /usr/local/bin/agenthail version >/dev/null
test -L "$custom_claude/skills/agenthail-operations"
test -L "$custom_codex/skills/agenthail-operations"
test "$(stat -f %Lp "$HOME/.agenthail")" = 700
test "$(stat -f %Lp "$HOME/.agenthail/skill-links")" = 600

# An install while the app isn't running leaves it closed.
kill -TERM "$upgraded_menu_pid"
for _ in {1..30}; do
	is_alive "$upgraded_menu_pid" || break
	sleep 1
done
if is_alive "$upgraded_menu_pid"; then
	echo "error: the app ($upgraded_menu_pid) was still running 30s after TERM" >&2
	exit 1
fi
sudo installer -pkg "$pkg" -target /
test ! -e "/Library/Application Support/Agenthail/.reopen-app"
sleep 5
reopened="$({ pgrep -u "$UID" -f '^/Applications/Agenthail.app/Contents/MacOS/Agenthail$' || true; } | xargs)"
if [ -n "$reopened" ]; then
	echo "error: the install opened the app ($reopened), which was not running before it" >&2
	exit 1
fi
/usr/local/bin/agenthail daemon status

sudo /usr/local/bin/agenthail-uninstall
test ! -e "$custom_claude/skills/agenthail-operations" && test ! -L "$custom_claude/skills/agenthail-operations"
test ! -L "$custom_codex/skills/agenthail-operations"
test -L "$custom_codex/skills/agenthail-other"
test ! -e "$HOME/.agenthail/skill-links"
rm -rf "$custom_claude" "$custom_codex"
test ! -e /usr/local/bin/agenthail
test ! -e /usr/local/bin/agenthail-uninstall
test ! -e "/Library/Application Support/Agenthail"
test ! -e /Applications/Agenthail.app
test -d "$HOME/.agenthail"
fixture_is_running "$unrelated_pid" "$unrelated_app/Contents/MacOS/Agenthail"
kill -TERM "$unrelated_pid"
for _ in {1..30}; do
	! fixture_is_running "$unrelated_pid" "$unrelated_app/Contents/MacOS/Agenthail" && break
	sleep 1
done
if fixture_is_running "$unrelated_pid" "$unrelated_app/Contents/MacOS/Agenthail"; then
	echo "error: unrelated fixture did not stop during cleanup" >&2
	exit 1
fi
unrelated_pid=""
rm -f "$unrelated_marker"
if launchctl print "gui/$UID/com.agenthail.daemon" >/dev/null 2>&1; then
	echo "error: daemon service remained loaded after uninstall" >&2
	exit 1
fi

# A first install, with no Agenthail.app before it, opens the app in front.
sudo installer -pkg "$pkg" -target /
test ! -e "/Library/Application Support/Agenthail/.reopen-app"
fresh_pid=""
for _ in {1..30}; do
	fresh_pid="$({ pgrep -u "$UID" -f '^/Applications/Agenthail.app/Contents/MacOS/Agenthail$' || true; } | xargs)"
	[ -n "$fresh_pid" ] && [ "$(front_bundle)" = com.agenthail.app ] && break
	sleep 1
done
front_after_fresh="$(front_bundle)"
if [ -z "$fresh_pid" ] || [ "$front_after_fresh" != com.agenthail.app ]; then
	echo "error: a first install left the app [$fresh_pid] with [$front_after_fresh] in front" >&2
	exit 1
fi
sudo /usr/local/bin/agenthail-uninstall
test ! -e /Applications/Agenthail.app
for _ in {1..30}; do
	is_alive "$fresh_pid" || break
	sleep 1
done
if is_alive "$fresh_pid"; then
	echo "error: the app ($fresh_pid) was still running after uninstall" >&2
	exit 1
fi

echo "package install, upgrade, and uninstall verified"
