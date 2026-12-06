# The missing-ZIP case end to end, on the Mac and the iPhone

Status: ready-for-agent
Blocked by: 01, 02, 03, 04, 05, 06, 07, 08, 09
Spec: ../spec.md (Problem, motivating case)

## Goal

Show that customers imported without ZIPs get their ZIPs from a scanned printed list, on both devices, and that sync carries the change.

## Scope

- One Rust test that tells the whole story with invented data:
  1. Import invented customers with `csv` (name, birth date, phone, address without ZIP), so every ZIP is empty.
  2. Draw a two-page printed list (`vision::test::draw`) with Name, DOB, Phone, Address (ending in "OH 45040" style ZIPs) for most of them, plus: one person not in Nura, one name-only row, two customers with one name, a row repeated on page two, one ZIP printed with a smudge (low confidence), and a Medicare ID column.
  3. Fill scan, read, confirm the columns, review.
  4. Check the plan: Ready count, the question list, one check, skipped "1 isn't in Nura".
  5. Answer the questions, settle the check, apply.
  6. Check every ZIP and the single-county counties, that nothing else changed, the history entries, and undo.
- With the sync fake cloud (`sync/fake_cloud.rs`), apply on one device and check that the other receives the new ZIP and county values.
- iPhone Simulator pass with the same invented list as picture files through "Scan with the camera", applying on the phone, with sync to a Mac dev build where available (`scripts/mac-sync-dev.sh`).

## Acceptance criteria

- The Rust test passes and runs in the normal `cargo test` set (Vision is available on the macOS runner, as for the other scan tests).
- The fake-cloud test shows the filled columns arrive with no conflict repair.
- On the iPhone Simulator the whole flow, from the camera stand-in to "N customers filled", needs no iPad or Mac, and the customer page shows the ZIP and the "Fill in missing info" history entry.
- Evidence (commands, counts, screenshots at 402pt) is added under `## Comments`.
- Before reporting done: `cargo test`, `cargo clippy --all-targets -D warnings` (also for `aarch64-apple-ios-sim`), `cargo fmt --check`, `bun run check`, `bun test scripts`, and an OCR delegation review of the branch with no open Critical or High findings.

## Tests

- `scan::tests::imported_customers_get_their_zips_from_a_printed_list`
- `sync::transport_tests::a_fill_on_the_iphone_reaches_the_mac`

## Comments

2026-12-05, implementation evidence. All data is invented.

Rust: `scan::tests::imported_customers_get_their_zips_from_a_printed_list` imports ten customers with no ZIPs, reads a two-page drawn list and checks the plan. Five customers are ready. Joan Park has two candidates and Edward Vale matches on the name only, so both are questions. Gus Tran isn't in Nura. Milo Reyes has a smudged ZIP to check. Flora Moss's second row merges into her first, and Nina Cole matches on her Medicare ID alone. The test answers the questions, settles the check and applies seven customers. It then checks every ZIP and county, that no other value changed, the history entry and the undo. `sync::transport_tests::a_fill_on_the_iphone_reaches_the_mac` fills a customer on one device, and the other device gets the ZIP, county and phone with no repair notice.

iPhone 18 Pro Simulator (iOS 27.2, 402pt wide): a new vault holds Ruth Alvarez, Harold Finch and Flora Moss with no ZIPs. The simulator has no camera, so the printed list went in as a PNG through Add files. The run went Customers, Fill in missing info, Pages, Columns, Review, Fill 3 customers, done. There was no hand-off screen. The review said "Nura can fill 3 customers." and "1 row skipped: 1 isn't in Nura." Harold's longer printed address was listed as a difference and left as it was. After the fill, each customer had a ZIP and county, and the history read "Fill in missing info. Changed county, ZIP". Undo from the vault menu put every value back. The screenshots are fill-01 to fill-15 in the session scratchpad.

Not done here: the Mac dev build sync check (`scripts/mac-sync-dev.sh`) and the 375pt, 820pt and 1366pt screenshots. The history line orders fields by key, so it reads "county, ZIP" and not "ZIP, county".
