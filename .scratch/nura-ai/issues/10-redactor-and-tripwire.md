# Redact the user's text and scan every request

Status: resolved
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

### 2026-12-06: built

What was built:

- `src-tauri/src/ai/vault_index.rs` has `VaultIndex`, the folded form shared by the redactor and the tripwire (NFKC with accents removed, lower case, zero-width and bidi characters dropped, and a byte map back to the typed text), and the in-memory slot for both indexes. `build` runs at unlock (`records/trash.rs` calls `ai::unlocked`) and when the assistant is turned on. `forget` runs first thing in `Vault::lock` and when the assistant is turned off. `refresh` rebuilds when a record the indexes read has changed (`records::ai_index::stamp`). The agent loop (ticket 12) should call it before it redacts or builds a body.
- `VaultIndex` holds full names in several forms: as stored, first plus last, the first word of the first name plus the last, "Last First", and "Mr./Mrs./Ms. Last" when the last name is unique. It also holds attendee names, 10-digit phones, emails, member IDs and policy numbers (letters and digits only), birth dates as digits (YYYYMMDD, MMDDYYYY and without leading zeros), street lines of addresses, record names, and each word of first and last names for rule 3. It stores the folded values only and never writes them anywhere.
- `src-tauri/src/ai/redact.rs` has `FreeTextIndex`, which keeps only hashes of 8-word shingles, and `run(text, &VaultIndex, &FreeTextIndex, &Chat)`. `Chat` holds `has_person` and `public_only`. The result is `Redaction::Blocked { why, copy }` or `Redaction::Ready(Draft)` with chips, prompts, an optional warning, `has_person` and counts by kind for `ai_egress.redactions`. Both serialize for the composer (ticket 13). `Draft::finish(mint)` takes a handle for each chip and is the only maker of `UserText`. `redact::log` writes the `blocked` / `health_with_person` row through `sent::block`.
- `src-tauri/src/ai/tripwire.rs` has `scan(bytes, &VaultIndex, &FreeTextIndex)`, `check` for one string (ticket 21 can reuse it), and the SSN and MBI patterns (`identifier`, `mbi`). It reads only string values. Phones and birth dates are matched on digit runs joined across separators, and IDs on letter-and-digit runs. Text spelled one letter at a time is matched against names written with no spaces, and emails with spaces removed.
- `outbound.rs`: `Outbound::build` ends with the scan. A hit is `Blocked::Tripwire(Match)`. New codes are `unindexed` (no indexes held, so nothing is built) and `health_with_person`. `UserText::redacted` is for `redact` only.
- `src-tauri/src/records/ai_index.rs` holds the SQL that reads the values (one `UNION ALL` over live rows), the sync members' device names from the keyring, and the stamp. `privacy.rs` lets `src/ai/` name `records::ai_index`, and only `vault_index.rs` may call `ai_index::entries`. `records/counties.rs` gained `place_names()`.
- Data files: `src-tauri/src/ai/health_terms.txt` and `src-tauri/src/ai/common_words.txt`. One-word state and county names from `counties.json` join the common-word list.
- New dependency: `unicode-normalization` 0.1, for NFKC and NFD. It is not an HTTP or TLS crate.

Tests (full lib suite: 1011 passed, 9 ignored): 23 in `ai::redact`, 9 in `ai::tripwire`, 2 in `records::ai_index`, and 1 in `vault` (`the_assistants_indexes_are_built_at_unlock_and_dropped_at_lock`). They cover every §12.3 case this ticket owns, red-team cases 7, 8, 9, 22 and 23, the 7-word fragment, every leak kind in plain, JSON-escaped, NFD, zero-width and spaced variants, JSON numbers and keys skipped, the kind-only block row, empty indexes after lock, and a note shingle in a tool result's `RefText`. Copy provenance (the rendered-phone and short-fragment cases) is ticket 22's.

Choices and deviations:

- `VaultIndex` lives in `ai/vault_index.rs`, not `ai/mod.rs`, so `mod.rs` stays short. The vault reads are in `records/ai_index.rs` rather than a projection. `project.rs` refuses `Local` values, and folders, documents and sync devices are unreachable, so a projection would have meant loosening those checks. The values only decide what is blocked or swapped, and none can enter a body.
- `tripwire::scan` also takes the `FreeTextIndex`, as the scope's last bullet requires.
- The tripwire does not look for catalog plan, plan type, activity type or carrier names. They are the agent's catalog, they often equal a public CMS plan or carrier name, and the block copy says "a customer's details". The redactor still swaps them to `pl_`, `pt_`, `at_` and `ca_` chips. Event, venue, folder, document, batch task and device names are checked by both.
- A record name made only of common words or words of 1 or 2 letters is left out, for example the built-in "Medicare Advantage" and "Call". Otherwise every "call" typed would become a chip.
- Names with no chip are masked: an attendee with no client is `[name]`, a batch task title is `[task]`, a device name is `[device]`, and a member ID that belongs to no client is `[id]`. A digit run next to a phone or ID word (within three words) is `[number]`. A vault address becomes the person's `p_` chip, like a phone or email. A client's birth date is masked as `[date]` in any conversation. Ages become `[age 70-74]`.
- When two customers share a name, the chip carries both records and the composer has the user pick. An error from `finish`'s `mint` stops the message.
- In a `public_only` conversation, a person, policy number or person-bearing record name (event, venue, folder, document, batch task, device) blocks with the public-only copy. Catalog names stay as typed, since that conversation takes no chips, and no rule 3 prompts are shown. ZIPs still become `z_` handles.
- A one-word name such as "Cher" isn't a full name and isn't matched. Rule 3 can still ask about it.
- In tests each thread keeps its own indexes, and a thread that built none checks against empty ones. In the app, `current()` is `None` until an unlock with the assistant on, and `Outbound::build` then refuses with `unindexed`.
- The "spaced" variant in the tripwire tests puts a space after every character. For the free-text shingle, which is matched on words, the variant splits the words with runs of spaces and line breaks.

### 2026-12-06: review fixes

- Text in brackets counts as a chip the user made only when it is a well-formed handle (`Handle::shape`). Before, `⟦Mary Lopez⟧` or `⟦212-555-0199⟧` skipped every rule and went out as typed.
- The indexes also read customers, attendees, policy numbers and free text in Trash. A trashed customer is still a customer. Their values are masked (`[name]`, `[phone]`, `[id]`), never swapped for a handle, and rule 3 doesn't offer them. Catalog and record names still come from live records only.
- `FreeTextIndex` also reads `customer.permission_source`, `plan.coverage`, `event.location` and the `source` columns of `event_attendee` and `event_policy`, free-text columns in the spec §4.2 table that the first version missed.
- Left for ticket 12: the agent loop must call `vault_index::refresh` before it redacts or builds a body (noted in its Comments).
- Not changed: a one-word event, venue, folder, document, task or device name that isn't on the common-word list is looked for by the tripwire, so a model reply that happens to use that word blocks the request. That follows spec §4.8. If it blocks too often, ticket 20's evals should show it.
