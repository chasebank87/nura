# Trash, purge tombstones and restore across devices

Status: ready-for-human
Blocked by: 05
Milestone: M1

## Goal

Deletes and restores converge across devices without resurrecting purged data or losing restores.

## Scope

- `deleted_at` and `deleted_batch` sync as one register with one HLC.
- A remote field edit to a trashed row updates fields but leaves it in Trash.
- After apply, a live child whose parent is trashed moves into the parent's `deleted_batch`, and a notice says so.
- Purge writes a permanent tombstone (record name, purge HLC, `base_trash_hlc`, passphrase flag) in place of the record. Receivers run the local purge path: hard delete, cascades, image wipe, draft and visits scrub (`records/trash.rs:206-265`), file removal.
- An expiry purge (`records/trash.rs:407-420`) whose `base_trash_hlc` is older than a restore on the receiving device loses; that device uploads the full row again.
- A passphrase purge (`records/trash.rs:463-473`) always wins.

## Acceptance criteria

- A trashes a customer while B edits the customer's name offline. After sync, the customer is in Trash on both with the new name.
- A trashes a customer while B adds a policy to it offline. After sync, both are in the same trash batch on both devices, and restoring the batch on either device restores both.
- A purges by expiry while B restores the same row offline. After sync, the row is live on both.
- A purges with the passphrase while B edits offline. After sync, the row is gone on both and no change image keeps its data.
- A device that fetches a tombstone for a row it never had does nothing and records nothing.

## Notes

Files: `src-tauri/src/records/trash.rs`, `src-tauri/src/records/mod.rs:137-148, 333-368`, `src-tauri/src/sync/apply.rs`, `src-tauri/src/vault/store.rs` (file removal).

## Comments

### 2026-12-04, agent: built

What I built:

- New migration `sync::TRASH` with two device-only tables. `sync_tombstone (tbl, row_id, purged, base_trash, passphrase)` keeps the tombstone of every purged record row, and nothing deletes from it. `sync_notice (kind, tbl, row_id, other, at)` holds what sync did on its own, by ids only. Both use `IF NOT EXISTS`.
- Local purges: `records::purge_as(db, batch, passphrase)`. `Vault::purge` (the passphrase purge) passes `true` and `purge_expired` passes `false`. With sync on, each removed row gets a `sync_tombstone` row from the clocks its delete stamped (`sync::note_tombstone`). With sync off it does nothing, and `purge` stays the same for Mac users. `Record::read` sends the kept tombstone, with the passphrase flag.
- Remote tombstones of record tables now apply (ticket 05 deferred them), in `sync::apply::purge`:
  - Nothing happens for a row this device never had, and nothing is stored.
  - If this device purged the row too, it keeps the stronger tombstone. A passphrase purge stays one, and the later purge gives the clocks.
  - If the row is here, the local purge path runs (`records::trash::purge_row`). It runs `forget_row` (change images wiped and relabelled, drafts, pins and recents scrubbed), notes the document files for `Store::finish_purges`, and deletes the row. Records that can't be without the row (needed parents, or a NOT NULL link) are purged with it, each with its own tombstone. Records that only point at it lose the link. A remote `document_version` tombstone also notes its file.
  - An expiry purge loses when this device's trash clock is newer than the tombstone's `base_trash`. The row stays, keeps the purge clock beside its own, and is marked dirty, so the full row goes back over the tombstone. A device holding an expiry tombstone takes the row back when a live record arrives with a newer trash clock. A passphrase purge always wins. A live record that loses to a local tombstone marks the tombstone dirty, so it goes out again.
  - A purge drops parked copies of the same row.
- Trash register: `deleted_at` and `deleted_batch` already merged as one register with one clock (tickets 03 and 05). So a remote field edit to a trashed row changes the fields and leaves the row in Trash. A test now covers it.
- Child under a trashed owner: `sync::repair::adopt` runs before each applied batch commits. For each changed record row it checks whether a needed owner is in Trash. If so, `records::trash_into` moves the row into the owner's `deleted_batch` with the owner's `deleted_at`. It logs a `change` row labelled "Moved to Trash with its owner" and adds a `trashed_with_owner` notice. Once a row is in Trash, its live needed children follow it. A device that receives a child already moved by another device also gets the notice. `sync_status` now returns `notices`.
- Refactor: `Batch::log` is now a free function `records::log`, shared with `trash_into`.

Decisions:

