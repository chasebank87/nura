# Design

## Context

**What Nura has today.** `records/cms.rs` imports three CSV files in Nura's own layout (`docs/cms-data.md`) and stores only name, carrier, kind and premium per plan, plus county service areas. The importer has limits that rule out CMS's real files:
- Files are read in the window and sent to Rust as text, capped at 64 MB in total.
- It reads only commas, and it drops a row with any byte that isn't valid UTF-8.
- It treats a header that appears twice as missing.
- It rejects money written as `"$2,400.00 "`.

The only comparison today checks one CMS plan against one catalog plan.

**What CMS publishes.** CMS publishes two free files that cover the comparison. Both were checked against the CY2027 releases:
- **Landscape zip** (12.6 MB, one 79 MB CSV, 130,315 rows). It has one row per contract, plan and segment for each county: plan type, SNP type, premiums, in-network MOOP, Part D deductible, and Part C, Part D and overall star ratings.
  - It has no county code, only the state and county name.
  - Money is text such as `"$2,400.00 "`, and "Not Applicable" means none.
  - It leaves out employer plans.
- **PBP benefits zip** (23 MB, 263 MB unzipped, 144 tab-delimited files with a data dictionary). It holds the benefit detail:
  - deductibles and the out-of-network MOOP in `pbp_Section_D.txt`
  - office copays in `pbp_b7_health_prof.txt`
  - emergency and urgent care in `pbp_b4_emerg_urgent.txt`
  - hospital stays in `pbp_b1a_inpat_hosp.txt`
  - extras in the dental, eye, hearing, OTC and fitness files
  - drug tiers in `pbp_mrx_tier.txt`

  Some PBP files are Windows-1252, not UTF-8. `PlanArea.txt` uses SSA county codes, which are not FIPS codes. Columns change every year, so each year is read against that year's dictionary.

Landscape arrives in late September for the next plan year, PBP about October 1 and star ratings about October 8. Landscape is refreshed through November, and PBP quarterly.

**The old hosted app.** It drove headless Chrome against a broker website (`backend/app/services/medicare_advantage_crawler.py` in the NeuraSure repository) and failed in these ways:
- It broke whenever that site's markup changed, and returned an empty list when it was blocked.
- It made up plan names in one fallback.
- It used Warren County, Ohio whenever a county lookup failed.
- It kept no plan year.
- It cached by search text, and parallel writes collided.

**Medicare Plan Finder.** It has no public API. Its data endpoints answer 401 without the key built into medicare.gov's own pages, and its pages answer 403 to anything that isn't a full browser.

## Goals / Non-Goals

**Goals:**
- Compare Medicare Advantage and drug plans in one county, side by side.
- Show only figures the app read from a named CMS file.
- Say plainly when a figure is unknown.
- Keep comparison working offline.
- Allow one opt-in download of public files that carries no customer data.

**Non-Goals:**
- Drug cost estimates for a customer's drugs.
- Provider network lookups.
- Medicare Supplement or Long-Term Care rates.
- Any request to medicare.gov.
- Recommending a plan. The agent chooses.

## Decisions

### 1. Data source

The user asked for live Plan Finder data plus offline files. Scraping Plan Finder was dropped for these reasons:
- It would need medicare.gov's private key.
- It would have to pass as a browser to get through bot blocking.
- It would send the customer's ZIP.
- It would fail in the same ways the old app did.

The user then chose this approach:
- Read the CMS Landscape and PBP files.
- Allow an opt-in download of those same files from www.cms.gov, off by default.
- Keep each year's data as a dated snapshot, because plans change once a year.

A search for a documented third-party API is recorded under Assumptions.

### 2. Read the zips in Rust from a path

- A native file dialog in Rust returns the path, as document attach already does (`documents.rs`). The window never holds the file.
- The `zip` crate (deflate only) opens each entry as a stream, and the `csv` reader takes the right delimiter: comma for Landscape, tab for PBP.
- Rows are read one at a time, so memory doesn't grow with file size.
- The 64 MB cap stays on the old CSV import only. The new importer limits each zip to 200 MB compressed and 1.5 GB uncompressed, and refuses an entry that would unzip outside its folder name.
- A user may also pick an already unzipped folder.

### 3. Text decoding

Each file is decoded as UTF-8. If that fails, Windows-1252 is used, through a 128-entry table for bytes 0x80 to 0x9F, with no new crate. The import report names the files that needed Windows-1252.

