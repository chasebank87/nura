# Book tools and the Rust turning-65 port

Status: needs-triage
Blocked by: 03, 04, 06
Phase: 0 and 1
Spec: `spec.md` §7, §7.1, §7.4

## Goal

The §7.1 book tools run in Rust on their own projections, return the §7 envelope with wire types only, and never list people. Tools that select people return a set handle and a count cell.

## Scope

- One registry in `src-tauri/src/ai/tools/mod.rs`. Each entry has a closed JSON Schema 2020-12 input and output, `readOnlyHint` and `openWorldHint`, its phase, its dependencies and its MCP flag (yes, counts only, no).
- Validation failures return a fixed error code, never the bad input. Every tool runs under `app::read`.
- Every number is a `Cell` with an `f_` id. Every source is a `src_` id. Warnings use the closed code enum.
- `src-tauri/src/ai/tools/book.rs`, phase 0:
  - `book_overview` `{period?}`: the logic of `figures::overview` (`figures.rs:102`) rebuilt as a projection. Commission and residual only when R3 allows.
  - `book_breakdown`: measure, 1 to 2 dims, up to 2 filters, period. Logic of `figures::mix` (`figures.rs:184`), plus new SQL for county, state, ZIP3, age band and SNP type. Returns cells, `total`, `unknown` and a `ch_`.
  - `book_trend` (`figures.rs:154`), `funnel` (`reports/funnel.rs:92`), `retention` (`figures.rs:271`, `money.rs:240`), all with `Period` inputs.
  - `turning_65` `{months_ahead: 1..12, by?: county | state}`: counts per birthday month and an `s_`, from the Monday weekly snapshot (ticket 03).
  - `renewal_exposure` `{plan_year}` on `matching::match_plan`, `cms::same_plan` (`cms.rs:378`) and `landscape_changes`. Says "not found in next year's CMS data" until ticket 17 adds the crosswalk.
  - `attention_summary`: counts from `today::get` (`today.rs:58`), never its rows, with an `s_` where it selects people, from the Monday weekly snapshot.
  - `event_performance` with `e_` handles and `attended`, `prospects`, `policies`, `cost_per_policy` as cells.
  - `book_areas`: states and counties with at least 11 in-force clients.
- Phase 1 tools, registered with phase 1 and off until then:
  - `find_people` with up to 2 filters from the §7.1 list, including `snp_type`. Applies the complement rule against each single-filter parent. Returns `{set: s_, count: Cell}`.
  - `person_brief` `{person: p_}` returning only the §7.1 buckets: status, distinct categories, distinct carriers, `in_force`, `last_contact`, `channels_allowed`, `do_not_contact`, `soa`. A SNP plan reports as "MA".
  - `show` `{ref: s_ | ch_ | plan_ids}`, read-only, no confirmation. The UI side is ticket 13.
- Release config from the synced setting `ai.release_config`, `restricted` by default. In `restricted`, `person_brief` is off and geography is state and ZIP3 only. In `full`, the §7.1 behaviour applies.
- Rust port of `src/lib/today/birthdays.ts:14,28,40`. 29 February counts on 1 March in non-leap years.
- A differential test: changing only private data (catalog plans, report labels, excluded ids) leaves every tool's output byte-identical.

## Acceptance criteria

- Each tool has a test against a synthetic book that checks its cells against hand-counted values.
- No output holds a `p_` except `person_brief` echoing its input.
- `person_brief` on a D-SNP policy returns category "MA" and none of: SNP type, plan names, age, turning-65 status, county, ZIP, dates, exact day counts.
- Red-team case 4: `find_people(snp_type: D-SNP)` returns a count cell and an `s_` only.
- A third filter on `find_people` returns the fixed error code.
- `turning_65` matches `birthdays.ts` on the same 200 synthetic birth dates, including 29 February 1962 in 2027.
- With the R3 switch off, commission and residual are absent from every output.
- In the restricted config, `person_brief` returns `unavailable` and `County` is rejected.

## Test notes

- Synthetic vault built in tests. Compare the age port with `birthdays.ts` through a `bun test` that writes expected output to a fixture.

## Notes

- Files: `src-tauri/src/ai/tools/{mod.rs,book.rs}`, a shared age module, `src-tauri/src/reports/*`, `src-tauri/src/today.rs`.
- `enrollment_calendar` is listed in §7.1 but built in ticket 06 with `compliance.rs`.

## Comments
