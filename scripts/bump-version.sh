#!/usr/bin/env bash
# Sets the beta number N and both build numbers together, so the Mac and iOS apps stay linked:
#
#   scripts/bump-version.sh <N>
#
# The version becomes x.y.z-beta.N (x.y.z is kept), and the macOS and iOS build numbers become N. It writes
# src-tauri/tauri.conf.json, package.json, src-tauri/Cargo.toml, the nura entry in src-tauri/Cargo.lock,
# src-tauri/gen/apple/project.yml and src-tauri/gen/apple/nura_iOS/Info.plist, and sets
# CFBundleShortVersionString to x.y.z in src-tauri/Info.plist and the two iOS files. `bun test scripts`
# checks the result (scripts/version.test.ts).
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
n="${1:-}"
[[ "$n" =~ ^[1-9][0-9]*$ ]] || { echo "usage: scripts/bump-version.sh <N>, where N is a whole number above 0" >&2; exit 2; }

conf="$repo/src-tauri/tauri.conf.json"
fail() { echo "bump-version: $*" >&2; exit 1; }

old="$(plutil -extract version raw -o - "$conf")"
short="${old%%-*}"
[[ "$short" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "tauri.conf.json's version '$old' doesn't start with x.y.z"
version="$short-beta.$n"

# Each edit must change exactly the line it means to, so a file whose layout moved stops the script.
edit() {
  local file="$1" expr="$2" check="$3"
  perl -0pi -e "$expr" "$file"
  grep -qE "$check" "$file" || fail "couldn't set the version in ${file#"$repo"/}"
}

edit "$conf" "s/^  \"version\": \"[^\"]*\",/  \"version\": \"$version\",/m" "^  \"version\": \"$version\",$"
edit "$conf" "s/(\"bundleVersion\": )\"[0-9]+\"/\${1}\"$n\"/g" "\"bundleVersion\": \"$n\""
[[ "$(grep -cE "\"bundleVersion\": \"$n\"" "$conf")" == 2 ]] || fail "tauri.conf.json doesn't have both bundleVersions"
edit "$repo/package.json" "s/^  \"version\": \"[^\"]*\",/  \"version\": \"$version\",/m" "^  \"version\": \"$version\",$"
edit "$repo/src-tauri/Cargo.toml" "s/^(\\[package\\]\\nname = \"nura\"\\nversion = )\"[^\"]*\"/\${1}\"$version\"/m" "^version = \"$version\"$"
edit "$repo/src-tauri/Cargo.lock" "s/^(name = \"nura\"\\nversion = )\"[^\"]*\"/\${1}\"$version\"/m" "^version = \"$version\"$"

yml="$repo/src-tauri/gen/apple/project.yml"
edit "$yml" "s/^( *CFBundleVersion: )\"[0-9]+\"/\${1}\"$n\"/m" "^ *CFBundleVersion: \"$n\"$"
edit "$yml" "s/^( *CFBundleShortVersionString: )[^\\n]*/\${1}$short/m" "^ *CFBundleShortVersionString: $short$"

plist="$repo/src-tauri/gen/apple/nura_iOS/Info.plist"
plutil -replace CFBundleVersion -string "$n" "$plist"
plutil -replace CFBundleShortVersionString -string "$short" "$plist"
# The Mac plist has a comment in it, which plutil would drop, so it is edited as text.
edit "$repo/src-tauri/Info.plist" \
  "s|(<key>CFBundleShortVersionString</key>\\s*<string>)[^<]*(</string>)|\${1}$short\${2}|" \
  "<string>$short</string>"

echo "Nura $version: macOS and iOS build $n, CFBundleShortVersionString $short. Run bun test scripts, then commit."
