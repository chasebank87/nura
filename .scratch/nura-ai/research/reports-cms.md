# Nura AI spec: existing analytics and CMS plan data that AI tools can reuse

Paths below are relative to `/Users/chase/.t3/worktrees/nura/nura-ai-spec-a1e923a0580aa7ea`. No web sources were fetched. The cms.gov URLs come from the code and docs. I did not check them live.

## 0. Constraint to put in the spec first

- `src-tauri/src/privacy.rs` contains tests that fail the build if network code appears outside `swift/shared/CmsDownload.swift` or names a host other than `www.cms.gov`:
  - `NETWORK_FILE` is at :44 and `CMS_HOST` at :48.
  - `nothing_connects_but_the_cms_download_and_sync` is at :124.
  - `only_the_download_reaches_the_swift_request` is at :140.
  - `no_http_or_tls_crate_is_in_the_tree` is at :236.
  - `a_macos_build_has_no_http_or_tls_client` is at :263.
  - `page_loads_nothing_remote` is at :278.
- An OpenRouter client therefore needs an explicit, reviewed change to these tests: a second allowed network file and the `openrouter.ai` host. The spec has to say this outright.
- The existing CMS download is the model to copy, with these properties:
  - Rust builds and checks every path.
  - Swift only performs the request.
  - Customer values cannot reach the request (`records/cms/download.rs:1-6`).
  - The feature is opt-in (`docs/cms-data.md` "Download from cms.gov").

## 1. CMS plan data

### Tables

All CMS tables are keyed by `(plan_year, contract, plan, segment)`. Columns:

| Table | Defined at | Columns |
|---|---|---|
| `cms_dataset` | `src-tauri/src/records/schema.sql:67`, extended at `cms/files.rs:698-700` | `plan_year` (PK), `source`, `release`, `imported_at`, plus `origin` (`csv`/`file`/`download`), `files` (JSON: name, size, Last-Modified), `pbp` (bool) |
| `cms_plan` | `schema.sql:68-71` | `name`, `carrier` (Landscape "Organization Marketing Name"), `kind` (`advantage`/`drug`), `premium` (cents; taken from figure `premium_total`, `files.rs:651-656`) |
| `cms_area` | `schema.sql:72-75` | `county_fips` (5 digits). PDP "All Counties" expands to every county in the state (`counties.rs:111-113`) |
| `cms_plan_detail` | `cms/files.rs:687-691` | `plan_type` (CMS text, e.g. `HMO`, `Local PPO`), `snp_type`, `parent` (Parent Organization Name), `drugs` (bool), `pbp` (whether PBP rows were present) |
| `cms_figure` | `cms/files.rs:692-697` | `figure` key, `kind` (`amount`, `amount_range`, `percent`, `percent_range`, `yes`, `no`, `none`, `not_covered`, `stars`, `unknown`; `cms/figures.rs:18-47`), `low`, `high` (cents, hundredths of a percent, or tenths of a star), `per`, `days`, `note`, `source_file`, `source_columns` |

### Figure keys

All are listed in `FIGURES` at `cms/figures.rs:452`.

**From the Landscape CSV:**

- `premium_total` (:454) uses "Monthly Consolidated Premium (Part C + D)" with fallbacks in `landscape.rs:81`.
- `premium_c` (:469)
- `premium_d` (:478)
- `moop_in` (:515) uses "In-Network Maximum Out-of-Pocket (MOOP) Amount".
- `part_d_deductible` (:618)
- `drugs` (:609) uses "Part D Coverage Indicator".
- Star ratings:
  - `stars_overall` (:712) uses "Overall Star Rating".
  - `stars_c` (:721) uses "Part C Summary Star Rating".
  - `stars_d` (:730) uses "Part D Summary Star Rating".
  - Star parsing is at `landscape.rs:52`. "Plan Too New To Be Measured" is stored as unknown with note `too_new`. "Not Enough Data Available" is stored as unknown with note `not_enough_data`. "Not Applicable" is stored as `none` (`landscape.rs:314-316`).

**From the PBP benefits files:**

