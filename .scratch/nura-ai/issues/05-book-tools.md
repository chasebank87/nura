# Book tools and the Rust turning-65 port

Status: needs-triage
Blocked by: 03, 04, 06
Phase: 0 and 1
Spec: `spec.md` §7, §7.1; `tools.md` §7

## Goal

The §7.1 book tools run in Rust on their own projections, return the §7 envelope with wire types only, and never list people. Tools that select people return a set handle and a count cell.

## Scope

- One registry in `src-tauri/src/ai/tools/mod.rs`. Each entry has a closed JSON Schema 2020-12 input and output, `readOnlyHint` and `openWorldHint`, its phase, its dependencies and its MCP flag (yes, counts only, no).
- Validation failures return a fixed error code, never the bad input. Every tool runs under `app::read`.
- Every number is a `Cell` with an `f_` id. Every source is a `src_` id. Warnings use the closed code enum.
- `src-tauri/src/ai/tools/book.rs`, phase 0:
  - `book_overview` `{period?}`: the logic of `figures::overview` (`records/reports/figures.rs:102`) rebuilt as a projection. Commission and residual only when the synced setting `ai.commission` (R3) is on.
  - `book_breakdown`: measure, 0 to 2 dims, up to 2 filters, period. `in: s_` is phase 1, in ticket 22. Logic of `figures::mix` (`figures.rs:184`), plus new SQL for county, state, ZIP3, age band and SNP type. Returns cells, `total`, `unknown` and a `ch_`.
  - `book_trend` (`figures.rs:154`), `funnel` (`reports/funnel.rs:92`), `retention` (`figures.rs:271`, `money.rs:240`), all with `Period` inputs.
  - `turning_65` `{months_ahead: 1..12, by?: county | state}`: counts per birthday month and an `s_`, from the Monday weekly snapshot (ticket 03).
  - `renewal_exposure` `{plan_year}` on `matching::match_plan`, `cms::same_plan` (`cms.rs:378`) and `landscape_changes`. Says "not found in next year's CMS data" until ticket 17 adds the crosswalk.
  - `attention_summary`: the counts `today::get` (`records/today.rs:58`) shows, built on the same projection as `find(task)` and never on `today::get` rows, with an `s_` where it selects people, from the Monday weekly snapshot. Its exact unlinked counts go into the ledger paired with the linked totals (ticket 03).
  - `event_performance` with `e_` handles and `attended`, `prospects`, `policies`, `cost_per_policy` as cells. A venue used only by events of kind `meeting` needs 11 attendees before its cells release (`tools.md` §7.4).
  - `book_areas`: states and counties with at least 11 in-force clients.
- `book_breakdown` takes `by?: Dim[0..2]` (total only when left out) and `period?` (default: the last completed month), per `tools.md` §7.1.
- The phase 1 record tools (`find`, `describe`, `rows`, `show`), `figure_set` and `figure_math` are ticket 22. `app_status` is ticket 23.
- Release config from the synced setting `ai.release_config`, `restricted` by default. In `restricted`, geography is state and ZIP3 only, and off tools return the fixed code `off_in_restricted_config` with the same shape every time. In `full`, the `tools.md` behaviour applies.
- Rust port of `src/lib/today/birthdays.ts:14,28,40`. 29 February counts on 1 March in non-leap years.
- A differential test: changing only private data (catalog plans, report labels, excluded ids) leaves every tool's output byte-identical.

## Acceptance criteria

- Each tool has a test against a synthetic book that checks its cells against hand-counted values.
- No output holds a `p_`.
- `book_breakdown` with no `by` returns only the total cell, through the complement and ledger rules.
- Red-team case 4 (with ticket 22): `find(person, snp_type: D-SNP)` returns a count cell and an `s_` only.
- `turning_65` matches `birthdays.ts` on the same 200 synthetic birth dates, including 29 February 1962 in 2027.
- With `ai.commission` off, commission and residual are absent from every output.
- `event_performance` by `Venue` sends `{"lt": 11}` for a venue used only by meetings with 10 attendees.
- In the restricted config, `County` is rejected.

## Test notes

- Synthetic vault built in tests. Compare the age port with `birthdays.ts` through a `bun test` that writes expected output to a fixture.

## Notes

- Files: `src-tauri/src/ai/tools/{mod.rs,book.rs}`, a shared age module, `src-tauri/src/records/reports/*`, `src-tauri/src/records/today.rs`.
- `enrollment_calendar` is listed in §7.1 but built in ticket 06 with `compliance.rs`.

## Comments
