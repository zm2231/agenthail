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
fixtures="$HOME/.agenthail-pkg-fixtures"
front_app="$fixtures/Front.app"
front_process="$fixtures/front-process"
front_fixture_pid=""
front_trace=""
front_trace_pid=""
front_trace_end=""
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
	state="$(ps -p "$1" -o stat= 2>/dev/null | tr -d ' ' || true)"
	[ -n "$state" ] && [ "${state#Z}" = "$state" ]
}
front_bundle() {
	lsappinfo info -only bundleid "$(lsappinfo front)" 2>/dev/null | sed -n 's/^"CFBundleIdentifier"="\(.*\)"$/\1/p'
}
front_pid() {
	lsappinfo info -only pid "$(lsappinfo front)" 2>/dev/null | sed -n 's/^"pid"=\([0-9][0-9]*\)$/\1/p'
}
now_ms() {
	perl -MTime::HiRes=time -e 'printf "%.0f\n", time * 1000' 2>/dev/null || echo "$(date +%s)000"
}
# lsappinfo, given a second to answer, so a stall shows as a gap in a trace instead of ending it.
lsappinfo_quick() {
	perl -e 'alarm 1; exec @ARGV or exit 127' lsappinfo "$@" 2>/dev/null || true
}
# Records "ms pid bundle-id" of the front app every 250 ms until $2 exists, for at most 150 seconds.
trace_front() {
	local i asn
	for ((i = 0; i < 600; i++)); do
		[ -e "$2" ] && return 0
		asn="$(lsappinfo_quick front)"
		printf '%s %s %s\n' "$(now_ms)" \
			"$(lsappinfo_quick info -only pid "$asn" | sed -n 's/^"pid"=\([0-9][0-9]*\)$/\1/p')" \
			"$(lsappinfo_quick info -only bundleid "$asn" | sed -n 's/^"CFBundleIdentifier"="\(.*\)"$/\1/p')" >>"$1"
		sleep 0.25
	done
}
begin_front_trace() {
	front_trace="$fixtures/front-$1.txt"
	rm -f "$front_trace" "$front_trace.done"
	trace_front "$front_trace" "$front_trace.done" &
	front_trace_pid=$!
}
end_front_trace() {
	front_trace_end="$(now_ms)"
	touch "$front_trace.done"
	wait "$front_trace_pid"
	front_trace_pid=""
}
print_front_trace() {
	awk 'NR == 1 { t0 = $1 } { printf "%7d ms  pid %-7s %s\n", $1 - t0, $2, $3 }' "$1"
}
# Puts a fixture app in front. "bundled" opens the fixture as an app; "plain" runs its
# executable from the shell, a foreground app with no bundle, as a game or JVM app is.
start_front() {
	if [ "$1" = bundled ]; then
		open -n "$front_app" --args "Bundled front app"
		for _ in {1..30}; do
			front_fixture_pid="$({ pgrep -u "$UID" -f "^$front_app/Contents/MacOS/Front" || true; } | head -n 1)"
			[ -n "$front_fixture_pid" ] && break
			sleep 1
		done
	else
		"$front_process" "Front process without a bundle" >/dev/null 2>&1 &
		front_fixture_pid=$!
	fi
	for _ in {1..30}; do
		[ -n "$front_fixture_pid" ] && [ "$(front_pid)" = "$front_fixture_pid" ] && break
		sleep 1
	done
	if [ -z "$front_fixture_pid" ] || [ "$(front_pid)" != "$front_fixture_pid" ]; then
		echo "error: the $1 front app [$front_fixture_pid] did not come to the front; [$(front_bundle)] is in front" >&2
		exit 1
	fi
	# The front settles before an install starts, so any app taking it later is the install's doing.
	for _ in {1..12}; do
		sleep 0.25
		[ "$(front_pid)" = "$front_fixture_pid" ] && continue
		echo "error: the $1 front app [$front_fixture_pid] lost the front to [$(front_pid) $(front_bundle)] before the install" >&2
		exit 1
	done
}
stop_front() {
	[ -n "$front_fixture_pid" ] || return 0
	kill -TERM "$front_fixture_pid" >/dev/null 2>&1 || true
	for _ in {1..30}; do
		is_alive "$front_fixture_pid" || break
		sleep 1
	done
	front_fixture_pid=""
}
# Relaunches a copy of the installed app as postinstall reopens it, with
# scripts/fixtures/activation-log.m loaded, and prints each AppKit call that
# activates the app, hides or shows it, changes its activation policy or orders a
# window front, with when the app became active. The copy has its own bundle id and home.
explain_activation() {
	local flags copy home log app_pid trace lsregister
	lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
	flags="$(sed -n 's|^quiet) run_user /usr/bin/open \(.*\) -a /Applications/Agenthail.app.*|\1|p' "$ROOT/packaging/scripts/postinstall")"
	[ -n "$flags" ] || { echo "postinstall has no quiet reopen to explain"; return 0; }
	read -r -a flags <<<"$flags"
	copy="$fixtures/AgenthailTrace.app"
	home="$fixtures/trace-home"
	log="$fixtures/activation.txt"
	trace="$fixtures/trace-front.txt"
	rm -rf "$copy" "$home" "$log" "$trace" "$trace.done"
	mkdir -p "$home"
	clang -dynamiclib -fobjc-arc -framework AppKit -o "$fixtures/activation-log.dylib" "$ROOT/scripts/fixtures/activation-log.m"
	ditto /Applications/Agenthail.app "$copy"
	mv "$copy/Contents/MacOS/Agenthail" "$copy/Contents/MacOS/AgenthailTrace"
	plutil -replace CFBundleExecutable -string AgenthailTrace "$copy/Contents/Info.plist"
	plutil -replace CFBundleIdentifier -string com.agenthail.trace "$copy/Contents/Info.plist"
	plutil -remove CFBundleURLTypes "$copy/Contents/Info.plist"
	plutil -insert LSEnvironment -json "{\"DYLD_INSERT_LIBRARIES\":\"$fixtures/activation-log.dylib\",\"AGENTHAIL_ACTIVATION_LOG\":\"$log\"}" "$copy/Contents/Info.plist"
	codesign --force --deep --sign - "$copy" >/dev/null 2>&1
	"$lsregister" -f "$copy" >/dev/null 2>&1
	trace_front "$trace" "$trace.done" &
	sleep 1
	echo "explain: open ${flags[*]} -a <copy> at $(now_ms)"
	open "${flags[@]}" --env HOME="$home" --env DYLD_INSERT_LIBRARIES="$fixtures/activation-log.dylib" --env AGENTHAIL_ACTIVATION_LOG="$log" -a "$copy"
	sleep 15
	touch "$trace.done"
	app_pid="$(pgrep -u "$UID" -f "^$copy/Contents/MacOS/AgenthailTrace" | head -n 1)"
	[ -z "$app_pid" ] || kill -TERM "$app_pid"
	sleep 2
	echo "explain: front app every 250 ms (ms since the first sample, at $(head -n 1 "$trace" | cut -d' ' -f1)):"
	print_front_trace "$trace"
	echo "explain: AppKit calls in the relaunched app (@HIT epoch-ms call, then its stack):"
	if [ -s "$log" ]; then cat "$log"; else echo "explain: nothing logged; the library was not loaded"; fi
	"$lsregister" -u "$copy" >/dev/null 2>&1
	rm -rf "$copy" "$home"
}
# Fails unless the app in front at the start of $1 stayed in front: Agenthail must not
# be in front in any sample, from the install until 15 seconds after it.
check_front_kept() {
	echo "front app every 250 ms, $1:"
	print_front_trace "$front_trace"
	if ! awk -v end="$front_trace_end" 'NF < 2 { next } seen && $1 - last > 3500 { exit 1 } { last = $1; seen = 1 } END { exit !(seen && end - last < 3500) }' "$front_trace"; then
		echo "error: the front app was not identified through the $1: a gap of more than 3.5 seconds" >&2
		exit 1
	fi
	if grep -q ' com.agenthail.app$' "$front_trace" || [ "$(awk 'NF >= 2 { pid = $2 } END { print pid }' "$front_trace")" != "$2" ]; then
		echo "error: the front app [$2] did not stay in front through the $1" >&2
		(set +eE; trap - ERR; explain_activation)
		exit 1
	fi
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
	[ -z "$front_fixture_pid" ] || kill -TERM "$front_fixture_pid" >/dev/null 2>&1 || true
	[ -z "$front_trace" ] || touch "$front_trace.done"
	[ -z "$front_trace_pid" ] || wait "$front_trace_pid" 2>/dev/null || true
	rm -f "$legacy_marker" "$unrelated_marker"
	rm -rf "$fixtures"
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
# An app, and a foreground process with no bundle, for the person to be working in
# while an update reopens Agenthail.
rm -rf "$fixtures"
mkdir -p "$front_app/Contents/MacOS"
plutil -create xml1 "$front_app/Contents/Info.plist"
plutil -insert CFBundleIdentifier -string com.agenthail.test.front "$front_app/Contents/Info.plist"
plutil -insert CFBundleExecutable -string Front "$front_app/Contents/Info.plist"
plutil -insert CFBundlePackageType -string APPL "$front_app/Contents/Info.plist"
swiftc "$ROOT/scripts/fixtures/front-app.swift" -o "$front_app/Contents/MacOS/Front"
cp "$front_app/Contents/MacOS/Front" "$front_process"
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
if missing_json="$(trap - ERR; /usr/local/bin/agenthail doctor --json 2>/dev/null)"; then
	echo "error: doctor stayed healthy with Codex turned on and not installed" >&2
	exit 1
fi
jq -e '(.ok | not) and ([.surfaces[] | select(.ok | not) | .surface] == ["codex"])' <<<"$missing_json" >/dev/null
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
stale_app="$(cd "$stale_app" && pwd -P)"
# Opened quiet, as postinstall reopens the app, so only the update can bring an
# Agenthail app in front of the fixture below.
open -g --env MAC_APP_QUIET=1 --stdout "$TMPDIR/agenthail-pkg-stale.log" --stderr "$TMPDIR/agenthail-pkg-stale.log" "$stale_app"
for _ in {1..30}; do
	stale_pid="$(tr -d '[:space:]' <"$HOME/.agenthail/menu-app.lock" 2>/dev/null || true)"
	fixture_is_running "$stale_pid" "$stale_app/Contents/MacOS/Agenthail" && break
	sleep 1
done
if ! fixture_is_running "$stale_pid" "$stale_app/Contents/MacOS/Agenthail"; then
	echo "error: the copy opened from $stale_app did not take the app lock; [$stale_pid] holds it" >&2
	exit 1
fi
start_front bundled
before_upgrade="$(stat -f %i "$daemon_exe")"
begin_front_trace bundled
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
# The reopened app comes back behind the app in front and never takes the front.
sleep 15
end_front_trace
check_front_kept "update with an app in front" "$front_fixture_pid"
(set +eE; trap - ERR; explain_activation)
stop_front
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

# The same with a foreground process that has no bundle in front.
start_front plain
begin_front_trace plain
sudo installer -pkg "$pkg" -target /
reopened_pid=""
for _ in {1..30}; do
	reopened_pid="$({ pgrep -u "$UID" -f '^/Applications/Agenthail.app/Contents/MacOS/Agenthail$' || true; } | head -n 1)"
	[ -n "$reopened_pid" ] && [ "$reopened_pid" != "$upgraded_menu_pid" ] && break
	sleep 1
done
test -n "$reopened_pid" && test "$reopened_pid" != "$upgraded_menu_pid"
sleep 15
end_front_trace
check_front_kept "update with a process without a bundle in front" "$front_fixture_pid"
stop_front
upgraded_menu_pid="$reopened_pid"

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