| Figure | Line | PBP file |
|---|---|---|
| `part_b_reduction` | :487 | `pbp_Section_D` |
| `deductible` | :496 | `pbp_Section_D` |
| `moop_combined` | :524 | `pbp_Section_D` |
| `moop_out` | :539 | `pbp_Section_D` |
| `copay_pcp`, `copay_specialist` | :548, :557 | `pbp_b7_health_prof` |
| `copay_emergency`, `copay_urgent` | :566, :575 | `pbp_b4_emerg_urgent` |
| `hospital_stay` | :584 | `pbp_b1a_inpat_hosp` |
| `drug_deductible` | :627 | `pbp_mrx` |
| `tier_1`–`tier_5` | :635-639 | `pbp_mrx_tier`, via `tier_figure` :743 |
| `dental_max` | :641 | `pbp_b16_dental` |
| `eyewear` | :658 | `pbp_b17_eye_exams_wear` |
| `hearing_aids` | :674 | `pbp_b18_hearing_exams_aids` |
| `otc` | :689 | `pbp_b13_other_services` |
| `fitness` | :703 | `pbp_b14_preventive` |

The comparison grid groups the figures at `cms/compare.rs:26-105`.

### Landscape columns read

These are defined at `cms/landscape.rs:19-34`:

- Contract Year
- State Territory Abbreviation
- County Name
- Contract ID / Plan ID / Segment ID
- Plan Name
- Organization Marketing Name
- Parent Organization Name
- Plan Type
- SNP Type
- Contract Category Type

The full CY2027 header is at `landscape.rs:281`. It also contains columns the importer does not store, such as MA Region, PDP Region, LIS fields and enrollment capacity.

### Exclusions on import

Per `docs/cms-data.md` "Plans left out", the importer drops:
- contracts starting with `E`
- plan IDs of 800 or more
- plans PBP marks as employer-only (`pbp_a_eghp_yn`, `files.rs:32`)

It also drops territories (`counties.rs:49-50`). SNPs are kept and labeled.

### Ways data gets in

All three ways replace one plan year in a single transaction:

1. **Picked CMS zips or folders.** `files::read` (`cms/files.rs:297`) reads them, and `files::store` (:624) writes them. The Landscape file is `CY<year>_Landscape_<release>.zip` and the PBP file is `pbp-benefits-<year>.zip`.
2. **Nura's CSV layout.** `cms::import` (`cms.rs:312`) reads `plans.csv`, `areas.csv` and `regions.csv`. This route gives name, carrier and premium only, with no figures or stars.
3. **Opt-in download** (`cms/download.rs`). Base is `https://www.cms.gov`:
   - `https://www.cms.gov/medicare/coverage/prescription-drug-coverage` (`LANDSCAPE_PAGE`, :37)
   - `https://www.cms.gov/data-research/statistics-trends-and-reports/medicare-advantagepart-d-contract-and-enrollment-data/benefits-data/pbp-benefits-<year>` (`PBP_PAGE`, :39)
   - The zips those pages link under `/files/zip/` (:40): `cy<year>-landscape-<release>.zip` (newest release wins, `landscape_link` :235) and `pbp-benefits-<year>.zip` (`pbp_link` :249).
   - Each zip gets a HEAD request; if its size and Last-Modified match what is stored, nothing is re-downloaded (`same` :281).
   - Checks run weekly and on "Check now".

### Years available

