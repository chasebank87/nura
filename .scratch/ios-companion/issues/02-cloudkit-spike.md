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

## Comments

### 2026-12-04, spike run (agent)

The spike code is on branch `spike/cloudkit` (commit d18e6f7, pushed). Nobody merges it. `src-tauri/swift/shared/CloudKitSpike.swift` starts a CKSyncEngine on the private database at launch, before the vault opens, so it needs no unlock. `src-tauri/src/ck_spike.rs` calls it. Everything it does goes to the os_log subsystem `nura.spike`. On the Mac, read the log with `/usr/bin/log show --info --predicate 'subsystem == "nura.spike"'`. Use the full path, because zsh has a `log` builtin. On the Simulator, run the same command through `xcrun simctl spawn <udid> log show ...`. Environment switches: `NURA_CK_PUSH=1` registers for remote notifications from Swift (default on iOS, off on the Mac). `NURA_CK_LIMITS=1` runs the limits test, and `NURA_CK_ATOMIC=1` hands the engine one hand-built atomic batch. `NURA_CK_POLL=<s>` sets the poll interval (30 s by default, 0 turns it off). `NURA_CK_TAG=b` gives a second Mac process its own engine state, and `NURA_CK_ONESHOT=1` saves one record and quits.

**Apple account changes.** Xcode automatic signing (`xcodebuild -allowProvisioningUpdates -allowProvisioningDeviceRegistration`, team MZSC4FTLNA) built a throwaway macOS helper project with bundle id `com.chasebank87.nura` and made these changes:
- It registered the App ID `com.chasebank87.nura` with the name "XC com chasebank87 nura", with iCloud (CloudKit) and Push Notifications.
- It created and assigned the container `iCloud.com.chasebank87.nura`. No other container exists.
- It created the certificate "Apple Development: Chase Elder (Y8VV789D5P)".
- It created the profile "Mac Team Provisioning Profile: com.chasebank87.nura" (UUID a462bc57-a552-402e-a627-93bb48c65e80, expires 2027-12-05).
- It registered this Mac (macbook_pro_m5, 00006050-001370D20268C01C) as a development device. Without that step, Xcode refused to make a Mac development profile.

No keys, no Developer ID profile, no App Store Connect changes and no uploads.

**Builds.**
- Mac: `tauri build --debug --bundles app`, signed with Apple Development, the profile embedded as `Contents/embedded.provisionprofile`, hardened runtime on. `codesign --verify --strict` passes. The signature carries `com.apple.developer.icloud-container-identifiers`, `icloud-services = [CloudKit]` and `com.apple.developer.aps-environment = development`.
- Notarization is pending. No notarytool keychain profile and no `APPLE_ID` or `APPLE_API_KEY` variables exist on this Mac, and the only signing identities are Developer ID Application and the new Apple Development certificate. A notarized CloudKit build also needs a Developer ID provisioning profile with iCloud, which automatic signing doesn't make. All Mac tests below used the development-signed build.
- iOS Simulator: `tauri ios build --target aarch64-sim --debug` succeeded. The binary's `__entitlements` section has `aps-environment`, the container and CloudKit. `Info.plist` has `UIBackgroundModes = [remote-notification]`. The build was installed over the existing app (`com.chasebank87.nura`). The data container kept the test vault, and the app opens to "Nura is locked". A separate bundle id would have needed a second App ID, which isn't approved.

**CKSyncEngine inside Tauri works on both platforms.** On the Mac, the first run hit `CKError 5 "Couldn't get container configuration"` while the new container propagated. About a minute later the engine logged `accountChange signIn` and created its database subscription (`cloudd: CKDModifySubscriptionsURLRequest`). The next run logged:
```
event sentDatabaseChanges savedZones=["spike-a"]
event sentDatabaseChanges savedZones=["spike-b"]
event sentRecordZoneChanges saved=2 failedSaves=0
fetched record zone=spike-a id=hello-mac-6E1513E7 bytes=24 from=mac latency=3.1s
```
On iOS the engine starts and runs its events. The account is missing, though: `accountStatus=3` (noAccount) and `CKError 9 "Could not determine iCloud account status"`.

