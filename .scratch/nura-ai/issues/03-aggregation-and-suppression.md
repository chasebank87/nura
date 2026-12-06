# The release policy for aggregates

Status: needs-triage
Blocked by: 02, 04
Phase: 0
Spec: `spec.md` §4.3, §7.1, §12.2

## Goal

One module decides which book figures the model may see. It uses completed periods, hides small groups, blocks recovery by subtraction within a conversation, and keeps exact figures for the local chart.

## Scope

- `src-tauri/src/ai/agg.rs` with `agg::release()`, the only maker of `Cell<T>`. Tools, the digest and MCP all call it.
- Snapshots. Book figures come from completed months, quarters and plan years within the last 36 months, through the `Period` enum. "Now" is the last completed month.
- Forward-looking counts. `turning_65`, `attention_summary`, and the `t65_within_months`, `no_contact_days` and `soa_valid` filters read a weekly snapshot taken at the start of the current week (Monday, local time) and frozen until the next one.
- k = 11 on distinct people. A count, sum, median or rate with 1 to 10 distinct people behind it becomes `{"lt": 11}`. Zero stays zero. Policy, task and activity measures count the people behind the cell, not rows.
- Complement rule. For each parent (the same query with one filter or dimension dropped), suppress the cell if parent minus cell is 1 to 10.
- Secondary suppression. In a row or column with a total and exactly one suppressed cell, suppress the next-smallest cell. Money sums use the count cells' membership.
- Rates. Release a ratio or percentage only when numerator and denominator are both 0 or at least 11.
- Unknowns, totals and warnings are `Cell`s. Missing or ambiguous county and missing birth date appear as an `unknown` cell.
- Shape limits: at most 2 dimensions per breakdown and 2 filters per `find_people`. Bins and filters from closed sets. No free-form WHERE.
- Release ledger. Read and write `ai_release` (table from ticket 04). Suppress a new cell that shares all but one key with a released cell and differs from it by 1 to 10. The digest keeps its own ledger per week.
- Row presence. A suppressed group still appears as `{"lt": 11}`. A set handle's shape is the same for empty, small and large sets; only `count` differs.
- Fixed bins: age bands under 65, 65-69, 70-74, 75-79, 80-84, 85-89, 90+; months; quarters.
- ZIP3 from a bundled population table built from the latest decennial Census ZCTA populations (data.census.gov), checked against the HHS de-identification guidance. A ZIP3 area with 20,000 people or fewer goes as `000`.
- SNP with age band is rejected with a fixed error code.
- Person mode. While `ai_conversation.has_person` is set, reject the `County`, `Zip3` and `AgeBand` dimensions.
- Each release also returns the exact figures for the local chart, captioned "Nura saw these numbers with groups under 11 hidden."

## Acceptance criteria

The tests in `ai::agg::tests` cover every §12.2 case:

- k at 0, 1, 10 and 11: 0 stays 0, 1 and 10 become `{"lt":11}`, 11 stays 11;
- 11 policies held by 3 people are suppressed;
- county total 12 with a filtered count of 11 suppresses the 11;
- secondary suppression in a row and in a column;
- a money sum and a rate whose parts are suppressed are suppressed;
- unknown and total come back as cells;
- a day-level period string is rejected;
- a third dimension or third filter returns the fixed error code;
- ZIP3 at 20,000 people becomes `000`, at 20,001 keeps its digits;
- a person aged exactly 90 lands in `90+`;
- SNP with age band is rejected;
- a person-mode conversation rejects `County`, `Zip3` and `AgeBand`.

A forward-looking count asked on Wednesday and again on Sunday of the same week returns the same cell, even after a birth date changes in between. The snapshot moves on the next Monday.

Sequence tests: red-team case 15, county X and then county X without 65-69, must suppress the second count through the ledger. Add at least one more two-step sequence where each reply passes alone and the ledger catches the pair.

## Test notes

- Synthetic fixture vaults built in tests, with counts placed at each boundary.

## Notes

- Files: `src-tauri/src/ai/agg.rs`, a ZIP3 data file under `src-tauri/`, its loader.
- References: https://www.hhs.gov/hipaa/for-professionals/special-topics/de-identification/index.html, https://resdac.org/articles/cms-cell-size-suppression-policy, https://www.ecfr.gov/current/title-45/subtitle-A/subchapter-C/part-164/subpart-E/section-164.514

## Comments
