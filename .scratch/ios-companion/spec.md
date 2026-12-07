# iOS companion with end-to-end encrypted iCloud sync

Status: draft for owner review
Branch: `ios-companion` (from `main` at 14b9f08)
Architecture decision: `adr-sync.md` in this folder (the repo has no `docs/adr/` yet)

All code paths are under `src-tauri/` unless they start with `src/`. Line numbers refer to 14b9f08.

## Goal

An agent can do all of their Nura work on an iPhone or iPad and see the same customers, policies, plans, activities, tasks, events, documents and reports as on their Mac. Changes made on any device reach the others through the user's iCloud private database. iCloud only ever holds ciphertext that Nura encrypted on the device with keys derived from the vault, so an SSN or Medicare ID is unreadable in iCloud even when the user has not turned on Advanced Data Protection.

## Owner's decisions

These are fixed inputs to this spec.

1. **One app.** The iOS companion is the iOS target of the same Tauri 2 app: the same SvelteKit UI and the same Rust core. There is no separate Swift or React Native app.
2. **Sync through iCloud, end to end encrypted.** Only ciphertext reaches the CloudKit private database. Nura encrypts each record on the device with keys derived from the vault key. Apple's `encryptedValues` and Advanced Data Protection are not part of the security argument.
3. **Full parity on iPhone and iPad.** Every feature the Mac has either works on iOS or has a named iOS replacement (see "Mac-only feature replacements").

## Scope

In scope:

- An iOS build of the app for iPhone and iPad, minimum iOS 17.0 (CKSyncEngine needs iOS 17).
- Sync between any number of devices on one Apple ID, Mac and iOS, for every table classed `sync` below.
- Document file sync, with eager download on the Mac and on-demand download on iOS.
- Device joining by QR pairing, with a backup file as the fallback.
- Re-keying after a lost device.
- A touch layer, a compact (iPhone) layout and iPad layouts for the existing UI.
- iOS replacements for the Mac-only features.
- TestFlight and App Store delivery for iOS. The Mac keeps Developer ID distribution.

Out of scope: see "Non-goals".

## Terms

- **Vault identity.** The `vault_id`, vault key and field key in `vault/keys.json` (`vault/mod.rs:39-56`). Every synced device holds the same vault identity.
- **Sync row.** The state Nura syncs for one database row: every synced column, plus a clock for each column.
- **HLC.** A hybrid logical clock stamp: wall-clock milliseconds plus a counter, compared together with the device id. See Kulkarni et al., "Logical Physical Clocks", https://www.cse.buffalo.edu/~demirbas/publications/hlc.pdf.
- **Outbox.** Ready-to-send ciphertext records in the `sync/` folder.
- **Inbox.** Fetched ciphertext records in the `sync/` folder that wait for the vault to unlock.
- **Generation (G).** The number in every sync key label. Re-keying raises it by one.

## Sync model

The full rationale and the rejected alternative are in `adr-sync.md`.

### One record per row, merged per field

- Each synced row becomes one CloudKit record. The record holds the row's full current state and one HLC per column.
- Merge is per-field last-writer-wins on `(HLC, device_id)`. The result is the same in any order and any number of times, so a dropped send or a duplicate fetch fixes itself.
- A device that was offline for a month fetches the current records. It never replays history.
- The local `version` column stays a per-device optimistic-concurrency counter (`records/mod.rs:116-118`). Applying a remote change raises it, so a form that loaded the old row gets `Conflict` and the undo check at `records/mod.rs:217-221` refuses an undo across a remote change.

### Capture

