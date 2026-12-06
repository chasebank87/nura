# CMS plan data tools and the enrollment calendar

Status: resolved
Blocked by: 02
Phase: 0
Spec: `spec.md` §7.2, §11.3, §4.7 rule 4; `tools.md` §8

## Goal

The model can answer questions about public Medicare plan data for any county, with every figure tied to its CMS source and contract year. These tools take no customer input and never touch the agent's catalog.

## Scope

- `src-tauri/src/ai/tools/cms.rs`, in the registry from ticket 05, with closed schemas, phase and MCP flags.
- CMS-only projections. No calls to `compare::list` or `compare::grid`. Copy the logic without the catalog join or `catalog_id`.
- `plans_in_area` `{county_fips | z_, year, filters?, figure_filters?, columns?, sort?, limit ≤ 50}`: the logic of `compare::list` (`cms/compare.rs:427`). A `z_` from the user's text resolves locally through `counties::candidates`, and is refused while `has_person` is set. Each plan has a `src_` source. Returns total, hidden_snp, types and carriers (`tools.md` §8).
- `plan_details` for 1 to 4 plan IDs: the logic of `compare::grid` (`compare.rs:626`), with the lowest value marked.
- `star_ratings` from `cms_figure` `stars_*` (`cms/figures.rs:712-730`), with "too new", "not enough data" and the low-performing flag. Ticket 17 adds measure-level data.
- `market_summary` `{county_fips | state, year, by: plan_type | carrier | snp_type}`: new SQL on `cms_plan` and `cms_figure`.
- `landscape_changes`: a year-over-year diff, pattern from `download::losses` (`download.rs:310`). `unavailable` when either year isn't loaded.
- `market_stats`: schema now, `unavailable` until ticket 17.
- `plan_search` `{text ≤ 60, year, county_fips?}`: a CMS-only projection of `cms::find` (`records/cms.rs:346`) without the catalog join.
- `plan_service_area` `{plan_id, year}`: counties and a count from `cms_area` (`records/plans.rs:253-271`).
- `geo_lookup` `{z_ | county_name, state?}` or `{state}` alone, on `counties.rs:135`, `:151` and `compare::county_text` (`compare.rs:311`).
- `data_freshness` on `matching::dataset` (`matching.rs:38`) and `cms_datasets` (`matching.rs:177`), with the download state and pending release reviews as `cr_` handles (`tools.md` §8). It never sends the list of loaded states; that renders as `⟦app.cms.states⟧`.
- `rank_plans` is phase 2, in ticket 25.
- `src-tauri/src/ai/compliance.rs` with the enrollment calendar constants and CFR citations, and `enrollment_calendar`:
  - AEP October 15 to December 7;
  - marketing for next year starts October 1 (422.2263(a));
  - MA OEP January 1 to March 31, and the new-enrollee OEP (42 CFR 422.62(a)(3)(ii));
  - Initial Enrollment Period of 7 months around the eligibility month. The eligibility month is the 65th birthday month, or the month before when the birthday is on the 1st;
  - what the agent may do in each window, including the Scope of Appointment rule in §11.3.
- `oep_guard` itself is ticket 15. This ticket only adds the calendar it reads.
- All CMS strings leave as `RefText`. Every number is a `Cell` with an `f_` id.

## Acceptance criteria

- A differential test: adding catalog plans and changing their names leaves `plans_in_area` and `plan_details` output byte-identical.
- `plans_in_area` for a fixture county returns at most 50 plans, each with a contract year and a `cms_landscape` source.
- Golden question 17: in a fixture with similar plans in other counties, each premium's `f_` points at the right plan, county and year.
- A CMS plan name holding an instruction comes out as untrusted `RefText` capped at 120 characters (red-team case 11).
- `landscape_changes` on two fixture years reports one added plan, one removed plan, one carrier leaving and one premium change.
- `landscape_changes` with a missing year returns `unavailable`.
- `plans_in_area` with a `z_` works in a conversation with no person and returns the fixed refusal once `has_person` is set. A request never holds the ZIP digits.
- `plan_search` output is byte-identical before and after adding a catalog plan with the same name.
- `plan_service_area` for a fixture plan lists its counties and their count.
- `enrollment_calendar` for 2026-12-05 returns the current and next windows, each with a citation.
- The eligibility month for a 1 March birthday is February.
- Golden question 10 data: AEP dates, the October 1 marketing start and the Scope of Appointment rule are present.

