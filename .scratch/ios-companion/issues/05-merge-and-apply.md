# Per-field merge, apply and a fake cloud

Status: ready-for-human
Blocked by: 03, 04
Milestone: M1

## Goal

Apply fetched records to the local vault with per-field last-writer-wins, write receipts, recompute derived data, and test it against an in-memory cloud.

## Scope

- `apply(records)` runs one `Batch` per incoming batch id with the remote-apply flag on. For each column, the higher `(HLC, device_id)` wins. A winning remote change raises `version` and `updated_at`.
- Change rows labelled "From <device name>" with no images, so Trash restore by batch works.
- After apply: recompute `status`, `had_in_force` and `was_client` for touched customers unless pinned, then reminders rebuild.
- Automatic history rows (`status_history`, `policy_history`) get uuid v5 ids from customer or policy id, transition and the policy's effective or end date. Confirm, and write in Comments, whether `evaluate_status` reads anything besides synced data and today's date.
- Clock skew: apply with a warning when a remote HLC is 1 to 24 hours ahead; park the record when more than 24 hours ahead.
- A fake cloud in tests: a shared map of records with a server change tag, `save` that returns a conflict on a stale tag, and `fetch since token`.
- Two-replica tests for concurrent edits.

## Acceptance criteria

- Device A edits a customer's phone and device B edits the email offline. After both sync, both devices show both changes.
- Both edit the same field; the higher HLC wins on both devices, regardless of fetch order.
- Applying the same record twice changes nothing the second time.
- A form holding the old `version` gets `Conflict` after a remote apply (`records/mod.rs:116-118`).
- Two replicas that both run `evaluate_all` on the same day for the same policy ending produce one `status_history` row, including when their time zones differ by 10 hours.
- A record 2 days ahead is parked and listed by a `sync_status` command.

## Notes

Files: new `src-tauri/src/sync/{apply.rs,fake_cloud.rs}`, `src-tauri/src/records/customers.rs:371-419`, `src-tauri/src/records/policies.rs:468-504`, `src-tauri/src/records/mod.rs` (`unchanged()` at `:261-270`).
