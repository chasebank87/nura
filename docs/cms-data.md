# CMS plan data files

Settings › Plan data gets plan data three ways:

- **CMS files.** The user picks the Landscape zip and the PBP benefits zip as CMS publishes them.
- **Download from cms.gov.** Nura gets the same two zips itself. It is off until the user turns it on.
- **CSV files in Nura's own layout.** These hold only names, carriers and premiums.

Each import replaces one plan year in a single transaction. If anything fails, the earlier data stays. Import does not change catalog plans or policies.

## CMS files

The code is in `src-tauri/src/records/cms/`. `files.rs` reads and stores, `landscape.rs` reads the Landscape CSV, and `figures.rs` maps each figure to its PBP file and columns.

- **Landscape zip** (`CY<year>_Landscape_<release>.zip`). One row per plan and county. It gives the plan type, SNP type, premiums, in-network out-of-pocket maximum, Part D deductible and star ratings. It is required.
- **PBP benefits zip** (`pbp-benefits-<year>.zip`). Tab-separated files with deductibles, copays, hospital stays, drug tiers and extras. It is optional. Without it, those figures are unknown.
- Either one may also be a folder with the files already unzipped.

The window never holds the files. A native panel gives Rust the path, and the window gets a token.

**Limits.** Each zip may be up to 200 MB, unzip to at most 1.5 GB and hold at most 5,000 files. Nura refuses a zip with a path that would unzip outside its folder.

**Text.** Each file is read as UTF-8. If that fails, it is read as Windows-1252, and the preview names the file.

**Plans left out.** Nura leaves out and counts contracts that start with `E`, plan IDs of 800 or more, and plans that PBP marks as employer-only. Special Needs Plans are kept and labeled.

**Counties.** Landscape names counties without codes. Nura matches the state and a normalized county name, with a small table for spellings that still differ, such as DeKalb, LaSalle and St. Louis City. A county that doesn't match is never guessed. The preview lists it with its row count. Puerto Rico and the other territories never match, because Nura has no county list for them. "All Counties" on a drug plan means every county in that state.

**Figures.** Each stored figure names the file and columns it came from. A figure the files don't give is stored as unknown, with the reason. A missing column makes that figure unknown for every plan, and the preview names it. Nothing is guessed. A few figures follow from the file's answers rather than an amount, and say so: "no" to both the copay and coinsurance questions shows as "$0.00, no copay or coinsurance", and "no" to a deductible question as "$0.00, no deductible". An HMO, MSA or cost plan that leaves the out-of-network maximum blank shows "No out-of-network coverage". An OTC benefit with no maximum of its own takes the maximum of the combined benefit group in `pbp_Section_D` that lists it, marked as shared.

**Plan year.** The PBP rows carry no year, so the year comes from the zip or folder name or from the dictionary file in it. If none of them names a year, the PBP file is refused.

**Preview.** Checking the files writes nothing. It shows the plan counts by type, the rows left out, the counties that didn't match, the figures that will be unknown and the files read as Windows-1252.

## Download from cms.gov

The download is off in a new vault. Turning it on in Settings › Plan data first shows what Nura will request, from where, and that no customer data is sent.

**What Nura requests.** Only these, from `https://www.cms.gov`, with no query string:

- `/medicare/coverage/prescription-drug-coverage`, the page that links each year's Landscape zip
- `/data-research/statistics-trends-and-reports/medicare-advantagepart-d-contract-and-enrollment-data/benefits-data/pbp-benefits-<year>`, the page that links that year's PBP zip
- the zips those pages link under `/files/zip/`: `cy<year>-landscape-<release>.zip` and `pbp-benefits-<year>.zip`

Nura ignores a link to another host or with a query string. Rust checks every path before Swift requests it (`records/cms/download.rs`).

**How.** `src-tauri/swift/shared/CmsDownload.swift` is the only network code in the app. It uses an ephemeral `URLSession` with no cookies, no cache and the user agent `Nura`. It follows a redirect only to `www.cms.gov` over HTTPS. It stops a response over 100 MB and a request that takes more than 120 seconds. `src-tauri/src/privacy.rs` fails if network code appears in any other file, or if that file names another host.

**When.** Once a week when Nura opens, and when the user selects Check now. It looks for the current year, and from September 1 also for the next year.

**What a check does.**

1. It reads the two pages and finds the newest Landscape zip and the PBP zip for each year.
2. It asks for each zip's size and `Last-Modified` date. If they match the stored files, nothing is downloaded.
3. Otherwise it downloads the zips to a temporary folder and reads them with the same importer as picked files. Nura removes the folder once the import ends, whether it worked or not.
4. If the new release keeps every plan, county and known figure the stored data has, it replaces the stored data. Settings shows it as downloaded from cms.gov, with its date and release.
5. If it would leave something out, the stored data stays. Settings shows what would be lost, and the user can use the new release or keep the current data.

**Failures.** If a check fails, the stored data stays. Settings shows what went wrong and when the last successful check was. If CMS moves its pages, the user can still download the files in a browser and import them.

**Turning it off.** No further request is made, and the stored data stays.

## CSV files in Nura's layout

The app refuses a file with other columns and names the missing ones.

All files are UTF-8 CSV with a header row. Column order doesn't matter, names ignore case, and extra columns are ignored. A quoted value may contain a comma. All files together may be up to 64 MB.

### plans.csv

| Column | Value |
|---|---|
| plan_year | Four digits. Every row must be for the year being imported. |
| contract_id | A letter and four digits, such as `H0000` |
| plan_id | One to three digits. `14` and `014` are the same. |
| segment_id | One to three digits. `0` means `000`. |
| plan_name | Required, up to 200 characters |
| carrier | Required, up to 200 characters |
| kind | `advantage` or `drug` |
| monthly_premium | Dollars, such as `18.40`. Empty is unknown. `0` is free. |

If two rows have the same contract, plan and segment, neither is used.

### areas.csv

| Column | Value |
|---|---|
| contract_id, plan_id, segment_id | A plan in plans.csv |
| county_fips | Five-digit county code that includes the state. Empty if the row names a region. |
| region_code | Optional column. A code in regions.csv. |

A row has a county or a region, not both. If any row for a plan is bad, none of that plan's area is used and its match is unknown. A partly read area could call a plan not available where it is sold.

### regions.csv

Only needed when areas.csv names regions, as for drug plans.

| Column | Value |
|---|---|
| region_code | Any text |
| county_fips | Five-digit county code |

### What import does

The app checks every row and shows the counts, the rows left out and the reasons. After confirmation it replaces that year's data.
