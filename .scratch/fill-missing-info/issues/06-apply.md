# Fill N customers in one undoable batch

Status: ready-for-agent
Blocked by: 05
Spec: ../spec.md ("Apply", "Sync and history", "Undo")

## Goal

One tap writes every approved fill as one batch that syncs, shows in each customer's history, and undoes as one.

## Scope

- `accept::fill(db, store, choice, kept) -> Result<Outcome>` in `src-tauri/src/scan/accept.rs`, next to `accept::accept`, sharing `seen`, `keep`, `forget` and `totals`:
  - Require a fill scan.
  - Run `fill::problem` on every approved lead. Reopen those with a problem and return `reopened` without writing.
  - Count distinct targets. A count different from `expected` is `Conflict`.
  - `Batch::begin(db, "Fill in missing info")`. One `customers::save_in(&batch, Some(target), patch, Some(version), None)` per customer, with the union of its records' fields, the ZIP from the address where that was the source, and the derived county.
  - Mark records `updated` with the batch id, record `seen` hashes, keep pages and `forget` when finishing.
- `commands::fill_apply(shared, epoch, expected, choice)` mirrors `commands::finish` (Turn, LongWork, keep before the lock check, `check(epoch)`), then `reminders::sync` and `sync::worker::poke()`.
- Command `scan_fill_apply(expected, keep, finish) -> Outcome`, registered, and listed in `sync/coverage.rs` with `run.write` so the test checks that `zip`, `county_fips` and the other written columns are stamped.
- `api.ts`: `scan.fillApply(expected, keep, finish)`. `explainScan` for the `expected` conflict ("The list changed. Look at it again.").

## Acceptance criteria

- Applying three Ready customers writes exactly the planned fields. Every other column of those customers is as before, apart from `version`, `updated_at` and the `review` flags of the filled fields. Customers that weren't filled don't change at all.
- The `change` rows of the batch have label "Fill in missing info". `records::timeline::timeline` for a filled customer has an entry "Fill in missing info" with "Changed ZIP, County".
- `records::undo` of the receipt restores every customer, and the scan's records go back to approved (`follow_undo`). Applying again works.
- A customer changed between review and apply: the outcome has `reopened: 1`, no receipt, and no customer changed.
- A customer trashed between review and apply: the same.
- `expected` off by one: `Conflict`, nothing written.
- A lock (epoch change) before the write: `Locked`, nothing written, the scan intact.
- With sync on in the coverage fixture, every written customer column has a newer clock in a dirty row.
- Finishing with keep makes one document per page, with protected numbers covered, as `scan_finish` does.

## Tests

- `scan::tests::fill_applies_in_one_batch_and_undoes`: extends the pattern of `updates_change_only_chosen_values_and_twins_need_a_choice` for fill mode. Invented customers imported without ZIPs, a drawn printed list with addresses that end in ZIPs, review, apply, check rows, history, undo, apply again.
- `scan::tests::fill_apply_asks_again_after_a_change`: change one customer and trash another between review and apply.
- `scan::tests::fill_apply_refuses_a_stale_count`.
- `scan::tests::fill_apply_stops_at_a_lock`: bump `shared.epoch` before apply.
- `sync::coverage` passes with `scan_fill_apply` under `run.write`.