### 4. A fixed figure list, each with a source

Nura stores a fixed list of figures, not every PBP column:
- One row per plan (`cms_plan_detail`).
- One row per plan and figure (`cms_figure`), with the figure key, a kind and the source.
  - Kinds: amount in cents, a range of amounts, a percent or a range of percents, yes/no, not covered, or unknown.
  - The source records the file name and column(s).

A `figures.rs` table maps each figure key to the file, the columns and how to read them for a given plan year. The table is written against the CY2027 dictionary and tested with rows copied from its layout using invented plan names and IDs.

For a year it doesn't know, the importer uses the newest mapping and checks that every column it needs is present. A missing column makes that figure unknown for every plan, and the preview names it. Nothing is guessed.

The v1 figures:
- **From Landscape:**
  - organization marketing name and parent organization
  - plan type (HMO, HMO-POS, Local PPO, Regional PPO, PFFS, Cost, PDP and others as written)
  - SNP type
  - whether drugs are covered
  - Part C premium, Part D premium and the total monthly premium
  - in-network MOOP
  - Part D deductible
  - overall, Part C and Part D star ratings
- **From PBP:**
  - medical deductible
  - combined and out-of-network MOOP
  - Part B premium reduction
  - copays for PCP, specialist, emergency room and urgent care
  - the first hospital stay interval
  - drug deductible
  - copays for tiers 1 to 5 at a preferred retail pharmacy for a 30-day supply
  - dental yearly maximum, eyewear allowance, hearing aid coverage, OTC allowance with its period, and whether fitness is included

A cost share that differs inside and outside the network shows the in-network value. A range shows as a range.

### 5. Plan identity and filters

Plans are keyed by contract, plan, segment and plan year, as the existing CMS tables are. Rows are left out and counted when:
- the contract starts with `E`
- the plan ID is 800 or higher
- the plan is employer-only (`pbp_a_eghp_yn`)

SNP plans are stored. The comparison hides them unless the agent turns on "Show Special Needs Plans", and a shown SNP is labeled with its type.

### 6. County matching

Landscape names counties. Nura matches them on the state abbreviation and a normalized county name:
- lower case
- "County", "Parish", "Borough", "Census Area", "Municipality" and "city and borough" removed
- "St." written as "saint"
- spaces, periods and apostrophes removed

A small table in code, covered by tests, adds the known spellings that still differ. Examples are `DeKalb`, `LaSalle`, `McKean`, `Baltimore City` and `St. Louis City`.

A county that doesn't match is never guessed. The plan keeps its other counties, and the preview lists each unmatched state and county with a row count. Puerto Rico and other territories can't match because `counties.json` has none. The preview says so, and it is listed as a known limit.

PDP rows that say "All Counties" cover every county in that state.

### 7. Import replaces a year in one transaction

Preview reads everything and writes nothing. It reports:
- plan counts by type
- rows left out, with reasons
- unmatched counties
- figures that were missing
- files decoded as Windows-1252

The import then replaces that year's `cms_plan`, `cms_area`, `cms_plan_detail` and `cms_figure` rows, plus the `cms_dataset` row, in one transaction. A failure leaves the earlier dataset in place.

The dataset records how it was imported (file or download), the zip names, their sizes and `Last-Modified` dates, and the release label taken from the Landscape file name, such as `202611`. Importing a Landscape file without PBP is allowed. The PBP figures then stay unknown, and the comparison says PBP data is missing.

### 8. Comparison screen

`/plans/compare` has these parts:
- **Plan year and place.** The plan year defaults to `salesYear()`. The place is a customer or a county. With a customer, their county is used. If they have none, the screen asks for one and offers the ZIP's candidate counties.
- **Filters.** Plan type, drug coverage, carrier, highest premium, highest MOOP, lowest star rating, and SNP.
- **Plan list.** It sorts by total premium, MOOP or star rating. Unknown values sort last.
- **Comparison grid.** Up to four plans, one column each, one row per figure, in groups: costs, doctor visits, hospital, drugs, extras, and ratings. Each cell shows its value or "Unknown", and a source note names the file and column. Rows where every plan has the same value can be collapsed. The lowest cost in a row is marked only when every plan in the row has a known value.
- **Choose.** "Choose for <customer>" adds the plan to the catalog through the existing `cms_add` path if it isn't there yet. It then opens the sale form with that plan, and logs an activity on the customer. The activity holds the year, county, compared plan IDs and names, and the figure values shown, so the timeline keeps what the agent saw even after a new import.

