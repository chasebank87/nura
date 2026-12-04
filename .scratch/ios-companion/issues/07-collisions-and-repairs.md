# Resolve unique-rule collisions, folder cycles and orphans after merge

Status: ready-for-human
Blocked by: 05
Milestone: M1

## Goal

A merge never leaves the vault breaking a unique index, a foreign key or the folder tree.

## Scope

- Apply with deferred foreign keys, then run one resolver before commit. It reuses the restore collision code (`src-tauri/src/records/trash.rs:103-150`).
- Type names (`plan_type`, `activity_type`, NOCASE): the lower create HLC keeps the name; references to the loser move to the winner; the loser goes to Trash.
- Pair tables (`customer_interest`, `event_attendee`, `event_policy`, `document_link`) and open duplicate tasks: the later create HLC goes to Trash.
- One primary `event_policy` per policy: the later `is_primary` HLC keeps it.
- `policy_residual (policy_id, from_month)`: the later row goes to Trash with a notice.
- Folder cycles: the folder with the newest `parent_id` HLC moves to the root.
- Orphans: park for 7 days with a notice, then drop. A late parent un-parks them.
- Every repair is a synced write, so all devices reach the same result.

## Acceptance criteria

- Two devices each create activity type "Webinar" offline, and each logs an activity with it. After sync, one "Webinar" type exists on both devices and both activities use it.
- Two devices move folder X into Y and Y into X offline. After sync, the tree has no cycle and both devices show the same tree.
- After every test, `PRAGMA foreign_key_check` is empty and no partial unique index is violated.

## Notes

Files: `src-tauri/src/records/trash.rs:103-150`, `src-tauri/src/records/plan_types.rs`, `src-tauri/src/records/schema.sql` (unique indexes), new `src-tauri/src/sync/repair.rs`.
