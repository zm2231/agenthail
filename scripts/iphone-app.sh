#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
IOS_BUNDLE_ID="${IOS_BUNDLE_ID:-com.agenthail.ios}"
PLISTBUDDY=/usr/libexec/PlistBuddy
SERVICE=AgenthailNotificationService
SERVICE_SOURCES="$ROOT/bake/app/ios/NotificationService"
CALL_SOURCES="$ROOT/bake/app/ios/Call"
WEBRTC_LICENSE="$ROOT/native/iOS/WebRTC-LICENSE.txt"
WEBRTC_VERSION=154.0.0
WEBRTC_URL="https://github.com/stasel/WebRTC/releases/download/$WEBRTC_VERSION/WebRTC-M154.xcframework.zip"
WEBRTC_SHA256=a2bcdda93578c82452ceb6e49d54a2746e1bcb4caf7c2fa601ffac8028b58c16

fail() {
	echo "$1" >&2
	exit 1
}

value() { "$PLISTBUDDY" -c "Print :$2" "$1" 2>/dev/null; }

same() {
	[ "$2" = "$3" ] || fail "$1 is '$2', expected '$3'"
}

at_least_ios_27_1() {
	[[ "$1" =~ ^([0-9]+)\.([0-9]+)(\.[0-9]+)*$ ]] && ((BASH_REMATCH[1] > 27 || (BASH_REMATCH[1] == 27 && BASH_REMATCH[2] >= 1)))
}

fills_an_unfolded_iphone() {
	local bundle="$1" binary="$2" name linked
	name="$(value "$bundle/Info.plist" DTSDKName)"
	linked="$(xcrun vtool -show-build "$binary" | awk '$1 == "sdk" {print $2}')"
	at_least_ios_27_1 "${name#iphoneos}" || fail "$(basename "$bundle") names the SDK '$name', expected iphoneos27.1 or later"
	at_least_ios_27_1 "$linked" || fail "$(basename "$binary") is linked with the iOS SDK '$linked', expected 27.1 or later"
}

target_dir() { printf '%s\n' "${CARGO_TARGET_DIR:-$ROOT/bake/app/target}"; }

triple() {
	case "$1" in
	device) echo aarch64-apple-ios ;;
	simulator) echo aarch64-apple-ios-sim ;;
	*) fail "expected device or simulator, not '$1'" ;;
	esac
}

stamp() {
	local plist="$1" id="$2" platform="$3" version="$4" build="$5" supported=iPhoneOS sdk_version sdk_build
	if [ "$platform" = iphonesimulator ]; then supported=iPhoneSimulator; fi
	sdk_version="$(xcrun --sdk "$platform" --show-sdk-version)"
	sdk_build="$(xcrun --sdk "$platform" --show-sdk-build-version)"
	plutil -replace CFBundleIdentifier -string "$id" "$plist"
	plutil -replace CFBundleShortVersionString -string "$version" "$plist"
	plutil -replace CFBundleVersion -string "$build" "$plist"
	plutil -replace CFBundleSupportedPlatforms -json "[\"$supported\"]" "$plist"
	plutil -replace AgenthailKeychainGroup -string "${APPLE_TEAM_ID:+$APPLE_TEAM_ID.}$IOS_BUNDLE_ID.shared" "$plist"
	plutil -replace BuildMachineOSBuild -string "$(sw_vers -buildVersion)" "$plist"
	plutil -replace DTCompiler -string com.apple.compilers.llvm.clang.1_0 "$plist"
	plutil -replace DTPlatformName -string "$platform" "$plist"
	plutil -replace DTPlatformVersion -string "$sdk_version" "$plist"
	plutil -replace DTPlatformBuild -string "$sdk_build" "$plist"
	plutil -replace DTSDKName -string "$platform$sdk_version" "$plist"
	plutil -replace DTSDKBuild -string "$sdk_build" "$plist"
	plutil -replace DTXcode -string "$(xcodebuild -version | awk '/^Xcode/ {split($2, v, "."); printf "%02d%d%d", v[1], v[2], v[3]}')" "$plist"
	plutil -replace DTXcodeBuild -string "$(xcodebuild -version | awk '/^Build version/ {print $3}')" "$plist"
	plutil -convert binary1 "$plist"
	plutil -lint "$plist" >/dev/null
}

