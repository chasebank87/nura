#!/usr/bin/env bash
# Builds the iOS app for the App Store, checks the signed .ipa, and uploads it to App Store Connect, where it
# goes to TestFlight. It never submits for review, adds testers or changes the App Store listing.
#
#   scripts/ios-release.sh [--no-upload] [--repo PATH]
#
# Steps:
#   1. Build number: bundle.iOS.bundleVersion in src-tauri/tauri.conf.json, which scripts/bump-version.sh
#      sets together with the beta number and the macOS build number. The script refuses to go on when
#      that number isn't the beta number in the version, when the macOS build number differs, when
#      src-tauri/gen/apple/project.yml or src-tauri/gen/apple/nura_iOS/Info.plist say otherwise, or when App
#      Store Connect already has the build. It never picks a number or changes a file.
#   2. `tauri ios build --archive-only` makes the archive (Xcode's automatic signing, Apple Development).
#   3. `xcodebuild -exportArchive` signs it for the App Store with manual signing: the profile in
#      PROFILE_NAME and the Apple Distribution certificate whose key is only in the release keychain. That
#      keychain goes first in the search list for the export alone, and the list is put back on exit.
#   4. Checks of the .ipa: bundle id, display name Nura, the build number and version, the mascot icon,
#      ITSAppUsesNonExemptEncryption false, the profile and certificate it was signed with, and sync:
#      NuraCloudKit true, the remote-notification background mode, aps-environment production and the
#      iCloud container.
#   5. Unless --no-upload: `altool --validate-app`, then `altool --upload-app` with the App Store Connect
#      API key, then the API is polled until the build's processing state is VALID.
#
# Needs: Xcode, bun, the rustup toolchain with the aarch64-apple-ios target, and in ASC_DIR
# (~/.appstoreconnect): key_id, issuer_id, private_keys/AuthKey_<key_id>.p8 and
# release-keychain-password. The API key can't use cloud-managed certificates, so the export always signs
# manually. Secrets are never printed: the issuer id is removed from altool's output before it is shown or
# saved, and the keychain password goes to `security` on its standard input, not in its arguments.
#
# Settings, with their defaults: OUT_DIR (a new temporary folder), ASC_DIR, ASC_APP_ID (6843207242),
# RELEASE_KEYCHAIN (~/Library/Keychains/nura-release.keychain-db), PROFILE_NAME
# ("Nura App Store (release keychain)"), PROFILE_UUID, IDENTITY_SHA1 (the certificate's SHA-1),
# STEP_LIMIT (90: seconds before a keychain, signing or export step counts as blocked, for example by a
# password prompt, and is stopped), POLL_MINUTES (45).
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
upload=1
while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-upload) upload=0; shift ;;
    --repo) repo="$(cd "${2:?--repo needs a path}" && pwd)"; shift 2 ;;
    -h | --help) sed -n '2,34p' "$0"; exit 0 ;;
    *) echo "Unknown option: $1" >&2; exit 2 ;;
  esac
done

asc_dir="${ASC_DIR:-$HOME/.appstoreconnect}"
app_id="${ASC_APP_ID:-6843207242}"
bundle_id="com.chasebank87.nura"
team="MZSC4FTLNA"
container="iCloud.com.chasebank87.nura"
keychain="${RELEASE_KEYCHAIN:-$HOME/Library/Keychains/nura-release.keychain-db}"
profile_name="${PROFILE_NAME:-Nura App Store (release keychain)}"
profile_uuid="${PROFILE_UUID:-e902b4af-3d6a-4218-a47a-4e7b1df57f3c}"
identity_sha1="${IDENTITY_SHA1:-25D11FC836BC3225C2E6A18FECB5733FDB385B1B}"
step_limit="${STEP_LIMIT:-90}"
poll_minutes="${POLL_MINUTES:-45}"
out="${OUT_DIR:-$(mktemp -d)}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"

conf="$repo/src-tauri/tauri.conf.json"
yml="$repo/src-tauri/gen/apple/project.yml"
plist="$repo/src-tauri/gen/apple/nura_iOS/Info.plist"
archive="$repo/src-tauri/gen/apple/build/nura_iOS.xcarchive"

fail() { echo "ios-release: $*" >&2; exit 1; }
say() { echo "==> $*"; }

# A cargo from Homebrew's rust formula can come before rustup's on PATH, and it has no iOS standard library,
# so the build fails with "can't find crate for `core`". rustup's own cargo and rustc sit next to rustup.
rustup_bin="$(command -v rustup)" || fail "rustup isn't installed"
rustup_bin="$(dirname "$(realpath "$rustup_bin")")"
[[ -x "$rustup_bin/cargo" && -x "$rustup_bin/rustc" ]] || fail "rustup's cargo and rustc aren't in $rustup_bin"
export PATH="$rustup_bin:$PATH"
[[ -d "$(rustc --print target-libdir --target aarch64-apple-ios)" ]] || fail "the aarch64-apple-ios target is missing. Run: rustup target add aarch64-apple-ios"