Customer name fields are only read through the existing customer view. This change doesn't touch how they are stored or edited.

### 9. Opt-in download

The download has these parts:
- **Setting.** "Download Medicare plan files from cms.gov" in Settings › Plan data, off by default. Turning it on shows exactly what will be requested and from where.
- **Where Nura looks for releases.** It reads two public pages:
  - `https://www.cms.gov/medicare/coverage/prescription-drug-coverage`, for links matching `/files/zip/cy<year>-landscape-<release>.zip`
  - `https://www.cms.gov/data-research/statistics-trends-and-reports/medicare-advantagepart-d-contract-and-enrollment-data/benefits-data/pbp-benefits-<year>`, for `/files/zip/pbp-benefits-<year>.zip`

  Rust parses the links. Only same-host paths under `/files/zip/` are accepted.
- **Network code.** One Swift file, `swift/CmsDownload.swift`, makes the requests with an ephemeral `URLSession`:
  - no cookies, no cache, a fixed user agent `Nura`
  - redirects allowed only to `www.cms.gov` over HTTPS
  - a 100 MB response limit
  - a 120-second timeout

  Rust passes it only a path that has already been checked against that host and prefix. No customer value can reach that function, because its only argument is the checked path.
- **When it checks.** On launch, at most once every seven days, and from a "Check now" button. Only these years are checked: the current year, and from September 1 the next year. A HEAD request compares size and `Last-Modified` with the stored snapshot. A new release goes through the same preview. Automatic checks import a new release only if nothing was left out that the stored dataset kept. Otherwise they show a notice and wait for the user.
- **Snapshot.** The downloaded bytes stay in memory or in a temporary folder that is deleted after import. The stored dataset is the snapshot, shown as "from cms.gov on <date>, release <label>".
- **Offline.** Everything else works offline. A failed check says when the last successful one was and keeps the stored data.

### 10. Privacy tests

`privacy.rs` keeps its word list. These rules are added:
- Network words may appear only in `swift/CmsDownload.swift`.
- That file must contain the host `www.cms.gov` and no other host.
- The Rust wrapper must reject any path that is not under `/files/zip/` on that host, or under the two release pages.

The crate check and CSP check stay as they are, because `URLSession` needs no crate. The `network-privacy` delta replaces "no feature opens a connection" with "no feature opens a connection except the opt-in CMS download".

## Risks / Trade-offs

- [CMS renames a column or a file] → Every figure has its own source check. A missing column makes only that figure unknown, and the preview names it.
- [CMS moves the download pages] → The download fails with a message and a link to the page for the user to open. Manual import keeps working.
- [Landscape county names drift] → Unmatched counties are listed, never guessed, and the spelling table is tested.
- [The figure list is too short for some agents] → Adding a figure is a row in `figures.rs` with a test. Nothing else changes.
- [A Landscape refresh replaces star ratings mid-season] → The timeline activity keeps the values the agent saw.
- [The network exception weakens Nura's promise] → It is off by default, limited to one host and one Swift file, sends no customer data, and is enforced by tests.

## Migration Plan

New migrations are appended to `vault/db.rs`:
- `cms_plan_detail`, `cms_figure` and the setting rows
- extra `cms_dataset` columns for the import source and file details

The schema, CMS tables and old CSV import stay as they are. Existing datasets show "no PBP data" until they are reimported.

## Assumptions

- CY2027 file layouts are the reference. Earlier years may import with more figures unknown.
- No free documented API serves Medicare Advantage plan figures by county. A search on 2026-12-04 checked these sources:
  - **developer.cms.gov.** Its APIs cover the ACA Marketplace, claims and Blue Button.
  - **data.cms.gov.** Its dataset API doesn't host the Landscape, PBP or star files.
  - **The HPMS API.** It is only for plan sponsors sending data to CMS.
  - **Ideon's Medicare Advantage Plan Search.** This is the one documented live API. It takes ZIP, FIPS and date, needs a sales contact to turn on, charges per request, has no drug search for Medicare Advantage, and doesn't document MOOP or stars.
  - **ConnectureDRX, SunFire and CSG.** Each needs a contract and has no public docs.

  The CMS files stay the source. Ideon could be added later only as a separate opt-in.

## Open Questions

- Should the comparison be printable or exportable as a PDF for the customer? It isn't in v1, and the existing report PDF code could add it later.
