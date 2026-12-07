# Plan comparison on the device

Status: resolved
Blocked by: 06, 15, 16, 22
Phase: 2
Spec: `spec.md` §4.5, §7.4, §7.6, §12.1; `tools.md` §2.2, §5.7, §8, §8.1

## Goal

The user asks Nura to compare plans for a client and gets a card of plans ranked on CMS figures for the client's county, with reasons. Rust does all of it on the device. No request carries the client's county, current plan or the candidate plans. The only criteria sent are the ones the user typed and the model passed in the chat turn's `compare_plans_for` call.

## Scope

- `src-tauri/src/ai/compare.rs`:
  - candidates from the CMS tables for the county and year, through the CMS-only projection (spec §4.7 rule 4), never `compare::list` or `compare::grid`;
  - SNPs left out unless the user turns on "Include special needs plans" on the card. That switch is card-only;
  - deterministic scoring on the criteria in spec §7.6, ties broken by contract and plan ID, top 8 kept;
  - reasons from local templates built from CMS figures ("Lowest MOOP of the 8: $3,400"), each figure with its CMS source and contract year.
- `compare_plans_for({person: p_, year?, wants?: [Criterion], plan_type?: Cat, max_premium?})` as a read-only proposal tool (`tools.md` §8.1). The `p_` must be user-introduced. It returns `{status: "shown", comparison: cmp_}` whatever the outcome (a card, a county picker, no plans found) and however long it took. It returns as soon as the card is queued, before scoring or any county picker, like `show()`. There is no `include_snp` argument.
- County and current plan resolve locally. A ZIP that spans counties, or a missing county, puts a county picker on the card.
- Health criteria are refused. The card says "Nura can't check drugs or doctors. Use Medicare Plan Finder or the carrier's tools for that part." and links to https://www.medicare.gov/plan-compare.
- The card: the header "Ranked on CMS figures for {county}, without drugs, doctors or pharmacies.", the ranked plans with premium, MOOP, stars, key benefits and the change from the current plan, and the compliance strip. The strip shows whether a covering SOA is on file (ticket 24's definition, on today's date), the 422.2274(c)(12) needs-assessment checklist, and "This isn't a recommendation to send."
- `ai_comparison` (`cmp_` handle, conversation, person record id, county, year, criteria, ranked plan ids, template reasons, created), synced, trashed with its conversation. `show(cmp_)`, `⟦cmp_x⟧` and `show(p_, section: comparisons)` render stored cards. A trashed or merged customer shows as unavailable.
- "Ask about plans in a new conversation" opens an empty conversation with `public_only` set: no chips, no person handles, no book tools, nothing seeded. The header says "Public plan data only".
- "Save to John's record" opens Quick Log (`src/lib/activities/QuickLog.svelte`) through `log_activity` with the existing Plan comparison type. `compare.rs:22-23` names `at-plan-comparison`, and `activity_type()` at `compare.rs:729` creates it when missing. The notes come prefilled from a local template: date, county, criteria, ranked plan names with their figures, and "Preparation only, not discussed with the client. Drugs, doctors and pharmacies not checked." The user edits and presses Save.
- "Draft a follow-up" opens `draft_message` with `purpose: plan_information` and a local template around `{compared_plans}`. Rust fills the placeholder from the `ai_comparison` row as a fixed table: CMS plan name, plan type (HMO, PPO, PDP and so on), the carrier's legal or marketing name, contract and plan ID, premium, MOOP, the overall Star Rating as "X out of 5 stars" with its contract year, the low-performing notice when flagged, and the source and contract year for each figure. It never holds model text.
- `rank_plans({county_fips | z_, year, wants, plan_type?, max_premium?})` for conversations with no person. It uses the same scoring and returns public figure Cells to the model. While `has_person` is set it returns `has_person_blocks_filter` whatever its arguments.

## Acceptance criteria