- `app::write` runs the caller's closure and then `reminders::sync`, with no transaction of its own (`app.rs:131-143`). The transaction belongs to `Batch` (`records/mod.rs:74-90`, commit at `:159-163`). Stamping after `app::write` returns would run after commit and lose edits on a crash.
- So Nura captures writes with SQLite triggers on every synced table. Each trigger writes to a persistent `sync_row` table inside the same transaction: a dirty flag and the pending per-column HLCs. A Rust scalar function, `nura_hlc()`, registered on the connection, supplies the HLC.
- Triggers also catch the writes that skip `Batch::log`: undo (`records/mod.rs:239, 248`), protected values (`records/protected.rs:119-168`), allowance (`records/allowance.rs:51-79`), `document_version` inserts (`records/documents.rs:85-103`), settings and FK `CASCADE` or `SET NULL` side effects.
- A test runs every Tauri command against a fixture vault and checks that every changed column of a synced table got a newer HLC.

### Batches and receipts

- Each record carries the id and label of the last batch that changed it. A receiving device writes `change` rows for the applied batch with the label prefixed "From <device name>" and no images. Trash on any device can then restore by `deleted_batch`.
- Undo stays local and is a forward write. It syncs as ordinary edits.
- After applying a fetched batch, the Rust worker emits a `nura-sync` event to the page, which refreshes through the existing `changed` target (`src/lib/app/call.ts:53`).

### Derived columns and automatic rules

- `customer.status`, `had_in_force` and `was_client` are not synced unless `status_pinned` is set. Each device recomputes them after an apply. Two app builds with slightly different rules then cannot overwrite each other forever.
- Policy ending (`records/policies.rs:468-504`) only moves one way, so `policy` columns sync as ordinary fields.
- `evaluate_all` (`records/customers.rs:400-419`) and `end_passed` run on every device on unlock and on a new local day (`app.rs:58-74`). Their history rows (`status_history`, `policy_history`) get uuid v5 ids built from the customer or policy, the transition, and the policy's effective or end date, never the local date. Two devices that see the same transition write the same row.

### Clock skew

- A remote HLC more than 1 hour ahead of local time is applied, and Nura logs a warning.
- A remote HLC more than 24 hours ahead is parked, not applied. Settings shows "This device's clock is wrong" on the sending device and "A device's clock is wrong" on receivers.

### Trash and purge

- `deleted_at` and `deleted_batch` form one trash register with one HLC.
- A remote edit to a trashed row updates its fields but does not take it out of Trash.
- When a merge leaves a live child under a trashed parent, Nura moves the child into the parent's `deleted_batch` and shows a notice. The child is restorable with the parent.
- A purge replaces the record with a permanent tombstone holding only the record name, the purge HLC and `base_trash_hlc`. Nura never deletes tombstones. Each receiving device replays its local purge path: cascades, image wipe, draft and visits scrub (`records/trash.rs:206-265`) and file removal.
- An expiry purge (30 days, `records/trash.rs:17`) carries `base_trash_hlc`. If another device restored the row after that HLC, the restore wins and that device uploads the full row again.
- A passphrase purge (`records/trash.rs:463-473`) always wins.

### Collisions and repairs

One resolver handles merge results that break a rule. It reuses the restore collision code (`records/trash.rs:103-150`).

| Rule | Resolution |
|---|---|
| `plan_type.name`, `activity_type.name` (NOCASE) | The row with the lower create HLC keeps the name. References to the other row move to it, and the other row goes to Trash. |
| Pair tables (`customer_interest`, `event_attendee`, `event_policy`, `document_link`) | The row with the later create HLC goes to Trash. |
| One primary `event_policy` per policy | The later `is_primary` HLC wins; the other row loses the flag. |
| `policy_residual (policy_id, from_month)` | The later row goes to Trash, and a notice names the policy. |
| `task_no_duplicate` while open | The later task goes to Trash. |
| Folder cycle | The folder whose `parent_id` HLC is newest moves to the root. |
| Missing parent | Foreign keys are deferred during apply. An orphan is parked for 7 days with a notice, then dropped. |

### JSON list fields

`review`, `permission_channels` and `plan_type_ids` are whole-value last-writer-wins in v1. Two offline additions to the same list keep only the later one (open question 4).

