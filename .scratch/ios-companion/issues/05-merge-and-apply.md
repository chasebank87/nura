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

## Comments

### 2026-12-04, agent: built (commit 4144508)

What I built:

- `src-tauri/src/sync/apply.rs`: `apply(db, records, devices)` and `apply_at(..., now_ms, day)`. Each register (a column, or `deleted_at` and `deleted_batch` together as `trash`) takes the remote value when the remote clock is higher than the local one, compared as `(HLC, device id)`. A missing row is inserted from every value the record carries. Every write goes through `apply_remote`, so the row keeps the newer clock per register and isn't marked dirty again.
- One `Batch` per sender batch id (`Batch::begin_remote`). It keeps the sender's id, and the triggers record the sender's id and original label in `sync_row`, so this device sends them on unchanged. Each changed record-table row gets a `change` receipt labelled "From <device>: <label>" ("From <device>" when the record has no label) with no images. A received batch can't be undone here (`undo` returns `NotFound`), and Trash lists and restores it by the sender's `deleted_batch`.
- A winning remote change raises `version` by one. `updated_at` is a synced column, so it takes the winning value and isn't set to the local time; a local time would differ on every device and never converge. `draft.at`, which only this device uses, gets the local time.
- After all batches, the status rule runs once as a local "Automatic status update" batch for each customer the apply touched (customer rows, and the old and new customer of a policy), unless the customer is pinned or in Trash. Then `reminders::sync`.
- Automatic history ids: `records::automatic_id` is uuid v5 in a fixed Nura namespace. Status rows use `(customer, new status, day)`. For a change into force the day is the earliest `effective_date` among the policies in force. For a change out of force it is the latest `end_date` that has passed. Policy-ending rows use `(policy, "ended", end_date)`. `records::create_automatic` writes the row, leaves an existing live row alone, and brings a row in Trash back with the new values. Without that last case, a change that was undone and then happened again would have had no history row.
- Clock skew: a record whose newest clock is more than 24 hours ahead of the wall clock goes to `sync_parked` with reason `ahead`, and its clocks are not observed. 1 to 24 hours ahead applies, and the largest skew goes to `sync_skew`. A batch the vault refuses with a constraint error is retried record by record. Records that still fail wait in `sync_parked` with reason `waiting`. Every apply retries due parked records first, then retries waiting ones up to 8 more times while that makes progress.
- New migration `sync::PARKING`: `CREATE TABLE IF NOT EXISTS sync_parked` and `sync_skew`. It only adds tables. Both are device-only in `classes.rs`.
- `sync_status` command (`sync/commands.rs`): sync on or off, the dirty row count, parked rows (table, row id, reason, how far ahead, when) and the last skew. It shows ids, never contents. The coverage test runs it.
- `sync/fake_cloud.rs` (test only): `FakeCloud` keeps sealed bytes by zone and record name. Each save gets a new server change tag from one counter. A save based on an older tag gets `Saved::Conflict` with the server copy. `changes_since(zone, token)` returns changes in tag order. `Replica` is an in-memory vault with sync on: `push` sends every dirty row and, on a conflict, merges the server copy and sends again; `pull` opens and applies. `settle` syncs replicas until a round sends nothing. No method is named `fetch(`, because `privacy.rs` treats that word as a network call.
- Helpers in `sync/mod.rs`: `device_id`, `dirty`, `mark_sent` (clears dirty only if the clocks didn't change since the read), `begin_remote_batch`.
- `uuid` gains the `v5` feature (adds `sha1_smol` 1.0.1 to `Cargo.lock`).

Does `evaluate_status` read anything besides synced data and today's date? Yes, it also reads this device's own derived columns. In full, it reads:

- synced: `policy.status`, `ever_active`, `effective_date`, `end_date`, `deleted_at` and `customer_id`, and `customer.status_pinned` and `deleted_at`;
- derived, kept per device: `customer.status`, `had_in_force` and `was_client`. These hold the device's memory of its last evaluation. Each device recomputes them from synced data, so they normally match. They differ when one device saw a policy in force on a day the other never evaluated. For example, a policy that started and ended between two unlocks of the phone: the Mac records "client" and "inactive", and the phone never sees the customer become a client.
- the local date (now a parameter: `in_force_on`, `evaluate_status_on`, `evaluate_all_on`, `end_passed_on`).

`entered_at` and `recorded_at` take the local time, but these are written, not read, and merge by last writer.

Other decisions:

- The status history id leaves out the old status. A device whose derived status differed (see above) still writes the same row, and `old_status` merges by last writer.
- Batches apply in order of their oldest clock, which puts a parent's create batch before its child's. Inside a batch, parent tables come first, and foreign keys are deferred to commit.
- Tombstones of record tables are counted as `deferred` and not applied, and a remote live row is not inserted over a local `_purged` record-table row. Both belong to ticket 06 (passphrase purge must win). Tombstones of `setting`, `draft` and `protected` rows apply now: the row goes when the purge clock is newer than every other local clock, and comes back when a later create arrives (the rule ticket 03's review asked for).
- A value no SQLite type holds (`Field::Other`) is skipped, as is a column this build doesn't know.

Test evidence (`cargo test`: 565 passed, 0 failed, 5 ignored; 15 are new):

- `sync::merge_tests::edits_to_different_fields_on_two_offline_devices_both_survive`: A edits the phone and B the email offline. B's save conflicts, B merges and sends again, and both devices end with both values, the same clocks, and no dirty rows.
- `the_higher_clock_wins_an_edit_of_the_same_field_in_any_fetch_order`: three more replicas get the two records in each order, separately and in one apply. All show the value with the higher clock, and so do A and B after syncing.
- `applying_the_same_records_twice_changes_nothing_the_second_time`: every table except `sync_meta` (the clock moves past what it sees) is identical after a second apply and after the device's own record comes back.
- `a_form_holding_the_old_version_gets_conflict_after_a_remote_change`: `Batch::update` with the old version returns `Conflict`, and undo of an earlier local edit of the same customer is refused.
- `two_devices_that_both_see_a_policy_end_write_one_history_row` and `devices_ten_hours_apart_write_one_history_row_for_one_policy_ending`: one status row per change and one policy-ending row on both devices. The second test runs two cases: B hears from A first, or B works out the change alone on its next day. As a check of the check, both tests fail when the status row id is random again.
- `an_undone_automatic_change_that_happens_again_shows_again_in_history`.
- `a_pinned_status_is_left_alone_and_an_unpinned_one_is_worked_out_after_apply`.
- `receipts_name_the_sending_device_and_trash_restores_the_senders_batch`: "From Mac: Add customer" and "From Mac: Delete customer" with no images. B restores A's batch from Trash, and A receives "From iPhone: Restore from Trash".
- `a_record_two_days_ahead_is_parked_and_listed_and_one_two_hours_ahead_applies_with_a_warning`: the parked record is not applied, `sync_status` lists it, the local clock doesn't jump to it, and it applies once the clock catches up.
- `a_child_whose_parent_has_not_arrived_waits_and_applies_when_it_does`, `settings_pins_and_protected_values_follow_the_newer_of_removal_and_creation`, `records_of_unknown_tables_and_device_only_rows_are_ignored`.
- `the_parking_migration_is_additive_and_idempotent_on_a_vault_from_the_previous_schema`: a file vault at the schema before this migration opens with its data and sync off, and running the migration again changes nothing.
- `sync::fake_cloud::tests::a_save_on_a_stale_tag_is_refused_with_the_server_copy_and_changes_come_in_order`.
- Write timing (`timed` from ticket 03: 1,000 customers added, then 1,000 edits, each its own batch, best of 3, in-memory vault, three runs each). Before: sync off 57-60 ms and 69-71 ms, sync on 72-77 ms and 79-84 ms. After: sync off 57-60 ms and 68-74 ms, sync on 73-74 ms and 79-82 ms. The write path with sync off is unchanged.
- `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, `bun run check` (0 errors) and `bun test scripts` (89 pass) are clean.

Left open:

- Record-table tombstones and resurrection over a local purge (ticket 06). In the fake cloud, a deferred tombstone is not fetched again after the token moves past it, and a replica that hits a save conflict on a tombstone would send its live row over it. Ticket 06 has to handle both.
- Values of columns this build doesn't know are dropped on apply; their clocks are kept. Keeping the values for re-sending needs per-row storage (spec, "Schema changes"; ticket 20).
- Unique-rule collisions (two "Webinar" types) wait in `sync_parked` until ticket 07's resolver. Waiting records have no 7-day limit or notice yet.
- Applying a record observes its clocks, so a peer 23 hours ahead moves this device's clock 23 hours ahead. That is how the HLC works; the 24-hour park limits it.
- `apply` has no caller outside tests until the transport (ticket 09). Device names come from the `Devices` map, which pairing fills (ticket 10). Until then a receipt says "From another device".
- "This device's clock is wrong" on the sending device needs the sender to learn of the parking. Only "A device's clock is wrong" has data now (`sync_status.skew`).

### 2026-12-04, independent review of 4144508

Fixed (High), with tests:

- **Automatic status history lost repeated changes, on a Mac with sync off too.** `create_automatic` leaves an existing live row alone, so two different changes with the same id wrote one row. The out-of-force id only used the last passed `end_date`, which is empty (or an old year's date) when a policy went to Trash. So a customer who lost coverage twice through Trash, or once through Trash after an older policy ended, got no second "inactive" row. The in-force id only used the first `effective_date`, so a policy restored from Trash (same dates) left no second "client" row. Before ticket 05 both wrote a row. The fix is in `customers::transition_day`, and it still uses synced data only. Out of force, the key adds the sorted `deleted_batch` ids of the customer's trashed ever-active policies. In force, it adds the count of live automatic "inactive" rows. Tests: `a_customer_who_loses_coverage_twice_through_trash_gets_two_history_rows`, `a_policy_restored_from_trash_shows_the_customer_becoming_a_client_again` (both on a plain vault with sync off, and both failed before the fix), and `two_devices_agree_on_history_through_delete_and_restore_of_a_policy` (two replicas, one row per change on each, `assert_same`). The time-zone and two-device ending tests still pass.

Open (Medium):

- The status of a device that misses a state can differ from another device's and never converge. If B receives a policy's create and its trash in one apply, B never sees the customer in force. B keeps "lead" while A shows "inactive", and the synced history shows client and inactive. This is the same kind of gap the build comment describes for dates, but it comes from how records are grouped into applies, not from dates. Possible fix: seed a never-evaluated customer from the latest synced automatic history row. Note that a simple "adopt the latest row" breaks the 10-hour time-zone case.
- In-force key: when a device whose status is still "lead" receives A's client and inactive rows together while its own date is still in force (time zones plus offline), it writes a second "client" row (a duplicate, nothing lost). This is rare.
- `last_batch`/`last_label` are overwritten by a remote apply even while the row is still dirty with a local unsent change (`triggers::stamp`, `last_batch = excluded.last_batch`). After a save conflict, B sends its own edit under A's batch id and label. A then gets "From iPhone: <A's label>" receipts inside A's own batch id, so the attribution is wrong. Undo of that batch on A returns `NotFound` instead of `Conflict`. Keep the local batch while `sync_row.dirty = 1`.
- Fake cloud `push`: if the server copy of a conflict is parked (`ahead` or `waiting`), the replica re-sends its own row over it. The cloud then loses the other device's newer value until that device edits the row again. The parked copy still applies locally later. Ticket 09 should not overwrite a server copy it could not merge.
- Any non-constraint SQLite error in `write_group` (for example `SQLITE_MISMATCH` on a bad key type), or `Damaged` from a bad local clock, aborts the whole apply. The token is not advanced, so one bad record blocks sync until it is fixed. Park such records with their own reason instead.

Open (Low):

- A re-fetched record that is still parked is parked again as a duplicate row (`park` with no id). There is no dedupe by (table, row id, clocks).
- Policy-ending ids `(policy, "ended", end)` still collide if an ended policy is made active again with the same past end date and ends again.
- An out-of-force change with no passed end and no Trash (an `effective_date` moved into the future) still gets an empty date part.
- Checked and fine: per-register LWW and `(HLC, device)` tie-break; idempotent re-apply; version bump for stale forms; skew parking before any clock is observed; tombstone vs create for settings and protected values in both orders; FK deferral and record-by-record fallback; no `unwrap` on fetched data; nothing logged; the `PARKING` migration only adds tables.

Results after the fix: `cargo test` 568 passed, 0 failed, 5 ignored (3 new). `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` are clean, `bun run check` has 0 errors and `bun test scripts` has 89 passing. OCR delegate review: 1 reviewable file (`records/customers.rs`) reviewed, `merge_tests.rs` excluded by default path, no open findings.