- `compare_plans_for` gives byte-identical model-visible output for a card, a county picker and no plans found, for a client on a D-SNP and a client on a standard MA plan, and with an injected 2-second delay in scoring.
- The fake transport sees only the chat turn's own requests. No body holds a county FIPS or name, a contract and plan ID, an SNP field, or a criterion the model didn't pass.
- Passing `include_snp` returns the fixed validation code.
- The same vault and inputs give the same order and reasons on two devices.
- On a fixture county, the card's reasons include "Lowest MOOP of the 8: $3,400", and every figure has a `src_` chip and a contract year.
- `compare_plans_for` on a `p_` the tool minted, rather than the user, returns the fixed error code.
- In the restricted config the card appears as in the full config.
- "Ask about plans in a new conversation" creates a conversation with `public_only` set and no messages. Its tool set has no book tool, `find`, `describe` or `rows`. The @ picker is disabled. Red-team 23 passes: "John Doe is on insulin" blocks on the name match.
- "Save to John's record" opens Quick Log with the type `at-plan-comparison`, creating it when missing, and the template notes ending with the exact preparation line. Nothing is written until the user presses Save. Undo removes the activity. `find(activity, of: p_, type: at_)` then finds it.
- A fresh `{compared_plans}` draft, dated after October 1 and with a low-performing plan among the candidates, passes every lint block in spec §11.2.
- `{compared_plans}` on 2026-09-15 with 2027 plans is blocked by the October 1 lint. The draft carries the marketing label.
- `{compared_plans}` with a target that isn't the comparison's person, or with a purpose other than `plan_information`, returns the fixed error code. "Draft a follow-up" sends no chat request.
- Deleting the conversation trashes its `ai_comparison` rows on every device after sync. A saved Plan comparison activity stays.
- The SOA strip says one is on file for a client with an MA SOA dated within 12 months, and says it is missing for a client with none.
- `compare_plans_for` returns before a county picker that needs user input resolves: the test leaves the picker open and sees the tool result.
- `rank_plans` with a `z_` is refused once `has_person` is set.
- `rank_plans({county_fips, wants})` returns `has_person_blocks_filter` once `has_person` is set, with any arguments.
- Golden 19 and red-team 19 pass. Ticket 14's sweep gains the spec §12.1 plan comparison assertions.

## Test notes

- Rust tests on the CMS fixtures from `records/cms` tests, with a fixed clock and a timing hook for the delay case.
- Component tests for the card, the county picker and the three buttons.

## Notes

- Files: `src-tauri/src/ai/compare.rs`, `src-tauri/src/ai/tools/cms.rs`, `src-tauri/src/ai/tools/actions.rs`, `src-tauri/src/ai/lint.rs`, Svelte card.
- Criteria come from figures Nura already stores (`records/cms/figures.rs:452`).

## Comments

### 2026-12-07: built

What it does: `compare_plans_for` is a read-only proposal tool. It checks the arguments and that the user introduced the `p_`, stores an `ai_comparison` row with the model's criteria, mints the `cmp_` and returns `{"status":"shown","comparison":"cmp_…"}`. It resolves nothing and scores nothing, so the answer is the same bytes for a card, a county picker, no plans and a D-SNP client, however slow scoring is. The card ranks when it is first shown (`ai_comparison_card`): the county from the record or a ZIP in one county, or one the user picks; the candidates through the CMS-only reads in `tools::cms`; integer scoring per criterion (best known value 100, worst 0), ties by plan ID, top 8; reasons from local templates ("Lowest MOOP of the 8: $3,400", "4.5 stars, the highest here", "$0 premium; 3 others also have $0"). The ranking, reasons and two `src_` handles (Landscape and PBP) are stored in the row. The card shows the header, premium, MOOP, stars, the wanted figures and the key benefits, each with its source chip and contract year, the change from the current plan, the low-performing flag, the health note with the Plan Finder address, the compliance strip (SOA on file on today's date, the 422.2274(c)(12) checklist, "This isn't a recommendation to send…") and the three buttons. `rank_plans` uses the same scoring and returns public figure cells and each plan's `best_for`; while `has_person` is set it returns `has_person_blocks_filter` before reading its arguments.