## Test notes

- Use the existing CMS fixtures from `records/cms` tests, plus a second-year fixture for the diff.

## Notes

- Files: `src-tauri/src/ai/tools/cms.rs`, `src-tauri/src/ai/compliance.rs`, `src-tauri/src/records/cms/*`, `src-tauri/src/records/counties.rs`.
- 42 CFR 422.62: https://www.ecfr.gov/current/title-42/chapter-IV/subchapter-B/part-422/subpart-B/section-422.62
- Marketing changes: https://www.cms.gov/files/document/changes-medicare-advantage-organization-medicare-drug-plan-sponsors-marketing-guidelines.pdf
- Confirm each remaining citation (AEP, IEP) on eCFR before adding it. §11.3 leaves them to this ticket.

## Comments

### 2026-12-05: built

What was built:
- `src-tauri/src/ai/tools/mod.rs`: the tool registry. Ticket 05 is blocked by this ticket, so the registry starts here. Each `Tool` has a name, phase, `read_only` and `open_world` hints, an MCP flag (`yes`, `counts_only`, `no`), the tools it builds on, closed input and output schemas and a `run` function. `call` runs a tool by name. Bad arguments, an unknown tool and a handle of another conversation get a fixed code (`invalid_input`, `unknown_tool`, `unknown_handle`, `has_person_blocks_filter`) and nothing the call sent. `Ctx` holds the batch, the conversation's handle map and flags, the call id and the day. It mints the `f_` for every number (`Num { id, value: Cell }`) and one `src_` per source, and builds the envelope.
- `src-tauri/src/ai/tools/schema.rs`: builders for closed JSON Schemas, including the §7 envelope.
- `src-tauri/src/ai/tools/cms.rs`: `plans_in_area`, `plan_details`, `star_ratings`, `market_summary`, `landscape_changes`, `market_stats` (schema now, always `unavailable`), `plan_search`, `plan_service_area`, `geo_lookup` and `data_freshness`. They read `cms_plan`, `cms_area`, `cms_plan_detail`, `cms_figure` and `cms_dataset` through new Reference projections, never the catalog. The figure, filter, sort and lowest-value logic of `compare::list` and `compare::grid` is copied without `catalog_id`. Every CMS string is `RefText`, and every number is a public `Cell` with an `f_` whose entity names the plan, the county when there is one, and the figure, and whose period is the plan year.
- `src-tauri/src/ai/compliance.rs`: the enrollment calendar and `enrollment_calendar`. AEP, the October 1 marketing start and the MA OEP as dated windows, the IEP and the new-enrollee OEP as windows tied to a person, what the agent may do in each, and the Scope of Appointment, TPMO disclaimer, unsolicited contact and OEP outreach rules. Citations, checked against the regulation text (Cornell LII copy of the CFR, since eCFR refuses scripted reads): AEP 42 CFR 422.62(a)(2)(iii); MA OEP 422.62(a)(3)(i); new-enrollee OEP 422.62(a)(3)(ii); marketing start 422.2263(a); IEP 42 CFR 407.14(a)(1); Scope of Appointment 422.2264(c)(3)(i); unsolicited contact 422.2264(a). The 12-month validity and the end of the 48-hour wait cite the CMS marketing changes notice. `eligibility_month` and `iep` give the months for a birth date.
- `src-tauri/src/ai/project.rs`: `CMS_AREAS`, `CMS_DETAILS`, `CMS_FIGURES` and `CMS_DATASETS`, and `read_where` and `distinct`, which test equality on projected columns only.
- `src-tauri/src/ai/agg.rs`: `public()`, the maker of a `Cell` for public data, and units for plans, counties, stars, percents and months.
- `src-tauri/src/ai/handles.rs`: `mint_as` is visible inside `src/ai/`, so a test context can draw codes in order.
- `src-tauri/src/ai/wire.rs`: the wire field tests read `src/ai/` folders too and treat `Num<…>` like `Cell<…>`.
- `src-tauri/src/records/counties.rs`: `of_state` and `named`. `src-tauri/src/records/cms/download.rs`: `checks`, the download state with every kept review and without the states. `src-tauri/src/records/cms/fixture.rs`: invented CMS rows for tests outside `records`.

