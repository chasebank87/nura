#!/usr/bin/env bash
# Builds one universal Nura.app and a disk image in dist/, signed with Developer ID and the hardened runtime.
# A signed build has iCloud sync: it embeds the "Nura Developer ID" provisioning profile as
# Contents/embedded.provisionprofile and is signed with src-tauri/Entitlements.release.plist (CloudKit on the
# production environment and push). NURA_MAC_PROFILE is the profile's path. It defaults to the installed
# copy in ~/Library/Developer/Xcode/UserData/Provisioning Profiles.
# With NOTARIZE_PROFILE set to a notarytool keychain profile, both are notarized and stapled.
# UNSIGNED=1 makes a local test package without sync that must not be published.
set -euo pipefail
cd "$(dirname "$0")/.."
version="$(sed -n 's/.*"version": "\(.*\)".*/\1/p' src-tauri/tauri.conf.json | head -n 1)"
# Cargo runs in src-tauri, so a relative target folder must not be read from here.
target="${CARGO_TARGET_DIR:-src-tauri/target}"
mkdir -p "$target"
target="$(cd "$target" && pwd)"
export CARGO_TARGET_DIR="$target"
bundle="$target/universal-apple-darwin/release/bundle"
app="$bundle/macos/Nura.app"
dmg="dist/Nura-$version-universal.dmg"
mkdir -p dist

app_id="MZSC4FTLNA.com.chasebank87.nura"
container="iCloud.com.chasebank87.nura"
entitlements_file="src-tauri/Entitlements.release.plist"
profile_uuid="7b035cce-7dd1-4d58-8604-60929ff7c8ed"
if [[ -z "${UNSIGNED:-}" ]]; then
  identity="${APPLE_SIGNING_IDENTITY:-$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -n 1)}"
  [[ "$identity" == "Developer ID Application:"* ]] || { echo "A release needs a Developer ID Application identity." >&2; exit 1; }
  export APPLE_SIGNING_IDENTITY="$identity"
  # The profile must be the Developer ID one for this app, unexpired, and list the signing certificate.
  profile="${NURA_MAC_PROFILE:-$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles/$profile_uuid.provisionprofile}"
  [[ -f "$profile" ]] || { echo "No Developer ID provisioning profile at $profile. Set NURA_MAC_PROFILE (see RELEASING.md)." >&2; exit 1; }
  decoded="$(mktemp -d)/profile.plist"
  security cms -D -i "$profile" > "$decoded" 2> /dev/null || { echo "$profile isn't a provisioning profile." >&2; exit 1; }
  [[ "$(plutil -extract Entitlements.com\\.apple\\.application-identifier raw -o - "$decoded")" == "$app_id" ]] || { echo "The profile is for another app." >&2; exit 1; }
  [[ "$(plutil -extract Platform.0 raw -o - "$decoded")" == OSX ]] || { echo "The profile isn't a Mac profile." >&2; exit 1; }
  ! plutil -extract ProvisionedDevices raw -o - "$decoded" > /dev/null 2>&1 || { echo "The profile lists devices, so it isn't a Developer ID profile." >&2; exit 1; }
  [[ "$(plutil -extract ExpirationDate raw -o - "$decoded")" > "$(date -u +%Y-%m-%dT%H:%M:%SZ)" ]] || { echo "The profile has expired." >&2; exit 1; }
  # Every valid identity with this name; an expired certificate with the same name doesn't count.
  signers="$(security find-identity -v -p codesigning | grep -F "\"$identity\"" | awk '{print $2}')"
  listed=""
  count="$(plutil -extract DeveloperCertificates raw -o - "$decoded")"
  for ((n = 0; n < count; n++)); do
    listed+=" $(plutil -extract "DeveloperCertificates.$n" raw -o - "$decoded" | base64 --decode | shasum -a 1 | cut -d' ' -f1 | tr '[:lower:]' '[:upper:]')"
  done
  found=""
  for signer in $signers; do [[ "$listed" == *"$signer"* ]] && found=1; done
  [[ -n "$found" ]] || { echo "The profile doesn't list the certificate of $identity." >&2; exit 1; }
fi
# Tauri makes only the app's own binary universal, but it bundles every binary of the crate from the universal
# folder. So it builds first, the MCP relay `nura-mcp` (src/bin/nura-mcp.rs) is joined here, and then it bundles.
bun run tauri build --target universal-apple-darwin --no-bundle
helpers=(nura-mcp)
for helper in "${helpers[@]}"; do
  lipo -create -output "$target/universal-apple-darwin/release/$helper" \
    "$target/aarch64-apple-darwin/release/$helper" "$target/x86_64-apple-darwin/release/$helper"
