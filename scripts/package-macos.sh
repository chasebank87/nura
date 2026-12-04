#!/usr/bin/env bash
# Builds one universal Nura.app and a disk image in dist/, signed with Developer ID and the hardened runtime.
# With NOTARIZE_PROFILE set to a notarytool keychain profile, both are notarized and stapled.
# UNSIGNED=1 makes a local test package that must not be published.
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

if [[ -z "${UNSIGNED:-}" ]]; then
  identity="${APPLE_SIGNING_IDENTITY:-$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -n 1)}"
  [[ "$identity" == "Developer ID Application:"* ]] || { echo "A release needs a Developer ID Application identity." >&2; exit 1; }
  export APPLE_SIGNING_IDENTITY="$identity"
fi
bun run tauri build --target universal-apple-darwin --bundles app
binary="$app/Contents/MacOS/nura"
[[ -x "$binary" ]] || { echo "No nura binary in $app." >&2; exit 1; }
plist="$app/Contents/Info.plist"
[[ "$(plutil -extract CFBundleIdentifier raw "$plist")" == "com.chasebank87.nura" ]] || { echo "Wrong bundle identifier." >&2; exit 1; }
plutil -extract NSCameraUsageDescription raw "$plist" > /dev/null || { echo "Info.plist has no camera usage string." >&2; exit 1; }
for arch in x86_64 arm64; do lipo "$binary" -verify_arch "$arch"; done
# Both halves must use the Swift libraries that come with macOS.
if otool -arch all -L "$binary" | grep -q '@rpath'; then echo "The app expects libraries it does not ship." >&2; exit 1; fi

if [[ -z "${UNSIGNED:-}" ]]; then
  codesign --verify --deep --strict "$app"
  info="$(codesign -dv "$binary" 2>&1)"
  entitlements="$(codesign -d --entitlements - --xml "$binary" 2> /dev/null || true)"
  [[ "$info" == *"(runtime)"* ]] || { echo "The hardened runtime is off." >&2; exit 1; }
  for refused in get-task-allow allow-unsigned-executable-memory disable-library-validation network.client; do
    [[ "$entitlements" != *"$refused"* ]] || { echo "Refused entitlement: $refused" >&2; exit 1; }
  done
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
