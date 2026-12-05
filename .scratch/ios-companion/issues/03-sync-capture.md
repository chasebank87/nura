# Capture every synced write with triggers and HLC stamps

Status: ready-for-human
Milestone: M1

## Goal

Every change to a synced column records a newer HLC in the same transaction as the data, so no edit can be lost between commit and send.

## Scope

- A migration adds `sync_row (tbl, row_id, dirty, clocks, last_batch, last_label)` and `sync_meta (device_id, hlc_last)`.
- A Rust `Hlc` type (wall-clock ms, counter, device id) and a scalar function `nura_hlc()` registered on every connection in `vault/db.rs`.
- A sync class registry in Rust listing each table and column as sync, device-only or derived, matching the table in `spec.md`.
- Generated `AFTER INSERT`, `AFTER UPDATE` and `AFTER DELETE` triggers for each synced table that stamp only the columns that changed. Derived columns are skipped unless `status_pinned` is set.
- `Batch` exposes its id and label to the triggers (a TEMP single-row table set in `Batch::begin`).
- A remote-apply flag on the connection that makes the triggers record the remote clocks instead of new ones.

## Acceptance criteria

- A test runs every registered command (`build.rs:36-61` list) against a fixture vault and asserts that every changed synced column has a newer HLC in `sync_row`.
- Undo, a protected-value write, an allowance write, a `document_version` insert, a setting change and an FK `SET NULL` cascade each produce stamps.
- Killing the process after `Batch::commit` and before any further call leaves `sync_row.dirty = 1` for the changed rows after reopen.
- `nura_hlc()` never returns a value lower than the last one, even when the wall clock goes back.
- With sync off, writes are no slower than 10 percent in the existing benchmarks or a timed test of 1,000 updates.

## Notes

Files: `src-tauri/src/vault/db.rs` (MIGRATIONS at `:25-44`, connection setup at `:259-282`), `src-tauri/src/records/mod.rs` (`Batch` at `:74-163`), new `src-tauri/src/sync/{mod.rs,hlc.rs,classes.rs,triggers.rs}`.

Context: `app::write` has no transaction (`src-tauri/src/app.rs:131-143`), which is why stamping must happen in triggers.

## Comments

### 2026-12-04, agent: built (commit 237d017)

What I built:

- `src-tauri/src/sync/` with `mod.rs` (migration, `attach`, `enable`, batch context, `apply_remote`, `stamps`), `hlc.rs` (`Hlc`, `Clock`), `classes.rs` (sync class of every table and column) and `triggers.rs` (generated trigger SQL).
- A migration appended to `MIGRATIONS` that adds `sync_row (tbl, row_id, dirty, clocks, last_batch, last_label)` and `sync_meta (device_id, hlc_last, enabled)`. It only adds, uses `IF NOT EXISTS` and `INSERT OR IGNORE`, and running it twice changes nothing.
- `nura_hlc()`, `nura_hlc_last()` and `nura_stamp(name, changed, ...)` registered on every connection after migration (`db::create`, `db::open`/`open_copy`, `db::memory`).
- `Batch::begin` writes its id and label to the temp `sync_ctx` row. `Batch::commit` clears it, and a rollback clears it too.
- `build.rs` also writes the command names to `OUT_DIR/commands.rs` for the coverage test.

Decisions:

