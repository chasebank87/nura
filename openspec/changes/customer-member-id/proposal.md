## Why

A carrier's member ID belongs to the person: every policy that person has with the carrier shows the same
number. Scanning saved it as the policy number, which mixed up two different things. A carrier's policy number
is separate and is often not on the printout at all.

A printout with the headings "MbrLastName" and "MbrFirstName" also came out as three name columns. The scanner
didn't know the "Mbr" abbreviation, so it found "LastName" and "FirstName" inside the two headings, and the
first names were split between two columns. "Humana ID" wasn't recognized either.

## What Changes

- Customers get a Member ID. It's shown on the customer page, can be edited on the form, can be searched in
  the customer list, can be imported from CSV, and is exported. A Social Security number or Medicare ID
  is refused there, because those are sealed separately.
- Two customers with the same member ID are flagged as likely duplicates.
- A member ID column on a scanned printout fills the customer's Member ID. Policy number is a separate
  choice in the column list.
- Scan headings can start with "Mbr", "Mem" or "Member", and a carrier name can come before "ID", as in
  "Humana ID".
- Lines are still grouped into one person by member ID, and policies Nura already has are still found by
  the customer's member ID when a policy has no number.
- A migration copies a member-ID-shaped policy number (one letter and eight digits) to the customer when all
  of that customer's policies have the same one. Policies keep their number.

## Impact

- `customer` table: a new `member_id` column and an index. Migration `MEMBER_ID`.
- Scan layouts remembered before this change keep their column choices. A column that was matched as the
  policy number still groups lines by person.
