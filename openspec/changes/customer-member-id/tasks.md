## 1. Records

- [x] 1.1 Add `member_id` to customers, with a migration that copies it from scanned policy numbers
- [x] 1.2 Validate it, and refuse protected numbers
- [x] 1.3 Flag likely duplicates by member ID; merge, CSV import and export carry it

## 2. Scanning

- [x] 2.1 Read "Mbr…" and "<carrier> ID" headings
- [x] 2.2 Map a member ID column to the customer, and a policy number column to the policy
- [x] 2.3 Group lines and find existing policies by member ID

## 3. Interface

- [x] 3.1 Member ID on the customer form, page and list search
- [x] 3.2 Member ID and Policy number as separate scan column choices

## 4. Tests

- [x] 4.1 Validation, duplicates, CSV, migration, headings and the scanned printouts
