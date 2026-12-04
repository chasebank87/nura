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
