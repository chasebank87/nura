# CloudKit spike: CKSyncEngine inside Tauri on iOS and a notarized Mac build

Status: ready-for-human
Blocked by: 01
Milestone: M0

## Goal

Find out whether CKSyncEngine works in a Tauri app, where tao owns the app delegate, before any sync code depends on it.

## Scope

- Add the iCloud (CloudKit) container, push (`aps-environment`) and Remote notifications background mode to the iOS entitlements and `Info.ios.plist`.
- A throwaway Swift file that starts a CKSyncEngine on the private database, creates two custom zones, saves and fetches opaque `Bytes` records, and logs push arrivals.
- Same code in a Developer ID signed and notarized Mac build with the CloudKit entitlement.
- Check whether CKSyncEngine receives pushes without forwarding APNs callbacks from the app delegate. If not, try `registerForRemoteNotifications` from Swift and record what is needed.
- Check whether fetching a zone can skip downloading CKAssets. Record the fallback if it can't.
- Check whether re-running `tauri ios init` keeps an edited entitlements file.
- Confirm the per-request record and size limits by saving a batch of 250 records of 64 KiB.

## Acceptance criteria

- A record saved on the Simulator (signed into a test Apple ID) appears on the notarized Mac build within 60 seconds with the app in the foreground, and the reverse.
- The ticket's Comments state, with evidence: push works yes or no and how; asset skip yes or no; entitlements survive re-init yes or no; limits observed.
- The spike code is not merged.

## Notes

Files: `src-tauri/gen/apple/*_iOS.entitlements`, `src-tauri/Info.ios.plist` (new), `src-tauri/Entitlements.plist` or the macOS entitlements file, `src-tauri/tauri.conf.json` (macOS `minimumSystemVersion` to 14.0 for the spike build).

References: https://developer.apple.com/documentation/cloudkit/cksyncengine-5sie5.md, https://developer.apple.com/help/account/reference/supported-capabilities-macos.
