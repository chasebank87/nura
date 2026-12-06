# The fill plan and the user's decisions

Status: ready-for-agent
Blocked by: 01, 02, 04
Spec: ../spec.md ("Fields", "Commands", "The plan", "Two rows for one customer", "fill::problem", "Edge cases")

## Goal

Nura works out, per customer, which blanks the paper fills, which values differ, and what needs the user, and it keeps the user's answers so apply can tell when something changed.

## Scope

In `src-tauri/src/scan/fill.rs` and `scan/commands.rs`:

- `FILLABLE`: zip, address, phone, email, birth_date, member_id, join_date, current_coverage, notes. `county_fips` is derived only. `name` can only be a tapped difference.
- `blank(value: &Value) -> bool`: `Null`, or a string that is empty after trim.
- `same(field, now, paper) -> bool` per the spec's table.
- `plan(db) -> Plan` with `Summary`, `Entry`, `Fill`, `Diff`, `Candidate`, `Conflict` as in the spec. It uses `records::all` for people and reads, `classify` from ticket 02, `zip_in_address` and `county_for` from ticket 04, and the live customer rows. Values with open marks become `Kind::Check` fills. A matched customer with no fill is `Kind::Nothing`. Lines in `scan_line` with state `unread` and no decision count in `skipped.unread_lines`.
- Two people on one customer merge into one entry. Agreeing values fill. Disagreeing ones become a `Conflict`.
- `review(db) -> Plan` (the command `scan_fill_review`): `follow_undo`, then refresh decisions as the spec lists (auto matches approved with `how = 'auto'`, confirmed ones recomputed, version changes and trashed targets reopened), then `plan`.
- `decide(db, id, target, state, use)` (the command `scan_fill_decide`): confirm a question (`how = 'confirmed'`, current version), skip, reopen, or set tapped differences. The server computes `fields` = fillable blanks with a value and no open mark, plus `use`. Refuse `use` fields that aren't listed differences or conflicts, and targets that weren't candidates.
- `problem(db, record, records) -> Option<AppError>` as in the spec.
- Register both commands. Add them to `sync/coverage.rs` (they write device-only tables, so `run.any`/`run.ok` as for `scan_decide`).
- `api.ts`: `Plan` types, `scan.fillReview()`, `scan.fillDecide(id, target, state, use)`.

## Acceptance criteria

- Customer Ruth Alvarez has no ZIP. The paper row "ALVAREZ, RUTH, 04/12/1958, (555) 555-0142, 12 Elm St, Mason OH 45040" gives one Ready entry with fills `zip 45040` (from the address) and `county_fips 39165` (from the ZIP), and a phone difference when her phone differs.
- A customer who has every field the paper shows is `Nothing`.
- A zip of "N/A" in Nura is a difference, never a fill.
- A paper ZIP with low confidence is a `Check` fill. After `scan_settle` it is Ready on the next `review`.
- `scan_edit` to "" on a fill takes that field out.
- After `scan_fill_decide(..., use: ["phone"])`, `fields` holds the phone, and the plan shows the difference as used.
- Changing the customer (`customers::save`) after review makes the next `review` show the entry as Changed and not approved. A tap (`decide` approved) approves it again with the new version.
- Trashing the customer makes the next `review` show Gone, and `decide` approved with that target fails.
- Two rows for one customer with the same phone and different ZIPs: phone fills, ZIP is a conflict, and choosing one row's ZIP approves it.
- `review` run twice in a row changes nothing the second time.
- No plan field contains a Medicare ID, SSN or match tag.

## Tests

- Unit tests for `blank` and `same` (every row of the spec's table).
- Bench tests in `scan/tests.rs`, each with invented customers and a drawn `table_page`:
  - `fill_plan_fills_blanks_and_lists_differences`
  - `fill_plan_takes_the_zip_from_the_address_and_the_county_from_the_zip`
  - `fill_asks_again_when_a_customer_changed_or_went_to_trash`
  - `fill_merges_two_rows_for_one_customer`
  - `fill_checks_and_clears_marked_values`
  - `fill_review_is_idempotent`
- `sync::coverage` passes with the two new commands.
