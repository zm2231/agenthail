#!/bin/bash
# Agenthail quiet relaunch trace, MODE=current.
#
# Relaunches a scratch copy of the Agenthail app the way the package's postinstall
# does after an update, while another app is in front, and records the front app
# every 250 ms for 15 seconds from the relaunch.
#
#   current: the installed /Applications/Agenthail.app, opened as postinstall in
#            v0.2.209 does: open -g -j --env MAC_APP_QUIET=1
#   fix:     the app built from the fix commit below, opened as the fixed
#            postinstall does: open -g --env MAC_APP_QUIET=1
#
# Four passes, one front app each:
#   1 plain, a bundled app in front (an AppleScript applet this script builds)
#   2 plain, a non-bundled foreground process in front (osascript, no .app)
#   3 and 4 the same under lldb, with a backtrace at every AppKit call that
#     activates the app, hides or unhides it, changes its activation policy or
#     orders a window front. Skipped unless Developer Tools access is enabled,
#     because otherwise macOS asks for a password in a dialog that takes the front.
#
# Isolation: everything lives in a new directory under /tmp. The app copy gets
# its own bundle id (com.agenthail.trace), executable name and scratch HOME, and
# its agenthail:// link handler is removed, so it shares nothing with the
# installed Agenthail. Only processes this script started are stopped, each by
# its recorded pid. On exit it unregisters both scratch bundles from Launch
# Services and deletes the scratch directory and any preferences, saved state
# or caches the two scratch bundle ids created under ~/Library.
#
# Options (environment):
#   SOURCE_APP=/Applications/Agenthail.app   the bundle to copy
#   FIX_BINARY=/path/to/agenthail-rune        fix mode: use this build instead of building
#   PASSES="1 2 3 4"                          which passes to run
#
# Output: printed, and saved to /tmp/agenthail-quiet-trace-<mode>-<time>.txt.

MODE="current"
FIX_REPO="https://github.com/zm2231/agenthail.git"
FIX_COMMIT="8773356380194e8a82bc770d582fc35cefbef0a0"
SOURCE_APP="${SOURCE_APP:-/Applications/Agenthail.app}"
PASSES="${PASSES:-1 2 3 4}"
TRACE_ID=com.agenthail.trace
FRONT_ID=com.agenthail.trace.front
LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister

case "$MODE" in
current) OPEN_FLAGS="-g -j" ;;
fix) OPEN_FLAGS="-g" ;;
*) echo "error: MODE must be current or fix" >&2; exit 64 ;;
esac
if [ "$(uname)" != Darwin ]; then echo "error: run this on the Mac" >&2; exit 64; fi
if ioreg -n Root -d1 2>/dev/null | grep -q '"IOConsoleLocked" = Yes'; then
	echo "error: the screen is locked; unlock it and run again" >&2
	exit 1
fi

WORK="$(mktemp -d /tmp/ah-quiet.XXXXXX)" || exit 1
REPORT="/tmp/agenthail-quiet-trace-$MODE-$(date +%Y%m%d-%H%M%S).txt"
exec > >(tee "$REPORT") 2>&1

APP="$WORK/AgenthailTrace.app"
EXE="$APP/Contents/MacOS/AgenthailTrace"
FRONT_APP="$WORK/TraceFront.app"
SCRATCH_HOME="$WORK/home"
mkdir -p "$SCRATCH_HOME"

app_pid=""
front_pid=""
lldb_pid=""
sampler_pid=""

# Library paths the scratch bundle ids may create; only ones absent now are removed at exit.
library_paths() {
	local id
	for id in "$TRACE_ID" "$FRONT_ID"; do
		printf '%s\n' "$HOME/Library/Preferences/$id.plist" "$HOME/Library/Saved Application State/$id.savedState" \
			"$HOME/Library/Caches/$id" "$HOME/Library/HTTPStorages/$id" "$HOME/Library/HTTPStorages/$id.binarycookies" \
			"$HOME/Library/WebKit/$id" "$HOME/Library/Application Support/$id"
	done
}
NEW_PATHS="$WORK.new-paths"
library_paths | while IFS= read -r p; do [ -e "$p" ] || printf '%s\n' "$p"; done >"$NEW_PATHS"

