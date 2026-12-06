# Medicare ID match tags for fill scans

Status: ready-for-agent
Blocked by: 01, 02
Spec: ../spec.md ("Medicare ID match tags")

## Goal

A Medicare ID printed beside a person counts as the second detail, without the ID ever being stored.

## Scope

- `scan::read` passes the vault's `Sealer` to `save_text` when the scan's mode is fill. In the add mode nothing changes.
- In `save_text`, before `secret::hide`, for each word run that `secret::find` (and the page-alone `layout::find(..).secret`) marks, join its text, and if `protected::parse(Field::MedicareId, text)` succeeds, compute `sealer.match_tag("medicare_id", &protected::normal(text))`. Collect `{x, y, w, h, tag}` (tag in lowercase hex, box as the union of the run's word boxes) and store the list as JSON in `scan_page.tags`. Zeroize the joined text.
- `turn` and a re-read clear `tags` with the other read columns.
- `fill.rs`: `tags_of(record, pages) -> Option<Vec<u8>>`, the tag whose box centre falls inside one of the record's cell spots. Two different tags inside one person's spots give `None`.
- `classify` gets each candidate's `protected.match_tag` for `medicare_id` in one query per plan (`SELECT customer_id, match_tag FROM protected WHERE field = 'medicare_id'`), and fills `Detail::MedicareId`.
- No tag, plaintext or last four is ever returned to the page. The plan only says "Same Medicare ID".

## Acceptance criteria

- A fill scan of a page with a Medicare ID column and a customer whose sealed Medicare ID matches: the person is `Match` on name and Medicare ID, with no other detail on paper.
- The same page in the add mode leaves `scan_page.tags` empty.
- No scan table holds the Medicare ID or any 4-character run of it (check with the existing `texts` helper).
- A misread ID (one letter wrong) matches nobody and the person becomes a question.
- Discarding or finishing the scan removes the tags.

## Tests

- `scan::tests::fill_matches_on_a_medicare_id_without_keeping_it` (Bench): invented customer with `protected::save` of an invented valid MBI (for example "1EG4-TE5-MK73", already used in tests), a drawn page with Name and "MBI" columns, fill scan, check the class, then search every scan table's text for the MBI and its last four.
- `scan::tests::add_mode_stores_no_tags`.
- Unit test for `tags_of` with two boxes in one person.