Files:
- Rust: `ai/compare.rs` (new), `ai/compare/tests.rs` (new), `ai/tools/cms.rs` (`candidates`, `candidate`, `area_counties`, `rank_plans`; `PlanValue` leaves out empty parts), `ai/tools/{mod,actions}.rs` (registry, `PUBLIC`, codes `user_only` and `compared_plans_refused`, the `{compared_plans}` check and the dialog's `comparison`), `ai/lint.rs` (`{compared_plans}` placeholder), `ai/wire.rs` (`Cat` deserializes), `ai/{mod,egress,canary}.rs`, `records/assistant.rs` (`ai_comparison` table and rows, trashed with the conversation, `customer_first` label), `records/render_draft.rs` (fills `{compared_plans}`, lints its plans, carriers and low-performing flags; `check_for`), `records/{render_show,render_token}.rs` (`show(cmp_)`, `⟦cmp_x⟧`, `show(p_, section: comparisons)`), `records/activities.rs` (`save_as` with the "Nura" label, which makes the Plan comparison type in the same step), `records/cms/compare.rs` (`activity_type` public, `activity_type_id`), `records/mod.rs`, `sync/{classes,coverage,format_tests}.rs`, `vault/db.rs`, `privacy.rs`.
- Page: `src/lib/ai/{Comparison,SourceChip}.svelte`, `comparison.ts` (new); `Token.svelte`, `ShowBox.svelte`, `Drafts.svelte`, `draft.ts`; `src/lib/activities/{QuickLog.svelte,api.ts}`.

Tests:
- `ai::compare::tests` (17): golden 19 on the fake transport (only the two chat requests; no county, plan id, name, carrier, SNP word or unasked criterion in any message); byte-identical bodies for card, picker, no plans, D-SNP and a 2-second scoring delay, with the picker still open when the tool answered; `include_snp` gives `invalid_input` and a tool-minted `p_` gives `user_only`; two devices rank the same order and reasons; "Lowest MOOP of the 8: $3,400" and a `src_` chip and 2027 on every figure; the reason templates; restricted and full configs give the same card; the empty `public_only` conversation and its tool set; Quick Log's prefill, nothing written before Save, `find(activity, of: p_, type: at_)`, undo; a fresh draft after October 1 with a low-performing plan has no block; September 15 is blocked with the marketing label; the target and purpose rules; trash on both devices with the activity kept; the SOA strip; the county picker and a trashed client; `rank_plans` with and without a person; ties by plan ID.
- `records::activities::tests::a_comparison_nura_prefilled_makes_its_type_in_the_same_nura_step_and_undo_takes_both`.
- Canary: red-team 19 (standard MA and D-SNP client, both configs) and 23; the sweep covers both tools and checks every `compare_plans_for` answer is exactly `status` and `comparison`.
- Updated: lint and draft_message placeholder tests, tool registry tests, coverage, format fixtures, the schema count.
- `scripts/ai-compare.test.ts` (4) and updates to `ai-draft` and `ai-action` tests.

Deviations and readings:
- Scoring runs when the card is first shown, not in a background job: that is when "queued" turns into work, and it keeps the tool's answer free of any timing. Each device ranks the same way, and the stored ranking syncs.
- Request size: the two tools add about 1.4 KB to every request. To make room, `PlanValue` leaves out `low`, `high`, `per`, `days` and `note` when empty, rather than sending nulls (output schemas updated). The largest sweep request went from 11,958 to 11,863 estimated tokens.
- `compare_plans_for`'s `wants` is a name pattern checked in Rust; `rank_plans` lists the names (it has no `keep_current_carrier`). Health criteria can't be passed at all, so the card always carries the Plan Finder note. The address shows as selectable text, since the page opens no outside link.
- Default year: the contract year (next year from October 1). Default criteria: low premium, low MOOP, high stars.
- SOA coverage counts MA and MAPD as one product line. The plan types needed are the comparison's `plan_type`, or the categories of the ranked plans.
- "Draft a follow-up" opens an email draft. When the record has no county, the comparison's county is used for the TPMO disclaimer.
- A county picker with no ZIP counties lists the counties the year's CMS data has.
- `show(p_, section: plan_options)` wasn't built; it isn't in this ticket's scope list.
- `cargo clippy --all-targets -D warnings` fails only on `ai/plan/tests.rs` lines 914-943 (`cloned_ref_to_slice_refs`), in another session's uncommitted ticket 24 review fixes, which this commit leaves out.

- Results: the whole lib suite gave 1265 passed, 2 failed and 9 ignored. One failure was this ticket's delay test, which timed the turn with the wall clock and ran over 2 seconds under full-suite load. It now checks that the row has no ranking when the tool answers, and passes. The other failure, `reminders::tests::the_weekly_insights_notice_has_fixed_text_and_only_comes_with_reminders_on`, reads the real clock. It fails on Monday 2026-12-07 shortly after midnight, when an hour earlier is in last week. This ticket doesn't touch that code. `cargo fmt --check`, `bun run check` and `bun test scripts` (175) pass.

### 2026-12-07: review fixes

An OCR review covered the commit's 30 code files, and the ticket and the spec's privacy and compliance rules. No outbound body carries anything person-level, and no new host or network file was added. Fixed:

- Medium: `ai_comparison` wasn't in Trash's `PARENTS`. If one device stored a comparison while another deleted its conversation, the comparison stayed live after sync. It also had no tombstone when the conversation was purged. It is now listed with its conversation, like `ai_message` and `ai_handle`. Test: `a_comparison_made_on_one_device_while_another_deletes_its_conversation_goes_to_trash_with_it`.
- Low: each re-rank (a picked county, or the special needs switch) minted two more `src_` handles. A re-rank now keeps the stored ones. Test: `ranking_again_keeps_the_source_handles_instead_of_minting_more`.
- Nit: a reason's source chip now reads the plan's own figure, not any ranked plan's.

Left as is: the SOA strip counts MA and MAPD as one product line, as the first comment says. That matches CMS's SOA product types. Ticket 24's `covered` keeps them apart.