### Backup and snapshot restore

Restoring a backup (`vault/backup/restore.rs:72-96`) or going back to an update snapshot (`vault/mod.rs:395-417`) does not replace iCloud. After the swap, Nura fetches iCloud, keeps rows that exist only in iCloud, and re-stamps the columns where the restored value differs, as one batch that can be undone.

### Schema changes

- Synced tables only gain columns and tables. No column is renamed or removed.
- A record keeps fields and tables the app doesn't know and writes them back unchanged.
- The zone holds `sync_format` and `min_reader`. An app older than `min_reader` stops sending and shows "Update Nura on this device".
- Checked-in golden fixtures of every past record format stay in the test suite.

### Sync class for each table

| Table or key | Class |
|---|---|
| `plan_type`, `activity_type`, `customer`, `customer_interest`, `status_history`, `consent_history`, `appointment_proof`, `plan`, `policy`, `policy_residual`, `policy_history`, `event`, `event_attendee`, `event_policy`, `event_outcome`, `activity`, `task`, `folder`, `document`, `document_link` | sync |
| `protected` | sync, as the sealed blob and match tag |
| `document_version` | sync (insert only); the file goes to the blob zone |
| `setting`: `theme`, `show_nura`, `celebrations`, `motion`, `cards`, `reminders` | sync |
| `setting`: `idle_minutes`, `cms_download` | open question 5 (device-only until decided) |
| `setting`: `passphrase_confirmed`, `backup.*`, `cms_download_*` status, `purged_file:*`, `exporting:*` | device-only |
| `draft`: form drafts, `view:*`, `recent:v1`, quick-log handoff | device-only |
| `draft`: `pins:v1`, `views:*` | open question 5 (device-only until decided) |
| `change`, `protected_undo`, `allowance_undo` | device-only |
| `cms_*` | rebuilt on each device by download or import |
| `scan_*` | device-only (one session per vault, `scan/mod.rs:499`) |
| `keys.json` minus `touch` | the vault identity, delivered by pairing, never synced as a record |
| `attempts.json`, `window.json`, `.lock`, snapshots, `replaced/`, `quarantine/` | device-only |
| `ai_conversation`, `ai_handle`, `ai_chart`, `ai_release`, `ai_insight`, `ai_tpmo_count` (Nura assistant spec §5.4) | sync |
| `ai_message` | sync; never edited, trashed with its conversation |
| `ai_digest` | sync; one row per week, so two builds merge field by field |
| `ai_plan` | sync; one row per ISO week with no person ids; an approval wins over a dismissal after sync |
| `setting`: `ai.retention`, `ai.narrator_device`, `ai.insights`, `ai.release_config`, `ai.commission`, `ai.plan`, `ai.plan_daily_cap`, `ai.plan_days`, `ai.playbook.*`, `agent.name`, `agent.phone`, `agent.email`, `agent.website` | sync |
| `setting`: other `ai.*` keys | device-only |
| `ai_egress`, `ai_usage`, `ai_snapshot`, `ai_mcp_client` (Mac only) | device-only |

## Encryption and keys

### Record encryption

- Keys come from the vault key by HKDF-SHA256 with `vault_id` as salt, the same way as today (`vault/crypto.rs:30-36`):
  - record key `nura/sync/record/G`
  - name key `nura/sync/name/G` (HMAC for record and zone names)
  - blob key `nura/sync/blob/G` (wraps file keys for the blob zone only if needed; files are already ciphertext)