done
bun run tauri bundle --target universal-apple-darwin --bundles app
binary="$app/Contents/MacOS/nura"
[[ -x "$binary" ]] || { echo "No nura binary in $app." >&2; exit 1; }
for helper in "${helpers[@]}"; do
  [[ -x "$app/Contents/MacOS/$helper" ]] || { echo "No $helper in $app." >&2; exit 1; }
  for arch in x86_64 arm64; do lipo "$app/Contents/MacOS/$helper" -verify_arch "$arch"; done
done
plist="$app/Contents/Info.plist"
[[ "$(plutil -extract CFBundleIdentifier raw "$plist")" == "com.chasebank87.nura" ]] || { echo "Wrong bundle identifier." >&2; exit 1; }
plutil -extract NSCameraUsageDescription raw "$plist" > /dev/null || { echo "Info.plist has no camera usage string." >&2; exit 1; }
for arch in x86_64 arm64; do lipo "$binary" -verify_arch "$arch"; done
# Both halves must use the Swift libraries that come with macOS.
if otool -arch all -L "$binary" | grep -q '@rpath'; then echo "The app expects libraries it does not ship." >&2; exit 1; fi

if [[ -z "${UNSIGNED:-}" ]]; then
  # Tauri signed the bundle without entitlements. With the profile inside it, it is signed again with them.
  cp "$profile" "$app/Contents/embedded.provisionprofile"
  codesign --force --options runtime --timestamp --entitlements "$entitlements_file" --sign "$identity" "$app"
  codesign --verify --deep --strict "$app"
  for helper in "${helpers[@]}"; do
    [[ "$(codesign -dv "$app/Contents/MacOS/$helper" 2>&1)" == *"(runtime)"* ]] || { echo "$helper isn't signed with the hardened runtime." >&2; exit 1; }
  done
  info="$(codesign -dv "$binary" 2>&1)"
  entitlements="$(codesign -d --entitlements - --xml "$binary" 2> /dev/null || true)"
  [[ "$info" == *"(runtime)"* ]] || { echo "The hardened runtime is off." >&2; exit 1; }
  for refused in get-task-allow allow-unsigned-executable-memory disable-library-validation network.client; do
    [[ "$entitlements" != *"$refused"* ]] || { echo "Refused entitlement: $refused" >&2; exit 1; }
  done
  # Sync needs these, on CloudKit's production environment. Sync.swift checks the first two at launch.
  entitled() { plutil -extract "$1" raw -o - - <<< "$entitlements" 2> /dev/null || true; }
  [[ "$(entitled com\\.apple\\.developer\\.icloud-container-identifiers.0)" == "$container" ]] || { echo "The iCloud container is missing." >&2; exit 1; }
  [[ "$(entitled com\\.apple\\.developer\\.icloud-services.0)" == CloudKit ]] || { echo "CloudKit is missing." >&2; exit 1; }
  [[ "$(entitled com\\.apple\\.developer\\.icloud-container-environment)" == Production ]] || { echo "CloudKit isn't on the production environment." >&2; exit 1; }
  [[ "$(entitled com\\.apple\\.developer\\.aps-environment)" == production ]] || { echo "Push isn't on the production environment." >&2; exit 1; }
  [[ "$(entitled com\\.apple\\.application-identifier)" == "$app_id" ]] || { echo "Wrong application identifier." >&2; exit 1; }
  embedded="$(security cms -D -i "$app/Contents/embedded.provisionprofile" 2> /dev/null | plutil -extract UUID raw -o - - || true)"
  [[ "$embedded" == "$(plutil -extract UUID raw -o - "$decoded")" ]] || { echo "The embedded profile is missing." >&2; exit 1; }
fi

retry() { for n in 1 2 3; do "$@" && return 0; [[ $n == 3 ]] || sleep 60; done; return 1; }
notarize() { xcrun notarytool submit "$1" --keychain-profile "$NOTARIZE_PROFILE" --wait; }
if [[ -n "${NOTARIZE_PROFILE:-}" ]]; then
  zip="$(mktemp -d)/Nura.zip"
  ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"
  notarize "$zip"
  retry xcrun stapler staple "$app"
fi
stage="$(mktemp -d)"
ditto "$app" "$stage/Nura.app"
ln -s /Applications "$stage/Applications"
retry hdiutil create -volname Nura -srcfolder "$stage" -fs HFS+ -format UDZO -ov "$dmg"
if [[ -z "${UNSIGNED:-}" ]]; then codesign --sign "$identity" --timestamp "$dmg"; fi
if [[ -n "${NOTARIZE_PROFILE:-}" ]]; then
  notarize "$dmg"
  retry xcrun stapler staple "$dmg"
  spctl --assess --type execute "$app"
fi
(cd dist && shasum -a 256 -- *.dmg > SHA256SUMS.txt && cat SHA256SUMS.txt)
