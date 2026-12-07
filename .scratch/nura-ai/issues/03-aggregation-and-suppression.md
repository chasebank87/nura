# The release policy for aggregates

Status: resolved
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

### 2026-12-05: built

What was built:
- `src-tauri/src/ai/agg.rs`, the release policy. `release()` takes an `Ask` (ledger key parts, `by`, `filters`, other `terms` such as a set's lineage or `linked=none`, the base, the `withheld`, `person_scoped` and `has_person` flags), the exact `Data` (cells, unknown, total, each with the distinct people behind it) and a `parent` function that counts the people behind a predicate list on the same snapshot. It applies the shape and combination rules, k = 11 on people, the rate rule, the complement rule against each parent, the ledger (exact-key answers and neighbour checks), secondary suppression on rows and columns, and the small-base rule. It returns the model's `Breakdown` and a local `Chart` with the exact figures and the caption. `count()` is a release with no dimensions and returns `Count` (a cell or `"withheld"`). `blank()` gives the same shape for `suppressed` and `stale`. Also `check_shape`, `check_period`, `bucket`, `warn`, `age_band`, `month_of`, `quarter_of` and `zip3`.
- The ledger. `Ledger::load` and `save` read and write `ai_release` per conversation or per digest week. A key is the tool, measure, path, scope, part, unit, snapshot id and canonical predicate list, stored as JSON. Each entry holds the cell the model got and, for a released cell, its exact value and people.
- Snapshots. `keep_copies` writes this device's week and day copies of the declared projections into `ai_snapshot` with `sync::last_clock` as the watermark. It keeps the first copy of a cut and prunes Monday copies older than 8 weeks and day copies older than 7 days. It runs at unlock on a device with the assistant on (`Vault::clean_up`) and inside `pin()`. `pin()` records `snapshot_id` (`w<monday>.d<day>`), `week_cut`, `day_cut` and the watermarks of the pinning device's copies on `ai_conversation`. `read()` returns the pinned copy, or `None` (stale) when it is missing or behind the pinned watermark.
- `src-tauri/src/ai/zip3.txt`: people per ZIP3, summed from 2020 Census DHC table P1 for every ZCTA5 (data.census.gov, DECENNIALDHC2020.P1). 18 areas have 20,000 people or fewer, and the header lists them.
- `src-tauri/src/ai/wire.rs`: `Cell::released` is `pub(super)`, and a new privacy test keeps it to `agg.rs`. `Dim` gains `Interest(Cat)` and `DocCategory(DocCat)`, with `DocCat::sensitive()`. `YearMonth`, `Year` and `Quarter` have read accessors.
- `src-tauri/src/records/assistant.rs`: the SQL for the ledger read, the pin and the snapshot copies.

Tests (`ai::agg::tests`):
- `k_keeps_0_and_11_and_hides_1_and_10`, `eleven_policies_held_by_three_people_are_hidden`, `a_county_total_of_12_hides_a_filtered_count_of_11`, `one_hidden_cell_in_a_row_hides_the_next_smallest`, `one_hidden_cell_in_a_row_or_a_column_of_a_grid_hides_another`, `money_and_rates_with_hidden_parts_are_hidden`, `unknown_and_total_come_back_as_cells`, `a_day_level_period_is_rejected_and_a_day_window_on_people_is_withheld`, `a_third_dimension_or_filter_gets_the_fixed_code`, `a_zip3_of_20000_people_goes_as_000_and_one_of_20001_keeps_its_digits`, `ages_fall_in_fixed_bands_and_90_is_90_plus`, `snp_with_age_band_is_rejected`, `a_person_conversation_rejects_filters_that_could_point_at_them`, `a_base_of_10_hides_every_cell_and_a_base_of_11_releases`, `person_scoped_and_withheld_inputs_give_the_same_suppressed_envelope`, `keys_that_differ_only_in_snapshot_are_not_neighbours_but_one_predicate_is`, `an_overdue_total_and_an_exact_unlinked_count_are_never_both_released`, `red_team_15_county_x_then_county_x_without_65_to_69_is_caught_by_the_ledger`, `a_released_subgroup_then_its_whole_group_is_caught_by_the_ledger`, `a_set_count_has_one_shape_for_any_size_and_one_record_counts_are_buckets`, `every_release_keeps_the_exact_figures_for_the_chart`.
- On synthetic vaults: `a_forward_count_on_wednesday_and_sunday_reads_the_monday_copy`, `a_conversation_from_sunday_reads_its_snapshot_on_tuesday_on_a_second_device`, `a_second_device_whose_copy_is_behind_the_pin_is_stale`, `a_cell_in_the_ledger_comes_back_the_same_on_both_devices`, `a_conversation_whose_monday_copy_is_gone_is_stale`.
- `privacy::only_the_release_policy_makes_a_cell`.

Deviations and readings:
- Neighbours. The tool doesn't count as a key part, because `tools.md` §5.3 item 4 has counts from every tool difference against each other. Predicate lists differ by one when one list is the other plus one predicate. Swapping one value for another (county X for county Y) is not a subtraction, so it isn't a neighbour. A neighbour is suppressed when the people differ by 1 to 10, or, for count units, when the values do.
- Agent-own pairs use the general neighbour rule. An unlinked count has 0 people, so k passes it, and its key is the total's key plus `linked=none`. A count the ledger hides comes back as `"withheld"`, as item 13 says. A breakdown cell the ledger hides comes back as `{"lt": 11}`.
- The complement rule counts people, so it skips true zeros (no value, no people).
- Secondary suppression treats every row and column of a two-dimension breakdown as having a total, since a one-dimension breakdown could release it. The next-smallest cell is the released, non-zero cell with the fewest people.
- `Interest` as a `by` dimension contains the LTC group, so it is rejected with `AgeBand` or `County` and in person mode. The same goes for `DocCategory` as a `by` dimension in person mode.
- `withheld` and `person_scoped` results, day windows on person-linked kinds and 3 or 4 predicates all give `suppressed`. They do the same work, write nothing to the ledger and keep the exact chart. Their shape is `{"cells": [], "total": {"lt": 11}, "unknown": ...}`, so they don't list which groups exist.
- One watermark column holds both cuts' watermarks as JSON (`{"week", "day"}`), taken from the pinning device's copies rather than its current clock, so the pinning device is never stale against itself. A cut keeps its first copy on each device, so a device whose copy predates the pin stays stale for that conversation. The user then starts a new conversation (UI in ticket 13).
- The day copy holds no projections yet, because no unlinked read is declared. Ticket 05 adds them to `Link::reads`.
- `check_period` accepts the current month and up to 12 months ahead as forward periods, and plan years from 3 back to 1 ahead. Tools call it; `release()` does not.
- The ZIP3 table comes from 2020 data. The 17 areas in the HHS guidance came from the 2000 census. In 2020, 063, 790, 830, 831 and 890 are over 20,000, and 202, 204, 205, 369, 753 and 772 are new to the list.
- Residual: two devices that pin one conversation before syncing could merge `snapshot_id` from one and the watermark from the other, since fields merge one by one.
- Copies stay on a device after the assistant is turned off. They are pruned only while it is on.

### 2026-12-05: review fixes

- The combination rules now run over the flattened list: the call's `by` and filters plus `Ask.terms`, such as an `in:` set's lineage. A term is `name=value` with a `Dim` name. In person mode a lineage term on county, ZIP3, age band, SNP type, LTC interest, a sensitive document category, `zip`, `t65_in` or `birthday_within` gets `has_person_blocks_filter`. SNP with age band and LTC with age band or county are rejected across terms too.
- Secondary suppression on a one-dimension breakdown: when a row has one hidden cell and no other cell can hide (the rest are zero or answered by the ledger), the total is hidden instead, since it would equal the hidden cell plus known values.
- Left open: a hidden cell in a two-dimension grid whose row is otherwise zero has nothing to hide in the same release; the row total from a later one-dimension breakdown could give it away. Ledger rows that fail to parse are skipped on load. The watermark is one HLC, not a per-device vector. Snapshot copies keep county, birth date and status rows of later trashed customers until they are pruned.

2026-12-06, phase 0 review fixes:
- Two-dimension grids: when a grid line has one hidden cell and nothing else to hide, its total goes into the ledger as held. A later one-dimension breakdown by the same tool answers it hidden, and another tool's figure with the same predicates clashes with it.
- `Ledger::load` fails with `Storage` on a row that doesn't parse, instead of skipping it.
- The watermark is now a per-device vector, `sync::seen_clocks`: the newest clock from each device over the synced rows' clocks and tombstones. A copy is stale when it is behind on any device the pin names. A watermark from an earlier build counts as stale.
- Snapshot copies: purging a record drops every copy that holds its id (`trash::forget_row`), and an unlock with both the assistant and the weekly insights off drops every copy. Copies still keep a record that is only in Trash, since Trash can be undone.