stop_pid() {
	local pid="$1"
	[ -n "$pid" ] || return 0
	kill -0 "$pid" 2>/dev/null || return 0
	kill -TERM "$pid" 2>/dev/null
	for _ in 1 2 3 4 5 6 7 8 9 10; do
		kill -0 "$pid" 2>/dev/null || return 0
		sleep 0.5
	done
	kill -KILL "$pid" 2>/dev/null
}

stop_pass() {
	stop_pid "$sampler_pid"; sampler_pid=""
	stop_pid "$app_pid"; app_pid=""
	stop_pid "$lldb_pid"; lldb_pid=""
	stop_pid "$front_pid"; front_pid=""
}

cleanup() {
	stop_pass
	[ -d "$APP" ] && "$LSREGISTER" -u "$APP" >/dev/null 2>&1
	[ -d "$FRONT_APP" ] && "$LSREGISTER" -u "$FRONT_APP" >/dev/null 2>&1
	if [ -f "$NEW_PATHS" ]; then
		while IFS= read -r p; do
			[ -e "$p" ] || continue
			case "$p" in *"/Preferences/"*) defaults delete "$(basename "$p" .plist)" >/dev/null 2>&1 ;; esac
			rm -rf "$p"
		done <"$NEW_PATHS"
		rm -f "$NEW_PATHS"
	fi
	rm -rf "$WORK"
	echo "report: $REPORT"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

now_ms() { perl -MTime::HiRes=time -e 'printf "%.0f\n", time * 1000'; }

# Finds a process by the executable path, which is unique to this run's scratch directory.
pid_of() { pgrep -f "^$1" 2>/dev/null | head -n 1; }

wait_front() {
	local pid="$1" label="$2"
	for _ in $(seq 1 40); do
		[ "$(front_pid_now)" = "$pid" ] && return 0
		sleep 0.25
	done
	echo ">>> Click the window titled \"$label\" to put it in front (waiting up to 60 s)."
	for _ in $(seq 1 240); do
		[ "$(front_pid_now)" = "$pid" ] && return 0
		sleep 0.25
	done
	return 1
}

front_pid_now() { lsappinfo info -only pid "$(lsappinfo front)" 2>/dev/null | sed -n 's/.*=[[:space:]]*\([0-9][0-9]*\).*/\1/p'; }

echo "== Agenthail quiet relaunch trace, mode $MODE"
echo "date: $(date)   macOS $(sw_vers -productVersion) ($(sw_vers -buildVersion))   $(uname -m)"

# --- the app under test -------------------------------------------------------
if [ ! -d "$SOURCE_APP" ]; then echo "error: no app at $SOURCE_APP" >&2; exit 1; fi
echo "source app: $SOURCE_APP version $(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$SOURCE_APP/Contents/Info.plist" 2>/dev/null) revision $(/usr/libexec/PlistBuddy -c 'Print :AgenthailRevision' "$SOURCE_APP/Contents/Info.plist" 2>/dev/null)"
ditto "$SOURCE_APP" "$APP" || exit 1
if [ "$MODE" = fix ]; then
	if [ -n "${FIX_BINARY:-}" ]; then
		binary="$FIX_BINARY"
	else
		echo "building the fix at $FIX_COMMIT (cargo build --release; several minutes)"
		git clone -q --filter=blob:none "$FIX_REPO" "$WORK/src" || exit 1
		git -C "$WORK/src" checkout -q "$FIX_COMMIT" || exit 1
		(cd "$WORK/src/bake/app" && AGENTHAIL_RELEASE=true CARGO_TARGET_DIR="$WORK/target" cargo build --release --locked) || exit 1
		binary="$WORK/target/release/agenthail-rune"
	fi
	[ -x "$binary" ] || { echo "error: no fix build at $binary" >&2; exit 1; }
	cp "$binary" "$APP/Contents/MacOS/Agenthail"
	echo "fix binary: $binary"
