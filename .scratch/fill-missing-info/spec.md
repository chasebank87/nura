# Fill in missing info

Status: ready-for-agent
Owner decisions: 2026-12-05 (final, listed below)
Branch: `fill-missing-info`

## Problem

Customers often come into Nura with gaps. An import may leave every ZIP empty, or a scan may have read an address column but no phone column. The agent usually has a printed list of the same customers that does show the missing values. Today the only way to use that list is to scan it as if it held new customers and decide "update" one record at a time on the Mac or iPad. That review asks about every difference, needs every doubt settled, and doesn't run on the iPhone.

"Fill in missing info" is a second mode of the existing scan. The agent scans a printed list of people they already have. Nura finds each person and fills only the fields that are empty in Nura. It changes nothing else unless the agent taps a single difference to take the paper's value. The whole flow runs on the iPhone, and on the iPad and Mac.

Motivating case: customers were imported without ZIP codes. The agent scans a printed customer list that has a ZIP column, or addresses that end in a ZIP, and Nura fills each customer's ZIP (and the county when the ZIP names only one).

## Owner decisions (2026-12-05, final)

1. The name is "Fill in missing info". It is a button in Customers and a choice when a scan starts.
2. Only blanks are filled. A value the customer already has never changes. When the paper differs from a value in Nura, the review lists that difference so the user can see it. Nothing changes unless the user taps that one difference to use the paper's value.
3. A row fills without asking only when the name and at least one more detail agree: birth date, phone, address (street or ZIP), Medicare ID or member ID. Email does not count. Rows that match on the name only go in a short "Is this the same person?" list, and each needs a tap to confirm or skip. When two customers both fit a row, that row goes to the same list and never fills on its own.
4. People on the paper who aren't in Nura are ignored. A note says how many rows were skipped.
5. Phone first. Scanning with the camera, the review and the apply all work on the iPhone. For this mode this overrides iOS companion owner decision 10 ("Finish on iPad or Mac"). The iPad and Mac work too, and the Mac adds pages by drop, PDF or Continuity Camera as the scan does today.

## What is reused

Fill mode is a flag on the existing scan session. It doesn't add a second engine.

| Part | Reused as is | Changed for fill mode |
|---|---|---|
| Pages, camera, reading, straightening, protected-number hiding (`scan/mod.rs`, `vision.rs`, `secret.rs`) | yes | Fill mode also stores Medicare match tags for hidden values (see Matching) |
| Layout, columns and records (`layout.rs`, `sheet.rs`, `records::rebuild`) | yes | none |
| Column mapping and remembered layouts (`fields::guess`, `records::matched`, `scan_layout`) | yes | ZIP and address headings guess on spreadsheet prints (all modes). Match hides policy fields in fill mode |
| Reading values, marks and edits (`fields::read`, `scan_edit`, `scan_settle`) | yes | none |
| Lines of one person (`people::assemble`) | yes | Policy parts of a line are ignored in fill mode |
| Decisions on a record (`scan_record.action/target/target_version/fields/state`) | yes, with action `update` | Fill mode writes them through its own command, which computes the fields |
| Re-asking when a customer changed (`problem` and `reopen` in `accept.rs`) | same pattern | `fill::problem` checks blanks instead of open marks |
| Applying in one batch (`accept::accept`, `customers::save_in`, `seen`, `keep`, `forget`, `follow_undo`) | yes | `accept::fill` merges per customer and labels the batch "Fill in missing info" |
| Likely duplicates (`records::merge::Index`, `Likely`, `Twins`) | as one input | A name index finds name-only candidates, which `Index` can't |

## Fields

The customer table keeps `address` and `zip` in separate columns (`records/schema.sql`), and `county_fips` beside them. The scan already maps a ZIP column to `zip` (`csv::guess` names zip, zipcode, postalcode, postcode) and joins Address, City and State columns into `address` with ", " (`fields::read`, `ADDRESS_PARTS`). Today a paper with only an address column puts the whole line, ZIP included, in `address` and leaves `zip` empty (see `scan/tests.rs`, "12 Elm St, Mason OH 45040"). That is how the motivating gap arises.

