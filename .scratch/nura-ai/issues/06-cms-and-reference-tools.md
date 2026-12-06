# CMS plan data tools and the enrollment calendar

Status: needs-triage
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