key_id="$(tr -d ' \n' < "$asc_dir/key_id")"
issuer="$(tr -d ' \n' < "$asc_dir/issuer_id")"
[[ -f "$asc_dir/private_keys/AuthKey_$key_id.p8" ]] || fail "no API key file in $asc_dir/private_keys"
[[ "$issuer" =~ ^[0-9a-f-]{36}$ ]] || fail "issuer_id isn't a UUID"
[[ "$keychain" != *[[:space:]]* ]] || fail "the release keychain's path has a space in it"
# altool's output goes through this, so the issuer id never reaches the screen or a log file. The id is
# passed in the environment and matched in any case.
redact() { ISSUER="$issuer" perl -pe 's/\Q$ENV{ISSUER}\E/<issuer>/gi'; }

# Runs a step that might wait for a password prompt. Past the limit it is stopped and reported.
limited() {
  local seconds="$1"
  shift
  local code=0
  if command -v timeout > /dev/null; then
    timeout "$seconds" "$@" || code=$?
  else
    perl -e 'alarm shift; exec @ARGV' "$seconds" "$@" || code=$?
    [[ $code == 142 ]] && code=124
  fi
  if [[ $code == 124 ]]; then
    echo "ios-release: '$1' was still running after ${seconds}s and was stopped. A password prompt may be waiting." >&2
  fi
  return "$code"
}

# A token for the App Store Connect API, from altool. It is never printed.
token() {
  xcrun altool --generate-jwt --apiKey "$key_id" --apiIssuer "$issuer" 2>&1 |
    grep -oE 'eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+' | head -n 1
}

# GET from the API. The path is everything after /v1/.
api() {
  local jwt
  jwt="$(token)"
  [[ -n "$jwt" ]] || fail "altool made no API token"
  curl -fsS --max-time 60 -H "Authorization: Bearer $jwt" "https://api.appstoreconnect.apple.com/v1/$1"
}

# --- 1. Version and build number ----------------------------------------------------------------------

version="$(plutil -extract version raw -o - "$conf")"
short="${version%%-*}"
build_number="$(plutil -extract bundle.iOS.bundleVersion raw -o - "$conf")"
mac_build="$(plutil -extract bundle.macOS.bundleVersion raw -o - "$conf")"
bump="Set it with scripts/bump-version.sh <N> and commit."
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+-beta\.([1-9][0-9]*)$ ]] || fail "the version '$version' isn't x.y.z-beta.N. $bump"
[[ "$build_number" == "${BASH_REMATCH[1]}" ]] ||
  fail "the iOS build number $build_number isn't the beta number in $version. $bump"
[[ "$mac_build" == "$build_number" ]] || fail "the macOS build number $mac_build isn't the iOS one, $build_number. $bump"
grep -qE "^ *CFBundleVersion: \"$build_number\"$" "$yml" || fail "project.yml's CFBundleVersion isn't $build_number. $bump"
grep -qE "^ *CFBundleShortVersionString: $short$" "$yml" || fail "project.yml's CFBundleShortVersionString isn't $short. $bump"
[[ "$(plutil -extract CFBundleVersion raw -o - "$plist")" == "$build_number" ]] ||
  fail "nura_iOS/Info.plist's CFBundleVersion isn't $build_number. $bump"
[[ "$(plutil -extract CFBundleShortVersionString raw -o - "$plist")" == "$short" ]] ||
  fail "nura_iOS/Info.plist's CFBundleShortVersionString isn't $short. $bump"
# Every build number App Store Connect has for the app, one per line. A number can be used only once.
used="$(api "builds?filter%5Bapp%5D=$app_id&fields%5Bbuilds%5D=version&limit=200" |
  python3 -c 'import json, sys; print("\n".join(b["attributes"]["version"] for b in json.load(sys.stdin)["data"]))')"
! grep -qxF "$build_number" <<< "$used" ||
  fail "App Store Connect already has build $build_number. Raise the beta number with scripts/bump-version.sh."
say "Nura $short ($build_number), from version $version"

# --- 2. Archive -------------------------------------------------------------------------------------------

# Tauri runs `pod install`. The project has no pods, so a stand-in that does nothing is enough.
if ! command -v pod > /dev/null; then
  mkdir -p "$out/bin"
  printf '#!/bin/sh\nexit 0\n' > "$out/bin/pod"
  chmod +x "$out/bin/pod"
  export PATH="$out/bin:$PATH"