fi
mv "$APP/Contents/MacOS/Agenthail" "$EXE"
plist="$APP/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleExecutable AgenthailTrace" -c "Set :CFBundleIdentifier $TRACE_ID" \
	-c "Set :CFBundleName AgenthailTrace" "$plist" || exit 1
/usr/libexec/PlistBuddy -c "Set :CFBundleDisplayName AgenthailTrace" "$plist" 2>/dev/null
/usr/libexec/PlistBuddy -c "Delete :CFBundleURLTypes" "$plist" 2>/dev/null
cat >"$WORK/debuggable.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>com.apple.security.get-task-allow</key><true/></dict></plist>
PLIST
codesign --force --deep --sign - --entitlements "$WORK/debuggable.plist" "$APP" >/dev/null 2>&1 || { echo "error: codesign failed" >&2; exit 1; }

# --- the front apps -------------------------------------------------------------
cat >"$WORK/front.js" <<'JS'
ObjC.import('Cocoa');
function run(argv) {
	var secs = parseFloat((argv && argv[0]) || '180');
	var title = (argv && argv[1]) || 'Agenthail trace: bundled front app';
	var app = $.NSApplication.sharedApplication;
	app.setActivationPolicy($.NSApplicationActivationPolicyRegular);
	app.finishLaunching;
	var w = $.NSWindow.alloc.initWithContentRectStyleMaskBackingDefer($.NSMakeRect(120, 160, 560, 240), $.NSWindowStyleMaskTitled, $.NSBackingStoreBuffered, false);
	w.setTitle(title);
	w.makeKeyAndOrderFront(null);
	app.activateIgnoringOtherApps(true);
	var end = $.NSDate.dateWithTimeIntervalSinceNow(secs);
	var mask = Math.pow(2, 53) - 1;
	while ($.NSDate.date.compare(end) < 0) {
		var e = app.nextEventMatchingMaskUntilDateInModeDequeue(mask, $.NSDate.dateWithTimeIntervalSinceNow(0.2), $.NSDefaultRunLoopMode, true);
		if (e && !e.isNil()) { app.sendEvent(e); }
	}
}
JS
osacompile -l JavaScript -s -o "$FRONT_APP" "$WORK/front.js" >/dev/null 2>&1 || { echo "error: osacompile failed" >&2; exit 1; }
/usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier $FRONT_ID" "$FRONT_APP/Contents/Info.plist" 2>/dev/null ||
	/usr/libexec/PlistBuddy -c "Add :CFBundleIdentifier string $FRONT_ID" "$FRONT_APP/Contents/Info.plist"
codesign --force --deep --sign - "$FRONT_APP" >/dev/null 2>&1

start_front() {
	case "$1" in
	bundled)
		open -n "$FRONT_APP" || return 1
		for _ in $(seq 1 40); do front_pid="$(pid_of "$FRONT_APP/Contents/MacOS/")"; [ -n "$front_pid" ] && break; sleep 0.25; done
		front_label="Agenthail trace: bundled front app"
		;;
	plain)
		front_label="Agenthail trace: non-bundled front process"
		/usr/bin/osascript -l JavaScript "$WORK/front.js" 180 "$front_label" >/dev/null 2>&1 &
		front_pid=$!
		;;
	esac
	[ -n "$front_pid" ] || return 1
	wait_front "$front_pid" "$front_label"
}

# --- lldb -----------------------------------------------------------------------
LLDB=""
for candidate in "$(xcode-select -p 2>/dev/null)/usr/bin/lldb" /Library/Developer/CommandLineTools/usr/bin/lldb /Applications/Xcode.app/Contents/Developer/usr/bin/lldb; do
	[ -x "$candidate" ] && { LLDB="$candidate"; break; }
