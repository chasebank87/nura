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

## Comments

### 2026-12-05, agent: built (commit ed35c0e)

What I built:

- `swift/shared/Sync.swift` is the only CloudKit code. It runs CKSyncEngine on the private database of `iCloud.com.chasebank87.nura` and moves sealed bytes only. CloudKit sees one record type `R` with one Bytes field `b`. The `@_cdecl` exports are `ns_sync_available`, `ns_sync_start`, `ns_sync_stop`, `ns_sync_now` (send, then fetch) and `ns_sync_queue` (the outbox changed). Rust passes five callbacks to `ns_sync_start`: fetched, sent, conflict, event and fits. Each one writes a file in `sync/` or reads a counter and returns. None of them takes the vault.
- `ns_sync_available` reads the app's own signature (`SecTaskCopyValueForEntitlement`) and is true only when the build has CloudKit and the Nura container. CloudKit stops an app that has no entitlement, so nothing else runs without this check. The Developer ID release has no entitlement, so Mac users see no change. The Sync page and its place in Settings only show in a build that has it.
- `src-tauri/src/sync/folder.rs` holds the layout of `<data>/sync/`: `config.json` (zone names), `outbox/`, `inbox/`, `sent/`, `conflict/`, `fields/` (system fields, Swift only), `engine-state`, `data-token` and `status.json`. Only 64-hex-digit names become file names. Rust and Swift both check names that come back from CloudKit.
- `outbox.rs`: the worker seals each dirty row whose clocks aren't queued yet, writes it to `outbox/<record name>`, and records the clocks and digest in a new device-only table `sync_out` (migration `outbox::MIGRATION`, additive). When CloudKit saves a record, the sent callback removes the outbox file if it still holds those bytes and keeps the digest in `sent/`. At the next unlock the worker calls `mark_sent` with the sealed clocks, so a row that changed since stays dirty. Rows with a parked fetched copy are not sent, so this device never writes over a server copy it couldn't merge (ticket 05 review). A record over 960 KiB is counted as too large and skipped, and Settings says so.
- `inbox.rs`: each fetched record is written to disk durably before CloudKit saves its change token. File names start with the time and a counter. The worker opens and applies up to 2,000 files per pass, then removes them. A damaged record, or one from another vault or generation, is dropped and counted. The zone header comes through here too, and a `min_reader` above this build stops all sending ("Update Nura on this Mac").
- `serverRecordChanged`: Swift puts the server copy in the inbox, saves the server's system fields and calls the conflict callback. Rust drops the stale outbox copy and its `sync_out` row. The worker merges the server copy and seals the row again on the server's tag. `zoneNotFound` saves the zones again and retries. `unknownItem` drops the system fields and retries.
- Batches: `outbox::fits` caps a send at 350 records and 1.5 MB. The first record always fits, and the largest record is 960 KiB. Swift calls it while it builds each `RecordZoneChangeBatch`. I left `atomicByZone` off. One conflict would fail the whole batch, and per-field merge makes partial arrival safe.
- `worker.rs`: `Link` holds the shared state. The worker thread wakes after every `app::write`, after each callback, or after 5 seconds. While the vault is unlocked it handles answers, drains the inbox, then seals new changes and tells Swift. It asks CloudKit for changes on unlock and every 60 seconds. Swift also asks on `didBecomeActive` and on a CloudKit push. `Vault::lock` seals pending changes first (`worker::before_lock`), so an edit made just before locking still goes out while the vault is locked. After an apply that changed rows, the page gets a `nura-sync` event, and `call.ts` passes it to the existing `changed` refresh.
- Account changes: sign-out or a switched account drops system fields and the zone token, and every row goes again to the account in use. A zone deleted by another device or by an encrypted-data reset is saved again, and every row goes again. A zone the user purged from iCloud settings stops the transport ("Nura's data in iCloud was deleted. Turn sync on again to upload..."). Turning sync on again sends everything.
- Push: Swift adds `didRegisterForRemoteNotifications`, `didFail...` and `didReceiveRemoteNotification` to tao's `TaoAppDelegateParent` (or `AppDelegate` on iOS) with `class_addMethod`, then registers. A CloudKit push starts a send and fetch.
- `sync_turn_on` command and Settings > Sync. Before anything is turned on, the page explains sync and has a "Turn on sync" button. Once on, it shows Up to date, Sending, Waiting or Needs attention, the last sync time, changes waiting to send, changes on hold, clock warnings, too-large and damaged counts, and the last problem in plain words. `sync_status` gained a `transport` part.
- Turning sync on gives the vault a new device id if it never stamped a row. Two copies of one vault folder that are both turned on then never share an id. Copies made after sync was on are ticket 10's job.
- `privacy.rs`: `CLOUD_WORDS` (`import CloudKit`, `CKContainer`, `CKSyncEngine`, `CKRecord`, `registerForRemoteNotifications` and others) may appear only in `swift/shared/Sync.swift`, which may use no other network word and names no host. The check test now also fails for a new Swift file with `CKContainer`.
- macOS 14.0 minimum in `tauri.conf.json`, `.cargo/config.toml`, the Swift target in `build.rs` and the README. `build.rs` links CloudKit.
- Entitlements: `src-tauri/Entitlements.dev.plist` has the CloudKit container, CloudKit and `aps-environment = development`. `scripts/mac-sync-dev.sh` builds a debug app, embeds the Mac development profile that automatic signing made, and signs with Apple Development and the hardened runtime. The release config and `package-macos.sh` are unchanged. They need a Developer ID profile with iCloud, which doesn't exist (I made none).

