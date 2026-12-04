# Mac transport: CKSyncEngine bridge, outbox, inbox and the sync worker

Status: ready-for-human
Blocked by: 02, 08
Milestone: M2

## Goal

Two Macs signed into one Apple ID and holding the same vault sync records through iCloud.

## Scope

- Raise the macOS minimum to 14.0 (`src-tauri/tauri.conf.json:33`) and add the CloudKit and push entitlements found in ticket 02.
- Outbox: when a row is stamped, Rust encrypts its record and writes it to `sync/outbox/` (outside SQLCipher). Sent records are removed on acknowledgement.
- Inbox: fetched ciphertext goes to `sync/inbox/`. The worker drains it under `app::write` while unlocked, then runs derived rules, repairs and the reminder rebuild.
- `swift/Sync.swift` with `@_cdecl` exports: start, stop, request fetch, and callbacks that only read the outbox or write the inbox and return. They never take the vault mutex.
- CKSyncEngine state saved to `sync/engine-state`. Per-record system fields saved so saves don't always conflict.
- `serverRecordChanged`: the server record goes to the inbox, the worker merges it, and the row is re-queued.
- Fetch on unlock, on app activation and every 60 seconds while unlocked.
- A `nura-sync` event to the page through the existing `eval` pattern (`src-tauri/src/lib.rs:139-141`), which triggers the `changed` refresh (`src/lib/app/call.ts:53`).
- Settings shows sync on or off, last sync time, pending count and parked records.
- `privacy.rs` adds CloudKit words to `NETWORK_WORDS` (`src-tauri/src/privacy.rs:48`) and allows only `Sync.swift` and `CmsDownload.swift`.

## Acceptance criteria

- An edit on Mac A shows on Mac B within 90 seconds with both unlocked, without a manual refresh.
- An edit made on Mac A while offline reaches Mac B after A reconnects, including after A was locked in between.
- Quitting Mac A right after an edit and reopening it later still sends the edit.
- A `serverRecordChanged` caused by simultaneous edits to different fields keeps both changes.
- The privacy test fails if a new Swift file mentions `CKContainer`.

## Notes

Files: new `src-tauri/swift/Sync.swift`, new `src-tauri/src/sync/{outbox.rs,inbox.rs,worker.rs,bridge.rs}`, `src-tauri/build.rs` (CloudKit framework), `src-tauri/src/lib.rs`, `src-tauri/src/app.rs`, `src-tauri/src/privacy.rs`, `src/lib/settings/` (sync status).