done
if [ -z "$LLDB" ]; then
	LLDB_SKIP="no lldb (install the Command Line Tools)"
elif ! DevToolsSecurity -status 2>/dev/null | grep -q 'currently enabled'; then
	LLDB_SKIP="Developer Tools access is off; run 'sudo DevToolsSecurity -enable' to allow passes 3 and 4 without a password dialog"
else
	LLDB_SKIP=""
fi
cat >"$WORK/breakpoints.lldb" <<'LLDB'
settings set target.process.stop-on-exec false
process handle SIGTERM --stop false --pass true --notify true
breakpoint set -G true -n "-[NSApplication activateIgnoringOtherApps:]" -C "script import time; print('@HIT %.3f activateIgnoringOtherApps' % time.time())" -C "register read x2" -C "bt 18"
breakpoint set -G true -n "-[NSApplication activate]" -C "script import time; print('@HIT %.3f activate' % time.time())" -C "bt 18"
breakpoint set -G true -n "-[NSRunningApplication activateWithOptions:]" -C "script import time; print('@HIT %.3f NSRunningApplication.activateWithOptions' % time.time())" -C "bt 18"
breakpoint set -G true -n "-[NSApplication unhide:]" -C "script import time; print('@HIT %.3f unhide' % time.time())" -C "bt 18"
breakpoint set -G true -n "-[NSApplication unhideWithoutActivation]" -C "script import time; print('@HIT %.3f unhideWithoutActivation' % time.time())" -C "bt 12"
breakpoint set -G true -n "-[NSApplication hide:]" -C "script import time; print('@HIT %.3f hide' % time.time())" -C "bt 12"
breakpoint set -G true -n "-[NSApplication setActivationPolicy:]" -C "script import time; print('@HIT %.3f setActivationPolicy' % time.time())" -C "register read x2" -C "bt 12"
breakpoint set -G true -n "-[NSWindow makeKeyAndOrderFront:]" -C "script import time; print('@HIT %.3f makeKeyAndOrderFront' % time.time())" -C "bt 18"
breakpoint set -G true -n "-[NSWindow orderFrontRegardless]" -C "script import time; print('@HIT %.3f orderFrontRegardless' % time.time())" -C "bt 18"
breakpoint set -G true -r "SetFrontProcess" -C "script import time; print('@HIT %.3f SetFrontProcess*' % time.time())" -C "bt 25"
continue
LLDB

# --- the trace ------------------------------------------------------------------
cat >"$WORK/sampler.pl" <<'PERL'
use strict; use warnings; use IO::Handle; use Time::HiRes qw(time sleep);
my ($secs, $out, $appid) = @ARGV;
open(my $fh, '>', $out) or die "$out: $!";
$fh->autoflush(1);
my $start = time; my $next = $start;
while (time - $start < $secs) {
	my $asn = `lsappinfo front 2>/dev/null`; chomp $asn;
	my $info = $asn ne '' ? `lsappinfo info '$asn' 2>/dev/null` : '';
	my ($name) = $info =~ /^\s*"([^"]*)"/m;
	my ($bid) = $info =~ /bundleID="([^"]*)"/;
	my ($pid) = $info =~ /\bpid = (\d+)/;
	my $app = `lsappinfo find bundleid=$appid 2>/dev/null`; chomp $app; $app =~ s/\s.*//;
	my $ainfo = $app ne '' ? `lsappinfo info '$app' 2>/dev/null` : '';
	my ($apid) = $ainfo =~ /\bpid = (\d+)/;
	my ($atype) = $ainfo =~ /\btype="([^"]*)"/;
	printf $fh "%.3f\t%s\t%s\t%s\t%s\t%s\n", time, $pid // '-', $bid // '-', $name // '-', $apid // '-', $atype // '-';
	$next += 0.25; my $d = $next - time; sleep($d) if $d > 0;
}
PERL

