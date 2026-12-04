# CMS plan data files

The app reads plan data from CSV files with the layout below. This is the app's own layout. Nobody has inspected the files CMS publishes for this project, so the app can't read them. Someone must write an adapter against a real file for each plan year before that file can be used. The app refuses a file with other columns and names the missing ones.

All files are UTF-8 CSV with a header row. Column order doesn't matter, names ignore case, and extra columns are ignored. A quoted value may contain a comma. All files together may be up to 64 MB.

## plans.csv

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

## areas.csv

| Column | Value |
|---|---|
| contract_id, plan_id, segment_id | A plan in plans.csv |
| county_fips | Five-digit county code that includes the state. Empty if the row names a region. |
| region_code | Optional column. A code in regions.csv. |

A row has a county or a region, not both. If any row for a plan is bad, none of that plan's area is used and its match is unknown. A partly read area could call a plan not available where it is sold.

## regions.csv

Only needed when areas.csv names regions, as for drug plans.

| Column | Value |
|---|---|
| region_code | Any text |
| county_fips | Five-digit county code |

## What import does

The app checks every row and shows the counts, the rows left out and the reasons. After confirmation it replaces that year's data in one transaction. If anything fails, the earlier data stays. Import does not change catalog plans or policies.
