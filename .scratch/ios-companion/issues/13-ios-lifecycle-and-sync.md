# iOS lifecycle, lock, file protection and sync on iPad

Status: ready-for-human
Blocked by: 01, 10, 11
Milestone: M3

## Goal

The iPad joins the vault, locks the way an iOS app should, and syncs without keys in memory while in the background.

## Scope

- Replace `ns_watch_session` (`src-tauri/swift/Bridge.swift:91-100`) on iOS with `didEnterBackground` and `protectedDataWillBecomeUnavailable` to lock, and `willResignActive` to show a native cover.
- Lock without destroying the webview: lock the vault, navigate to `/`, hide the cover after the reload. Replace the Mac flow at `src-tauri/src/lib.rs:31-63` on iOS only.
- `closeWindow()` (`src/lib/app/form.svelte.ts:20-22`) becomes dismiss or back on iOS; forms save drafts on `visibilitychange` and `pagehide`.
- Vault folder `NSFileProtectionComplete` and `isExcludedFromBackup`. `sync/` at `CompleteUntilFirstUserAuthentication`.
- Face ID through the existing Secure Enclave wrap code (`src-tauri/swift/Bridge.swift:28-43`), `NSFaceIDUsageDescription`, wording "Face ID" where the device has it.
- iOS build of `Sync.swift` in the Swift package, with the outbox sending while locked and the inbox waiting for unlock.
- Argon2 memory cap at 256 MiB with more iterations when sync is on, after checking `os_proc_available_memory()`.
- QR scanning with the camera for pairing.

## Acceptance criteria

- An iPad pairs with a Mac by QR code and shows the Mac's data.
- An edit made on the iPad just before switching apps reaches the Mac while the iPad is in the background and locked.
- A Mac edit fetched while the iPad is locked applies after the next unlock.
- The app switcher snapshot shows the cover, not data.
- Locking and unlocking 20 times in a row leaves no blank screen.
- A form with unsaved text survives the app being killed in the background, as a draft.

## Notes

Files: `src-tauri/swift/ios/` (Bridge, Sync), `src-tauri/src/lib.rs`, `src-tauri/src/vault/mod.rs`, `src-tauri/src/vault/crypto.rs:84-115`, `src/lib/app/form.svelte.ts`, `src/lib/app/Shell.svelte`, `src-tauri/Info.ios.plist`.

## Comments

### 2026-12-05, agent: built (commit 1f284f1)

What I built:

- `src-tauri/src/lifecycle.rs` decides when the vault locks. `swift/ios/Session.swift` reports what iOS does: leaving the screen (`willResignActive`), going to the background, coming back, the device locking (`protectedDataWillBecomeUnavailable`) and the end of the background time iOS gave the app. The vault locks when the grace period ends, when the device locks, and at the latest when iOS is about to suspend the app. A suspended app never holds the vault's keys. Returning after the grace period locks too, in case no timer ran.
- Grace period (owner decision 6): a device-only setting `lock_grace`, 0, 30 or 60 seconds, 60 by default, under "Lock after you leave Nura" in Settings > Security on iOS. "Right away" waits half a second so the page can save a draft. iOS gives a backgrounded app about 30 seconds, so "After 1 minute" ends at about 30 seconds in practice, and the page says so. Keeping the keys in a suspended app for the full minute would break the ADR's rule against keys in memory in the background. If the owner wants the full minute anyway, that is a one-line change in `lifecycle.rs`, but the keys would then sit in a suspended process.
- Cover: a native view in its own window above the app's, so menus and the keyboard are under it too. It goes up on `willResignActive` and comes off on `didBecomeActive`. A lock (`lib.rs`, iOS `lock`) puts it up, hides the page, locks the vault on a thread, reloads the page in place, and lifts the cover once the reload finished (`on_page_load`). An 8-second safety timer lifts it if the reload never reports back.
- Drafts: forms save their encrypted draft on `app-leaving` (sent by Rust on `willResignActive`), `visibilitychange` and `pagehide`, not only after a pause in typing. `closeWindow()` goes back on iOS, or to Today when there is nothing to go back to.
- Face ID: `swift/ios/SecureEnclave.swift` uses the same Secure Enclave wrap as the Mac. `ns_se_kind` tells Rust whether the device has Face ID, Touch ID or Optic ID, and `vault_status` returns that name as `biometry`. Every sentence that said "Touch ID" now uses it (unlock, setup, security, notices, fresh checks, restore and the error messages). The Simulator has no Secure Enclave, so a `targetEnvironment(simulator)` branch keeps a software P-256 key in the Simulator's Keychain and asks for Face ID with `LAContext` first, because the Simulator's Keychain doesn't enforce biometric access control. That branch is not in device builds.
- File protection (`vault/protect.rs`, `swift/ios/Protect.swift`): the app folder is `NSFileProtectionComplete` and excluded from device backups. `sync/`, `.lock` and `attempts.json` are `CompleteUntilFirstUserAuthentication`, so a push can start the app while the device is locked and CloudKit can still use `sync/`. `Folder::create` protects a sync folder again whenever it is made. The launch sets the classes on a thread.
- Sync on iOS: `bridge.rs` calls Swift on every Apple platform, and `bridge::launch` runs on iOS. `ns_sync_available` on iOS reads `NuraCloudKit` from Info.plist, which `project.yml` sets next to the CloudKit entitlements (iOS has no public call to read the app's own entitlements). `project.yml` now holds the entitlements (`aps-environment` development, the container, CloudKit), `UIBackgroundModes` remote-notification, `NSFaceIDUsageDescription` and the camera text. `src-tauri/Info.ios.plist` gives iOS its own camera wording, because Tauri merges the Mac's `Info.plist` over `project.yml`. `ns_device_name` reads a name cached on the main thread at launch, which closes the deadlock risk from ticket 10's review.
- Argon2 (spec, "Argon2 on iOS"): new wraps were already 256 MiB, t=3. With sync on, an unlock that opens a wrap above 256 MiB makes it again at 256 MiB with more iterations (up to 10) and shares it through the keyring. On iOS, `Kdf::derive` checks `os_proc_available_memory()` first and refuses with `low_memory` when the run and 64 MiB of room don't fit.
- Pairing by camera: `sync_pair_scan` opens `swift/ios/PairingScan.swift` (AVFoundation, QR only, codes that start with `NURA1`). Join shows "Scan the code" on iOS and passes the text to the existing join. A device without a camera or without permission gets a plain message.

Test evidence:

- `cargo test`: 674 passed, 0 failed, 8 ignored. New: `lifecycle::tests` (6: a quick trip keeps the vault open, the grace timer locks while away, an earlier trip's timer never locks a later one, returning late locks, no grace and the end of background time lock, codes match Swift), `records::settings::tests::the_lock_grace_period_takes_only_its_choices_and_stays_on_this_device`, `vault::crypto::tests` (2: the cap keeps the cost, a run that doesn't fit is refused), `vault::tests::with_sync_on_an_unlock_makes_a_wrap_an_iphone_can_open`, `vault::touch::tests::the_page_gets_the_name_the_device_uses`, `vault::protect::tests` and `sync::transport_tests::an_ipad_edit_made_just_before_leaving_goes_out_locked_and_a_mac_edit_waits_for_the_unlock` (fake cloud: the lock flush seals the iPad's edit, the engine sends it while locked, the Mac gets it; the Mac's edit waits in the iPad's inbox untouched until the unlock applies it).
- `cargo clippy --all-targets -D warnings` with and without `--features live`, clippy for `aarch64-apple-ios-sim`, `cargo fmt --check`, `bun run check` (0 errors, 0 warnings) and `bun test scripts` (96 pass) are clean. `tauri ios build --target aarch64-sim --debug` succeeded, and the built app carries the entitlements and the iOS plist keys. `scripts/mac-sync-dev.sh` built and signed the Mac app (`codesign --verify --strict` passes), and it starts with a scratch data folder.

On the iOS Simulator (iPhone 18 Pro, iOS 27.2), with a fresh vault and a throwaway passphrase:

- Setup says "Use Face ID?" and "Turn on Face ID". With a face enrolled, Face ID unlocks; a face that doesn't match shows the system "Face Not Recognized", and Cancel shows "Face ID was cancelled."
- The app switcher snapshot (read from the app's `SplashBoard` folder) shows the cover, not the page.
- 45 seconds in the background locked the vault, and coming back showed the lock screen with no blank screen in between. A 4-second trip away kept it open.
- 20 lock and Face ID unlock cycles in a row through More > Lock, each checked for the lock screen and for Today: 20 of 20, no blank screen.
- A form with typed text, then home, then the app stopped and launched again: after the unlock, the form showed "Your unsaved draft is back." with the text.
- Settings > Security shows the grace setting with its note. Join a vault > Scan the code on the Simulator says it has no camera.

Pending beta (needs real devices; the Simulator has no CloudKit with Advanced Data Protection):

- An iPad pairing with a Mac by QR code and showing the Mac's data, including the camera scan of a real code.
- An iPad edit reaching the Mac while the iPad is in the background and locked, and a Mac edit fetched while the iPad is locked applying after the unlock. Both are covered with the fake cloud above.
- File protection classes take effect only on a device. The Simulator accepts the calls but doesn't enforce them, so a push launch while the device is locked is untested.
- Face ID with the real Secure Enclave, and `os_proc_available_memory()` on an iPhone 12.

Left open:

- Medium: a lock that happens in the background reloads the page when the app returns. If the reload takes longer than 8 seconds, the safety timer lifts the cover over a hidden, still-loading page for a moment.
- Medium: a push launch while the device is locked can't read `keys.json`, so the lock screen first offers only the passphrase. `+layout.svelte` reads the status again when the page becomes visible, which brings Face ID back.
- Low: in the background the Rust grace timer thread keeps sleeping after the lock at the end of background time. It does nothing when it wakes.

OCR delegate review (workspace): 34 reviewable files, all reviewed. `transport_tests.rs`, the two generated plist files and `Info.ios.plist` were excluded by default. Fixed during the review (Medium): the camera session started and stopped on a concurrent queue, so a quick cancel could race the start; both now run on one serial queue. The protection walk visited every file on the main thread at launch; it now runs on a thread. No Critical or High findings.

### 2026-12-05, independent review (commit 1a46d01)

Reviewed with ticket 19. The fixes in that ticket's review touch two things from this ticket:

- High, fixed: the vault folder's `NSFileProtectionComplete` class made a committed key reset's `ready.json` unreadable during a push launch while the device was locked, and `recover` then deleted the half-moved reset. Details and test in ticket 19.
- The keyring wrap fix there also covers wraps that `cap_wrap` shares: a capped wrap of the old keys no longer reaches devices after a reset.

Left open:

- Medium: `Folder::create` runs `protect::sync_folder` every time, and `Link::update` calls it on every status change. On iOS that walks every file in `sync/` from a Swift callback. On a large first sync, with many inbox files, the work grows with the square of the record count. Protecting only a newly made folder would fix it.
- Medium: `lock_before_suspend` waits up to 3 seconds on the main thread for the vault. When the worker holds the vault for CloudKit calls (`rekey::pass`, up to 30 seconds each), the app is suspended with the vault open, and the lock happens on a thread after that.
- Low: Mac with sync off: no change found. The lifecycle sends only "lock now" on the Mac, `cap_wrap` needs sync on, `protect` does nothing there, and the new Security sections appear only with sync on.