fi
rm -rf "$archive"
say "Archiving"
(cd "$repo" && bun run tauri ios build --archive-only --export-method app-store-connect --ci)
[[ -d "$archive" ]] || fail "no archive at $archive"
archived="$archive/Products/Applications/Nura.app"
[[ "$(plutil -extract CFBundleVersion raw -o - "$archived/Info.plist")" == "$build_number" ]] ||
  fail "the archive has another build number"

# --- 3. Export, signed for the App Store ----------------------------------------------------------------

[[ -f "$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles/$profile_uuid.mobileprovision" ]] ||
  fail "the profile $profile_uuid isn't installed"
options="$out/ExportOptions.plist"
cat > "$options" << EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>method</key>
	<string>app-store-connect</string>
	<key>destination</key>
	<string>export</string>
	<key>teamID</key>
	<string>$team</string>
	<key>signingStyle</key>
	<string>manual</string>
	<key>signingCertificate</key>
	<string>Apple Distribution</string>
	<key>provisioningProfiles</key>
	<dict>
		<key>$bundle_id</key>
		<string>$profile_name</string>
	</dict>
	<key>manageAppVersionAndBuildNumber</key>
	<false/>
	<key>uploadSymbols</key>
	<true/>
</dict>
</plist>
EOF

# The search list as it is now, put back exactly on any exit. A run that was killed before it could put the
# list back leaves the release keychain in it, so that one is left out of the saved list.
saved_list=()
while IFS= read -r line; do
  line="${line#"${line%%[![:space:]]*}"}"
  line="${line#\"}"
  line="${line%\"}"
  [[ "$line" == "$keychain" ]] || saved_list+=("$line")