### Fields that can be filled

| Customer field | Comes from | Notes |
|---|---|---|
| `zip` | a ZIP column, or the end of the address | See "ZIP from the address" |
| `county_fips` | the ZIP being filled | Only when the county is blank and `counties::candidates(zip)` returns exactly one county |
| `address` | Address column, with City and State joined as today | Filled as printed, the same as the add mode stores it |
| `phone` | Phone column | |
| `email` | Email column | A text gateway address still needs the user's check (existing mark) |
| `birth_date` | Birth date column | Two-digit years stay refused (existing mark) |
| `member_id` | Member ID column | The customer rule refuses anything shaped like an SSN or Medicare ID |
| `join_date` | Join date column | |
| `current_coverage` | Current coverage column | |
| `notes` | Notes column | |

### Fields that are never filled

- `name`, `first_name` and `last_name`. A customer always has a name, and the name is how the row is found. A different wording of the name is listed as a difference, and the user may tap it.
- `status`. It is never blank (the column defaults to `lead`), and policies move it. A status column on paper is ignored in fill mode and its differences aren't listed.
- SSN and Medicare ID. The scan never stores these values (`secret.rs`), so there is nothing to fill from. A Medicare ID on paper can still help find the person (see Matching). The review says "Medicare IDs and Social Security numbers are never read from paper. Add them on the customer's page."
- Consent and permission, interests, and anything about policies. Fill mode ignores policy columns. It adds and changes no policy.

### What "blank" means

A field is blank when the live customer row has SQL `NULL` there, or a string that is empty after trimming whitespace. Anything else is a value, including "N/A", "unknown", a value that the customer's `review` flags mark as doubtful, and a ZIP of "1". Those are listed as differences when the paper says otherwise, and never filled. This follows decision 2 literally.

On the paper side, a cell fills only when `fields::read` gives it a value. An empty cell, a placeholder ("N/A", "none"), number signs, a hidden value or a value that fails the customer rule has no value and never fills. A value with an open mark (low confidence, stray character, two looks that disagree, cut off, and so on) fills only after the user checks it or fixes it. A value the user clears with "Leave it empty" doesn't fill.

### ZIP from the address

In fill mode only, when no column maps to `zip` and the address value ends in a US state and a ZIP, the plan proposes that ZIP for the `zip` field. The pattern is a two-letter state code from the USPS list, then `#####` or `#####-####`, at the very end, with or without a comma before the state ("12 Elm St, Mason OH 45040", "9 Oak Ave, Hamilton, OH 45011-1234"). The proposed ZIP carries the address cell's spots and marks, and the review says "from the address". The address value itself is filled as printed, ZIP included, because that is how the add mode stores it today. The add mode doesn't change.

A pure function `fields::zip_in_address(text) -> Option<String>` does this. Its tests cover the forms above, a trailing apartment number ("Apt 45040" has no state before it and gives nothing), a five-digit house number at the start, and Canadian postal codes (nothing).

### County from the ZIP

When the plan fills `zip` and the customer's `county_fips` is blank, the plan also fills `county_fips` if `counties::candidates(zip)` returns exactly one county. With none or several, the county stays blank and the review says "Choose the county on the customer's page". This matches what the customer form does for a typed ZIP (`CountyField.svelte`). The county is derived, not read, and the review shows it as "County: Warren County, OH (from the ZIP)".

### When a paper value is "the same"

A difference is listed only when the values differ after this per-field comparison. The function is `fill::same(field, now, paper)`.

| Field | Same when |
|---|---|
| `name` | the lowercase alphanumeric words, sorted, are equal ("ALVAREZ, RUTH" and "Ruth Alvarez") |
| `phone` | the digits are equal after dropping a leading 1 from 11 digits, extension included |
| `email` | equal after trimming and lowercasing |
| `address` | equal after `layout::plain` (case and punctuation ignored) |
| `birth_date`, `join_date` | the ISO dates are equal |
| `member_id` | equal after uppercasing and dropping spaces and dashes |
| `zip` | the trimmed strings are equal. "45040" and "45040-1234" differ, so the +4 is listed and never replaces |
| others | equal after trimming |