**Push: not proven end to end. The app delegate needs no forwarding for the engine to subscribe.**
- The engine registers for push by itself. With mode 0 (no app delegate code at all), cloudd asked apsd for the app's token (`apsd: copyTokenForDomain sandbox.push.apple.com ... PerAppToken.v0`) and created the database subscription. Nura's code didn't touch the app delegate.
- Push arrival was not observed. Instance A ran with polling off, and instance B (`NURA_CK_TAG=b`, its own engine state) saved `hello-mac-b-2AB23CBB` at 20:31:00. A logged no fetch in the next 2.5 minutes. Both processes are on the same Mac and share one per-app push token, and CloudKit likely doesn't notify the device that made the change. This test can't settle push. The Simulator-to-Mac test below settles it: on the Mac, a `willFetchChanges reason=scheduled` with no `poll fetch` line before it means a push arrived.
- Swift can register for remote notifications by adding methods to tao's app delegate at runtime with `class_addMethod`. The delegate class is `TaoAppDelegateParent` on the Mac and `AppDelegate` on iOS. Neither implements the remote-notification callbacks (`respondsToDidReceive=false`). After the methods were added, both platforms got a token:
  ```
  mac: push: didRegisterForRemoteNotifications token=32 bytes
  ios: push: didRegisterForRemoteNotifications token=80 bytes
  ```
- `xcrun simctl push` can't stand in for a CloudKit push. A silent payload fails with `UNErrorDomain 1401 "Notification has no user visible content"`. An alert payload fails with `2003 "Source is not authorized"` because the app has no notification permission. Granting it would change the owner's app settings, so I left it alone. Either way, a simctl push goes to the app delegate, not to the engine. Push is optional in the spec (fetch on unlock, on foreground and every 60 s), and the two-way test can rely on the 30 s poll.

**Asset skip: no for the engine itself, yes per zone.** CKSyncEngine has no `desiredKeys`. `FetchChangesOptions` has only `scope` and `prioritizedZoneIDs` (from the SDK header). A default engine fetch downloads assets: `fetched record zone=spike-b id=asset-mac ... asset.fileURL=.../Caches/CloudKit/.../Assets/... downloaded=true`. Two ways around it work:
- An engine fetch whose scope leaves out the blob zone skips it: `probe: fetch with scope allExcluding(spike-b) done; zones with records=["spike-a"]`, and the probe logged `willFetchRecordZoneChanges` only for spike-a. The main engine can return `.allExcluding([blobZone])` from `nextFetchChangesOptions`.
- A plain `recordZoneChanges(inZoneWith:desiredKeys:)` on the blob zone without the asset key leaves the asset out: `assetSkip fallback id=asset-mac keys=["bytes"] hasFile=false`. The same call without `desiredKeys` gives `keys=["bytes", "file"] asset.downloaded=true`.

This matches the fallback in the spec's Documents section. Keep blobs in their own zone, exclude that zone from the main engine's fetch scope, and fetch it with `CKFetchRecordZoneChangesOperation` and `desiredKeys`.

**Entitlements survive `tauri ios init`: no, unless they are in `project.yml`.** Re-init on a copy of the project rewrote `nura_iOS.entitlements` to an empty `<dict/>`. It also regenerated `Info.plist` from `project.yml`, which dropped `NSCameraUsageDescription` (`tauri ios build` merges it back). With the keys under `targets.nura_iOS.entitlements.properties` in `project.yml`, a second re-init kept them unchanged. The spike branch makes this change. `UIBackgroundModes` also has to live in `project.yml` `info.properties`, and it survived re-init there. `tauri ios build` also reran xcodegen and kept both.

