# ZIP from the address, county from the ZIP, and ZIP column guesses

Status: ready-for-agent
Spec: ../spec.md ("ZIP from the address", "County from the ZIP", "Column guessing")

## Goal

A printed list with a ZIP column, or with addresses that end in a ZIP, gives Nura a ZIP to fill, and a county when the ZIP names one.

## Scope

- `fields::zip_in_address(text: &str) -> Option<String>`: the trailing `##### ` or `#####-####` when the token before it is a USPS state or territory code (with or without a comma between them). Nothing otherwise.
- `counties::candidates` is used as is. Add `fill::county_for(zip) -> Option<&'static str>` that returns the single candidate or `None`.
- `fields::guess` for `Kind::Sheet`: for a column whose `sheet::role` is `Other` (or `None`), try the `csv::guess` names for `zip` and `address`, and the city and state names already in `guess`'s `extra` list. Respect `secret` and the used-once rule. Don't change `sheet::ROLES` or how sheet columns are found.
- The add mode's stored address doesn't change (it keeps the ZIP in the address, as `scan/tests.rs` asserts).

## Acceptance criteria

- `zip_in_address` gives "45040" for "12 Elm St, Mason OH 45040", "45011-1234" for "9 Oak Ave, Hamilton, OH 45011-1234", and `None` for "77 Birch Road Apartment 45040", "45040 Main St", "12 Elm St", and "K1A 0B1".
- A spreadsheet print with headings "Last Name, First Name, Zip Code, City" guesses `last_name`, `first_name`, `zip`, `city`.
- A spreadsheet print whose ZIP column is marked secret still guesses nothing for it.
- `county_for("45040")` is Warren County, Ohio (39165), and a ZIP with several counties gives `None`.
- Every existing `scan::` and `fields::` test still passes.

## Tests

- Unit tests in `fields.rs` for `zip_in_address` (the cases above) and for the sheet guess.
- Unit test for `county_for` next to `counties.rs` tests, with one single-county and one multi-county ZIP taken from `zips.txt`.