- Records are XChaCha20-Poly1305. The AAD binds `vault_id`, G, zone name, record name and `sync_format`.
- Record names are `HMAC(name key, table:id)`. Zone names are `HMAC(name key, "data")` and `HMAC(name key, "blobs")`. CloudKit sees one record type, `R`, with one `Bytes` field.
- The plaintext is CBOR, padded to size buckets (256 B, 1 KiB, 4 KiB, 16 KiB, then 64 KiB steps). No compression, so length doesn't leak content.
- Protected values stay sealed to the field key inside the record (`vault/seal.rs:23-55`), so an SSN is encrypted twice.
- No `encryptedValues` on data records. Under standard protection Apple holds those keys (https://support.apple.com/guide/security/advanced-data-protection-for-icloud-sec973254c5f/web).

What Apple can still see: the number of records, their padded sizes, when they change, and which device sends them.

### Joining a device

1. **QR pairing (main path).** The member device shows a QR code with a one-time 256-bit secret, an ephemeral X25519 public key and a pairing id. The new device scans it and writes its own ephemeral key to a CloudKit rendezvous record that expires in 5 minutes. Both screens show a 6-digit confirmation code derived from the transcript. When the user confirms on the member device, it seals the vault identity to the new device under a key from X25519 plus the QR secret.
2. **Backup file (fallback).** Restoring a backup already carries the vault identity minus Touch ID (`vault/backup.rs:414-447`, test at `vault/backup/restore.rs:226-246`). After restore the device joins the existing zone.

Nura never stores vault keys in iCloud Keychain. Keychain trust would reduce to the Apple ID plus a device passcode (https://support.apple.com/guide/security/escrow-security-for-icloud-keychain-sec3e341e75d/web).

### Keyring

A keyring record, encrypted under the record key, lists member devices (random id, name, platform, added HLC) and carries the current passphrase wrap. A passphrase change on one device reaches the others through it. Only member devices can read it.

### Recovery record

Off by default. When the owner turns it on, Nura stores the passphrase-wrapped vault identity in CloudKit with a higher Argon2 cost and shows a strength meter on the passphrase. Apple could guess the passphrase offline against it. With it off, losing every device means restoring from a backup file (open question 1).

### Re-keying

"Reset encryption keys" (lost device or suspected leak) does this:

1. New vault key and field key, G+1.
2. SQLCipher rekey, re-seal every protected value, re-wrap every file key.
3. Upload a new data zone and blob zone under G+1, then delete the old zones.
4. Seal the new identity under the old record key in a re-key record, for devices that were online. Devices that were offline must pair again.

The re-key record is best effort. Removing the lost device from the Apple ID is the real revocation.

### Device identity

Each device has a random id stored in the vault and checked against a `ThisDeviceOnly` Keychain nonce on unlock. A mismatch means the vault was cloned (Migration Assistant, device backup), so the device takes a new id and joins as a new member. The iOS vault folder sets `isExcludedFromBackup`.

### Argon2 on iOS

Argon2id is currently 256 MiB to 1 GiB (`vault/crypto.rs:84-115`). When sync is on, Nura caps memory at 256 MiB and raises iterations to keep the cost, after checking `os_proc_available_memory()` on iOS. Ticket 01 measures this on the oldest supported iPhone.

## Transport

- CKSyncEngine on both platforms, in Swift. Swift moves opaque bytes; Rust does all encryption, merging and state. The macOS minimum rises from 13.3 to 14.0 (`tauri.conf.json:33`).
- Nura builds a record's ciphertext when the row is stamped, not when it is sent. The outbox holds ready ciphertext in `sync/`, outside SQLCipher, so the engine can send while the vault is locked or the app is in the background with no keys in memory.
- Fetched records go to the inbox. Applying them and resolving `serverRecordChanged` wait for unlock.
- Swift-to-Rust callbacks only write to the inbox or read the outbox, then return. They never take the vault mutex. A Rust worker drains the inbox under `app::write` while unlocked, then runs derived-column rules, repairs and the reminder rebuild, then sends `nura-sync` to the page.
- CKSyncEngine state (change tokens) lives in `sync/engine-state`. It holds no plaintext.
- File protection on iOS: the vault folder is `NSFileProtectionComplete`. `sync/` is `CompleteUntilFirstUserAuthentication`.
- Push is optional. Nura also fetches on unlock, on foreground and every 60 seconds while unlocked.
- One Nura batch becomes one `RecordZoneChangeBatch` with `atomicByZone` when it fits in 250 records (https://developer.apple.com/documentation/cloudkit/cksyncengine-5sie5/recordzonechangebatch.md). Bigger batches split; per-field merge makes partial arrival safe.
- First upload of an existing vault is about one record per row. Nobody has measured a real vault; ticket 01 does.

### Documents

- The existing `NSFILE01` ciphertext (`vault/store.rs:1-5`) uploads byte for byte as CKAssets in 8 MiB chunks, into a separate blob zone.
- The Mac downloads eagerly. iOS downloads on open, and the quarantine (`vault/store.rs:218-275`) treats a file listed by a row but not yet downloaded as "not downloaded", not as missing.
- If ticket 02 shows CKSyncEngine cannot skip asset download for a zone, blobs move to a separate engine or plain `CKFetchRecordZoneChangesOperation` for that zone.

### Swift build

- The Mac keeps `build.rs` building `libnurabridge.a` with `xcrun swiftc` (`build.rs:69-104`).
- iOS builds its Swift as a local Swift package (or a Tauri iOS plugin) referenced from `gen/apple`, compiled by Xcode. `@_cdecl` exports keep their names so Rust's `extern "C"` blocks don't change.
- `gen/apple` is committed. Ticket 02 checks whether `tauri ios init` preserves edited entitlements.
- `privacy.rs:44-72` gains CloudKit words and allows exactly one sync file.

## iOS layout

Layout follows window width, not device type, so iPad Split View and Slide Over get the compact layout.

| Width | Layout |
|---|---|
| under 700 px | Compact: bottom tab bar (Today, Customers, Tasks, Search, More), Quick Log action, Island as a sheet |
| 700 to 1100 px | Rail (the existing 78 px rail, `src/lib/app/Shell.svelte:232-246`) |
| 1100 px and up | Island (the existing sidebar) |

Shared changes:

- `src/app.html:6` gets `viewport-fit=cover`. The shell, tab bar, toaster and full-screen covers pad by `env(safe-area-inset-*)`.
- `100vh` becomes `100dvh` in the eight places that use it. Dialogs follow `visualViewport` for the keyboard.
- A `@media (pointer: coarse)` layer raises buttons, inputs, `.select`, `.tick`, `.pill` and sort buttons to 44 pt, and keeps inputs at 16 px to stop focus zoom.
- Hand-written `:hover` rules move inside `@media (hover: hover)`.
- The press effect (`src/app.css:161-167`) runs from a `pointerdown` class with the tap highlight off, cancelled on scroll.
- Dialogs become bottom sheets on compact widths. That covers Palette, QuickLog, Ask, DeleteAsk and PassphraseAsk.
- `<kbd>` hints hide without a hardware keyboard.
- A `UIKeyCommand` bridge on iPad dispatches the same `app-command` events the Mac menu sends (`lib.rs:102-111`, `Shell.svelte:127-136`), so they show in the iPad Command-hold overlay.
- DataList forces cards on compact widths and gets card snippets for policies, documents, reports/records and trash, a sort sheet, scrolling filter pills and a sticky selection bar.

Phone layouts for specific pages: plan compare (one plan per screen with scroll-snap and a sticky label column), events Month (agenda), activities table (cards), customer Merge (stacked per-field choices), customer profile tabs (scrolling segment), PDF preview (pinch, swipe, full screen), and scan Mark, Match and People (open question 10).

### Lock on iOS

- The Mac locks by hiding windows, opening a new one and destroying the old (`lib.rs:31-63`). iOS keeps its single webview, locks the vault, navigates to `/` and shows a native cover during the reload.
- iOS locks on `didEnterBackground` and `protectedDataWillBecomeUnavailable`, and shows a cover on `willResignActive` so the app switcher snapshot shows nothing (open question 6 for a grace period).
- `CloseRequested` and `RunEvent::Exit` never fire on iOS. Forms save their encrypted draft on `visibilitychange` and `pagehide`. `closeWindow()` (`src/lib/app/form.svelte.ts:20-22`) dismisses or goes back instead.
- Face ID uses the same Secure Enclave wrap code as Touch ID (`swift/Bridge.swift:28-43`). Each device enrolls its own wrap.

## Mac-only feature replacements

| Mac feature (file:line) | iOS replacement |
|---|---|
| Menu bar commands (`lib.rs:24, 103-135`) | On-screen buttons, the More sheet (with Lock) and the iPad `UIKeyCommand` bridge. `tauri::menu` is desktop-only, so the code is gated with `cfg(desktop)`. |
| Window frame (`window_frame.rs`) | Dropped on iOS. |
| Session watch on NSWorkspace (`Bridge.swift:91-100`) | UIApplication background and protected-data notifications. |
| Save panel `ns_choose_save` (`swift/Customers.swift:55-75`) | Rust writes a temp file, then Swift presents the share sheet or `UIDocumentPickerViewController(forExporting:asCopy:)`. Covers report PDF, retirement PDF, list export and mailing export. |
| Folder pick for document export (`records/documents.rs:651`) | Share sheet with the selected files. |
| Folder pick for backups (`vault/backup/commands.rs:67`) | Open question 11. If iOS keeps backups: a folder picker plus a security-scoped bookmark stored in place of the path (`vault/backup/schedule.rs:119-124`). |
| CMS folder import (`records/cms/files.rs:714`) | Zip import only, plus download (open question 8). |
| Pasteboard (`swift/Customers.swift:9-43`) | `UIPasteboard` with `.localOnly` and a 30-second expiry. |
| Open contact (`swift/Customers.swift:46-52`) | `UIApplication.shared.open`. |
| File drag and drop (`lib.rs:187`, `records/documents.rs:658-680`) | iPad: `UIDropInteraction` on the webview that copies files to a temp folder and calls the same import path. iPhone: the picker and the camera. |
| Hardware scanners (`swift/Scan.swift:466-586`) | Hidden. `ICScannerDevice` is unavailable on iOS. |
| Continuity Camera (`swift/Scan.swift:588-617`) | VisionKit `VNDocumentCameraViewController`, feeding the same page queue. |
| CMS download in the background (`records/cms/download.rs:621-723`) | Runs only in the foreground with progress; a background URLSession is a later option. |
| Idle lock thread (`lib.rs:252-270`) | Kept for the foreground. Background lock is the real guard. |

## Milestones

| Milestone | Outcome | Tickets |
|---|---|---|
| M0 Spikes | The app boots on the iOS Simulator and a device; CKSyncEngine works in a Tauri app on iOS and in a notarized Mac build; memory and size numbers exist. | 01, 02 |
| M1 Dormant sync core | The Rust core captures, encrypts, merges and repairs, proven by a fake cloud with three replicas. Nothing talks to iCloud. | 03 to 08 |
| M2 Mac to Mac | Two Macs pair and sync records and documents through iCloud. | 09 to 12 |
| M3 iPad | The iPad joins and syncs, with the touch layer and Mac-only replacements. | 13 to 15 |
| M4 iPhone | Every route works at 390 pt. | 16, 17 |
| M5 Capture and parity | Document camera, scan, reminders and CMS data on iOS. | 18 |
| M6 Hardening and release | Re-keying, recovery record, schema-skew drill, TestFlight and App Store. | 19, 20 |

## Test strategy

- **Capture coverage.** One test runs every Tauri command (the list `build.rs:36-61` writes to the capability file) against a fixture vault and checks that every changed synced column has a newer HLC in `sync_row`. A new write path that bypasses triggers fails it.
- **Convergence.** A proptest with three replicas and a fake cloud that drops, duplicates, reorders and delays records. After every run, all replicas reach the same state, no unique rule is broken, and `foreign_key_check` is clean.
- **Crash safety.** Tests kill the process between data commit and send, and in the middle of an inbox apply. After restart, nothing is lost and nothing applies twice.
- **Format fixtures.** Golden records for every `sync_format` stay checked in. A newer app reads them; an older reader test sees `min_reader` and stops sending.
- **Crypto.** Tampered ciphertext, a wrong AAD (other vault, other record name, other G) and a replayed old record all fail to apply.
- **Pairing.** A wrong confirmation code, an expired rendezvous and a replayed QR code all fail.
- **Cross-platform vault.** A vault created on the Mac opens on the iOS Simulator and the reverse, with the same SQLCipher provider and the same `cipher_*` settings.
- **Mac to Mac.** Two Macs on one test Apple ID, scripted: edit, trash, purge, restore, document add, offline for a day, clock 2 days ahead.
- **UI.** Simulator screenshots of every route at 390, 744, 1024 and 1366 pt widths, light and dark. A check for horizontal page scroll at 390.
- **Device.** Argon2, OCR on a 200-page scan and a CMS import on the oldest supported iPhone, watching jetsam.

## Non-goals

- Sharing a vault between different Apple IDs or between agents.
- A web client or Android build.
- Sync of CMS tables, scan sessions, undo state, form drafts or the change log.
- Character-level merge of free text. A note edited on two devices keeps the later version.
- Replacing iCloud contents from a backup ("new generation from backup") in v1.
- Background apply of fetched records on iOS. Nura applies them after the next unlock.
- Hardware scanner support on iOS.
- macOS 13 support once sync ships (pending open question 2).

## Owner decisions on the open questions

The owner accepted these on 2026-12-04.

1. **Recovery.** The iCloud recovery record stays off. If every device is lost, a backup file is required.
2. **macOS 13.** Support for macOS 13 is dropped. The minimum is macOS 14, which CKSyncEngine needs.
3. **Child added to a trashed parent.** The child goes to Trash with a notice. The parent isn't restored.
4. **JSON list fields.** v1 uses whole-value last-writer-wins. Two offline additions can keep only one.
5. **What syncs.** Pins and saved views sync. `idle_minutes` and the CMS download setting stay per device.
6. **iOS lock.** A 1-minute grace period after the app goes to the background, adjustable in settings.
7. **Reminders.** Every device shows every reminder. The iPhone updates its notices after its next unlock.
8. **CMS data on the phone.** Downloaded on demand for the states where the agent's customers live.
9. **Documents on the iPhone.** Downloaded on demand. A per-folder "Keep offline" option comes later.
10. **Scan review on the iPhone.** v1 shows "Finish on iPad or Mac". The iPad gets the full review.
11. **Backups.** Once sync is on, the Mac is the backup device.
12. **Oldest iPhone.** iPhone 12 (4 GB of RAM), on iOS 17 or later.
13. **Reset encryption keys.** A button the user can press, behind the passphrase and a clear warning.

Items 10 and 11 are the only places v1 falls short of full parity.

## Uncertain until a spike

- Whether CKSyncEngine receives pushes when tao owns the app delegate (ticket 02).
- Whether a zone can skip asset download during fetch (ticket 02).
- CloudKit entitlements on the Developer ID Mac build (ticket 02).
- Whether `@_cdecl` symbols link through Xcode's final link on iOS (ticket 01).
- Argon2 at 256 MiB on the oldest supported iPhone (ticket 01).
- Whether `evaluate_status` reads only synced data plus the date (ticket 05).
- Real vault sizes. Nobody has measured one (ticket 01).
- How Tauri iOS insets its WKWebView, and whether WKWebView passes every Command-key combination to `keydown` (ticket 01 records it, ticket 14 acts on it).
