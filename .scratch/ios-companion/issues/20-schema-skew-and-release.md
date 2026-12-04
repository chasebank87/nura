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
