#!/usr/bin/env bash
# Builds a debug Nura.app that can use iCloud sync, signed for development on this Mac.
# It needs the "Apple Development" certificate and the Mac development profile for com.chasebank87.nura,
# which Xcode's automatic signing makes. Never publish this build.
# Run two copies with their own data: NURA_DATA_DIR=<folder> <app>/Contents/MacOS/nura
# NURA_FEATURES=live adds the two-Mac pairing driver (src-tauri/src/sync/live.rs).
set -euo pipefail
cd "$(dirname "$0")/.."
target="${CARGO_TARGET_DIR:-src-tauri/target}"
mkdir -p "$target"
target="$(cd "$target" && pwd)"
export CARGO_TARGET_DIR="$target"
app="$target/debug/bundle/macos/Nura.app"
app_id="MZSC4FTLNA.com.chasebank87.nura"

identity="${APPLE_DEV_IDENTITY:-$(security find-identity -v -p codesigning | sed -n 's/.*"\(Apple Development: [^"]*\)".*/\1/p' | head -n 1)}"
[[ "$identity" == "Apple Development:"* ]] || { echo "No Apple Development certificate. Sign in to Xcode with the team first." >&2; exit 1; }

profile=""
now="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
for candidate in "$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles/"*.provisionprofile; do
  [[ -f "$candidate" ]] || continue
  plist="$(security cms -D -i "$candidate" 2> /dev/null)" || continue
  [[ "$(plutil -extract Entitlements.com\\.apple\\.application-identifier raw - <<< "$plist" 2> /dev/null)" == "$app_id" ]] || continue
  [[ "$(plutil -extract ExpirationDate raw - <<< "$plist")" > "$now" ]] || continue
  profile="$candidate"
done
[[ -n "$profile" ]] || { echo "No Mac development profile for $app_id. Let Xcode make one with automatic signing." >&2; exit 1; }

bun run tauri build --debug --bundles app ${NURA_FEATURES:+--features "$NURA_FEATURES"}
cp "$profile" "$app/Contents/embedded.provisionprofile"
codesign --force --options runtime --timestamp=none --entitlements src-tauri/Entitlements.dev.plist --sign "$identity" "$app"
codesign --verify --strict "$app"
entitlements="$(codesign -d --entitlements - --xml "$app" 2> /dev/null)"
[[ "$entitlements" == *"iCloud.com.chasebank87.nura"* ]] || { echo "The app lost its iCloud entitlement." >&2; exit 1; }
echo "$app"