**Limits for 250 records of 64 KiB (random bytes, Mac, development environment):**
- With `RecordZoneChangeBatch(pendingChanges:recordProvider:)`, the engine caps each batch at 23 records (1,507,328 bytes). It sent the 250 records in 11 batches over 10.5 s, all successful (`batch.save=23 ... bytes=1507328`, last batch 20).
- One hand-built batch of all 250 with `atomicByZone: true` failed every record: `failedSaves=250 errors=CKError 27 limitExceeded "Database commit size exceeds limit"`.
- Raw `modifyRecords`, atomic: 31 records (2.0 MB) and 62 (4,063,232 bytes) succeed. 80 (5,242,880 bytes), 100, 125 and 250 fail with `CKError 27 "Database commit size exceeds limit"`. The per-request ceiling is between 4.06 MB and 5.24 MB.
- Item count: 400 tiny records succeed. 401 fail with `CKError 27 "Your request contains 401 items which is more than the maximum number of items in a single request (400)"`.
- One record with a single Bytes field of 1.0 MB, 1 MiB, 1.1 MB, 2 MB or 5 MB (random) saved without error. The documented 1 MB record limit was not enforced here. Don't rely on that.
- The spike deleted all test records (`limits: cleanup deleted=1704 of 1704`).

For the spec, "one Nura batch becomes one `RecordZoneChangeBatch` with `atomicByZone` when it fits in 250 records" doesn't hold for large rows. Size the batch by bytes too (stay under about 4 MB, or under the engine's 1.5 MB), and keep it at 400 records or fewer.

**Two-way test: blocked on the owner.** The Simulator has no iCloud account. `Accounts3.sqlite` lists only HolidayCalendar and iTunesStore accounts, and the spike logs `accountStatus=3`. I did not sign in. What's ready:
- The spike build is installed on the Simulator (iPhone 18 Pro, 7705AAA5-2A8F-4C1D-828E-EB31DBA69FD8).
- The Mac build is at `<lease cloudkit-spike>/cargo/debug/bundle/macos/Nura.app`. Get the lease path with `sublet lease --name cloudkit-spike --idle 3d` from the spike worktree. The lease expires after 3 idle days.
- This Mac is signed in to iCloud (an `AppleAccount` and a `CloudKit` account exist).

Owner steps:
1. On the Simulator, open Settings and sign in with the same Apple ID as this Mac. CloudKit's private database belongs to one Apple ID, so a separate test Apple ID only works if the Mac signs in to it too.
2. Start the Mac app with a scratch data folder: `NURA_DATA_DIR=<lease>/macdata <lease>/cargo/debug/bundle/macos/Nura.app/Contents/MacOS/nura`.
3. Relaunch Nura on the Simulator. Each launch and each return to the foreground saves a `hello-<platform>-…` record.
4. Check the latency each side reports: `/usr/bin/log show --last 5m --info --predicate 'subsystem == "nura.spike"' | grep latency` on the Mac, and the same through `xcrun simctl spawn 7705AAA5-2A8F-4C1D-828E-EB31DBA69FD8 log show ...` on the Simulator. A line like `fetched record ... from=ios latency=12.3s` on the Mac passes one direction. `from=mac` on the Simulator passes the other.
5. For push, run the Mac with `NURA_CK_POLL=0` and look for `willFetchChanges reason=scheduled` after the Simulator saves.

Afterwards, reinstall the normal Nura build on the Simulator. The spike build replaced it, and the vault data stayed in place.

**Other notes.**
- Each launch re-saves `asset-<platform>` as a new CKRecord, so the server answers `CKError 14 "record to insert already exists"`. That's expected spike noise. Real code must keep the server record's system fields.
- Pending record IDs that the engine restores from its saved state need their records rebuilt from storage. The spike keeps them in memory, so after a restart its record provider returns nil for them and drops them. Nura's outbox in `sync/` already covers this.
- OCR review of the spike branch found no Critical or High issues. One Medium is still open: `batchCalls` and `excludeBlobZone` are unsynchronized in an `@unchecked Sendable` class. It's throwaway code, so I didn't fix it.

### 2026-12-04, owner decision

The owner's account has Advanced Data Protection on. CloudKit on the Simulator reports `accountStatus=4` ("Manatee is not available") until the device has a passcode and joins the trusted devices. The owner can't set a passcode on the Simulator, so the two-way Simulator-to-Mac test and the push-arrival check move to real devices in the beta. The Mac half already worked in this spike: CKSyncEngine sent and fetched records on the development-signed build. Real Nura devices always have a passcode, so this only affects Simulator testing.
