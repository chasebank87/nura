# Matching a printed person to a customer

Status: ready-for-agent
Blocked by: 01
Spec: ../spec.md ("Matching")

## Goal

For each person on a fill scan, Nura says whether it is one customer for sure, a question, or nobody, following owner decision 3.

## Scope

New module `src-tauri/src/scan/fill.rs` (declared in `scan/mod.rs`). Pure functions first, so most tests need no database.

- `NameFit::{Same, Near, No}` and `name_fit(paper: &str, first: Option<&str>, last: Option<&str>, whole: &str) -> NameFit`.
  - `Same`: sorted plain words equal, or first word of the first name and the whole last name (suffix included) equal. Middle names and initials, case and punctuation don't count. Split the paper name with `customers::split`.
  - `Near`: `Same` except a suffix on one side (`customers::SUFFIXES`; make it `pub(crate)`).
- `Names` index over live customers (`deleted_at IS NULL`): keys are the sorted words, and (first word of `first_name`, `last_name` without suffix), both through `layout::plain`. `Names::load(db)` and `Names::find(paper_name) -> Vec<(customer id, NameFit)>`.
- `Detail::{BirthDate, Phone, Street, Zip, MedicareId}`, `Agreement::{Agree, Differ}`, and `details(paper: &Row, paper_zip: Option<&str>, tag: Option<&[u8]>, customer: &Row, customer_tag: Option<&[u8]>) -> Vec<(Detail, Agreement)>`. Leave out a detail missing on either side.
  - `street_key(address) -> Option<String>` as the spec's table describes (house number, words to the first street suffix, suffixes normalized, units dropped).
  - Phone: first ten digits after dropping a leading 1, extension ignored.
  - Zip: first five digits.
- `classify(record, names, customers) -> Class` with `Class::{NoName, NotInNura, Match(customer), Question(Vec<Candidate>)}`. Rule 3 of the spec: exactly one `Same` candidate with an `Agree` and no `Differ` on `BirthDate`. Candidates are capped at 10 and ordered by agreeing details, then by name.
- `Candidate { id, name, fit, agree, differ, hints }`. `hints` uses `merge::Match::Email` and `Match::MemberId` from `merge::Index::find` when they agree. Don't change `merge::Index`.
- Medicare agreement takes the tags as inputs. Ticket 03 supplies them. Until then the paper tag is `None`.

## Acceptance criteria

- "ALVAREZ, RUTH" and customer Ruth Alvarez with the same birth date: `Match`.
- The same with no other column on paper: `Question`, reason name only.
- Same name, same phone, different birth date: `Question` with `BirthDate` in `differ`.
- Two customers named Harold Finch, one with the paper's phone: `Match` with that one. Both with the paper's phone: `Question` with two candidates.
- "Harold Finch Jr" on paper and customer "Harold Finch" with the same phone: `Question`, fit `Near`.
- Paper "Ruthie Alvarez", customer "Ruth Alvarez": `NotInNura`.
- Same name and same email only: `Question`, with the `Email` hint.
- "12 Elm St, Mason OH 45040" and "12 Elm Street" agree on `Street`. "12 Elm St Apt 4" and "12 Elm St" agree. "12 Elm St" and "14 Elm St" differ.
- A row with no readable name: `NoName`.
- Trashed customers are never candidates.
- Loading `Names` for 10,000 customers and classifying 10,000 rows runs in under a second in a release test build.

## Tests

- Unit tests in `fill.rs` for `name_fit`, `street_key`, phone and ZIP keys, and each `classify` case above, with rows built by `row!`.
- `scan::tests::fill_classifies_people_on_a_printout` (Bench): invented customers, a drawn table with Name, DOB, Phone, Address columns (`table_page`), checks the class of each person.
- A timing test marked `#[ignore]` for the 10,000 case, run in the ticket's evidence.