run_pass() {
	local n="$1" front="$2" debug="$3" trace="$WORK/trace-$1.tsv" lldb_log="$WORK/lldb-$1.txt" open_ms
	echo
	echo "== pass $n: $front app in front$([ "$debug" = 1 ] && echo ', under lldb')"
	if ! start_front "$front"; then
		echo "PRECONDITION FAILED: the $front front app (pid ${front_pid:-none}) did not come to the front; pass skipped"
		stop_pass
		return
	fi
	echo "front app: pid $front_pid, $(lsappinfo info -only bundleid "$(lsappinfo front)" 2>/dev/null | tr -d '\n')"
	if [ "$debug" = 1 ]; then
		"$LLDB" --batch -o "process attach --name AgenthailTrace --waitfor" -s "$WORK/breakpoints.lldb" >"$lldb_log" 2>&1 &
		lldb_pid=$!
		sleep 2
	fi
	perl "$WORK/sampler.pl" 16.5 "$trace" "$TRACE_ID" &
	sampler_pid=$!
	sleep 1
	open_ms="$(now_ms)"
	# shellcheck disable=SC2086
	open $OPEN_FLAGS --env MAC_APP_QUIET=1 --env HOME="$SCRATCH_HOME" -a "$APP"
	echo "ran: open $OPEN_FLAGS --env MAC_APP_QUIET=1 --env HOME=<scratch> -a <scratch copy>"
	for _ in $(seq 1 40); do app_pid="$(pid_of "$EXE")"; [ -n "$app_pid" ] && break; sleep 0.25; done
	echo "app pid: ${app_pid:-not found}"
	wait "$sampler_pid"; sampler_pid=""
	echo "t_ms(from open)  front_pid  front_bundle  front_name  app_pid  app_type"
	awk -F '\t' -v t0="$open_ms" '{ printf "%7d  %s  %s  %s  %s  %s\n", $1 * 1000 - t0, $2, $3, $4, $5, $6 }' "$trace"
	if awk -F '\t' -v t0="$open_ms" -v pid="$app_pid" -v id="$TRACE_ID" '$1 * 1000 >= t0 && (($2 == pid && pid != "") || $3 == id) { found = 1 } END { exit !found }' "$trace"; then
		first="$(awk -F '\t' -v t0="$open_ms" -v pid="$app_pid" -v id="$TRACE_ID" '$1 * 1000 >= t0 && (($2 == pid && pid != "") || $3 == id) { printf "%d", $1 * 1000 - t0; exit }' "$trace")"
		echo "RESULT pass $n: FAIL, the relaunched app was in front, first at ${first} ms"
	else
		echo "RESULT pass $n: PASS, the relaunched app never came to the front"
	fi
	if awk -F '\t' -v t0="$open_ms" -v pid="$front_pid" '$1 * 1000 >= t0 && $2 != pid { found = 1 } END { exit !found }' "$trace"; then
		echo "note pass $n: the front left the $front front app (pid $front_pid) at some point; see the trace"
	fi
	stop_pid "$app_pid"; app_pid=""
	if [ "$debug" = 1 ]; then
		sleep 1
		stop_pid "$lldb_pid"; lldb_pid=""
		echo "-- lldb, times relative to open (ms):"
		awk -v t0="$open_ms" '/^@HIT/ { printf "@ %7d ms  %s\n", $2 * 1000 - t0, $3; next } { print }' "$lldb_log" | grep -v '^(lldb) *$' | head -n 600
	fi
	stop_pass
	sleep 2
}

echo
echo "lsappinfo format check (front app now):"
lsappinfo info "$(lsappinfo front)" 2>/dev/null | head -n 6

for pass in $PASSES; do
	case "$pass" in
	1) run_pass 1 bundled 0 ;;
	2) run_pass 2 plain 0 ;;
	3 | 4)
		if [ -n "$LLDB_SKIP" ]; then echo; echo "== pass $pass skipped: $LLDB_SKIP"; continue; fi
		if [ "$pass" = 3 ]; then run_pass 3 bundled 1; else run_pass 4 plain 1; fi
		;;
	esac
done
