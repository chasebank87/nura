# Fill mode on the scan session

Status: ready-for-agent
Spec: ../spec.md ("Data model", "Commands")

## Goal

A scan knows whether it adds customers or fills missing info, and each mode's deciding commands refuse the other mode.

## Scope

- New migration `scan::FILL` in `src-tauri/src/scan/mod.rs`, appended to `MIGRATIONS` in `src-tauri/src/vault/db.rs`:
  ```sql
  ALTER TABLE scan ADD COLUMN mode TEXT NOT NULL DEFAULT 'add' CHECK (mode IN ('add', 'fill'));
  ALTER TABLE scan_page ADD COLUMN tags TEXT;
  ALTER TABLE scan_record ADD COLUMN how TEXT CHECK (how IN ('auto', 'confirmed'));
  ```
- `scan::start(db, confirmed, mode)` takes `Mode::{Add, Fill}`. A scan in the other mode gives `AppError::Conflict`. The same mode is a no-op, as today.
- `scan_start(confirmed, mode: Option<String>)`. A missing mode is "add". An unknown one is `Invalid { field: "mode", reason: NotAllowed }`.
- `scan::mode(db) -> Result<Mode>` helper. `commands::Status` gains `mode`.
- Guards: `records::decide`, `records::approve_clear` and `accept::accept` refuse a fill scan with `Invalid { field: "mode", reason: NotAllowed }`.
- `src/lib/scan/api.ts`: `Status.mode`, `scan.start(confirmed, mode)`, and `explainScan` text for `field === "mode"` ("This scan is for another job. Finish or discard it first.") and for the start conflict.
- `sync/coverage.rs`: call `scan_start` with `Some("fill")` once after the add-mode run discards its scan, and confirm `scan_status` reports it.
- The tables stay device-only in `sync/classes.rs` (they are listed already). No synced column changes.

## Acceptance criteria

- A vault created before this migration opens, and its open scan reads as mode "add".
- `scan_start(true, "fill")` on a vault with no scan makes a fill scan. `scan_status` says `mode: "fill"`.
- `scan_start(true, "fill")` while an add scan exists fails with `conflict` and changes nothing. The reverse too.
- `scan_finish`, `scan_decide` and `scan_approve_clear` on a fill scan fail with `invalid`/`mode` and write nothing.
- `scan_discard` clears a fill scan, and a new add scan can start after it.

## Tests

- `scan::tests::fill_mode_is_one_scan_at_a_time` (Bench): start add, try fill (Conflict), discard, start fill, status says fill, try add (Conflict).
- `scan::tests::add_commands_refuse_a_fill_scan`: on a fill scan with one read page, `records::decide`, `approve_clear` and `finish` each return the mode error, and `customer` has no rows.
- Migration test in `vault/db.rs` style: open a fixture vault at the previous version with an open scan, migrate, `mode` is "add".
- `sync::coverage` passes with the new `scan_start` call.
- `cargo clippy --all-targets -D warnings`, `cargo fmt --check`, `bun run check`.
