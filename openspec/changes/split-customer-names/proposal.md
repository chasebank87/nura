## Why

A customer has one name field, so the book can't be sorted or searched by last name, and a printout with
"LAST, FIRST" or separate first and last columns loses where the first name ends.

## What Changes

- Store `first_name` and `last_name` on each customer. `name` stays, always the two parts joined, so every
  list, search and report keeps working.
- The customer form asks for first and last name. One of them is required.
- A whole name from a CSV file, an event attendee or an older caller is split: "Last, First" in that order,
  otherwise the last word is the last name, with a suffix such as "Jr." kept on it.
- Scanning keeps the parts when the page shows them: separate first and last columns, or "LAST, FIRST".
- CSV import can map First name and Last name columns, or one whole-name column, not both.
- The customer list sorts by last name, then first name. CSV export adds First name and Last name.
- A migration splits the names of existing customers by the last-word rule.

## Impact

- `customer` table: two new columns and an index. Migration `NAME_PARTS`.
- Every write goes through `records::Batch`, which keeps the three columns in step, so undo, Trash and merge
  keep them together too.
