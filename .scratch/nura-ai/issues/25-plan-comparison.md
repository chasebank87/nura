# Plan comparison on the device

Status: needs-triage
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
