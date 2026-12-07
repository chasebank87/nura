# Releasing

A tag `v<version>` builds one universal Nura.app, signs it with Developer ID,
notarizes and staples it, and puts the disk image and `SHA256SUMS.txt` on a
draft GitHub release. `.github/workflows/release.yml` does the work, using
`scripts/package-macos.sh`.

The iOS app goes to TestFlight and the App Store from this Mac with
`scripts/ios-release.sh` (see "iOS"). Before either release, go through
"Linked versions" and "Keeping versions compatible".

## Linked versions

The Mac and iOS apps release together under one version, and you bump it with
one command:

```sh
scripts/bump-version.sh 7   # 0.1.0-beta.7, macOS build 7, iOS build 7
```

The rule:

- `version` in `src-tauri/tauri.conf.json` is `x.y.z-beta.N`. It is the one
  source of truth.
- `bundle.macOS.bundleVersion` and `bundle.iOS.bundleVersion` are both `N`.
- `CFBundleShortVersionString` is `x.y.z` (Apple wants numbers only) in
  `src-tauri/Info.plist`, `src-tauri/gen/apple/project.yml` and
  `src-tauri/gen/apple/nura_iOS/Info.plist`. `CFBundleVersion` in the two iOS
  files is `N`.
- `package.json`, `src-tauri/Cargo.toml` and `src-tauri/Cargo.lock` carry the
  same `x.y.z-beta.N`.

The script writes all of these. `scripts/version.test.ts`, which CI runs with
`bun test scripts`, fails when any of them disagree. Settings shows the version
as "Nura 0.1.0 beta 6" on the Mac, iPhone and iPad, so you can check that your
devices run the same release.

A build number can be used only once in App Store Connect. If an iOS upload of
build `N` fails after App Store Connect has seen it, bump to `N+1` and release
both platforms again.

## Secrets

Store these in the `release` environment with `gh secret set NAME --env release`,
not as repository secrets. If a name exists in both places, the environment's
copy wins, so a fix saved as a repository secret has no effect.

| Secret | Value |
|---|---|
| `APPLE_DEVELOPER_ID_APP_P12` | The Developer ID Application certificate and its private key, as a base64 `.p12` |
| `APPLE_P12_PASSWORD` | The password of that `.p12` |
| `APPLE_DEVELOPER_ID_PROFILE` | The "Nura Developer ID" provisioning profile, as base64 |
| `APPLE_API_KEY_P8` | An App Store Connect API key for notarization, as base64 or as the PEM text |
| `APPLE_API_KEY_ID` | That key's ID |
| `APPLE_API_ISSUER` | The Issuer ID above the key list, a UUID (not the key ID) |

Make the `.p12` with `base64 -i identity.p12 | pbcopy`. The API key needs the
Developer role at least.

Make the profile secret from the copy Xcode installed. It holds no private key,
but keep it in the environment with the rest:

```sh
base64 -i "$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles/7b035cce-7dd1-4d58-8604-60929ff7c8ed.provisionprofile" | gh secret set APPLE_DEVELOPER_ID_PROFILE --env release
```

## iCloud sync in the Mac release

Sync needs CloudKit and push entitlements, and macOS only accepts those with a
provisioning profile inside the app. The profile is "Nura Developer ID"
(JU9LWDUF85, type Developer ID, with the iCloud container
`iCloud.com.chasebank87.nura` and production push). It names the Developer ID
Application certificate 43Z3L233SJ, so it has to be made again if that
certificate is replaced.

`scripts/package-macos.sh` copies the profile to
`Contents/embedded.provisionprofile` and signs the app again with
`src-tauri/Entitlements.release.plist`: CloudKit on the production environment,
the container and production push. It refuses a profile for another app, an
expired one, one with devices in it, or one that doesn't list the signing
certificate, and it checks the entitlements in the signed app. Locally it uses
the installed profile; in CI the workflow decodes `APPLE_DEVELOPER_ID_PROFILE`
and sets `NURA_MAC_PROFILE`. Without the profile a signed build stops, so a
Homebrew build never goes out without sync by mistake.

The app shows the Sync page only when its signature has the CloudKit
entitlement. Before the first release with sync, the CloudKit schema for
`iCloud.com.chasebank87.nura` must be deployed to Production from the CloudKit
Console. The development build (`scripts/mac-sync-dev.sh`) uses the development
environment, so its data never mixes with release data.

To check a signed build:

```sh
app=src-tauri/target/universal-apple-darwin/release/bundle/macos/Nura.app
codesign --verify --deep --strict "$app"
codesign -d --entitlements - --xml "$app" | plutil -p -
security cms -D -i "$app/Contents/embedded.provisionprofile" | plutil -extract Name raw -o - -
spctl --assess --type execute "$app"   # passes only once notarized
```

## Environment protection

In Settings, Environments, `release`:

- Deployment branches and tags: selected tags only, with the rule `v*`.
- Required reviewers: yourself. The package job waits for approval.
- Do not allow administrators to bypass the rules.

Protect `v*` tags in a tag ruleset too, so only you can push them.

## Tag flow

1. Run `scripts/bump-version.sh <N>` (see "Linked versions"), commit, and
   merge that to `main` with CI green.
2. Tag and push:

   ```sh
   git tag -s v0.1.0 -m "Nura 0.1.0"
   git push origin v0.1.0
   ```

3. The workflow refuses a tag that doesn't match `tauri.conf.json`, then waits
   for approval of the `release` environment. It doesn't run the tests again,
   so tag a commit whose checks passed on `main`, on Intel and Apple silicon.