## Matching

Matching happens per person, as `people::assemble` groups lines today. In fill mode a person is one lead record with its joined lines. Policy parts are ignored, but lines that share a member ID still join, which merges a person printed once per policy.

### Name agreement

`fill::name_fit(paper_name, customer) -> NameFit` returns `Same`, `Near` or `No`.

- `Same` when the sorted plain words are equal, or when the first word of the first name and the whole last name (with its suffix) are equal, ignoring middle names, initials, case and punctuation. The paper name is split with `customers::split`, which already reads "LAST, FIRST". "ALVAREZ, RUTH M" and "Ruth Alvarez" are `Same`.
- `Near` when they would be `Same` except for a suffix on one side ("Harold Finch Jr" and "Harold Finch"). A `Near` customer can only be offered in the question list.
- `No` otherwise. Nicknames are `No`. The row then counts as not in Nura unless another customer fits.

A name index, `fill::Names`, is built once per plan from live customers (`deleted_at IS NULL`). It keys on the sorted words and on (first word of first name, last name without suffix), so finding candidates is a lookup and never a scan of all customers per row.

### Details that agree

`fill::details(paper, customer) -> Vec<(Detail, Agreement)>`, with `Detail` one of `BirthDate`, `Phone`, `Street`, `Zip`, `MedicareId`, and `Agreement` one of `Agree` or `Differ`. A detail missing on either side is left out.