webrtc() {
	local platform="$1" out="$2" zip slice
	zip="$(target_dir)/WebRTC-$WEBRTC_VERSION-$WEBRTC_SHA256.zip"
	mkdir -p "$(target_dir)"
	if [ "$(shasum -a 256 "$zip" 2>/dev/null | cut -d' ' -f1)" != "$WEBRTC_SHA256" ]; then
		curl --fail --silent --show-error --location --proto '=https' --retry 3 --output "$zip.part" "$WEBRTC_URL"
		same "WebRTC's checksum" "$(shasum -a 256 "$zip.part" | cut -d' ' -f1)" "$WEBRTC_SHA256"
		mv "$zip.part" "$zip"
	fi
	case "$platform" in
	iphoneos) slice=ios-arm64 ;;
	iphonesimulator) slice=ios-x86_64_arm64-simulator ;;
	esac
	unzip -q "$zip" "WebRTC.xcframework/$slice/WebRTC.framework/*" -d "$out/unpacked"
	mv "$out/unpacked/WebRTC.xcframework/$slice/WebRTC.framework" "$out/WebRTC.framework"
	rm -rf "$out/unpacked"
}

call_library() {
	local platform="$1" minimum="$2" out suffix="" library
	out="$(target_dir)/$platform-call"
	rm -rf "$out"
	mkdir -p "$out"
	webrtc "$platform" "$out"
	if [ "$platform" = iphonesimulator ]; then suffix=-simulator; fi
	xcrun --sdk "$platform" swiftc -swift-version 6 -O -whole-module-optimization -g -parse-as-library -static -emit-library \
		-module-name AgenthailCall -target "arm64-apple-ios$minimum$suffix" -F "$out" -o "$out/call.a" "$CALL_SOURCES"/*.swift >&2
	library="$out/call-$(shasum -a 256 "$out/call.a" | cut -c 1-16).a"
	mv "$out/call.a" "$library"
	printf '%s\n' "$library"
}

service() {
	local platform="$1" app="$2" version="$3" build="$4" minimum="$5" bundle built entitlements suffix=""
	local -a link=()
	bundle="$app/PlugIns/$SERVICE.appex"
	built="$(target_dir)/$platform-service"
	rm -rf "$built"
	mkdir -p "$built" "$bundle"
	entitlements="$built/entitlements.plist"
	sed -e "s/TEAM_ID\./${APPLE_TEAM_ID:+$APPLE_TEAM_ID.}/" -e "s/BUNDLE_ID/$IOS_BUNDLE_ID/" "$SERVICE_SOURCES/NotificationService.entitlements" >"$entitlements"
	if [ "$platform" = iphonesimulator ]; then
		suffix=-simulator
		link=(-Xlinker -sectcreate -Xlinker __TEXT -Xlinker __entitlements -Xlinker "$entitlements")
	fi
	xcrun --sdk "$platform" swiftc -swift-version 6 -O -whole-module-optimization -g -parse-as-library -application-extension \
		-module-name "$SERVICE" -target "arm64-apple-ios$minimum$suffix" -Xlinker -e -Xlinker _NSExtensionMain ${link[@]+"${link[@]}"} \
		-o "$built/$SERVICE" "$SERVICE_SOURCES/NotificationService.swift" \
		"$ROOT/native/PairedCredential.swift" "$ROOT/native/PushReceipts.swift" "$ROOT/native/RequestNotifications.swift" >&2
	xcrun strip -x -o "$bundle/$SERVICE" "$built/$SERVICE"
	cp "$SERVICE_SOURCES/Info.plist" "$bundle/Info.plist"
	stamp "$bundle/Info.plist" "$IOS_BUNDLE_ID.NotificationService" "$platform" "$version" "$build"
	if [ "$platform" = iphonesimulator ]; then codesign --force --sign - "$bundle"; fi
}

bundle() {
	local kind="$1" app="$2" version="${3#v}" build="$4"
	local target platform plist icons binary minimum revision modified entitlements call
	local -a link=()
	target="$(triple "$kind")"
	case "$kind" in
	device) platform=iphoneos ;;
	simulator) platform=iphonesimulator ;;
	esac
	[[ "$version" =~ ^[0-9]+(\.[0-9]+){0,2}$ ]] || fail "'$version' is not an App Store version"
	[[ "$build" =~ ^[0-9]+$ ]] || fail "'$build' is not a build number"
	plist="$app/Info.plist"
	minimum="$(value "$ROOT/bake/app/ios/Info.plist" MinimumOSVersion)"
	revision="${AGENTHAIL_REVISION:-$(git -C "$ROOT" rev-parse HEAD)}"
	modified="${AGENTHAIL_MODIFIED:-$([ -z "$(git -C "$ROOT" status --porcelain --untracked-files=no -- bake)" ] && echo false || echo true)}"
	entitlements="$(mktemp -t iphone-entitlements)"
	sed -e "s/TEAM_ID\./${APPLE_TEAM_ID:+$APPLE_TEAM_ID.}/" -e "s/BUNDLE_ID/$IOS_BUNDLE_ID/" "$ROOT/bake/app/ios/Agenthail.entitlements" >"$entitlements"
	call="$(set -e && call_library "$platform" "$minimum")"
	link=(
		-C "link-arg=-Wl,-force_load,$call"
		-C "link-arg=-L$(xcrun --sdk "$platform" --show-sdk-path)/usr/lib/swift"
		-C "link-arg=-L$(dirname "$(xcrun --find swiftc)")/../lib/swift/$platform"
		-C "link-arg=-F$(dirname "$call")" -C link-arg=-framework -C link-arg=WebRTC
		-C "link-arg=-Wl,-rpath,@executable_path/Frameworks"
	)
	if [ "$kind" = simulator ]; then link+=(-C "link-arg=-Wl,-sectcreate,__TEXT,__entitlements,$entitlements"); fi
	(
		cd "$ROOT/bake/app"
		IPHONEOS_DEPLOYMENT_TARGET="$minimum" \
			AGENTHAIL_RELEASE=true AGENTHAIL_VERSION="v$version" AGENTHAIL_REVISION="$revision" AGENTHAIL_MODIFIED="$modified" \
			CARGO_PROFILE_RELEASE_DEBUG=line-tables-only CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO=packed \
			cargo rustc --release --locked --bin agenthail-rune --target "$target" -- "${link[@]}" >&2
	)
	rm -f "$entitlements"
	binary="$(target_dir)/$target/release/agenthail-rune"
	test -x "$binary"

	rm -rf "$app"
	mkdir -p "$app"
	xcrun strip -x -o "$app/Agenthail" "$binary"
	cp "$ROOT/bake/app/ios/Info.plist" "$plist"
	cp "$ROOT/bake/app/ios/PrivacyInfo.xcprivacy" "$app/PrivacyInfo.xcprivacy"
	cp "$WEBRTC_LICENSE" "$app/WebRTC-LICENSE.txt"
	printf 'APPL????' >"$app/PkgInfo"
	mkdir "$app/Frameworks"
	ditto "$(dirname "$call")/WebRTC.framework" "$app/Frameworks/WebRTC.framework"
	rm -rf "$app/Frameworks/WebRTC.framework/Headers" "$app/Frameworks/WebRTC.framework/Modules"
	if [ "$kind" = simulator ]; then codesign --force --sign - "$app/Frameworks/WebRTC.framework"; fi

	icons="$(mktemp -t iphone-icons)"
	xcrun actool "$ROOT/native/iOS/Assets.xcassets" --compile "$app" --platform "$platform" \
		--minimum-deployment-target "$minimum" --target-device iphone --target-device ipad \
		--app-icon AppIcon --output-partial-info-plist "$icons" >/dev/null
	"$PLISTBUDDY" -c "Merge $icons" "$plist" >/dev/null
	rm -f "$icons"
	test -s "$app/Assets.car"

	if [ "$kind" = simulator ]; then plutil -replace AgenthailAPNSEnvironment -string sandbox "$plist"; fi
	stamp "$plist" "$IOS_BUNDLE_ID" "$platform" "$version" "$build"
	plutil -lint "$app/PrivacyInfo.xcprivacy" >/dev/null
	service "$platform" "$app" "$version" "$build" "$minimum"
}

entitlements_for() {
	sed -e "s/TEAM_ID/$APPLE_TEAM_ID/g" -e "s/BUNDLE_ID/$IOS_BUNDLE_ID/g" "$1" >"$2"
	plutil -lint "$2" >/dev/null
}

allows_keychain_groups() {
	local profile="$1" entitlements="$2"
	jq -en --argjson allowed "$(plutil -extract Entitlements.keychain-access-groups json -o - "$profile")" \
		--argjson wanted "$(plutil -extract keychain-access-groups json -o - "$entitlements")" \
		'$wanted | length > 0 and all(. as $group | any($allowed[]; . == $group or (endswith("*") and (.[:-1] as $prefix | $group | startswith($prefix)))))' >/dev/null
}

allows_app_attest() {
	local key='Entitlements.com\.apple\.developer\.devicecheck\.appattest-environment' allowed
	allowed="$(plutil -extract "$key" json -o - "$1" 2>/dev/null || plutil -extract "$key" raw -o - "$1" 2>/dev/null)" || return 1
	[[ "$allowed" == production || "$allowed" == *'"production"'* ]]
}

import_profile() {
	local encoded="$1" name="$2" bundle="$3" identity="$4" template="$5" profile plist index certificate found=false
	profile="$RUNNER_TEMP/$name.mobileprovision"
	plist="$RUNNER_TEMP/$name-profile.plist"
	printf '%s' "$encoded" | base64 --decode >"$profile"
	security cms -D -i "$profile" -o "$plist"
	[ "$(value "$plist" TeamIdentifier:0)" = "$APPLE_TEAM_ID" ] || fail "the $name profile belongs to another team"
	[ "$(value "$plist" Entitlements:application-identifier)" = "$APPLE_TEAM_ID.$bundle" ] || fail "the $name profile is for another app"
	[ "$(value "$plist" Entitlements:get-task-allow)" = false ] || fail "the $name profile allows debugging"
	[ "$(value "$plist" Entitlements:beta-reports-active)" = true ] || fail "the $name profile can't be used for TestFlight"
	! value "$plist" ProvisionedDevices >/dev/null || fail "the $name profile lists devices; an App Store profile is required"
	[ "$(value "$plist" Entitlements:com.apple.developer.team-identifier)" = "$APPLE_TEAM_ID" ] || fail "the $name profile's team entitlement is wrong"
	entitlements_for "$template" "$RUNNER_TEMP/$name-entitlements.plist"
	allows_keychain_groups "$plist" "$RUNNER_TEMP/$name-entitlements.plist" || fail "the $name profile doesn't allow every Keychain group it needs"
	[[ "$(plutil -extract ExpirationDate raw -o - "$plist")" > "$(date -u '+%Y-%m-%dT%H:%M:%SZ')" ]] || fail "the $name profile has expired"
	for index in $(seq 0 $(($(plutil -extract DeveloperCertificates raw -o - "$plist") - 1))); do
		certificate="$(plutil -extract "DeveloperCertificates.$index" raw -o - "$plist" | base64 --decode | shasum -a 1 | awk '{print toupper($1)}')"
		if [ "$certificate" = "$identity" ]; then found=true; fi
	done
	[ "$found" = true ] || fail "the $name profile doesn't include the Apple Distribution certificate"
}

import_signing() {
	: "${APPLE_TEAM_ID:?missing APPLE_TEAM_ID}"
	: "${RUNNER_TEMP:?missing RUNNER_TEMP}"
	: "${SIGNING_IDENTITIES_P12:?missing APPLE_IOS_SIGNING_IDENTITIES_P12_BASE64}"
	: "${SIGNING_IDENTITIES_P12_PASSWORD:?missing APPLE_IOS_SIGNING_IDENTITIES_P12_PASSWORD}"
	: "${PROVISIONING_PROFILE:?missing APPLE_IOS_PROVISIONING_PROFILE_BASE64}"
	: "${SERVICE_PROVISIONING_PROFILE:?missing APPLE_IOS_NOTIFICATION_SERVICE_PROVISIONING_PROFILE_BASE64}"
	: "${ASC_KEY:?missing APPLE_NOTARY_KEY_BASE64}"
	: "${ASC_KEY_ID:?missing APPLE_NOTARY_KEY_ID}"
	umask 077
	local keychain="$RUNNER_TEMP/agenthail-iphone.keychain-db" password identity plist
	password="$(openssl rand -hex 24)"
	printf '%s' "$SIGNING_IDENTITIES_P12" | base64 --decode >"$RUNNER_TEMP/iphone-signing.p12"
	security create-keychain -p "$password" "$keychain"
	security set-keychain-settings -lut 21600 "$keychain"
	security unlock-keychain -p "$password" "$keychain"
	security import "$RUNNER_TEMP/iphone-signing.p12" -k "$keychain" -P "$SIGNING_IDENTITIES_P12_PASSWORD" -T /usr/bin/codesign >/dev/null
	rm -f "$RUNNER_TEMP/iphone-signing.p12"
	security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
	security list-keychains -d user -s "$keychain"
	identity="$(security find-identity -v -p codesigning "$keychain" | sed -nE "s/^ *[0-9]+\) ([0-9A-F]{40}) \"Apple Distribution:.*\(${APPLE_TEAM_ID}\)\".*/\1/p" | head -n 1)"
	[ -n "$identity" ] || fail "the signing identities hold no Apple Distribution certificate for the team"
	printf '%s\n' "$identity" >"$RUNNER_TEMP/iphone.identity"

	import_profile "$PROVISIONING_PROFILE" iphone "$IOS_BUNDLE_ID" "$identity" "$ROOT/bake/app/ios/Agenthail.entitlements"
	plist="$RUNNER_TEMP/iphone-profile.plist"
	[ "$(value "$plist" Entitlements:aps-environment)" = production ] || fail "the profile has no production notifications"
	allows_app_attest "$plist" || fail "the profile doesn't allow production App Attest"
	import_profile "$SERVICE_PROVISIONING_PROFILE" iphone-service "$IOS_BUNDLE_ID.NotificationService" "$identity" "$SERVICE_SOURCES/NotificationService.entitlements"

	mkdir -p "$HOME/.appstoreconnect/private_keys"
	printf '%s' "$ASC_KEY" | base64 --decode >"$HOME/.appstoreconnect/private_keys/AuthKey_${ASC_KEY_ID}.p8"
}