- Tombstones live in their own table and not as a clock name in `sync_row`. That table can hold the passphrase flag and `base_trash`, and the migration stays additive.
- "Restore after the purge" means any trash clock newer than `base_trash`, not only a value of NULL. A row moved to Trash again after the purge saw it isn't expired yet, so keeping it is safe, and it expires later with a newer base.
- The rows a purge drops from `sync_parked` are out of date. The tombstone is the server's current copy of that record.
- The moved child keeps the owner's `deleted_at`, so both devices write the same values and Trash shows one entry with one countdown.
- `capture_keeps_writes_fast` now measures thread CPU time (`libc::clock_gettime(CLOCK_THREAD_CPUTIME_ID)`) and alternates the two vaults. It failed twice in the full suite after this ticket's tests were added. Other tests running beside it slowed it 15 times over, and the 3x bound was crossed by noise. HEAD passed the same suite once. The bound itself is unchanged.

Test evidence (`cargo test`: 579 passed, 0 failed, 5 ignored; 11 new, in `sync::trash_tests`):

- `a_customer_trashed_on_one_device_and_renamed_offline_on_the_other_stays_in_trash_with_the_new_name` (both send orders).
- `a_policy_added_offline_to_a_customer_trashed_elsewhere_joins_its_batch_and_comes_back_with_it`. It runs four cases: both send orders, then a restore on A or on B. The policy is in the customer's batch with its `deleted_at` on both devices, both show the notice, Trash lists one entry, and a restore on either device brings both back on both.
- `an_expiry_purge_loses_to_a_restore_made_offline_on_another_device` (both orders; the customer and its policy are live on both, and the cloud holds the live row again).
- `two_devices_that_both_expire_a_batch_keep_it_purged`.
- `a_passphrase_purge_wins_over_an_offline_restore_and_edit_and_no_change_image_keeps_the_data` (both orders). B restored and renamed offline. After sync the customer and policy are gone on both. Both hold a passphrase tombstone, and so does the cloud. No `change` row anywhere holds the new name or an image of the rows, and nothing is left dirty.
- `a_passphrase_purge_also_removes_a_child_added_offline_elsewhere`. The policy goes and the task stays, unlinked. Nothing is parked.
- `a_purged_document_notes_its_file_for_removal_on_every_device`, `a_tombstone_for_a_row_this_device_never_had_changes_nothing` (passphrase and expiry; the whole vault is unchanged), `the_passphrase_purge_of_the_app_leaves_a_passphrase_tombstone_and_expiry_does_not` (a real `Vault::purge`), `with_sync_off_a_purge_keeps_no_tombstone`, and `the_trash_migration_is_additive_and_idempotent_on_a_vault_from_the_previous_schema`.
- Every two-device test checks `PRAGMA foreign_key_check` and `assert_same`.
- Write timing (1,000 customers added, then 1,000 edits, each its own batch, best of 3, in-memory vault, wall clock, three runs each, before and after run one after the other). Before: sync off 57.6-58.6 ms and 68.8-70.0 ms, sync on 73.6-73.9 ms and 79.2-79.5 ms. After: sync off 58.2-59.2 ms and 69.9-71.9 ms, sync on 74.0-77.9 ms and 80.5-82.0 ms. This ticket doesn't change the write path with sync off or on, apart from the `log` refactor.
- `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, `bun run check` (0 errors) and `bun test scripts` (89 pass) are clean.

Left open:

- Undo on the device that made a delete returns `NotFound` once another device's change has joined the batch (here, the moved child's receipt). Trash restore still works. This is the same limit ticket 05's review noted for receipts inside a local batch.
- The fake cloud still re-sends its own copy when a conflict's server copy gets parked (ticket 05's review). The restore case converges here, but ticket 09 should not overwrite a server copy it could not merge.
- A document that a restore brings back after an expiry purge has its row again, but its file was removed on the purging device. Blob re-download belongs to ticket 11.
- Notices have no "seen" state or removal yet. That belongs with the Settings UI (ticket 12).

OCR delegate review (workspace): 9 reviewable files reviewed (`records/mod.rs`, `records/trash.rs`, `sync/apply.rs`, `sync/classes.rs`, `sync/commands.rs`, `sync/mod.rs`, `sync/record.rs`, `sync/repair.rs`, `vault/db.rs`). Test files and two other tickets' notes were excluded by default. No Medium or higher findings.

### 2026-12-04, agent: independent review of tickets 06 and 07

I found no Critical or High defect in this ticket's commit. The review notes and the two fixes, both in ticket 07's redirect code, are in `07-collisions-and-repairs.md`. These Medium items for this ticket are still open:

- A remote expiry purge cascades to live records that need the purged row, including NOT NULL type links. The local purge would refuse with `InUse`. See ticket 07's note for the case where a type that lost its name and then expired takes an offline device's new activity with it.
- `purge_row` leaves `document_link` rows that name the purged record by `kind` and `record_id`.
- A tombstone for a row this device never had leaves nothing behind. Ticket 09 has to keep the server copy at least as strong as any tombstone, as the fake cloud's merge-then-save does.