- **TEMP triggers, made per connection, and only while sync is on.** A trigger in `main` can't read a TEMP table, and the ticket asks for a TEMP batch table. TEMP triggers can read it. They also mean a vault with sync off has no triggers at all. `sync::enable` turns sync on, makes the triggers and stamps every existing row as dirty (the first upload). Nothing in the app calls it yet, so Mac users see no change.
- **`nura_stamp` ticks the clock once per row write.** It takes `(clock name, changed)` pairs and returns a JSON object with only the changed columns, so one write gets one HLC and no subquery can evaluate it twice. `nura_hlc()` is the plain single-stamp function, which the ticket names. Triggers persist `hlc_last` in `sync_meta` in the same transaction, so the clock survives a restart.
- **HLC text form:** 32 lowercase hex digits (12 for ms, 4 for the counter, 16 for the device id), so comparing the text compares `(HLC, device_id)`. A full counter moves on to the next millisecond.
- **Clock names:** each column has its own clock, apart from `deleted_at` and `deleted_batch`, which share one `trash` clock (spec: one trash register). A hard delete stamps `_purged`. `version` and `draft.at` are device-only.
- **Derived columns** (`customer.status`, `had_in_force`, `was_client`) are stamped only while `status_pinned = 1`, and are all stamped when the pin is set.
- **Row filters:** `setting` syncs only `theme`, `show_nura`, `celebrations`, `motion`, `cards` and `reminders`. `draft` syncs only `pins:v1` and `views:*` (owner decision 5). `protected` rows are named `customer_id/field`. `document_version` has no update trigger (insert only).
- **Remote apply:** `apply_remote` sets the row and its remote clocks in `sync_ctx`. The trigger writes those clocks and leaves `dirty` alone for that row. Cascades it causes are stamped as local writes. It refuses clocks that don't parse and tables that don't sync.
- Removed my first-draft `disable`: turning sync back on would not re-stamp rows changed while it was off. Turning sync off is a later ticket's question.
- `mod sync` has `#[cfg_attr(not(test), allow(dead_code))]` because enable, remote apply and the readers have no caller until M2.

Test evidence (`cargo test`: 536 passed, 0 failed, 4 ignored; 19 of the passing tests are new):

- `sync::coverage::every_command_stamps_every_synced_column_it_changes` runs every registered command against a fixture vault with sync on. That covers 183 of 212 commands, including a real scan read and `scan_finish`, backups, undo, merge, Trash restore and purge, and lock/unlock. The other 29 are in `NOT_RUN` with a reason each: native panels, Touch ID, pasteboard, network, scanner hardware, and the three whole-database swaps. Where one of them writes, the test calls the same function instead (`settings::save`, `settings::prefs`). After each command it diffs every synced row and asserts that each changed synced column has a newer clock in a dirty `sync_row`. The test fails if a command is neither run nor listed. As a check of the check, I removed the `task` and `protected` triggers and the test reported each missed column.
- `sync::tests::protected_values_allowance_documents_settings_and_cascades_are_stamped`, `undo_stamps_what_it_puts_back`: undo, protected value, allowance, `document_version` insert, setting, synced and device-only drafts, FK `SET NULL` and `CASCADE`.
- `sync::tests::a_batch_committed_just_before_a_crash_stays_dirty`: a child test process commits a batch and calls `abort()`. After reopening, the row is dirty with its clocks.
- `sync::hlc::tests::the_clock_never_goes_back_when_the_wall_clock_does` and `sync::tests::nura_hlc_never_goes_back_even_after_reopening_with_a_later_clock_saved` (stored clock an hour ahead of the wall clock).
- `sync::tests::the_migration_is_additive_and_idempotent_on_a_vault_from_the_previous_schema`: a file vault at the previous schema opens, keeps its data, takes a snapshot, and has sync off with no triggers.
- Also: `sync_is_off_until_enabled_and_off_means_no_triggers_and_no_stamps`, `an_update_stamps_only_the_changed_columns_with_the_batch`, `a_failed_batch_leaves_no_stamp`, `derived_status_columns_sync_only_while_pinned`, `remote_apply_records_the_remote_clocks_and_stays_clean`, `capture_keeps_writes_fast`, three `classes` tests (every table and column has a class, matched against the real schema) and four `hlc` tests.
- Write timing, 1,000 customers added and then 1,000 edits, each its own batch, in-memory vault: before the change 54-60 ms and 67-74 ms. After, with sync off, 57-58 ms and 69-71 ms, within noise and under 10 percent. With sync on, 74 ms and 80 ms.
- `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, `bun run check` (0 errors) and `bun test scripts` (89 pass) are clean.

Left open:

- `restore_run`, `replaced_return` and `snapshot_restore` swap in a whole database, which no trigger sees. Re-stamping after a swap is the spec's "Backup and snapshot restore" step.
- A restored backup or a cloned vault carries the same `sync_meta.device_id`. The Keychain nonce check (spec, "Device identity") has to give it a new id.
- `Clock::observe` exists for receiving remote stamps, but `apply_remote` doesn't call it yet. Ticket 05 should, so later local stamps come after remote ones.
- On a vault that has the importer columns from early test builds (`customer.imported`, `source_id`), those columns aren't classed and don't sync. The triggers name only the registry's columns, so this does no harm.
