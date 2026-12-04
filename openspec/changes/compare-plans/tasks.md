# Tasks

## 1. Reading CMS files

- [x] 1.1 Add a path-based zip reader with size, entry and path checks; tests use a small zip built in the test, plus oversized and path-escape entries
- [x] 1.2 Add UTF-8 with Windows-1252 fallback decoding; a test decodes 0x92 and 0x96 bytes and reports the file
- [x] 1.3 Parse Landscape money, "Not Applicable", stars and IDs; tests cover `"$2,400.00 "`, empty, "Not Applicable" and padded IDs
- [x] 1.4 Add county name matching with the spelling table; tests cover DeKalb, LaSalle, St. Louis City, a territory, "All Counties" and an unknown name
- [x] 1.5 Write `figures.rs` against the CY2027 dictionary; tests with invented rows in the real column layout check each figure, a missing column and a range

## 2. Storing

- [x] 2.1 Add migrations for `cms_plan_detail`, `cms_figure`, dataset source columns and settings; the migration test opens an old vault and finds its dataset unchanged
- [x] 2.2 Add preview and import commands that replace a year in one transaction; tests cover success, wrong year, Landscape only, employer rows and a failure partway

## 3. Comparison

- [x] 3.1 Add the county plan list with filters, sorting and SNP hiding; Rust tests cover unknown values under filters and the hidden count
- [x] 3.2 Add the comparison grid data with lowest marks and same-row collapse; tests cover a row with an unknown value
- [x] 3.3 Add "Choose for customer" with catalog add, sale form and timeline activity in one undoable step; tests cover an existing catalog plan, a new one and undo
- [ ] 3.4 Build `/plans/compare` and links from the customer page and plan pages; `links.test.ts` passes and every state renders with invented data in both themes
- [x] 3.5 List CMS plans not in the catalog in the sale form's plan picker, and add one to the catalog through the "Choose" path when it is picked; Rust tests cover a plan already in the catalog, SNP hiding, no county, no dataset, one catalog plan with unknown commission, a repeat add at the same time and undo; `scripts/compare.test.ts` covers the summary line, search and empty reasons

## 4. Download

- [x] 4.1 Add `swift/CmsDownload.swift` and its Rust wrapper with host, path and redirect checks; Rust tests reject other hosts, query strings and paths outside `/files/zip/`
- [x] 4.2 Parse release links from the two CMS pages; tests use saved page fragments with invented extra links
- [x] 4.3 Add the setting, weekly check, "Check now" and the snapshot rule; tests cover off by default, no change, a release that loses data, and failure
- [x] 4.4 Update `privacy.rs` for the single allowed file; the test fails when a network word is added anywhere else

## 5. Docs and checks

- [x] 5.1 Update `docs/cms-data.md` with the CMS file import and the download; `openspec validate compare-plans` passes
- [ ] 5.2 With the user, import the CY2027 files and compare plans in a county they serve, and record the unmatched county count