| Detail | Agree when |
|---|---|
| `BirthDate` | the ISO dates are equal |
| `Phone` | the first ten digits after dropping a leading 1 are equal (extensions ignored) |
| `Street` | the street keys are equal. The key is the house number and the street words up to and including the first street suffix, with suffixes normalized (st/street, ave/avenue, rd/road, dr/drive, ln/lane, ct/court, blvd/boulevard, pl/place, cir/circle, way, pkwy/parkway, hwy/highway, ter/terrace). Unit words (apt, unit, #, suite, ste) and anything after them are dropped. Without a suffix the key is the number and the next two words |
| `Zip` | the first five digits are equal. The paper ZIP may come from the address |
| `MedicareId` | the paper's Medicare match tag equals the customer's `protected.match_tag` for `medicare_id` |

A member ID counts as the second detail (owner, second round). It agrees when the printed ID, in capitals without spaces or dashes, equals the customer's `member_id` or the number of one of their live policies, which is where scans kept it before customers had one. A member ID or Medicare ID that agrees for only one of two namesakes settles which one is printed. A member ID that two customers share, or that belongs to a customer by another name, never fills by itself. Email never counts; when it agrees it shows as a hint in the question list ("Same email").

### Classifying a person

For each lead record, `fill::classify` decides one of these:

1. No usable name (the name read has no value): skipped, "no readable name".
2. No customer with a `Same` or `Near` name: skipped, "not in Nura".
3. Exactly one customer could be the person, and that customer is `Same` with at least one `Agree` detail: **match**. It fills without asking. A customer could be the person when the name is `Same`, `Near` or `Middle` and neither `BirthDate` nor `MedicareId` is `Differ`. So a second customer with the name and no details in Nura, or a Jr in the same household, makes the row a question (owner decision 3: "Two customers that both fit a row … never filled automatically").
4. Otherwise it is a **question**. The candidates are every `Same`, `Near` or `Middle` customer, at most 10, ordered by agreeing details. Each shows what Nura has for birth date, phone, address and ZIP beside the paper. Reasons are kept for the screen: "Only the name matches", "Birth date differs", "Suffix differs", "Middle name differs".

Rule 3 adds one safety the owner didn't name. A birth date that differs blocks the automatic fill even when the phone agrees, because a parent and child with one name often share a phone and an address. The row still reaches the user through the question list, so nothing is lost. `Middle` is a name where both sides have a middle name and they differ ("Mary Ann" and "Mary Beth"); an initial fits its name, and a missing middle name fits any.

A ZIP fills only when it goes with the address the customer has: not when that address ends in another ZIP, or the paper prints another street. Taking the paper's address on purpose brings its ZIP along. A town or state column without a street is no address.

### How this maps onto Likely and Twins

`merge::Index` finds likely duplicates by email, phone, member ID, and name with birth date (`Match::Email`, `Phone`, `MemberId`, `NameAndBirth`). It has no key for the name alone, the street or the ZIP. It can't serve decision 3 by itself, and adding those keys would change duplicate warnings across the app (a household shares a street and a ZIP). So `Index` stays as it is.

- `NameAndBirth` from `Index` is the same as rule 3 with `BirthDate` agreeing.
- `Phone` from `Index` plus a `Same` name is rule 3 with `Phone` agreeing.
- `Email` and `MemberId` from `Index` are hints only.
- `Street`, `Zip` and `MedicareId` are new and live in `fill.rs`.

`Twins` matters in the add mode because two rows of one scan might be one new customer. In fill mode, nobody new is added, so in-scan twins don't matter. Two rows that land on the same customer are handled by target (see "Two rows for one customer").

### Medicare ID match tags

The scan hides anything shaped like a Medicare ID before it stores words (`secret::find`, `secret::hide` in `save_text`). In fill mode only, `save_text` first computes `sealer.match_tag("medicare_id", protected::normal(text))` for each hidden word or word run whose text passes `protected::parse(Field::MedicareId, _)`. It stores the tags with their spots in a new `scan_page.tags` column, as JSON `[{"x","y","w","h","tag"}]` with the tag in hex. The tag is the same keyed HMAC that `protected.match_tag` already stores, so it reveals equality and nothing else. No plaintext is kept. `read` already holds the vault, so it passes `vault.sealer()` to `save_text`.

A person's tag is the tag whose spot falls inside one of the person's cell spots. A word hidden later by `rebuild` (a column found only once all pages are read) has no tag. A misread ID gives a tag that matches nobody. In both cases the row falls back to the other details, which is safe.

Scan tables are device-only (`sync/classes.rs`), so tags never leave the device, and `forget` removes them with the scan.

## Data model

One migration, `scan::FILL`, appended to `vault/db.rs` `MIGRATIONS`. It touches device-only tables only, so no synced schema changes.

```sql
ALTER TABLE scan ADD COLUMN mode TEXT NOT NULL DEFAULT 'add' CHECK (mode IN ('add', 'fill'));
ALTER TABLE scan_page ADD COLUMN tags TEXT;
ALTER TABLE scan_record ADD COLUMN how TEXT CHECK (how IN ('auto', 'confirmed'));
```

- `scan.mode` is the session flag. There is one scan per vault (`scan` has one row), so a fill scan and an add scan can't both be open. `scan_start` with a different mode while a scan exists fails with `Conflict`.
- `scan_record.how` records whether a fill decision came from rule 3 (`auto`) or from the user's tap in the question list (`confirmed`). The review uses it to keep confirmed people in their own group, and `scan_fill_review` uses it to know which decisions it may refresh.
- A fill decision reuses the record's existing columns: `action = 'update'`, `target` (the customer), `target_version` (the version the user saw), `fields` (the fields to write) and `state` (`open`, `approved`, `skipped`, `updated`). `fields` holds the blanks to fill plus any differences the user tapped. A field in `fields` whose live value isn't blank is a tapped difference, so no separate column is needed.
- A cleared paper value is the existing `scan_edit` with an empty value.
- A checked value is the existing `scan_settle`.

## Commands

All new commands go in `scan/commands.rs`, are registered like the others, and are listed in `sync/coverage.rs`.

| Command | Kind | What it does |
|---|---|---|
| `scan_start(confirmed, mode?)` | write, device-only tables | Existing command with an optional `mode` ("add" when left out). Fails with `Conflict` when a scan in the other mode exists |
| `scan_status` | read | Existing. `Status` gains `mode` |
| `scan_fill_review()` | write, device-only tables | Refreshes automatic decisions, then returns the `Plan`. See below |
| `scan_fill_decide(id, target, state, use)` | write, device-only tables | Confirms a question (`state: "approved"`, `target`), skips a person (`state: "skipped"`), puts one back (`state: "open"`), or sets the tapped differences (`use: [field]`) on an approved person. The server computes `fields` from the blanks plus `use`. It refuses a `use` field that isn't a listed difference, and any field outside the fillable list (except `name`) |
| `scan_fill_apply(expected, keep, finish)` | write, synced tables | Checks every approved fill, then writes them in one batch. Returns `Outcome` |

The add-mode commands that decide or add (`scan_decide`, `scan_approve_clear`, `scan_finish`) refuse a fill scan with `Invalid { field: "mode", reason: NotAllowed }`. `scan_fill_*` refuse an add scan the same way. Every other scan command (pages, reading, matching, `scan_edit`, `scan_settle`, `scan_record`, `scan_discard`) works in both modes.

### `scan_fill_review`

1. `follow_undo`, as the other readers do.
2. For each lead record that isn't finished:
   - `state = 'skipped'` stays skipped.
   - `how = 'confirmed'` with a target: if the target is live and its version still equals `target_version`, the fields are recomputed and the record stays or becomes `approved`. If the version changed, the record goes back to `open` with its target kept and the entry shows "Changed in Nura since you scanned. Check it again." If the target is in Trash, the record goes to `open` without a target and the entry says so.
   - `how = 'auto'` or no decision: classify again. A match with at least one fillable value becomes `approved`, `how = 'auto'`, with the current version. An `auto` record whose saved version differs from the live one is not approved again silently. It goes to `open` and shows as changed, the same as a confirmed one (owner: "the existing update path re-asks").
3. Return the plan.

Writing decisions here, rather than computing them at apply time, is what lets apply notice a change made after the user looked.

### The plan

```rust
pub struct Plan {
    pub summary: Summary,
    pub entries: Vec<Entry>,
}

pub struct Summary {
    pub customers: usize,             // people that "Fill N customers" writes
    pub values: usize,                // fields that will be written
    pub by_field: Vec<(&'static str, usize)>,
    pub questions: usize,
    pub checks: usize,                // paper values that need a look before they fill
    pub changed: usize,
    pub nothing: usize,               // matched, but every field is filled already
    pub skipped: Skipped,
}

pub struct Skipped { pub not_in_nura: usize, pub no_name: usize, pub by_you: usize, pub unread_lines: usize }

pub struct Entry {
    pub id: String,                   // lead record
    pub kind: Kind,                   // Ready, Check, Question, Changed, Gone, Nothing, Skipped
    pub how: Option<How>,
    pub paper_name: String,
    pub customer: Option<Near>,       // id and name
    pub fills: Vec<Fill>,
    pub differences: Vec<Diff>,
    pub candidates: Vec<Candidate>,   // questions only
    pub conflicts: Vec<Conflict>,     // two rows for one customer
    pub spots: Vec<Spot>,             // where the person is printed
}

pub struct Fill { pub field: &'static str, pub value: Option<String>, pub from: From, pub marks: Vec<Mark>, pub settled: bool, pub spots: Vec<Spot> }
pub enum From { Paper, Address, Zip }   // Zip means a county derived from the ZIP
pub struct Diff { pub field: &'static str, pub now: String, pub paper: String, pub used: bool, pub spots: Vec<Spot> }
pub struct Candidate { pub id: String, pub name: String, pub fit: NameFit, pub agree: Vec<Detail>, pub differ: Vec<Detail>, pub hints: Vec<Match> }
pub struct Conflict { pub field: &'static str, pub values: Vec<(String, String)> }  // (record id, value)
```

The `Plan` holds paper values and customer names, so it is only returned to the page and never written to disk or logs. That matches `records::detail` today.

### Two rows for one customer

When two people of the scan land on the same customer (by match or by confirmation), the plan merges them into one entry under the first row. For each blank field:

- If only one row has a value, or both rows have the same value (by `fill::same`), it fills.
- If the rows disagree, it doesn't fill. It shows as a conflict with both paper values, and the user taps the one to use (`scan_fill_decide` with `use` on that row) or leaves it.

`fill::problem` allows two approved records with the same target only when their `fields` don't overlap. `accept::fill` writes one patch per customer.

### `fill::problem`

The check before apply, run for every approved lead in fill mode. It is the fill-mode counterpart of `records::problem`, and `scan_fill_apply` uses it the way `accept::reopen` uses `problem`.

- the target is live, else `target` NotAllowed
- its version equals `target_version`, else `Conflict`
- `fields` isn't empty, and every field is fillable or `name`
- every field is blank in the live row, or is a listed difference (a tapped one)
- every field's paper value exists and has no open mark
- no other approved record with this target has an overlapping field

## Apply

`scan_fill_apply(expected, keep, finish)` runs in `blocking`, like `scan_finish`.

1. Take the scan `Turn` and `LongWork`, as `finish` does.
2. When `keep` and `finish`, stage the kept page pictures first with `accept::keep` (covers protected numbers and the allowance column).
3. `check(shared, epoch)` so a lock that came in between stops here.
4. `accept::fill(db, store, choice, kept)`:
   - Require a fill scan.
   - Run `fill::problem` on every approved lead. Records with a problem go back to `open`, and if any did, return `Outcome { receipt: None, reopened: n }` without writing anything.
   - Count the distinct target customers. If that isn't `expected`, fail with `Conflict` (the count on the button was stale), as `approve_clear` does.
   - `Batch::begin(db, "Fill in missing info")`.
   - Per customer, build one patch from all its approved records: each record's `row()` filtered to its `fields`, plus `zip` from the address when that was the source, plus `county_fips` when derived. Write it with `customers::save_in(&batch, Some(target), patch, Some(version), None)`. `save_in` drops unchanged keys, validates, and clears the `review` flag of each field it writes.
   - Mark each record `updated` with the batch id, and record `seen` hashes for records and pages, as `accept::accept` does.
   - Keep pages and `forget` when finishing, as `accept::accept` does.
   - `batch.commit(None)`.
5. `reminders::sync(db, false)` and `sync::worker::poke()`, as `app::write` does. (`scan_finish` doesn't poke today; fill apply should, so the iPhone sends the change at once.)

### Sync and history

Every customer write goes through `Batch` and `customers::save_in`, so the sync triggers stamp each changed column and the outbox picks the rows up. Scan tables stay device-only. A fill on the iPhone reaches the Mac and iPad as ordinary customer edits.

The batch writes `change` rows with label "Fill in missing info" and the changed fields. The customer's history (`records/timeline.rs`) then shows "Fill in missing info. Changed ZIP, County." No new history code is needed.

### Undo

The whole apply is one batch, so one undo reverts every customer it touched. The page offers it with `offerUndo(receipt, "42 customers filled", "Fill in missing info")`. `follow_undo` puts the scan's records back to `approved`, so an undone fill can be applied again while the scan is open. As everywhere in Nura, undo is offered until the vault locks.

`customers::save_in` with an expected version refuses if the customer changed in between, and `records::undo` refuses an undo when a later change touched the same fields. A fill can't overwrite a newer edit either way.

## Edge cases

| Case | What happens |
|---|---|
| Protected field (Medicare ID, SSN) | Never read, never filled, never listed as a difference. A Medicare ID on paper helps matching through its match tag, in fill mode only. A secret column stays unmappable, as today |
| Member ID shaped like a Medicare ID or SSN | `customers::validate` refuses it, `fields::read` marks it, and it never fills |
| Two rows for the same customer | Merged into one entry. Agreeing values fill. Disagreeing values become a conflict that the user resolves or leaves |
| Two customers fit one row | Question list, one button per candidate plus "None of these" |
| Same name, different birth date | Question list with "Birth date differs" |
| Customer trashed between review and apply | `fill::problem` finds the target gone. Apply writes nothing and reopens it. The entry says "Ruth Alvarez is in Trash now" and offers only Skip. Restoring her from Trash and returning to the review offers the fill again |
| Customer changed between review and apply | The version differs. Apply writes nothing, reopens that person, and says "1 customer changed since you checked. Look at it again. Nothing was filled." The review shows the entry as changed with its fresh blanks, and it needs a tap ("Fill this one") before the button counts it again |
| Customer changed between scan and review | `scan_fill_review` sees the version change on an earlier decision and asks again in the same way |
| A blank that someone filled meanwhile | Covered by the version check. After the re-ask, that field is a difference, no longer a fill |
| Paper value fails the customer rule (ZIP "4504") | No value, so it shows under "Check" with the picture of the cell. The user can type it or leave it |
| Vault locks mid-flow | Reading and the camera stop as today (`scan::on_lock`). Pages, decisions and the plan's inputs stay in the encrypted vault. After unlock, the scan page resumes at the review. The apply is one transaction. A lock before commit (`check(epoch)`) leaves nothing written. A lock after commit leaves the fill done, and the undo offer is gone, as for every action |
| iPhone goes to the background during apply | The apply is one short transaction under `LongWork`. The one-minute grace period (iOS owner decision 6) is longer than a 10,000-record apply |
| Printed lines that couldn't be read | Counted in `skipped.unread_lines`. Fill mode doesn't offer to type them |
| A page whose rows Nura can't find | On the Mac and iPad, Mark by hand as today. On the iPhone, the page says to turn the page or take it again. Mark by hand stays off the phone (see Open questions) |
| Starting fill while an add scan is open | `Conflict`. The page shows "You have a scan in progress for adding customers" with "Go on with it" and "Discard it" |
| Remembered layout maps policy columns | Harmless. Fill mode ignores policy columns and doesn't ask for the carrier or status words |

## The review screen

One new component, `src/lib/scan/Fill.svelte`, replaces Review and People when `status.mode === "fill"`. It is phone-first and fills the width on iPad and Mac with the same layout in two columns from 900pt. Nothing in it depends on hover or keys, though the Mac keeps Return to confirm a focused question.

Order, top to bottom:

1. **Summary card** (pebble shape `--pebble-2`). Nura in "happy" or "think" mood. "Nura can fill 42 customers." Below that, one line per field: "ZIP for 40, County for 31, Phone for 3." Then the open items as chips that scroll to their section: "5 questions", "2 values to check", "1 changed". Then the skipped note: "12 rows skipped: 10 aren't in Nura, 2 have no name Nura could read." When `unread_lines` is non-zero: "3 printed lines couldn't be read."
2. **Is this the same person?** One card per question. On top, the paper row: the crop of the printed name (existing `Crop.svelte`) and the paper's details. Under it, each candidate: name, then what agrees ("Same ZIP") and what differs ("Birth date differs"). Buttons: "Same person" (one per candidate when there are several) and "Not them" / "None of these". After a tap the card collapses to one line ("Ruth Alvarez, confirmed. Undo") and the next question gets focus.
3. **Check these values.** Each paper value with an open mark that would fill a blank: the field name, the crop, the read value in an input, and "Looks right", "Fix" (focus the input) and "Leave it empty". These call `scan_settle` and `scan_edit`.
4. **Changed since you scanned**, when any. Each entry shows its fresh fills and a "Fill this one" button.
5. **Ready to fill.** One row per customer: the customer's name, then one line per fill, "ZIP 45040", "County Warren County, OH, from the ZIP". A "From the address" note where it applies. Under the fills, "2 values differ from Nura" collapsed by default. Opening it shows each difference read-only, "Phone. In Nura: (555) 010-0100. On paper: (555) 555-0142", with a "Use paper" toggle button (`aria-pressed`). A conflict from two rows shows both paper values as two toggle buttons. Each row has "Skip" (and "Undo skip" when skipped). The list shows 50 rows, then "Show 50 more".
6. **Nothing to fill**, collapsed: "8 customers already have everything this list shows."
7. A sticky bar at the bottom, inside the safe area: "Fill 42 customers" (primary, disabled at 0) and "More" with "Discard scan" and "Leave for later". It sits above the home indicator with `padding-bottom: max(12px, env(safe-area-inset-bottom))`.

Apply sheet (the existing `Ask` dialog): "Fill 42 customers?" "Only empty fields change. You can undo this until Nura locks." When questions or checks are left: a choice of "Keep the rest for later" or "Finish without the rest", as in `Finish.svelte`. When finishing: "Keep the pages as documents" with the existing wording about covered numbers.

Done screen: Nura "joy". "42 customers filled." Counts by field. The note to store or shred the printouts, as today. "See customers" and "Scan another list".

Phone rules for every part of this screen and the Match step: no horizontal overflow at 402pt, 16px gutters, targets at least 44pt, inputs and selects at 16px or larger, safe areas on the sticky bar, and the beluga press on buttons (existing `data-press`). Plain copy, as above, with no "records", "fields" or "mapping" in what the user reads where a plainer word exists.

## Entry points and flow

- Customers page Hero: a secondary button "Fill in missing info" beside "Scan printouts". It links to `/customers/scan?mode=fill`.
- Scan page, before a scan starts (`Confirm.svelte`): two choices as large pills, "Add new customers" and "Fill in missing info", with one line each. `?mode=fill` preselects the second. The consent checkbox stays.
- Fill steps: Pages, Match, Review. There is no separate Finish step; the sticky bar applies. Match is skipped when every group is confirmed or remembered and confirmed.
- The iPhone "Finish on iPad or Mac" hand-off stays for the add mode and doesn't show in fill mode. The phone step bar stays hidden. A compact "Pages · Columns · Review" segment replaces it in fill mode so the user can go back.
- Match in fill mode: the Policy group of choices is hidden, the carrier and status-word questions don't show and aren't required, and a line above the columns says "Match the columns that identify people (name, birth date, phone, address, ZIP) and the ones you want to fill."

## Column guessing

`fields::guess` for a spreadsheet print (`Kind::Sheet`) only knows the roles in `sheet::ROLES`, which have no ZIP, address, city or state. A ZIP column on a spreadsheet print is left unmatched today. For a sheet column whose role is `Other`, `guess` also tries the names `csv::guess` knows for `zip` and `address`, and the city and state names from the `extra` list. `sheet.rs` roles and column finding don't change, so reading is unaffected. This helps both modes.

## Tests (summary)

Each ticket lists its own. The end-to-end test draws invented printouts with `vision::test::draw`, as `scan/tests.rs` does, and uses invented people only (for example "Ruth Alvarez", "Harold Finch", "Flora Moss"). It extends the pattern of `updates_change_only_chosen_values_and_twins_need_a_choice`.

## Open questions for the owner

Answered 2026-12-05, second round: a member ID counts and email doesn't; Mark by hand stays off the iPhone, which says to rescan or turn the page; a differing birth date blocks the automatic fill.

1. (Answered) Email and member ID don't count as the second detail (decision 3 lists birth date, phone, address and Medicare ID). A carrier list with name, member ID and ZIP would then send every row to the question list. Should member ID count?
2. Mark by hand stays off the iPhone. A page whose rows Nura can't find needs a retake or the iPad or Mac. Is that acceptable under decision 5?
3. A differing birth date blocks the automatic fill (rule 3 above). Confirm.

## Tickets

1. `01-fill-mode-session.md`: the mode flag, migration, `scan_start(mode)`, and mode guards
2. `02-matching.md`: name agreement, details, name index, classification
3. `03-medicare-match-tags.md`: tags at read time and Medicare agreement
4. `04-zip-and-column-guessing.md`: ZIP from the address, county from the ZIP, sheet column guesses
5. `05-fill-plan-and-decisions.md`: `scan_fill_review`, the plan, `scan_fill_decide`, re-asking
6. `06-apply.md`: `scan_fill_apply`, one batch, sync coverage, history, undo
7. `07-fill-review-screen.md`: `Fill.svelte`, phone first
8. `08-entry-points-and-flow.md`: Customers button, start choice, route steps, done screen
9. `09-match-step-on-phone.md`: Match in fill mode and at phone width
10. `10-end-to-end-and-iphone.md`: the motivating case end to end, and the iPhone Simulator pass
