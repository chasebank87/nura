# Backup and snapshot restore with sync on, and form conflicts

Status: ready-for-human
Blocked by: 09
Milestone: M2

## Goal

Restoring old data never wipes other devices' work, and a form that loses a race keeps the user's typing.

## Scope

- After a backup restore (`src-tauri/src/vault/backup/restore.rs:72-96`) or going back to an update snapshot (`src-tauri/src/vault/mod.rs:395-417`), fetch the whole zone, keep cloud-only rows, and re-stamp the columns where the restored value differs. All of it is one batch that can be undone.
- Same treatment for "return replaced".
- Form conflict: when a save gets `Conflict`, the form reloads the row and retries with only the fields the user changed. If a remote change touched one of those fields, show both values and let the user pick.
- History and receipts show "From <device name>" for remote batches.

## Acceptance criteria

- Mac A restores a 3-day-old backup while Mac B added a customer yesterday. After sync, both Macs have the customer, and A's restore is undoable as one batch.
- Mac A edits a customer's phone in an open form while Mac B changes the email. Saving on A keeps B's email without a prompt.
- Both change the phone. Saving on A shows both numbers.
- The Activity history shows a remote batch with the other device's name.

## Notes

Files: `src-tauri/src/vault/backup/restore.rs`, `src-tauri/src/vault/mod.rs`, `src-tauri/src/sync/apply.rs`, `src/lib/app/form.svelte.ts`, `src/lib/app/` receipt and history components.

## Comments

### 2026-12-05, agent: built (commit 9724a3d)

What I built:

- `src-tauri/src/sync/restore.rs`. `Vault::finish_restore`, `Vault::return_replaced` and `Vault::restore_snapshot` call `restore::swapped` after a successful swap. On a device that runs the transport, it clears the outbox, `sent/`, `conflict/` and the inbox, writes `sync/refetch` and then `sync/restore.json`. With sync off it writes nothing (tested), so Mac users who never turned sync on see no change.
- Swift (`pullData`): while `sync/refetch` exists, a pull starts with no token and also delivers this device's own saves. It removes the file only after reading the whole zone, and only if the file still holds what it read at the start. A missing zone also ends the refetch.
- Worker: at unlock, `restore::begin` records the restore in a new device-only table `sync_restore` (additive migration, with `sync_restore_seen`). It clears the restored vault's `sync_out` and parked records. A backup from before sync was on gets sync turned on without stamps and a new device id. A backup of another vault (zones don't match) stops sync on this device with the problem `other_vault`.
- Restore mode in `apply`. A row only iCloud has is inserted as usual and counted as kept. Where iCloud's copy is newer and differs, `restore::keep` adopts iCloud's clocks, then re-stamps the differing registers in the restore batch, and writes a `change` row whose before image is iCloud's value. A difference in `created_at` or `updated_at` alone is not kept, and the creation clock is never re-stamped, so collision decisions don't move. A settings, pin, view or protected row that iCloud removed comes back with new clocks. Record-row purges stay purges.
- `restore::finish` runs once the refetch file is gone and the inbox is empty. Rows with no clock yet get first stamps (`seed_all`), rows the fetch didn't name are marked to send, the keyring is marked to send and the zone header goes back in the outbox. Blob pieces are checked again (`blob_reset`). Until then `step`, the lock flush and the blob pass send nothing.
- Undo: the restore batch is one batch across all passes. `forget_images` keeps its images while it runs, so a lock in the middle doesn't cost the undo. Undo works until the first lock after the restore finishes, like any other undo.
- Page: `sync_restored` returns a finished restore once. `Shell` asks at mount and on every `nura-sync`, then shows, for example, "The backup is restored. Kept 1 record added on your other devices since then. 1 record changed on your other devices went back to the restored version. Undo brings back the newer version." with an Undo button. Settings > Sync shows "Restoring" while the fetch runs, and words `other_vault`.
- Forms: `Form` takes `{ version, latest }`. On `conflict`, it reloads the row (`rebase.ts`). Fields the user didn't change take the saved values, the version moves on, and the save runs again with only the user's fields, with no prompt. A field changed in both places becomes a clash: `FormStatus` names the field and shows "Keep yours: ..." and "Use the saved one: ...", and the user saves again. Everything typed stays. Wired into the customer, consent, task and document forms. Other forms keep the old message ("This changed somewhere else...").
- History: remote batches already show as "From <device>: <label>". A test checks it on the customer timeline and in `record_history`.
- `live.rs`: `phone`, `has`, `backup`, `restore`, `restored`, `undo_restore`.

