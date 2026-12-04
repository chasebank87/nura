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
