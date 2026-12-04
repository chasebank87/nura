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