Decisions that differ from the ticket or the spike:

- **The data zone is fetched outside the engine.** With two Nura copies on this Mac, each one's CKSyncEngine never received the other's changes after its first fetch. The database's list of changed zones leaves out changes from the same iCloud device, and both copies are one device to CloudKit. A fresh engine state fetched everything, and the next incremental fetch saw nothing again. A scoped `fetchChanges(.zoneIDs([data]))` didn't help, because the engine still asks the database list first. So `pullData` calls `recordZoneChanges(inZoneWith: data, since: token)` with its own token in `sync/data-token`, and the engine's fetch excludes both zones. The engine still sends, creates zones and reports zone deletions and account changes. Separate Macs probably don't need this, but it costs one small request per pull, and it is the only way to test on one Mac. Swift skips a fetched record whose change tag equals the one it saved, so its own saves don't come back.
- **Zones are saved once**, on a fresh engine state, on sign-in, and after a deletion or `zoneNotFound`. They aren't saved again at every launch.
- The outbox files skip the disk flush because the first upload writes one file per row. If a crash loses one, `outbox::check` notices at the next unlock and seals the row again. Inbox files do flush to disk.

Test evidence:

- `cargo test`: 625 passed, 0 failed, 7 ignored. 15 tests are new, in `sync::transport_tests`, `outbox`, `inbox` and `folder`. The transport tests use a stand-in engine that does what `Sync.swift` does against the fake cloud, with per-record server tags, conflicts and capped sends, through the real `Link` callbacks and worker steps:
  - `an_edit_on_one_mac_reaches_the_other_and_back_and_the_page_hears_about_it`
  - `an_edit_made_offline_and_locked_goes_out_after_reconnecting_and_is_marked_sent_at_unlock`
  - `the_lock_flush_seals_an_edit_the_worker_had_not_seen`
  - `quitting_right_after_an_edit_still_sends_it_after_reopening` (new engine state, no system fields, so it also conflicts and merges)
  - `simultaneous_edits_to_different_fields_keep_both_after_a_server_record_changed` (also checks that the cloud's record carries both clocks)
  - `a_large_first_upload_goes_in_sends_under_both_caps` (900 customers, some at 16 and 64 KiB)
  - `a_zone_that_needs_a_newer_reader_stops_this_build_from_sending`, `an_account_change_or_a_deleted_zone_sends_every_row_again`, `damaged_records_and_names_that_are_not_ours_are_dropped_and_counted`, `an_outbox_file_lost_in_a_crash_is_sealed_again_at_unlock`, `turning_sync_on_gives_a_copied_vault_its_own_device_id_and_queues_the_header_and_every_row`, `ckerror_codes_become_plain_problem_kinds`.
  - As a check of the checks, I removed the `sync_out` delete for conflicts. `quitting_right_after_an_edit...` failed.
- `privacy::a_network_word_anywhere_else_fails_the_check` covers `CKContainer` in a new Swift file, `import CloudKit` in the CMS file and `URLSession` in the sync file.
- `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, `bun run check` (0 errors, 0 warnings) and `bun test scripts` (89 pass) are clean. `tauri ios build --target aarch64-sim --debug` succeeded. `scripts/mac-sync-dev.sh` built and signed the Mac app, and `codesign --verify --strict` passed.

Two Mac copies on this Mac's iCloud, with separate `NURA_DATA_DIR` folders, using the development build:

- The ignored test `sync::transport_tests::live_vault` drives a vault folder while the app is closed: it creates the vault, turns sync on, edits a phone or email, and applies the inbox. It writes the result to `<folder>/live.json`. I created vault A, copied the folder to B before turning sync on, then turned sync on in each (device ids `cb3b...` and `ef10...`). Both apps then ran with the vault locked. Every exchange below went from outbox to iCloud to inbox while the vault was locked, and applied at the next unlock.
- First upload: A sent 12 records within 5 seconds. B's 12 saves all came back as `serverRecordChanged`, and B merged them and sent again. No problem was reported.
- A to B: A's phone edit reached B (555 0301, and again 555 0401 and 555 0501 with the final build).
- B to A: B's phone edit reached A (555 0302, 555 0402, 555 0502).
- At the same time: A changed the phone and B the email while both apps were closed. B's save hit `serverRecordChanged`, B merged, and both Macs ended with phone 555 0403 and email ann@example.org, with nothing left dirty.
- The live folders are in the sublet lease `live-sync` of this worktree. The passphrase is in the scratch harness, not in the repo.

Pending beta (needs a second Mac or real devices):

- "An edit on Mac A shows on Mac B within 90 seconds with both unlocked": the worker seals within about 5 seconds of a write and pulls every 60 seconds while unlocked, and the live runs show about 2 seconds from send to fetch. I couldn't drive the unlocked app from a script, so the unlocked UI path wasn't timed live.
- Push arrival: both copies share one push token on one Mac, so CloudKit doesn't push between them.
- A Developer ID (notarized) build with iCloud needs a Developer ID profile with the iCloud capability. I didn't create one.
- The CloudKit schema (record type `R`, field `b`) exists only in the development environment. Production needs a schema deploy before TestFlight or release (ticket 20).

Left open:

- The iOS build compiles `Sync.swift`, but `ns_sync_available` returns false on iOS and nothing starts there. Ticket 13 adds the iOS entitlements to `project.yml` as ticket 02 found, the file protection and an iOS version of the entitlement check.
- Device names in receipts are still "another device" until the keyring (ticket 10). The blob zone is created and left out of every fetch. Uploading and fetching blob metadata with `desiredKeys` is ticket 11.
- A failed apply (a non-constraint SQLite error, ticket 05 review) leaves its inbox files, and the next pass tries again every 5 seconds with the problem "failed".
- Applying a fetched record can leave the row dirty when this device holds a newer register (ticket 08 fix 4). That sends one extra identical save.
- The worker reads `keys.json` and derives the sync keys on every pass while unlocked, every 5 seconds or after a write.

OCR delegate review (workspace): 26 reviewable files, all reviewed. `README.md`, `scripts/links.test.ts`, `Entitlements.dev.plist` and `transport_tests.rs` were excluded by default. Fixed (High): the sent callback could remove a newer outbox copy that the worker wrote between its read and its remove. That change would have waited for the next unlock. Outbox writes and removals now share one lock. No other Medium or higher findings.

### 2026-12-05, independent review (agent, commit 3d2ffd0)

I read commits ed35c0e and 3f134e7 and looked for data loss in the transport, key handling, metadata leaks, Mac changes with sync off, Swift and Rust races, and memory on a large first sync.

Fixed in 3d2ffd0, each with a test in `sync::transport_tests`:

- High. A queued copy could go over a newer server copy. When `pullData` fetched a record that this device still had in `outbox/`, Swift saved the fetched copy's system fields. The next send then used the newer tag, so CloudKit accepted the stale copy without a `serverRecordChanged`, and the other device's edit was gone from iCloud. Per-field merge put it back only after one of the two devices applied the other's copy. A phone that was locked or lost before then lost the edit for good. `Link::on_fetched` now drops the queued copy and writes a conflict marker, the same path as a refused save, and the worker seals the row again after the merge. Test: `a_fetched_copy_stops_a_queued_older_copy_from_going_over_it`, which failed before the fix with the email field gone from the cloud copy.
- High. An updated build stayed blocked. `status.json` kept `blocked: true` once a header with a higher `min_reader` arrived. CloudKit delivers that header once, so a build that could read the new format never cleared the flag. It kept emptying the outbox and kept telling the user to update. The status now keeps the header's `min_reader`, and each build compares it with its own format. Test: `updating_this_build_lifts_the_newer_reader_block`.
- Medium. Sending every row again dropped the zone header. `resend_all` cleared the outbox, header included, and nothing put the header back. After an account change or a deleted zone, the new zone had no `min_reader`. The worker now puts the header back after the resend. If a header is already in the zone, the save conflicts and the copy is dropped. Test: `sending_every_row_again_puts_the_zone_header_back`.
- Medium. A deleted zone could go unnoticed. The engine's fetch excludes both zones, and the SDK doesn't say whether that scope still reports zone deletions. `pullData` treated `zoneNotFound` as "not made yet" and returned. A send would then make the zone again with only the rows still queued. `pullData` now treats `zoneNotFound` with a saved token as a deleted zone, so every row goes again. This is Swift only. The Rust side (`ZONE_GONE` makes every row go again) already had a test, and the new Swift branch was only compiled, not run against iCloud.

The test stand-in now skips a record whose tag it saved, as `Sync.swift` does. `merge_tests::synced` compares clocks as a map, because a row whose clocks no merge rewrote keeps the triggers' key order.

Open, Medium:

- A backup restore, or a new vault in the same data folder, can leave `sync/config.json` with a vault whose sync is off. The worker then does nothing (`enabled` is false), Swift keeps fetching into `inbox/` with nothing to drain it, and Settings still shows sync as on. Ticket 12 should clear or check the config when the vault is swapped.
- The first upload seals every dirty row in one pass under the vault lock (`outbox::flush` has no limit, and `before_lock` runs the same flush). On a vault with tens of thousands of rows, the app stalls for seconds, and the list of rows and clock JSON can reach tens of MB. A row limit per pass needs care: rows that are too large are picked again on every pass and could fill the limit.
- `inbox::drain` caps a pass at 2,000 files but not at a byte total. At the 960 KiB record limit, one pass could hold almost 2 GB. Typical records are a few KiB, but the iPhone 12 (4 GB) needs a byte cap before ticket 13.
- Outbox files skip the disk flush. After a power loss, APFS can leave a renamed file empty. Swift would send the empty bytes and overwrite the server copy, and other devices would count it as damaged. `on_sent` then removes the empty file, and the row stays dirty with `sync_out` matching its clocks, so it isn't sealed again until the next unlock's `outbox::check`. Swift could refuse to send an empty record, and `settle` could drop the `sync_out` row when a sent digest doesn't match and no outbox file is left.
- A sign-out followed by a different Apple ID makes every row go to the new account. That is ciphertext only, but on a shared Mac it puts the vault in another person's iCloud. The spec's non-goal of sharing between Apple IDs suggests asking first, or stopping and showing a problem instead.

Open, Low:

- `settle` can remove a `sent/` marker that `on_sent` rewrote between the read and the remove. The row then waits for the next unlock's check and is sent once more.
- After a purge, the engine still holds pending record saves, and a send in that window gets `zoneNotFound` and saves the zones again before `ns_sync_stop` arrives.
- `Transport.stop()` doesn't wait for a running `pullData` or for the old engine's last `stateUpdate`. Turning sync on twice in a row can run two pulls on one token file. Each one delivers duplicates and a possibly older token, which only costs a fetch again.
- If `deliver` fails during a `serverRecordChanged` (disk full), Swift drops the fields and retries with no tag, which conflicts again on every send until the disk has room.

Checked and fine: keys are only in memory while unlocked, and `SyncKeys` wipes them on drop. Nothing logs names, contents or keys. CloudKit sees record type `R`, field `b` and HMAC names only. With sync off, `bridge::launch` returns before anything starts, `before_lock` and `poke` do nothing, and the Sync page is hidden. The only change an existing user gets is the empty `sync_out` table. Inbox files reach the disk before the change token moves past them. Swift callbacks never take the vault lock, and the worker drops it before calling Swift.

Test results after the fixes: `cargo test` 628 passed, 0 failed, 7 ignored. `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` are clean. `bun run check` reports 0 errors and 0 warnings, and `bun test scripts` passes 89 tests. `scripts/mac-sync-dev.sh` built and signed the Mac app, and `tauri ios build --target aarch64-sim --debug` succeeded.

OCR delegate review of the fix: 3 reviewable files (`outbox.rs`, `worker.rs`, `Sync.swift`), all reviewed. The 2 test files were excluded by default. No Critical or High findings.