clean() {
	: "${RUNNER_TEMP:?missing RUNNER_TEMP}"
	security delete-keychain "$RUNNER_TEMP/agenthail-iphone.keychain-db" 2>/dev/null || true
	rm -f "$RUNNER_TEMP"/iphone-signing.p12 "$RUNNER_TEMP"/iphone.identity \
		"$RUNNER_TEMP"/iphone{,-service}.mobileprovision "$RUNNER_TEMP"/iphone{,-service}-{profile,entitlements}.plist
	rm -rf "$RUNNER_TEMP"/iphone-ipa.*
	if [ -n "${ASC_KEY_ID:-}" ]; then rm -f "$HOME/.appstoreconnect/private_keys/AuthKey_${ASC_KEY_ID}.p8"; fi
}

sign_bundle() {
	local bundle="$1" name="$2" template="$3" entitlements="$RUNNER_TEMP/$2-entitlements.plist"
	entitlements_for "$template" "$entitlements"
	cp "$RUNNER_TEMP/$name.mobileprovision" "$bundle/embedded.mobileprovision"
	chmod 644 "$bundle/embedded.mobileprovision"
	"$ROOT/scripts/codesign-with-retry.sh" --force --sign "$(cat "$RUNNER_TEMP/iphone.identity")" --entitlements "$entitlements" --generate-entitlement-der "$bundle"
}

