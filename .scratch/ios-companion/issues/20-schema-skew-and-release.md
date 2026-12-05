# Schema-skew drill, TestFlight and App Store release

Status: ready-for-human
Blocked by: 17, 18, 19
Milestone: M6

## Goal

Mixed app versions behave safely, and the iOS app ships through TestFlight to the App Store.

## Scope

- Drill: build two app versions where the newer adds a synced column and raises `min_reader`. Run them on two devices against one zone.
- The older app keeps unknown fields, stops sending once `min_reader` passes it, and shows "Update Nura on this device".
- `bundle.iOS` settings: `minimumSystemVersion` 17.0, `developmentTeam`, icons from `tauri icon`, `ITSAppUsesNonExemptEncryption` and the export compliance answers for app-level encryption.
- `tauri ios build --export-method app-store-connect` and upload to TestFlight.
- App Store privacy labels and review notes that explain the vault and pairing for the reviewer.
- A release checklist for keeping the Mac and iOS builds on compatible `sync_format` values.

## Acceptance criteria

- In the drill, no field written by the newer app is lost after the older app edits the same row.
- The older app shows the update message and sends nothing after `min_reader` rises.
- A TestFlight build installs on a physical iPhone and iPad, pairs with a notarized Mac build and syncs.
- App Store Connect accepts the build with no missing entitlement or plist key.

## Notes

Files: `src-tauri/tauri.conf.json`, `src-tauri/Info.ios.plist`, `src-tauri/gen/apple/`, `src-tauri/src/sync/record.rs`, `src-tauri/tests/sync-fixtures/`.

References: https://v2.tauri.app/distribute/app-store/, https://v2.tauri.app/distribute/sign/ios/.

## Comments

### 2026-12-04, owner release setup

- App Store Connect app record exists. The App Store name is **NuraSure** (Nura was taken), bundle id `com.chasebank87.nura`. The home-screen display name (CFBundleDisplayName) stays **Nura**.
- The App Store Connect API key (App Manager) is installed for uploads at `~/.appstoreconnect/private_keys/AuthKey_<id>.p8`, and the ids are in `~/.appstoreconnect/key_id` and `issuer_id`. A notarytool history call checked it.
- Export compliance: the owner chose the exemption for standard encryption that protects the user's own data. Set `ITSAppUsesNonExemptEncryption = NO` in the iOS Info.plist through `project.yml`.
- Internal TestFlight testing comes first (no beta review). Before the first sync test, deploy the CloudKit schema for `iCloud.com.chasebank87.nura` to Production.
- Mac beta uses the existing Homebrew tap. A CloudKit-enabled Developer ID build needs a Developer ID provisioning profile with iCloud.

### 2026-12-05, TestFlight smoke upload

- Build 0.1.0 (4) from ios-companion 18dd90a reached TestFlight on the first upload and went VALID about 2 minutes later. It is internal only, in the "Elders" group.
- Signing: the API key can't use cloud-managed distribution certificates, so automatic signing can't make them. An Apple Distribution certificate (A37TACYHXB) and an IOS_APP_STORE profile "Nura App Store" (2U6NV9RAN4) were created through the App Store Connect API, and exports use manual signing. The key is in the login keychain.
- Port commit 3c79bee from `release/testflight-smoke` (project.yml display name and encryption key, `bundle.iOS.developmentTeam`) into ios-companion.
- Fix before an external beta: NSCameraUsageDescription says "on this Mac" (ticket 15).

### 2026-12-05, release signing set up (lead)

- Revoked U8P545J9U3, the Apple Distribution certificate whose key an agent lost. Its serial was checked before the revoke.
- New Apple Distribution certificate **K3ZT2NDQUU**. Its private key exists only in `~/Library/Keychains/nura-release.keychain-db`. The keychain password is in `~/.appstoreconnect/release-keychain-password` (mode 600), and the partition list allows codesign. A test codesign with `--keychain` and a 30s timeout signed with the full chain and no prompt. Identity SHA-1: 8993A726DAAEE27510F96F28B2122197BC0DD131.
- Profiles, installed in `~/Library/Developer/Xcode/UserData/Provisioning Profiles`:
  - "Nura App Store (release keychain)" QY56AHF29F, uuid 18059cf4-6daa-426d-863f-f00808f088a7, IOS_APP_STORE, iCloud container plus aps production.
  - "Nura Developer ID" JU9LWDUF85, uuid 7b035cce-7dd1-4d58-8604-60929ff7c8ed, MAC_APP_DIRECT with the Developer ID Application certificate 43Z3L233SJ, iCloud container plus aps production.
- Still on the team, for the owner to decide later: A37TACYHXB and its profile "Nura App Store" 2U6NV9RAN4, with its key in the login keychain.
- The owner deploys the CloudKit schema to Production from the CloudKit Console.

### 2026-12-05, agent: built (commit 2a46c85)

What I built:

