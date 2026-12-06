# The release policy for aggregates

Status: needs-triage
Blocked by: 02, 04
Phase: 0
Spec: `spec.md` §4.3, §7.1, §12.2; `tools.md` §5.3, §7.4

## Goal

One module decides which book figures the model may see. It uses completed periods, hides small groups, blocks recovery by subtraction within a conversation, and keeps exact figures for the local chart.

## Scope

- `src-tauri/src/ai/agg.rs` with `agg::release()`, the only maker of `Cell<T>`. Tools, the digest and MCP all call it.
- Snapshots (spec §4.3, `tools.md` §5.3 item 10). Person-linked counts read a snapshot taken at the start of the week (Monday, local time); unlinked and app-state kinds read a start-of-day snapshot. Completed periods within the last 36 months come through the `Period` enum. Day windows on person-linked kinds are withheld.
- Pinned snapshots (spec §4.3). A snapshot is an as-of point. The first book tool in a conversation records `week_cut` (Monday 00:00 local, person-linked kinds) and `day_cut` (the conversation's start-of-day, unlinked and app-state kinds) on `ai_conversation`, with the pinning device's sync watermark. `snapshot_id` names the pair and pins it for every call, on every device.
- Snapshot copies. At each Monday cut and each start of day, every device writes the aggregate projections into the device-only table `ai_snapshot` with its watermark. Tools read the copy for the pinned cut. A missing copy, or one whose watermark is behind the pinned one, gives `stale`. A cell already in the ledger is answered from the ledger. Monday copies are kept 8 weeks, day copies 7 days. A conversation whose copy is gone gets `stale` with the usual shape, and the UI offers a new conversation.
- k = 11 on distinct people. A count, sum, median or rate with 1 to 10 distinct people behind it becomes `{"lt": 11}`. Zero stays zero. Policy, task and activity measures count the people behind the cell, not rows.
- Complement rule. For each parent (the same query with one filter or dimension dropped), suppress the cell if parent minus cell is 1 to 10.
- Secondary suppression. In a row or column with a total and exactly one suppressed cell, suppress the next-smallest cell. Money sums use the count cells' membership.
- Rates. Release a ratio or percentage only when numerator and denominator are both 0 or at least 11.
- Unknowns, totals and warnings are `Cell`s. Missing or ambiguous county and missing birth date appear as an `unknown` cell.
- Shape limits: at most 2 dimensions per breakdown; up to 2 predicates in a `find` lineage give a released count, 3 or 4 give withheld. Bins and filters from closed sets. No free-form WHERE.
- Small base. A breakdown whose base population (the `in:` set plus its filters) is under 11 serializes every cell, zeros included, as `{"lt": 11}`. `release()` takes the base as an input; ticket 22 computes it for scopes and handle filters.
- `person_scoped` and `withheld` inputs. A release over a set marked either way returns `suppressed` with the same shape and work as a release that ran. Ticket 22 sets the flags.
- Agent-own pairs. An exact count with no customer link enters the ledger under its key, paired with the key that has the `linked: none` term removed, so a released total minus the agent-own count can't leave 1 to 10 (`tools.md` §5.3 item 13).
- Scoped filters and one-record counts (`tools.md` §5.3 items 11 and 14) are decided in ticket 22. This module gives them the withheld result and the `none | 1 | 2_5 | over_5` bucket.
- Release ledger. Read and write `ai_release` (table from ticket 04). The key is the tool, measure, relation path, scope, figure part, unit, snapshot id and canonical predicate list. Suppress a new cell that shares all but one key part with a released cell and differs from it by 1 to 10. The digest keeps its own ledger per week.
- Row presence. A suppressed group still appears as `{"lt": 11}`. A set handle's shape is the same for empty, small and large sets; only `count` differs.
- Fixed bins: age bands under 65, 65-69, 70-74, 75-79, 80-84, 85-89, 90+; months; quarters.
- ZIP3 from a bundled population table built from the latest decennial Census ZCTA populations (data.census.gov), checked against the HHS de-identification guidance. A ZIP3 area with 20,000 people or fewer goes as `000`.
- SNP with age band is rejected with a fixed error code.
- Person mode. While `ai_conversation.has_person` is set, reject `County`, `Zip3`, `AgeBand`, `SnpType`, `Interest(LTC)` and sensitive document categories with the fixed code `has_person_blocks_filter` (`tools.md` §7.4). `Interest(LTC)` with `AgeBand` or `County` is rejected always.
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
- a person-mode conversation rejects `County`, `Zip3`, `AgeBand`, `SnpType` and `Interest(LTC)` with `has_person_blocks_filter`;
- a breakdown over a base of 10 sends every cell as `{"lt": 11}`, including zero cells, and a base of 11 releases normally;
- a release over a `person_scoped` input and one over a `withheld` input give byte-identical `suppressed` envelopes;
- two keys that differ only in snapshot id don't count as neighbours in the ledger, and two that differ only in one predicate do;
- with 14 released overdue tasks, an exact unlinked count of 9 is withheld, and in the other order the total is withheld.

A forward-looking count asked on Wednesday and again on Sunday of the same week returns the same cell, even after a birth date changes in between. The snapshot moves on the next Monday.

Pinned snapshots: a conversation started on Sunday and continued on Tuesday, on a second device, reads the same `snapshot_id` for every call. A new conversation on Tuesday reads the new week's snapshot.

Snapshot copies: a second device whose `ai_snapshot` copy for the pinned cut has an older watermark returns `stale`. A cell already in the ledger returns the ledger's value on both devices. A conversation whose Monday copy is older than 8 weeks gets `stale` with the usual result shape, and the UI offers a new conversation.

Sequence tests: red-team case 15, county X and then county X without 65-69, must suppress the second count through the ledger. Add at least one more two-step sequence where each reply passes alone and the ledger catches the pair.

## Test notes

- Synthetic fixture vaults built in tests, with counts placed at each boundary.

## Notes

- Files: `src-tauri/src/ai/agg.rs`, a ZIP3 data file under `src-tauri/`, its loader.
- References: https://www.hhs.gov/hipaa/for-professionals/special-topics/de-identification/index.html, https://resdac.org/articles/cms-cell-size-suppression-policy, https://www.ecfr.gov/current/title-45/subtitle-A/subchapter-C/part-164/subpart-E/section-164.514

## Comments