sign() {
	local app="$1" ipa="$2" stage
	: "${APPLE_TEAM_ID:?missing APPLE_TEAM_ID}"
	: "${RUNNER_TEMP:?missing RUNNER_TEMP}"
	"$ROOT/scripts/codesign-with-retry.sh" --force --sign "$(cat "$RUNNER_TEMP/iphone.identity")" "$app/Frameworks/WebRTC.framework"
	sign_bundle "$app/PlugIns/$SERVICE.appex" iphone-service "$SERVICE_SOURCES/NotificationService.entitlements"
	sign_bundle "$app" iphone "$ROOT/bake/app/ios/Agenthail.entitlements"
	stage="$(mktemp -d "$RUNNER_TEMP/iphone-ipa.XXXXXX")"
	mkdir "$stage/Payload"
	ditto "$app" "$stage/Payload/Agenthail.app"
	mkdir -p "$(dirname "$ipa")"
	rm -f "$ipa"
	ditto -c -k --norsrc --keepParent "$stage/Payload" "$ipa"
	rm -rf "$stage"
}

signed_as() {
	local bundle="$1" template="$2" signed="$3/signed.plist" expected="$3/expected.plist"
	codesign -d --entitlements - --xml "$bundle" >"$signed" 2>/dev/null
	entitlements_for "$template" "$expected"
	[ "$(plutil -convert json -o - "$signed" | jq -S .)" = "$(plutil -convert json -o - "$expected" | jq -S .)" ]
}