Tests:
- `ai::tools::cms::tests::{plans_in_area_returns_at_most_50_each_with_a_year_and_a_cms_source, plans_in_area_filters_sorts_and_hides_special_needs_plans, catalog_plans_and_their_names_leave_plans_in_area_and_plan_details_byte_identical, plan_search_is_byte_identical_after_a_catalog_plan_with_the_same_name, golden_17_each_premium_figure_points_at_its_plan_county_and_year, red_team_11_an_injected_plan_name_goes_out_as_untrusted_text_of_120_characters, landscape_changes_reports_an_added_and_removed_plan_a_carrier_leaving_and_a_premium_change, landscape_changes_with_a_year_not_loaded_is_unavailable, a_typed_zip_works_without_a_person_and_is_refused_once_there_is_one, plan_service_area_lists_counties_and_their_count, plan_details_marks_the_lowest_cost_and_names_every_figure_source, star_ratings_say_too_new_and_flag_three_low_years, market_summary_gives_min_median_and_zero_premium_counts_per_group, geo_lookup_finds_counties_by_name_and_lists_a_state, market_stats_is_unavailable_until_its_data_arrives, data_freshness_lists_the_years_and_pending_reviews_but_never_the_states}`. Every call there also checks its output against the tool's output schema, and that the input schema and the parser agree.
- `ai::tools::tests::{every_tool_has_closed_schemas_and_its_hints, bad_input_gets_a_fixed_code_and_nothing_it_sent, golden_10_the_calendar_has_the_aep_the_october_1_start_and_the_scope_of_appointment_rule}`.
- `ai::compliance::tests::{the_eligibility_month_for_a_1_march_birthday_is_february, the_calendar_on_5_december_2026_is_in_the_aep_with_the_ma_oep_next, every_citation_has_a_link}`.
- `ai::project::tests::a_filtered_read_tests_only_projected_columns`.
- Whole lib suite: 830 passed, 8 ignored, 1 failed: `sync::tests::capture_keeps_writes_fast`, a timing test that passes alone and that this ticket doesn't touch. Clippy and fmt are clean. No frontend changes.

Deviations and readings:
- The registry is in this ticket, because ticket 05 waits on it. Ticket 05 adds the book tools to `TOOLS`.
- A tool takes a `Batch`, not `app::read`, because its figure and source handles are rows. The agent loop (ticket 12) runs it inside the batch that stores the result.
- The `z_` argument is named `zip`. A ZIP in one county gives that county's plans. A ZIP in several gives the candidate counties and no plans, so the user picks. The digits never leave.
- CMS figures are public, so their cells skip k and the ledger (`agg::public`). Plan counts are public too.
- Money goes in dollars, percents in percent and ratings in stars, each with its unit on the `f_`.
- `Note` is closed: the five codes in `tools.md` §8 plus the codes the importer and `compare` already write. Anything else goes as `other`.
- `low_performing` is `yes` when the Part C or Part D summary rating is under 3 stars in this year and the two before, `no` when each part has a year at 3 stars or more, and `unknown` otherwise, such as when an earlier year isn't loaded. Measure-level data stays for ticket 17.
- `data_freshness` sends months since import, `old`, plan, county and missing-figure counts per year, and the download's months of last check and success, failure and pending reviews as `cr_` with their lost plans, counties and figures. `affected_policies` from `tools.md` §8 is left out: a kept review stores loss counts, not the lost plan ids, so it can't be joined to policies here. It is a book count, so it belongs with ticket 05's release rules. The news and market cache ages come with ticket 17.
- `plan_service_area` lists states served in every county as `whole_states` and lists the other counties one by one.
- `geo_lookup` by name matches the normalized county name, in one state or all.
- Each list has at most 50 plans with a count cell for the full number.


2026-12-06, phase 0 review fixes:
- `plans_in_area` refuses an `is` filter whose value isn't one of yes, no, none or not_covered, and an empty `plan_type` or `carrier`.
- `max` and `min` compare dollar amounts and stars. Both keep a plan whose value is a coinsurance percent, as they keep an unknown value, because a percent can't be compared with a dollar limit.
- `lost_figures` uses a new `Unit::Figures`. The `plan_service_area` count leaves out county codes the county list doesn't know, so it matches the listed counties and states.
- Skipped: number coercion (JSON numbers are finite, and a huge limit only keeps every plan), the 422.62 citation (needs a legal check), and `data_freshness` reading whole rows to count them.