done < <(security list-keychains -d user)
[[ ${#saved_list[@]} -gt 0 ]] || fail "couldn't read the keychain search list"
restore_list() { security list-keychains -d user -s "${saved_list[@]}"; }
trap restore_list EXIT
trap 'exit 130' INT TERM

say "Unlocking the release keychain"
# `security -i` reads the command from its standard input, so the password is never in a process's arguments.
printf 'unlock-keychain -p %s %s\n' "$(< "$asc_dir/release-keychain-password")" "$keychain" |
  limited "$step_limit" security -i || fail "couldn't unlock $keychain"
security find-identity -v -p codesigning "$keychain" | grep -q "$identity_sha1" ||
  fail "the release keychain has no signing identity $identity_sha1"
security list-keychains -d user -s "$keychain" "${saved_list[@]}"

export_dir="$out/export"
for attempt in 1 2 3; do
  rm -rf "$export_dir"
  say "Exporting (attempt $attempt)"
  code=0
  limited "$step_limit" xcodebuild -exportArchive -archivePath "$archive" -exportPath "$export_dir" \
    -exportOptionsPlist "$options" > "$out/export.log" 2>&1 || code=$?
  [[ $code == 0 ]] && break
  tail -n 30 "$out/export.log" >&2
  [[ $code != 124 ]] || fail "the export blocked"
  grep -q errSecInternalComponent "$out/export.log" && [[ $attempt -lt 3 ]] || fail "the export failed"
  echo "errSecInternalComponent: trying again" >&2
done
restore_list
trap - EXIT

ipa="$(find "$export_dir" -maxdepth 1 -name '*.ipa' | head -n 1)"
[[ -n "$ipa" ]] || fail "the export made no .ipa"

# --- 4. Checks --------------------------------------------------------------------------------------------

say "Checking $ipa"
check="$out/ipa"
rm -rf "$check"
mkdir -p "$check"
ditto -x -k "$ipa" "$check"
app="$(find "$check/Payload" -maxdepth 1 -name '*.app' | head -n 1)"
[[ -n "$app" ]] || fail "no app in the .ipa"
info="$app/Info.plist"
value() { plutil -extract "$1" raw -o - "$info" 2> /dev/null || true; }
expect() { [[ "$(value "$1")" == "$2" ]] || fail "Info.plist $1 is '$(value "$1")', not '$2'"; }
expect CFBundleIdentifier "$bundle_id"
expect CFBundleDisplayName Nura
expect CFBundleVersion "$build_number"
expect CFBundleShortVersionString "$short"
expect ITSAppUsesNonExemptEncryption false
expect MinimumOSVersion 17.0
[[ -n "$(value NSCameraUsageDescription)" && -n "$(value NSFaceIDUsageDescription)" ]] ||
  fail "a usage description is missing"

# The icon: the asset catalog's AppIcon, and the 120 px home-screen icon drawn from the mascot in the repo.
expect CFBundleIcons.CFBundlePrimaryIcon.CFBundleIconName AppIcon
[[ -f "$app/Assets.car" ]] || fail "no asset catalog"
python3 - "$app/AppIcon60x60@2x.png" "$repo/src-tauri/gen/apple/Assets.xcassets/AppIcon.appiconset/AppIcon-60x60@2x.png" "$out" << 'EOF'
import os, struct, subprocess, sys

def pixels(path, name):
    bmp = os.path.join(sys.argv[3], name + ".bmp")
    subprocess.run(["sips", "-s", "format", "bmp", "-z", "60", "60", path, "--out", bmp], check=True, capture_output=True)
    data = open(bmp, "rb").read()
    offset, = struct.unpack_from("<I", data, 10)
    bits, = struct.unpack_from("<H", data, 28)
    step = bits // 8
    return [data[i:i + 3] for i in range(offset, len(data) - step + 1, step)][:3600]

built, source = pixels(sys.argv[1], "built"), pixels(sys.argv[2], "source")
if len(built) != len(source) or not built:
    sys.exit("ios-release: the app icon couldn't be read")
diff = sum(abs(a - b) for p, q in zip(built, source) for a, b in zip(p, q)) / (len(built) * 3)
if diff > 6:
    sys.exit(f"ios-release: the app icon isn't the mascot in the repo (mean difference {diff:.1f})")
EOF

# Signing: the App Store profile and the release certificate.
security cms -D -i "$app/embedded.mobileprovision" > "$out/profile.plist" 2> /dev/null
[[ "$(plutil -extract UUID raw -o - "$out/profile.plist")" == "$profile_uuid" ]] || fail "signed with another profile"
limited "$step_limit" codesign --verify --deep --strict "$app" || fail "the signature doesn't verify"
rm -rf "$out/certs"
mkdir -p "$out/certs"
(cd "$out/certs" && codesign -d --extract-certificates "$app" 2> /dev/null)
signer="$(shasum -a 1 "$out/certs/codesign0" | cut -d' ' -f1 | tr '[:lower:]' '[:upper:]')"
[[ "$signer" == "$identity_sha1" ]] || fail "signed with certificate $signer, not $identity_sha1"

codesign -d --entitlements - --xml "$app" > "$out/entitlements.plist" 2> /dev/null
entitled() { plutil -extract "$1" raw -o - "$out/entitlements.plist" 2> /dev/null || true; }
[[ "$(entitled application-identifier)" == "$team.$bundle_id" ]] || fail "wrong application-identifier"
[[ "$(entitled get-task-allow)" != true ]] || fail "get-task-allow is on"
[[ "$(entitled beta-reports-active)" == true ]] || fail "beta-reports-active is off, so TestFlight refuses it"
# Sync.swift touches CloudKit only when NuraCloudKit is true, so without it the build would ship without sync.
expect NuraCloudKit true
[[ "$(entitled aps-environment)" == production ]] || fail "aps-environment is '$(entitled aps-environment)'"
[[ "$(entitled com\\.apple\\.developer\\.icloud-container-identifiers.0)" == "$container" ]] ||
  fail "the iCloud container is missing"
plutil -extract com\\.apple\\.developer\\.icloud-services xml1 -o - "$out/entitlements.plist" | grep -q CloudKit ||
  fail "CloudKit is missing from icloud-services"
plutil -extract UIBackgroundModes xml1 -o - "$info" | grep -q remote-notification ||
  fail "the remote-notification background mode is missing"
say "The .ipa passed its checks: $ipa"

# --- 5. Validate, upload, wait for processing -------------------------------------------------------------

if [[ $upload == 0 ]]; then
  echo "$ipa"
  exit 0
fi
altool() {
  local code=0
  xcrun altool "$@" -t ios --apiKey "$key_id" --apiIssuer "$issuer" 2>&1 | redact > "$out/altool.log" || code=$?
  cat "$out/altool.log"
  return "$code"
}
say "Validating"
altool --validate-app -f "$ipa" || fail "App Store Connect refused the build"
say "Uploading"
altool --upload-app -f "$ipa" || fail "the upload failed"

say "Waiting for App Store Connect to process build $build_number"
deadline=$(( $(date +%s) + poll_minutes * 60 ))
state=""
while :; do
  state="$(api "builds?filter%5Bapp%5D=$app_id&filter%5Bversion%5D=$build_number&filter%5BpreReleaseVersion.version%5D=$short&fields%5Bbuilds%5D=processingState" |
    python3 -c 'import json, sys; d = json.load(sys.stdin)["data"]; print(d[0]["attributes"]["processingState"] if d else "")' || true)"
  echo "    $(date +%H:%M:%S) ${state:-not listed yet}"
  case "$state" in
    VALID) break ;;
    INVALID | FAILED) fail "processing ended as $state" ;;
  esac
  [[ $(date +%s) -lt $deadline ]] || fail "still not VALID after $poll_minutes minutes"
  sleep 30
done
say "Build $short ($build_number) is VALID in App Store Connect"