verify() {
	local ipa="$1" version="${2#v}" build="$3" inspect app service plist shared family framework
	: "${APPLE_TEAM_ID:?missing APPLE_TEAM_ID}"
	: "${RUNNER_TEMP:?missing RUNNER_TEMP}"
	inspect="$(mktemp -d "$RUNNER_TEMP/iphone-inspect.XXXXXX")"
	unzip -q "$ipa" -d "$inspect"
	app="$inspect/Payload/Agenthail.app"
	plist="$app/Info.plist"
	shared="$APPLE_TEAM_ID.$IOS_BUNDLE_ID.shared"
	same "the bundle id" "$(value "$plist" CFBundleIdentifier)" "$IOS_BUNDLE_ID"
	same "the version" "$(value "$plist" CFBundleShortVersionString)" "$version"
	same "the build number" "$(value "$plist" CFBundleVersion)" "$build"
	same "the minimum iOS" "$(value "$plist" MinimumOSVersion)" 18.0
	family="$(plutil -extract UIDeviceFamily json -o - "$plist")"
	same "the device family" "$family" "[1,2]"
	same "the required device capabilities" "$(plutil -extract UIRequiredDeviceCapabilities json -o - "$plist")" '["arm64"]'
	same "the icon" "$(value "$plist" CFBundleIcons:CFBundlePrimaryIcon:CFBundleIconName)" AppIcon
	same "the iPad icon" "$(value "$plist" CFBundleIcons~ipad:CFBundlePrimaryIcon:CFBundleIconName)" AppIcon
	same "the encryption answer" "$(value "$plist" ITSAppUsesNonExemptEncryption)" false
	same "the background modes" "$(plutil -extract UIBackgroundModes json -o - "$plist")" '["remote-notification","audio","voip"]'
	same "the notification environment" "$(value "$plist" AgenthailAPNSEnvironment)" production
	same "the link scheme" "$(value "$plist" CFBundleURLTypes:0:CFBundleURLSchemes:0)" agenthail
	[ "$(value "$plist" AgenthailKeychainGroup)" = "$shared" ] || fail "the Keychain group isn't the shared one"
	[ -n "$(value "$plist" NSCameraUsageDescription)" ] || fail "the camera text is missing"
	[ -n "$(value "$plist" NSMicrophoneUsageDescription)" ] || fail "the microphone text is missing"
	"$ROOT/scripts/ios-release-plist-check.sh" "$app"
	same "the binary's platform" "$(xcrun vtool -show-build "$app/Agenthail" | awk '$1 == "platform" {print $2}')" IOS
	fills_an_unfolded_iphone "$app" "$app/Agenthail"
	codesign --verify --deep --strict "$app"
	signed_as "$app" "$ROOT/bake/app/ios/Agenthail.entitlements" "$inspect" || fail "the signed entitlements aren't exactly the app's own"
	same "the frameworks" "$(ls "$app/Frameworks")" WebRTC.framework
	framework="$app/Frameworks/WebRTC.framework"
	codesign --verify --strict "$framework"
	same "the call audio's signing team" "$(codesign -dv "$framework" 2>&1 | sed -n 's/^TeamIdentifier=//p')" "$APPLE_TEAM_ID"
	same "the call audio's platform" "$(xcrun vtool -show-build "$framework/WebRTC" | awk '$1 == "platform" {print $2}')" IOS
	xcrun otool -L "$app/Agenthail" | grep -q '@rpath/WebRTC.framework/WebRTC' || fail "the app doesn't load its call audio"
	xcrun nm -gU "$app/Agenthail" | grep -q ' _agenthail_call_start$' || fail "the app has no call library"
	cmp -s "$WEBRTC_LICENSE" "$app/WebRTC-LICENSE.txt" || fail "the call audio's licence is missing or changed"
	service="$app/PlugIns/$SERVICE.appex"
	same "the extensions" "$(ls "$app/PlugIns")" "$SERVICE.appex"
	plist="$service/Info.plist"
	same "the notification service's bundle id" "$(value "$plist" CFBundleIdentifier)" "$IOS_BUNDLE_ID.NotificationService"
	same "the notification service's version" "$(value "$plist" CFBundleShortVersionString)" "$version"
	same "the notification service's build number" "$(value "$plist" CFBundleVersion)" "$build"
	same "the notification service's minimum iOS" "$(value "$plist" MinimumOSVersion)" 18.0
	same "the notification service's kind" "$(value "$plist" NSExtension:NSExtensionPointIdentifier)" com.apple.usernotifications.service
	[ "$(value "$plist" AgenthailKeychainGroup)" = "$shared" ] || fail "the notification service's Keychain group isn't the shared one"
	"$ROOT/scripts/ios-release-plist-check.sh" "$service"
	same "the notification service's platform" "$(xcrun vtool -show-build "$service/$SERVICE" | awk '$1 == "platform" {print $2}')" IOS
	fills_an_unfolded_iphone "$service" "$service/$SERVICE"
	signed_as "$service" "$SERVICE_SOURCES/NotificationService.entitlements" "$inspect" || fail "the signed entitlements aren't exactly the notification service's own"
	cmp -s "$ROOT/bake/app/ios/PrivacyInfo.xcprivacy" "$app/PrivacyInfo.xcprivacy" || fail "the privacy manifest is missing or changed"
	[ -s "$app/Assets.car" ] || fail "the icon assets are missing"
	xcrun assetutil --info "$app/Assets.car" | jq -e 'any(.[]; .Name == "AppIcon")' >/dev/null || fail "the assets hold no app icon"
	rm -rf "$inspect"
}

