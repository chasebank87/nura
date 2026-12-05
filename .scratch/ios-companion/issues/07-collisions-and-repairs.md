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

## Comments

### 2026-12-04, agent: built

What I built:

- `records::trash::UNIQUE` lists the schema's partial unique indexes as rules (table, kind, columns, condition): type names, the four pair tables, the primary `event_policy`, `policy_residual (policy_id, from_month)` and the open-task rule. `trash::rival` finds the live row that takes a key. `trash::collision` (restore) now uses the same rules, and it still names every kind it reports. Restore's results are unchanged, and `restore_still_refuses_a_duplicate_and_names_it` checks that.
- `sync::repair::make_room` is the one resolver. `apply::merge` calls it before it writes a record whose row would be live, for an insert or an update. For each rule the row would break, the row made first (lower `created_at` clock, then the id) keeps a type name, a pair, a residual month or an open task. For the primary flag, the later `is_primary` clock wins. A local rival that loses is repaired at once as an ordinary local write. If the incoming row loses, the apply writes the losing value instead of the record's value (Trash, or `is_primary = 0`). `sync::restamp` then gives that register a new clock from this device and marks the row dirty, so the decision reaches the other devices.
- Rows that lose go to Trash in a batch every device works out the same way (`repair::batch_of`, a uuid v5), labelled "Repaired by sync". Notices: `type_merged` (`other` is the type that kept the name), `duplicate`, `residual_duplicate` (`other` is `policy/<id>`, naming the policy) and `folder_to_root`.
- Type names: a new migration `sync::REPAIRS` adds `sync_redirect (tbl, from_id, to_id)` (device-only, `IF NOT EXISTS`). Before each applied batch commits, `follow_redirects` moves every activity, plan and interest that names a losing type to the winner, in Trash or not. That includes rows that arrive in a later apply. A moved interest that now duplicates another goes through `make_room`. Chains of losers resolve to the last winner.
- Folder cycles: when a batch touched a folder, `folder_cycles` finds each cycle and moves the folder whose `parent_id` clock is newest to the top level.
- Orphans: foreign keys were already deferred during apply. A record parked as waiting now gets a `waiting` notice, which goes away when the parent arrives. At the start of each apply, records that waited 7 days are dropped, each with a `dropped` notice (`Applied.dropped` counts them). A record that was parked as `ahead` and then waits starts its 7 days when it starts to wait.
- Order inside one applied batch before commit: records merge, then redirects, then folder cycles, then children follow a trashed owner (ticket 06), then foreign keys are checked at commit.

Decisions:

- The resolver runs before the write, not after a failed one. SQLite checks unique indexes per statement and can't defer them, so a write that breaks one has to be avoided, not caught.
- A tie on the deciding clock, which can only happen when it is missing, falls back to comparing ids, so every device decides the same way.
- An `event_attendee` duplicate goes to Trash, as the spec's pair rule says. Restore keeps its own rule for this case (the restored seat loses its customer).
- No notice for a lost primary flag. The spec asks for none, and the link stays.
- `scripts/app.test.ts` reads the kinds `collision` can report from the Rust source. Its pattern now also matches `Without(..., "kind")` on one line, so it still checks every kind.

Test evidence (`cargo test`: 592 passed, 0 failed, 5 ignored; 13 new, in `sync::repair_tests`). Every two-device test checks `PRAGMA foreign_key_check`, checks that no uniqueness rule is broken among live rows (`rules_hold`), and runs `assert_same`:

- `two_devices_that_each_make_a_webinar_type_offline_end_with_one_used_by_both_activities` (both send orders; "Webinar" and "webinar", NOCASE). One live type on both, both activities use it, the loser is in Trash, and both devices show the `type_merged` notice.
- `an_activity_that_arrives_later_with_the_losing_type_moves_to_the_winner`.
- `two_devices_that_move_two_folders_into_each_other_end_with_the_same_tree_and_no_cycle` (both orders; the expected folder is the one with the newest `parent_id` clock), and `a_three_folder_cycle_is_cut_once`.
- `the_later_of_two_equal_interests_goes_to_trash`, `the_later_of_two_residuals_for_one_month_goes_to_trash_with_a_notice_naming_the_policy`, `the_later_of_two_equal_open_tasks_goes_to_trash` and `the_later_of_two_equal_document_links_goes_to_trash`. Each runs both orders and works out the expected loser from the `created_at` clocks.
- `the_later_primary_flag_keeps_the_primary_event_of_a_policy`.
- `an_orphan_waits_seven_days_with_a_notice_and_is_then_dropped` (still parked at 6 days, dropped at 8) and `a_late_parent_unparks_its_orphan_and_clears_the_notice`.
- `restore_still_refuses_a_duplicate_and_names_it` and `the_repairs_migration_is_additive_and_idempotent_on_a_vault_from_the_previous_schema`.
- As a check of the checks, I turned the resolver and the folder rule off: 9 of the 13 tests failed. The ones that still passed are the orphan, restore and migration tests, which don't use the resolver.
- Write timing (`capture_keeps_writes_fast` rounds, thread CPU time, best of 3, three runs each, ticket 06's commit and this one taking turns). 06: sync off 57.0-58.7 ms and 68.7-70.2 ms, sync on 74.1-76.5 ms and 79.5-81.6 ms. 07: sync off 56.9-58.3 ms and 69.3-69.9 ms, sync on 73.4-76.0 ms and 79.4-81.3 ms. The local write path isn't touched. The resolver only runs during an apply.
- `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, `bun run check` (0 errors) and `bun test scripts` (89 pass) are clean.

Left open:

- The convergence proptest with three replicas and a lossy cloud is ticket 08. These tests use two replicas and both send orders.
- `document_version.file UNIQUE` has no rule. Two versions can't share a file name unless the same encrypted file is added twice, so it is left to parking.
- A record parked for a reason other than a missing parent (a CHECK from a newer build, for example) also counts as waiting and is dropped after 7 days.
- Restoring a type that lost its name is refused by the index, as before. Restore has no friendly error for type names.
- Notices still have no "seen" state (ticket 12).

OCR delegate review (workspace): 7 reviewable files reviewed (`records/mod.rs`, `records/trash.rs`, `sync/apply.rs`, `sync/classes.rs`, `sync/mod.rs`, `sync/repair.rs`, `vault/db.rs`). `repair_tests.rs`, `scripts/app.test.ts` and two other tickets' notes were excluded by default. No Medium or higher findings.