4. When the draft release appears, download the disk image, check it on a Mac,
   and publish the release. A tag with a hyphen, such as `v0.2.0-beta.1`, is
   marked as a pre-release.

## Homebrew cask

The tap is a separate repository, `chasebank87/homebrew-tap`, with the cask
at `Casks/nura.rb`. `packaging/homebrew/tap/Casks/nura.rb.template` is its
source. After publishing a release, fill in the version and checksum:

```sh
version=0.1.0
sha=$(curl -fsSL "https://github.com/chasebank87/nura/releases/download/v$version/Nura-$version-universal.dmg" | shasum -a 256 | cut -d' ' -f1)
sed -e "s/@VERSION@/$version/" -e "s/@SHA256@/$sha/" packaging/homebrew/tap/Casks/nura.rb.template > ../homebrew-tap/Casks/nura.rb
```

The checksum must match the line for the disk image in the release's
`SHA256SUMS.txt`. Then check and push the tap:

```sh
cd ../homebrew-tap
brew style Casks/nura.rb
brew audit --cask --strict chasebank87/tap/nura
git commit -am "nura $version" && git push
```

Users install with `brew install --cask chasebank87/tap/nura`.

## iOS

The App Store Connect app is "NuraSure" (Nura was taken), id 6843207242,
bundle id `com.chasebank87.nura`. The name on the home screen is Nura.

```sh
scripts/ios-release.sh              # archive, sign, check, upload, wait
scripts/ios-release.sh --no-upload  # stop after the checks
```

The script needs, on this Mac:

- rustup with the `aarch64-apple-ios` target. The script puts rustup's `cargo` and `rustc` first on
  PATH, because Homebrew's `rust` formula has no iOS standard library.
- The App Store Connect API key: `~/.appstoreconnect/key_id`, `issuer_id` and
  `private_keys/AuthKey_<key id>.p8`. It makes the API tokens with
  `altool --generate-jwt` and never prints the issuer id.
- The Apple Distribution certificate K3ZT2NDQUU. Its private key is only in
  `~/Library/Keychains/nura-release.keychain-db`, whose password is in
  `~/.appstoreconnect/release-keychain-password`. The script unlocks it and
  puts it first in the keychain search list only during the export, then puts
  the list back as it was.
- The profile "Nura App Store (release keychain)" (QY56AHF29F, App Store, with
  the iCloud container and production push) in
  `~/Library/Developer/Xcode/UserData/Provisioning Profiles`.

The API key can't use cloud-managed certificates, so the export always signs
manually with that profile and certificate. The archive itself is signed by
Xcode's automatic signing with Apple Development.

The script takes its build number from `bundle.iOS.bundleVersion` in
`src-tauri/tauri.conf.json` and changes no files. It refuses to go on when that
number isn't the beta number in the version, when the macOS build number
differs, when `project.yml` or `nura_iOS/Info.plist` say otherwise, or when App
Store Connect already has the build. A build number can be used only once, even
when processing fails, so bump first with `scripts/bump-version.sh`.

Before uploading, the script checks the `.ipa`: the bundle id, display name
Nura, build number and version, the mascot icon, `ITSAppUsesNonExemptEncryption`
false (the owner chose the exemption for encryption that protects the user's
own data), the profile and certificate, and, for a sync build, the
`remote-notification` background mode, `aps-environment` production and the
iCloud container. Then `altool` validates and uploads it, and the script polls
the API until the build is VALID, which takes a few minutes.

A VALID build is in TestFlight for internal testers (the "Elders" group). Adding
external testers, submitting for review and the App Store listing (privacy
labels, review notes that explain the vault and pairing) are done by hand in
App Store Connect.

## Keeping versions compatible

The Mac and iOS apps sync records in a format numbered `SYNC_FORMAT`, and the
zone in iCloud says which `min_reader` a device needs to keep sending
(`src-tauri/src/sync/record.rs`). An app whose format is below the zone's
`min_reader` keeps receiving, but stops sending and shows "Update Nura on this
Mac" (or iPhone, iPad). Users update the Mac through Homebrew and iOS through
the App Store, so for a while their devices run different versions.

For every release that changes synced data:

1. Synced tables only gain columns and tables. Never rename or remove a synced
   column, and never change what an existing column means.
2. A change that older apps can read and pass on unchanged (a new column, a new
   table, a new top-level key) raises `SYNC_FORMAT` and leaves `MIN_READER` as
   it is. Older apps keep what they don't know and send it back with their own
   edits.
3. Raise `MIN_READER` only when older apps would do harm by sending, and only
   after the release that reads the new format has been out on both platforms
   for a while. The first device that runs the new app raises the zone's
   `min_reader`, and every older device stops sending until it updates.
4. Release the Mac (Homebrew) and iOS (TestFlight, then the App Store) builds
   with the same `SYNC_FORMAT` and `MIN_READER` together. When the two can't go
   out the same day, release the one with the lower `MIN_READER` first.
5. When `SYNC_FORMAT` goes up, add the golden fixtures of the new format to
   `src-tauri/tests/sync-fixtures/format-<n>/` with `NURA_WRITE_FIXTURES=1`
   (see `write_golden_fixtures`), and keep every older folder. The test suite
   fails if a format has no folder.
6. Run `cargo test sync::` before tagging. `the_schema_skew_drill` and
   `sync::skew_tests` check that an older app loses no field a newer one wrote,
   and that it stops sending once `min_reader` passes it.