validate() {
	local ipa="$1" attempt output result code
	: "${ASC_KEY_ID:?missing APPLE_NOTARY_KEY_ID}"
	: "${ASC_ISSUER_ID:?missing APPLE_NOTARY_ISSUER_ID}"
	for attempt in 1 2 3; do
		result=0
		output="$(xcrun altool --validate-app -f "$ipa" -t ios --apiKey "$ASC_KEY_ID" --apiIssuer "$ASC_ISSUER_ID" 2>&1)" || result=$?
		printf 'IPA validation attempt %s of 3\n%s\n' "$attempt" "$output"
		if [ "$result" -eq 0 ] && ! grep -q 'ERROR:' <<<"$output"; then return 0; fi
		code="$(sed -nE 's/.*Validation failed \(([0-9]{3})\).*/\1/p' <<<"$output" | head -n 1)"
		if [[ "$code" =~ ^4[0-9]{2}$ ]] && [ "$code" != 429 ]; then return 1; fi
		if [ "$attempt" -lt 3 ]; then sleep $((attempt * 10)); fi
	done
	return 1
}

dsyms() {
	local app="$1" zip="$2" stage dsym
	stage="$(mktemp -d -t iphone-dsyms)"
	ditto "$(target_dir)/aarch64-apple-ios/release/agenthail-rune.dSYM" "$stage/agenthail-rune.dSYM"
	ditto "$(target_dir)/iphoneos-service/$SERVICE.dSYM" "$stage/$SERVICE.dSYM"
	for dsym in "agenthail-rune.dSYM:$app/Agenthail" "$SERVICE.dSYM:$app/PlugIns/$SERVICE.appex/$SERVICE"; do
		same "the UUID of ${dsym%%:*}" "$(xcrun dwarfdump --uuid "$stage/${dsym%%:*}" | awk '{print $2}')" "$(xcrun dwarfdump --uuid "${dsym#*:}" | awk '{print $2}')"
	done
	mkdir -p "$(dirname "$zip")"
	ditto -c -k "$stage" "$zip"
	rm -rf "$stage"
}

shows_something() {
	local small shades
	small="$(mktemp -d)"
	sips -s format bmp -z 64 64 "$1" --out "$small/picture.bmp" >/dev/null
	shades="$(tail -c +139 "$small/picture.bmp" | xxd -p -c1 | sort -u | wc -l)"
	rm -rf "$small"
	((shades > 8))
}

picture() {
	local device="$1" shot="$2" screens screen shown=1
	screens="$(xcrun simctl io "$device" enumerate | awk '/Device Name:/ {name = $NF} /Screen Type: Integrated/ {print name}')"
	if [ "$(wc -w <<<"$screens")" -lt 2 ]; then
		xcrun simctl io "$device" screenshot "$shot" && shows_something "$shot"
		return
	fi
	for screen in $screens; do
		xcrun simctl io "$device" screenshot --display="$screen" "${shot%.png}-$screen.png" || return
		if shows_something "${shot%.png}-$screen.png"; then
			echo "screen $screen is lit"
			shown=0
		else
			echo "screen $screen is blank"
		fi
	done
	return "$shown"
}

newest_simulator() {
	local family="$1" device
	device="$(xcrun simctl list devices available --json |
		jq -r --arg family "$family" '[.devices | to_entries | sort_by(.key | [scan("[0-9]+") | tonumber]) | reverse[] | select(.key | contains("iOS")) | .value[] | select(.name | startswith($family))][0].udid // empty')"
	[ -n "$device" ] || fail "no $family simulator is installed"
	printf '%s\n' "$device"
}