- Whatever years are in `cms_dataset`. They are listed with plan and county counts by `matching.rs:177` (`cms_datasets`).
- The download fetches the current year, and from September 1 also the next year (`download.rs:258`).
- `matching::dataset` (`matching.rs:38`) returns the import date, origin and a flag for data more than 12 months old.
- On iOS, plan data is limited to the states where customers live plus states the user adds (`files.rs:62-63`; `download::customer_states` `download.rs:417`, which aggregates two-digit state codes from `county_fips` or from the ZIP's candidate counties).

### Existing CMS query functions

| Function | Location | What it does |
|---|---|---|
| `cms::find(db, year, customer?, text)` | `cms.rs:346` | Text search on name, carrier or ID. Optional customer-county filter. Limit 300. |
| `compare::list(db, year, customer?, county?, &Filters)` | `cms/compare.rs:427` | Plans sold in a county. `Filters` (:236): `plan_type`, `drugs`, `carrier`, `max_premium`, `max_moop`, `min_stars`, `show_snp`, sort by premium, MOOP or stars. Returns `Listing` (:280) with `total`, `hidden_snp`, `types`, `carriers`, and per plan premium, MOOP and stars as a `Cell` with source. |
| `compare::grid(db, year, &[Id])` | `compare.rs:626` | Up to 4 plans (`MOST` :21), every figure, lowest marked (:591). |
| `compare::offered` | `compare.rs:794` | CMS plans in the customer's county that are not yet in the catalog. |
| `compare::county_text(fips)` | `compare.rs:311` | Formats a county as "Hamilton County, OH". |
| `cms::compare(db, year, id)` | `cms.rs:409` | Compares a CMS plan with the catalog plan (name, carrier, premium). Not year over year. |
| `matching::for_customer` / `match_plan` | `matching.rs:128` | Whether each catalog plan is sold in the customer's county (`available`, `not_available`, `no_area`). |

## 2. Year-over-year comparison: what exists

- **No CMS plan-to-plan year-over-year comparison exists.** Nothing diffs `cms_plan`, `cms_figure` or `cms_area` between `plan_year` N and N+1.
- **Closest piece:** `download::losses` (`download.rs:310`). It compares a new release against the stored release of the same year, counting plans, counties and known figures that would be lost and whether PBP would be lost. That is release over release, not year over year. Its SQL patterns (:319-339) are a template for a `landscape_changes` diff.
- **Catalog carry-forward:** `plans::copy_candidates(db, from, to)` (`plans.rs:273`) runs `matching::match_plan` for the next year and tags each catalog plan as present, absent or unknown in next year's CMS data. That is a partial "is my plan still offered" signal.
- **Plan retirement:** `plans::affected(db, plan)` (`plans.rs:356`) lists the customers affected when a plan retires. It returns names and `do_not_contact`, which is personal data and must never go to the LLM.
- **Report periods:** `reports/figures.rs:89` `earlier()` compares the same days one year earlier. The result is a `Change` struct (`reports/mod.rs:115`) on the overview figures in_force, run_rate, commission and residual.

## 3. Report figures and aggregates already computed

**Entry point:** `reports::run(db, &Request{report, from, to, group, status}, today)` at `reports/mod.rs:369`. The Tauri command is `report_run` (:394).
- The period is validated at :72: no start date in the future, at most 60 months (`MAX_MONTHS` :22).
- Each `Figure` (`mod.rs:126`) has `key`, `label`, `formula`, `how`, `value` (None means not available), `unit` (`count`, `cents`, or `days` in tenths), `percent` in tenths, `change`, and `left_out` with reasons.
- It also has `ids`, `amounts`, `base` and `estimated`: internal customer, policy and event IDs plus per-record amounts. An AI tool wrapper must strip these.

| Report | Function | Figures |
|---|---|---|
| Overview (book summary) | `reports/figures.rs:102` | `in_force`, `run_rate` (monthly residual), `commission`, `residual`, `pending`, `pipeline`, and `customers:{lead,prospect,client,inactive}` counts. In-force and run-rate get a change against one year earlier. |
| Trends | `figures.rs:154` | Per month: started, ended, in_force, commission, residual |
| Mix (by carrier, plan type or plan) | `figures.rs:184` | `GroupBy` is `PlanType`, `Carrier` or `Plan` (`mod.rs:37`). `Standing` is `InForce`, `Pending`, `Active`, `Cancelled` or `Ended` (`mod.rs:45`). Gives counts and shares of the chosen set. The Plan group label is "plan_name, carrier, year". |
| Funnel | `reports/funnel.rs:92` | Per status: `entered:{status}`, `became:{status}` (share that later became Client), `direct` (Lead to Client with no Prospect step), and `median:{status}` days to Client (`median` :82). Uses `status_history` only. |
| Retention / lapses | `figures.rs:271` | `policy_retention` and `customer_retention`: in force on the first day versus the day after the period ends. Undated records are left out with a count. |
| Events | `figures.rs:335` | `event_cost`, `event_policies`, `event_commission`, `event_residual`, `event_ratio`. Labels include event names. |

**Underlying totals** in `records/money.rs`:
- `load` (:282) builds `Policy` (:25), which carries no customer fields.
- `Policy::in_force(day)` is at :43 and `started` at :59.
- Total functions: `in_force` (:179), `run_rate` (:191), `commission` (:196), `residual` (:211), `started` (:227), `ended` (:240), `pipeline` (:256).

**Gaps (none of these exists):**
- **By-county aggregate.** Not in reports or anywhere else. County appears only as an export column (`reports/export.rs:326`, which resolves it with `counties::find`).
- **Renewals.** No logic. Policies have `effective_date`, `end_date`, `plan_year` and `status`; `policy_history` holds status changes (`schema.sql:77-98`).
- **AEP/OEP.** No enrollment-period constants or logic anywhere. A grep for aep, oep, "enrollment period" and "October 15" over `src`, `src-tauri/src` and `docs` found nothing.
- **Demographics.** The customer table has `birth_date`, `zip`, `county_fips`, `status`, `permission` and `do_not_contact`, but no gender or income (`schema.sql:26-37`).

**Turning 65 and birthdays:** this exists in the frontend only, in TypeScript:
- `src/lib/today/birthdays.ts`:
  - `nextBirthday` (:14) puts 29 February on 1 March in other years.
  - `birthdays(people, today, days)` is at :28.
  - `turning65` (:40) filters `age === 65`.
- It is used in `src/lib/today/Birthdays.svelte:15-16`, with a 182-day window for turning 65 and 14 days for birthdays.
- It works on full customer rows with names, so it needs a Rust port that returns counts per month.

**Today:** `records/today.rs:58` `get()` returns:
- overdue, due-today and done task counts
- follow-ups in the next 7 days
- events in the next 14 days
- records to review, as counts plus the first three rows

The rows include customer names (REVIEWS at :38-56 join `c.name`). For AI use, only the counts are safe: `overdue`, `done`, `Review.count`.

## 4. ZIP-to-county mapping

| File | Contents |
|---|---|
| `src-tauri/src/records/counties.json` | 51 entries (50 states plus DC), each `[state_fips, abbr, name, [[county_fips, name], ...]]`. Loaded at `counties.rs:20-21`. No territories. |
| `src-tauri/src/records/zips.txt` | 3,139 lines (`wc -l`), one per county: `county_fips zip zip ...`. Source per header (:1-3): U.S. Census Bureau 2010 ZCTA to County Relationship File (`zcta_county_rel_10.txt`), via us-zcta-counties 0.0.2, retrieved 2026-12-03. A ZCTA that touches a county missing from `counties.json` is left out. More than 32,000 ZIPs (test at :178). |

Functions in `counties.rs`:
- `candidates(zip)` (:135) takes a 5-digit ZIP or ZIP+4 and returns every county the ZIP can be in. It never picks one; the user chooses.
- `find(fips)` (:30) returns the county name and state abbreviation.
- `known` (:34) and `state_known` (:39).
- `place(state, county)` (:108) matches a CMS county name using `normalize` (:69) and `SPELLINGS` (:56).
- Tauri commands: `zip_counties` (:146) and `county_list` (:151).

The stored customer county is `customer.county_fips`. When it is missing, `compare::list` falls back to `candidates(zip)` (`compare.rs:463-466`).

## 5. Proposed AI tool to existing function mapping

General rules for every tool wrapper (proposal):
- Run inside Rust under `app::read`.
- Return only aggregates: values, percents, counts, `left_out` counts.
- Drop `Figure.ids`, `amounts`, `base` and `estimated`.
- Never return names, IDs, notes, email, birth dates or `protected` data.
- Suppress small cells (for example n<5); the threshold is unverified and needs a decision.

CMS data is public, so CMS tools can return plan-level rows.

| Tool | Wraps | New work needed |
|---|---|---|
| `book_summary` | `reports::run(Name::Overview)` `mod.rs:369` → `figures::overview` `figures.rs:102`; add `Trends` (`figures.rs:154`) for monthly series | Strip IDs. Map `formula_name`/`how` (`mod.rs:267,299`) for the model's explanations. |
| `distribution_by_plan` / `by_carrier` | `reports::run(Name::Mix, group=PlanType\|Carrier\|Plan, status)` → `figures::mix` `figures.rs:184` | Strip IDs. |
| `distribution_by_geography` | None | New SQL: `customer.county_fips` (or `counties::candidates(zip)` marked ambiguous) joined to `money::load` in-force set, grouped by county or state. Names via `counties::find` `counties.rs:30`. Pattern: `download::customer_states` `download.rs:417`. |
| `distribution_by_demographic` | None | New age-band aggregate from `customer.birth_date` (port `birthdays.ts`), by status. Only age and status are available. |
| `turning_65` | Logic in `src/lib/today/birthdays.ts:14,28,40` | Port to Rust. Return counts per month and per county, not people. A per-customer list stays in the local UI and never goes to the LLM. |
| `lapses_retention` | `figures::retention` `figures.rs:271` (via `Name::Retention`); `Trends` "ended"; `money::ended` `money.rs:240` | Strip IDs. Optional cancelled/ended split via `Mix` with `Standing::Cancelled`/`Ended`. |
| `funnel` (extra) | `funnel::funnel` `reports/funnel.rs:92` | Strip IDs. |
| `renewals` | None. Closest: `plans::copy_candidates` `plans.rs:273` (catalog plan offered next year), `plans::affected` `plans.rs:356` (personal data, aggregate only) | New: count in-force policies by `plan_year` and whether a matching `cms_plan` exists in year+1, using `cms::same_plan` `cms.rs:378` / `matching::match_plan`. |
| `aep_oep_timing` | None | New: a fixed calendar (AEP Oct 15–Dec 7, MA OEP Jan 1–Mar 31; dates not checked in code, need a CMS source) combined with `Trends` started counts by month and `money::started` `money.rs:227`. |
| `policies_by_county` | None (same gap as geography) | New grouped query; `money::Policy::in_force` `money.rs:43` for status. |
| `plans_in_county` (CMS) | `compare::list` `cms/compare.rs:427` with `county=Some(fips)`, `customer=None` | Accept FIPS or ZIP (via `counties::candidates`). Never pass a customer ID; pass a county. |
| `star_ratings` | `compare::list` (`Filters.min_stars`, `Sort::Stars`) and `compare::grid` `compare.rs:626` reading `cms_figure` `stars_overall/stars_c/stars_d` | Optional aggregate SQL: distribution per county or carrier from `cms_figure` joined to `cms_area`. |
| `premiums` | `compare::list` (`max_premium`, `Sort::Premium`); `cms_plan.premium`; figures `premium_total/c/d` | Optional new aggregate: min, median and $0-premium count per county or plan type. |
| `plan_detail` / `compare_plans` (extra) | `compare::grid` `compare.rs:626`, `cms::find` `cms.rs:346` (call with `customer=None`) | None |
| `landscape_changes` | None. Templates: `download::losses` `download.rs:310`, `matching::dataset` `matching.rs:38`, `cms_datasets` `matching.rs:177` | New year N vs N+1 diff on `cms_plan`/`cms_area`/`cms_figure`: plans added or removed, counties entered or exited, changes in premium, MOOP and stars per county. Needs both years imported. |
| `data_freshness` (extra) | `matching::dataset` `matching.rs:38`, `download::status` `download.rs:501` | None |

## 6. Unverified items

- Whether the CMS page paths still resolve today. They come from `download.rs:37-40` and the docs; nothing was fetched.
- The AEP and OEP dates above are from general Medicare knowledge. No source in the repo states them.
- The small-cell suppression threshold is a proposal, not something in the code.