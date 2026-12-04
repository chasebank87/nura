# Proposal

## Why

When the agent picks a Medicare Advantage plan for a customer, they need to see several plans sold in the customer's county side by side: premiums, deductibles, maximum out-of-pocket, copays, drug coverage, star ratings and extra benefits. Nura only knows each plan's name, carrier and premium, and its importer reads only Nura's own CSV layout. Nobody can turn CMS's published files into that layout without writing a converter.

The hosted NeuraSure app had a plan search that scraped a broker website with a headless browser. It broke whenever that site changed, returned nothing when it was blocked, made up plan names in one fallback, and sent customers outside Ohio to Ohio plans. It never stored premiums, MOOP, star ratings or benefits, so it could not compare plans.

## What Changes

- Import the files CMS publishes for a plan year: the Landscape file and the Plan Benefit Package (PBP) benefits file. The user picks the zips as downloaded, and Nura reads them in place.
- Store a fixed set of comparison figures per plan, each one taken from a named CMS file and column. A figure the files don't give stays unknown.
- Match CMS county names to the county codes Nura already uses, and report every county it could not match.
- Add a comparison screen. The agent picks a customer or a county and a plan year, filters the plans sold there, picks up to four, and sees them side by side. Special Needs Plans are hidden unless the agent shows them.
- From the comparison, the agent can choose a plan for the customer. Nura adds it to the catalog when needed, opens the sale form with it, and records on the customer's timeline which plans were compared and the figures shown.
- Add an optional download. When the user turns it on in Settings, Nura fetches the same two public zips from www.cms.gov, keeps the result as a dated snapshot, and checks for a newer release at most once a week. The request carries no customer data. It is off by default.
- Keep the current three-file CSV import working.

Out of scope: drug cost estimates for a customer's drug list (they need the separate 2.5 GB formulary and pricing files), Medicare Supplement and Long-Term Care rates, provider network lookups, and any connection to medicare.gov Plan Finder.

## Capabilities

### New Capabilities

- `cms-public-files`: reading CMS Landscape and PBP files for a plan year into stored comparison figures
- `plan-comparison`: comparing plans sold in a county side by side and choosing one for a customer
- `plan-data-download`: the opt-in download of the public CMS files from www.cms.gov

### Modified Capabilities

- `network-privacy`: one opt-in exception for the CMS download, limited to www.cms.gov and to public files

## Impact

- **Rust.** New modules for reading the CMS files, for the comparison and for the download. Database migrations add the figure tables and settings.
- **Swift.** One file holds the only network call.
- **Svelte.** New comparison screens, plus changes to the plan data settings.
- **Dependencies.** The `zip` crate is added with deflate only and no network features.
- **Privacy tests.** They change to allow network code in exactly one Swift file, which may reach only www.cms.gov. The page's CSP does not change, so the window still cannot connect anywhere.
