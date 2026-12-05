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
