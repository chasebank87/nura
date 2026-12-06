# Book tools and the Rust turning-65 port

Status: resolved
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

### 2026-12-05

Built the phase 0 book tools in `src-tauri/src/ai/tools/book.rs`: `book_overview`, `book_breakdown`, `book_trend`, `funnel`, `retention`, `turning_65`, `renewal_exposure`, `attention_summary`, `event_performance` and `book_areas`. They read the conversation's pinned Monday copy, never the live tables or the reports' figures, and every number goes through `agg::release` with an `f_` handle. Tools that select people return an `s_` and a count. Each result also gets one `ch_` with the exact figures for the local chart.

- `ai/age.rs` ports `birthdays.ts` (`nextBirthday`, `birthdays`, `turning65`). `scripts/birthdays.test.ts` writes `src-tauri/tests/ai-fixtures/birthdays.json` from 200 synthetic birth dates on six days, and the Rust tests check the port against it, including 29 February 1962 in 2027.
- `ai/project.rs`: book projections (customers, policies, residuals, plans, plan types, events, attendees, outcomes, event links, tasks, status steps), all in the Monday copy. A projection can name `local` columns read only on the device: ids, `*_id` links and the short list in `ON_DEVICE`, each with its reason. They stay `Local` in the egress map.
- `ai/egress.rs`: `status_history.old_status` and `new_status` are Dimension and `entered_at` is a month, for the funnel.
- `ai/wire.rs`, `ai/agg.rs`: `Dim::Quarter`, `Dim::Event`, `Dim::Venue` and `Dim::Weekday`, so event groups release as one breakdown and secondary suppression covers them.
- `ai/tools/mod.rs`: the ten tools in the registry with their MCP flags, `Config` (`ai.release_config`, restricted by default; `ai.commission`, on unless `0`), the refusal codes `off_in_restricted_config`, `commission_off` and the release policy's own, and envelope warnings.

Tests in `ai/tools/book/tests.rs` on a synthetic book of 88 people, hand counted in the file's header: `book_overview_matches_the_hand_counts`, `book_breakdown_by_plan_category_and_snp_type`, `book_breakdown_with_no_by_returns_only_the_total`, `the_ledger_hides_a_total_that_differs_from_a_released_neighbour_by_a_small_group`, `red_team_4_a_d_snp_filter_returns_a_count_and_nothing_about_anyone`, `book_trend_counts_policies_in_force_each_month`, `funnel_counts_who_entered_and_who_became_a_client`, `retention_keeps_what_was_in_force_at_both_ends`, `turning_65_counts_by_birthday_month_and_gives_a_set`, `turning_65_selects_the_people_birthdays_ts_lists`, `renewal_exposure_says_not_found_until_the_crosswalk`, `attention_summary_counts_what_today_shows_and_pairs_the_unlinked_counts`, `event_performance_hides_a_venue_used_only_by_meetings_with_10_people`, `book_areas_lists_states_and_in_the_full_config_counties`, `the_restricted_config_rejects_county_with_one_code`, `no_output_holds_a_person_handle_or_a_vault_value`, `with_the_commission_switch_off_no_output_has_money`, `changing_only_private_data_leaves_every_output_byte_identical`, `bad_book_input_gets_a_fixed_code_and_nothing_it_sent`, `a_conversation_with_a_person_rejects_area_and_age_breakdowns`, `a_conversation_whose_copy_is_gone_is_stale`, `every_book_tool_is_covered_here`. Also `ai::age` tests, a projection test for device-only columns and the registry's MCP flags.

Readings and deviations:

- Every book tool reads the Monday copy, including event and plan counts that could use the day copy. One copy keeps a result's figures from one cut.
- The ledger key has no period part, so the period goes in the key's scope (`book@<period>`). Two figures over different periods with the same predicates count as neighbours.
- The base population for the small-base rule is the whole book when a call has no filter, and the people the filters keep otherwise. Without an `in:` set (ticket 22) there is nothing smaller.
- The default period is the last month completed on the day of the call, read on the Monday copy.
- `book_breakdown` measures are `customers`, `policies` (with `standing`) and `commission`. Policy dimensions don't fit `customers`. A carrier is a `by` only; a filter can't name one. `book_trend` measures are `started`, `ended`, `in_force`, `commission` and `residual`.
- `retention` leaves out the medians from `policy_history`; `attention_summary` leaves out `soa_needs_review` and `no_contact_180`. Both need projections this ticket doesn't add.
- `event_performance` groups by event, kind, venue or weekday. Day part, rating and attendee role wait for `event.start_time` and a role dimension. A meeting, or a venue used only by meetings, needs 11 attendees before its cells release. Cost and other money figures follow `ai.commission`.
- `renewal_exposure` looks for the same CMS id in next year's data and is `unavailable` until that year is loaded.
- Red-team case 4 with `find` is ticket 22. Here a D-SNP filter on `book_breakdown` returns only a total and a chart.
- Agent-own counts paired with a linked total can come back hidden by the complement rule, which compares people. That hides more than the ledger alone would.

2026-12-06, phase 0 review fixes:
- `event_performance`: a group, the unknown row or the total that holds a meeting needs 11 attendees, like a meeting's own row. Weekday groups follow the same rule. Venue groups still follow §7.4, which covers only venues used by meetings alone.
- Not changed then (fixed below, 2026-12-06): the `unknown_county` and `missing_birth_date` warnings counted the whole book outside the ledger.
- `ai.commission` turns money on only when unset or `"1"`. Any other value turns it off.

2026-12-06, the gaps warning:
- `unknown_county` and `missing_birth_date` now count the people the breakdown counts and go through the ledger (`agg::warning`). The predicates are the call's filters and terms plus the gap as an `unknown=` term on the area axes in `by` (`unknown=state`, `unknown=county`, `unknown=state+county`) or `unknown=age_band`. On a breakdown of people that is the key of the breakdown's own unknown cell, so the warning gets the same cell back. A warning also hides when a cell already decided under the same predicates, snapshot and scope was hidden. A breakdown of policies or money hides its unknown cell under another unit, and without this rule the people count would show what secondary suppression hid there.
- `turning_65`'s `missing_birth_date` still counts the whole book, because a missing birth date keeps a person out of every month. It now goes through the ledger as `customers` with `unknown=age_band`.
- The commission warnings on `event_performance` still use `agg::warn`, because no released cell holds their counts.
- Test: `the_unknown_county_warning_never_shows_an_unknown_cell_that_secondary_suppression_hid`.