test_call() {
	local device="${1:-}" out
	if [ -z "$device" ]; then device="$(newest_simulator iPhone)"; fi
	out="$(mktemp -d -t iphone-call-tests)"
	xcrun --sdk iphonesimulator swiftc -swift-version 6 -parse-as-library -module-name CallTests \
		-target "arm64-apple-ios$(value "$ROOT/bake/app/ios/Info.plist" MinimumOSVersion)-simulator" -o "$out/call-tests" \
		"$CALL_SOURCES/Call.swift" "$CALL_SOURCES/SystemCall.swift" "$ROOT/bake/app/ios/CallTests/CallTests.swift"
	xcrun simctl bootstatus "$device" -b >/dev/null
	xcrun simctl spawn "$device" "$out/call-tests"
	rm -rf "$out"
}

launch() {
	local app="$1" family="$2" shot="$3" device pid
	device="$(newest_simulator "$family")"
	codesign --force --sign - "$app"
	xcrun simctl bootstatus "$device" -b >/dev/null
	xcrun simctl install "$device" "$app"
	pid="$(xcrun simctl launch "$device" "$IOS_BUNDLE_ID" | awk '{print $2}')"
	[[ "$pid" =~ ^[0-9]+$ ]] || fail "the app did not start on $family"
	sleep 20
	ps -p "$pid" >/dev/null || fail "the app closed within 20 seconds on $family"
	picture "$device" "$shot" || fail "no picture shows the app on $family"
	ps -p "$pid" >/dev/null || fail "the app closed while its picture was taken on $family"
}

case "${1:-}" in
bundle) shift && bundle "$@" ;;
import) import_signing ;;
clean) clean ;;
sign) shift && sign "$@" ;;
verify) shift && verify "$@" ;;
validate) shift && validate "$@" ;;
dsyms) shift && dsyms "$@" ;;
launch) shift && launch "$@" ;;
test-call) shift && test_call "$@" ;;
*)
	echo "usage: $0 bundle device|simulator APP VERSION BUILD | import | clean | sign APP IPA | verify IPA VERSION BUILD | validate IPA | dsyms APP ZIP | launch APP iPhone|iPad SCREENSHOT | test-call [SIMULATOR]" >&2
	exit 2
	;;
esac