Test evidence:

- `cargo test`: 660 passed, 0 failed, 8 ignored. New in `sync::restore_tests` (two Macs with real vault folders, the fake cloud and the stand-in engine, which now honors `refetch` as Swift does):
  - `a_restored_backup_keeps_a_customer_added_on_the_other_mac_and_undoes_as_one_batch` (acceptance 1): before the zone is in, nothing is sent. After it, both Macs have Bo and Ann as in the backup. One undo on A brings back the newer phone and email on both.
  - `going_back_to_the_replaced_vault_brings_its_values_back_and_keeps_later_rows`
  - `a_backup_from_before_sync_was_on_takes_new_clocks_and_sends_rows_icloud_never_had`
  - `a_backup_of_another_vault_stops_sync_here_and_sends_nothing`, `a_swap_on_a_mac_with_sync_off_leaves_no_trace`
  - `a_crash_in_the_middle_of_the_restore_loses_nothing_and_still_undoes_as_one_batch` (crash at commits 0 to 3, then a lock and unlock)
  - `the_customer_history_names_the_mac_a_change_came_from` (acceptance 4)
  - As a check of the checks, applying without restore mode fails the backup and replaced-vault tests.
- `bun test scripts`: 96 pass. New: `scripts/rebase.test.ts` covers acceptance 2 (another field changed elsewhere: no clash, and only the phone is sent) and acceptance 3 (both changed the phone: both values, typing kept). `scripts/restored.test.ts` covers the message and checks every Rust label has its own words.
- `cargo clippy --all-targets -D warnings` with and without `--features live`, `cargo fmt --check` and `bun run check` (0 errors, 0 warnings) are clean. `tauri ios build --target aarch64-sim --debug` and `scripts/mac-sync-dev.sh` built.

Live, two copies of the dev build on this Mac's iCloud with separate `NURA_DATA_DIR` (B copied from A before sync was on), driven by `live.rs`:

- A made a backup. Then A changed Ann's phone and B added Bo, and both synced.
- A restored the backup. While A was still locked, Swift fetched the whole zone (14 records into the inbox, own saves included) and removed `refetch`. 15 seconds after the unlock, `restored` reported kept 1, restamped 1, undoable. A had Ann's backup phone and both customers. 70 seconds later B had the backup phone and still had Bo.
- `undo_restore` on A: B had the newer phone again after its next pull.
- A second restore after B added Cy kept both Bo and Cy (kept 2), and both Macs agreed.

Pending beta:

- The form conflict UI was only type-checked and unit-tested (`rebase.ts`). Saving a stale form against a real change from another Mac or an iPhone needs the beta. The backend `Conflict` on a stale version was already tested (ticket 05).
- Restore on an iPhone or iPad, and between two physical Macs. The Simulator has no CloudKit with Advanced Data Protection.

Left open:

- Medium: by the spec, a restore also reverts edits that other devices made after the backup to rows the backup has (B's email in the first test). Undo brings them back, but only until the next lock. The restore dialogs don't say this yet. With sync on, they could say "Records added on your other devices are kept" and "Changes to the same records go back to the backup".
- Low: a send already in flight when the swap clears the outbox can still land after the refetch. Swift then skips that copy as its own save. If the restore didn't re-stamp that field, the cloud would keep the older vault's value while this Mac keeps the restored one, until either side edits the field.
- Low: `restore::begin` doesn't re-run the device check or enter the keyring for a pre-sync backup. The next unlock does both.
- Low: Undo of the restore is offered only in the message after it finishes, and in the undo list until the lock. No other screen offers it.

OCR delegate review (workspace): 27 reviewable files, all reviewed. `transport_tests.rs`, `restore_tests.rs` and the two script tests were excluded by default. Fixed during the review (Medium): fetched copies that waited in the inbox before the swap could apply before the full fetch and become the before image of a kept row, so undo would put an older value back. `swapped` now clears the inbox first, before it asks for the fetch. No Critical or High findings.
