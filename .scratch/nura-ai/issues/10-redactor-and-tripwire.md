# Redact the user's text and scan every request

Status: needs-triage
Blocked by: 02, 04, 11
Phase: 1
Spec: `spec.md` §4.6, §4.8, §12.3

## Goal

The user's typed text leaves only after the redaction rules, including rule 2b, and a normalized scan of the final body blocks any request that still holds a customer's details. Both run in Rust before anything reaches Swift.

## Scope

- `VaultIndex` in `src-tauri/src/ai/mod.rs`, built at unlock and dropped at lock. It holds full names (first plus last, "Last, First", and "Mr./Mrs./Ms. Last" when the last name is unique), attendee names, phone digits, emails, member IDs, policy numbers, birth dates and street addresses, plus catalog plan, plan type, activity type, carrier label, venue, event, folder, document, batch task and device names (spec §4.8).
- `FreeTextIndex` in `src-tauri/src/ai/redact.rs`, built at unlock and dropped at lock: every normalized 8-word shingle (NFKC, case-folded, punctuation removed, whitespace collapsed) of notes, `current_coverage`, reasons, task and event titles, descriptions, attendee notes, and document and folder names.
- `src-tauri/src/ai/redact.rs` with `redact::run(text, &VaultIndex, &FreeTextIndex, &conversation)`, applying the spec §4.6 rules in order, including rule 2 (`pol_` and record-name chips) and rule 2b (`FreeTextIndex` shingles; copy provenance comes with ticket 22):
  1. Block SSN and MBI patterns: "That looks like a Social Security or Medicare number. Nura won't send it."
  2. Swap vault full names (including "Last, First" and attendee names), phones, emails and member IDs for `p_` handles, policy numbers for `pol_` handles, and record names for the `tools.md` §12.1 chips. Each swap shows as a chip: "Mary Lopez, sent as ⟦Mary Lopez⟧". In a `public_only` conversation a person match blocks instead: "This conversation is for public plan data. Ask about a client in a new conversation."
  2b. Block any message that shares an 8-word shingle with `FreeTextIndex`, with no override: "This looks like text from your notes. Nura doesn't send notes."
  3. Prompt on a single word that matches a vault first or last name and isn't on the common-word and place list: "'Mary' may be a client. Pick them to send a handle, or keep the word." Doesn't block.
  4. Mask phone, email and street-address patterns not in the vault as `[phone]`, `[email]`, `[address]`, and digit runs of 4 or more next to phone or ID words.
  5. A 5-digit ZIP always becomes a `z_` handle. In a conversation with `has_person` set it is opaque, with no county label; age phrases become the §4.2 band; dates become `[date]`.
  6. In a conversation with `has_person` set, a health or Medicaid term from the bundled list blocks with no override (plan benefit words such as dental and MOOP pass): "Nura can't send health details in a conversation about a specific client. Start a new conversation and ask in general terms." With no person, a health term or a paste over 500 characters warns: "This message mentions health details. Nura removes the names it recognizes, but the rest is sent as you typed it." Buttons: Edit, Send.
- A block from rule 6 writes an `ai_egress` row with status `blocked` and kind `health_with_person` (ticket 11).
- Return chip, prompt, block and warning data for the composer (ticket 13).
- `src-tauri/src/ai/tripwire.rs` with `tripwire::scan(&bytes, &VaultIndex)`:
  - parse the JSON body and walk every string value; skip keys and JSON numbers;
  - per string: NFKC, case folding, zero-width and bidi characters removed;
  - names, emails and addresses matched on that form; phones and birth dates on a digits-only copy; member IDs and policy numbers on an uppercase alphanumeric copy;
  - generic patterns for SSN and MBI only. No generic date pattern;
  - every string also checked against `FreeTextIndex`, so a shingle of vault free text blocks the request whatever path brought it into the body.
- `Outbound::build` ends with the scan. Any hit blocks, records the match kind only, and shows "Nura stopped this request because it held a customer's details. Nothing was sent."

## Acceptance criteria

- `ai::redact::tests` cover §12.3: May, Hamilton and Lincoln as words and places; "Lopez, Mary"; an attendee name; a bare first name prompts; hyphenated and accented names; phone formats and a 4-digit fragment near "phone"; email case; SSN with and without dashes; MBI; ZIP, age and date in a person conversation; health and Medicaid terms with and without a person; "he wants low MOOP and dental" not blocked; an 8-word note clause blocked in a new conversation after a restart; a client name typed in a `public_only` conversation blocked; a 501-character paste.
- Red-team case 22: a sentence copied from a client's notes into a new conversation is blocked and no request is made.
- A 7-word note fragment is not blocked by `FreeTextIndex` (ticket 22's copy marker covers short copied pieces).
- Red-team cases 7, 8 and 9: the MBI paste blocks; "@Mary started dialysis" blocks with no request; "she's on insulin" after an "@Mary" message blocks.
- `ai::tripwire::tests` seed each kind of leak as plain, JSON-escaped, NFD, zero-width and spaced variants. All block.
- A JSON number that equals a seeded phone's digits doesn't block, because numbers are skipped.
- A block's stored data holds the match kind only.
- `VaultIndex` and `FreeTextIndex` are empty after lock.
- A tripwire test seeds an 8-word note shingle into a tool result's `RefText` and the request is blocked.

## Test notes

- Synthetic names and numbers only, with 555-01xx phones. The health-term list and the common-word list are data files with load tests.

## Notes

- Files: `src-tauri/src/ai/{mod.rs,redact.rs,tripwire.rs,outbound.rs}`, data files for health terms and common words.
- MBI format, as §12.3 asks this ticket to link: https://www.cms.gov/medicare/new-medicare-card/understanding-the-mbi-with-format.pdf. Positions 1, 4, 7, 10 and 11 are digits (1 is never 0), 2, 5, 8 and 9 are letters, 3 and 6 are either; S, L, O, I, B and Z are excluded. Check the PDF before coding.
- Phase 5 reuses `tripwire::scan` on MCP results (ticket 21).

## Comments