- `src-tauri/src/sync/unknown.rs` and the `sync_unknown` table (a new migration). When a fetched record carries a column this build doesn't have, a value no SQLite type holds, unknown top-level keys or a higher format, apply keeps those parts per row with the clock each came with. `Record::read` puts them back when the row is sealed again, so an older app's edit to another field sends the newer app's fields unchanged. A kept field goes back only while the row's clock for that column is the one it came with, so an edit on the older device to the same column wins. A purge, a local delete and `note_tombstone` drop the kept parts, and a record for a row purged here keeps nothing. Before this, the older app dropped unknown columns from the cloud copy, and only the newer device still had them.
- Raising `min_reader` (worker.rs, `ZoneHeader::raised`). The header used to be written only at turn-on and after a resend, and a save over an existing header was dropped, so an updated build never raised `min_reader` in a zone that already had a header. Now each device remembers the header's `sync_format` and `min_reader` (including the header it wrote itself). The first step after an unlock in a build with higher numbers puts a raised header in the outbox. The numbers only go up, unknown header keys stay, and a build that may not send never writes a header. A conflict brings the server copy back through the inbox, and the next step raises that copy.
- `scripts/ios-release.sh`: picks the next build number from App Store Connect (or `--build-number`) and writes it to `tauri.conf.json`, `project.yml` and `Info.plist`. It then archives with `tauri ios build --archive-only` and exports with manual signing (profile "Nura App Store (release keychain)", certificate "Apple Distribution", the release keychain first in the search list only during the export, the list restored in a trap). It checks the `.ipa`, validates and uploads with `altool`, and polls the API until VALID. It makes API tokens with `altool --generate-jwt` and removes the issuer id from altool's output. Steps that could wait on a password prompt stop after 90 seconds, and the export retries `errSecInternalComponent` up to 3 times.
- Mac release with sync: `src-tauri/Entitlements.release.plist` (CloudKit with the container, `icloud-container-environment` Production, `aps-environment` production, app id and team). `scripts/package-macos.sh` embeds the "Nura Developer ID" profile as `Contents/embedded.provisionprofile` and signs again with those entitlements. It refuses a profile for another app, an expired profile, one with devices, or one that doesn't list the signing certificate, and it checks the entitlements and the embedded profile UUID in the signed app. `release.yml` decodes a new secret, `APPLE_DEVELOPER_ID_PROFILE` (base64), into `NURA_MAC_PROFILE`. I created and set no GitHub secrets.
- RELEASING.md: the new secret and how to make it, the Mac sync release, the iOS release, and a checklist for keeping `SYNC_FORMAT` and `MIN_READER` compatible across the Mac and iOS builds.

Test evidence:

- New tests: `sync::skew_tests` (5: an edit here sends back every field a newer build wrote, a later value replaces the kept one and a replayed older one doesn't, a replayed old record changes nothing, a row removed for good takes what it kept, the zone header only goes up) and `sync::transport_tests::the_schema_skew_drill`. The drill runs two devices against one fake zone. The newer build writes format 2 with a new column, a rich value in a known column and a new top-level key. The older build edits another field, and the cloud copy keeps every newer field. The newer build then raises `min_reader` at its next unlock. The older build shows `update_needed`, sends nothing (not even after a full resend), and its edit waits. After the update the edit goes out with the newer fields intact. With `unknown::fill` turned off, the drill and two skew tests fail.
- `cargo test --locked`: 701 passed, 0 failed, 8 ignored. `cargo clippy --all-targets -D warnings` with and without `--features live`, clippy for `aarch64-apple-ios-sim`, `cargo fmt --check`, `bun run check` (0 errors, 0 warnings) and `bun run test` (97 pass) are clean. `tauri ios build --target aarch64-sim --debug` succeeded.
- iOS export (item 3): the App Store export signs with Apple Distribution K3ZT2NDQUU (certificate SHA-1 matches) and profile 18059cf4. The signed app has `aps-environment` production (the archive says development, and the export changes it), the container, CloudKit, `icloud-container-environment` Production, `beta-reports-active` and no `get-task-allow`. Info.plist has display name Nura, `ITSAppUsesNonExemptEncryption` false and `UIBackgroundModes` remote-notification. The 120 px icon matches the repo's mascot (mean pixel difference 0.0, against 44.9 for another image).
- Build 0.1.0 (6) from commit 2a46c85: `altool` validated and uploaded it with no errors, and it was VALID in App Store Connect 2 minutes later. It goes only to internal TestFlight. I added no testers, submitted nothing for review and changed no metadata. The keychain search list afterwards was openvpn plus login, as before.
- Mac: `scripts/package-macos.sh` built and signed the universal app with Developer ID and the profile. `codesign --verify --deep --strict` passes, the entitlements are the five above plus app id and team, and the embedded profile is "Nura Developer ID". I notarized the app with notarytool and the API key (Accepted, id c7f593af) and stapled it. `spctl --assess` says "accepted, Notarized Developer ID", and the app started and stayed open. Nothing was published, and the disk image stayed local.

Left open:

- Medium: `ios-release.sh` passes the release keychain password to `security unlock-keychain -p`, so for a moment other local processes can see it in the process list. It is never printed.
- Low: re-keying (`rekey.rs`) writes `ZoneHeader::current()` into the new zones. An older build that may still send and resets the keys would write a lower `min_reader` there. The newer devices raise it again at their next unlock after they join the new zones.
- Low: a device whose status file predates this change has no saved `sync_format`, so the first raise after updating assumes the header's `sync_format` equals its `min_reader`. Every build so far uses format 1.
- The drill ran with the fake cloud. Two physical devices on two app versions against the production zone, and a TestFlight build pairing with the notarized Mac build, still need the owner's devices. The CloudKit schema has to be deployed to Production first.
- Not done, per the task: merging, tagging, the Homebrew tap, a GitHub release, external testers, review submission and App Store metadata (privacy labels, review notes).

Environment note: during this run `/opt/homebrew/opt/rustup` disappeared (Homebrew's `rust` 1.100.1 is on PATH now), and the first Mac build failed with mixed compilers (E0514). I built with `~/.rustup/toolchains/stable-aarch64-apple-darwin/bin` first on PATH and added the `x86_64-apple-darwin` target for the universal build.

OCR delegate review (workspace): 13 reviewable files, all reviewed. RELEASING.md, the two entitlements files, the generated Info.plist, the ticket and the two test files were excluded by default. Fixed during the review (Medium): `package-macos.sh` matched the signing certificate with `find-certificate -c`, which can pick an expired certificate with the same name. It now uses the valid identities from `find-identity -v`. No Critical or High findings.
