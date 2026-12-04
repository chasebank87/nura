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
