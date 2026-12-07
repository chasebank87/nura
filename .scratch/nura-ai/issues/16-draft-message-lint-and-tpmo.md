# Draft messages with consent, lint and the TPMO disclaimer

Status: resolved
Blocked by: 15
Phase: 2
Spec: `spec.md` §7.4, §10.6, §11.1, §11.2, §11.3

## Goal

Nura writes one template with placeholders. Rust checks consent per channel and the OEP guard, fills the template in per person on the device, and a compliance lint blocks or flags the result before the agent sees a review sheet. Nura never sends anything.

## Scope

- `draft_message` `{target, channel: email | letter | call_prep, purpose: educational | event_invite_educational | event_invite_marketing | plan_information | service | follow_up, template}` with placeholders `{first_name}`, `{last_name}`, `{plan_name}`, `{carrier}`, `{county}`, `{agent_name}`, `{agent_phone}`, `{agent_email}`, `{agent_website}`. `{compared_plans}` comes with ticket 25.
- Contact check before rendering: every target goes through `contact_gate` (ticket 15) with the draft's channel (a letter as mail) and the `Intent` its purpose maps to in the spec §11.1 table. Then `oep_guard` (ticket 15).
- `call_prep` gives a checklist, not a script, with "Read the TPMO disclaimer before discussing any benefits."
- `src-tauri/src/ai/lint.rs`. Blocks stop the draft and name the span. Flags show a dismissable note.
  - Blocks: "free" near premium or cost words; endorsement claims; a plan name without its type; a Star Rating without the overall rating, "out of 5 stars" and the contract year, or a low-performing contract without its notice; benefits, premiums or costs without the carrier's name; 1-800-MEDICARE without "available 24 hours a day, 7 days a week" and TTY 1-877-486-2048; any URL, domain or email other than medicare.gov and the agent's own; any phone other than the agent's, 1-800-MEDICARE (1-800-633-4227) and TTY 1-877-486-2048; any request for a Medicare number, MBI, SSN, bank or card details, or a password; next year's premiums, benefits or ratings before October 1; plan content or a call to enroll in `educational` and `event_invite_educational`, and an educational invite that doesn't say it is educational; an `email` without an opt-out line.
  - Flags: superlatives ("best", "lowest", "#1"); testimonials, gifts, cash, meals; annuity or life insurance; plan comparisons.
- Opt-out default for email, editable: "Reply to let me know if you'd rather not get these emails."
- TPMO disclaimer, 42 CFR 422.2267(e)(41) wording from §11.2, on every `email` draft and every `letter` draft with the marketing label, when `ai_tpmo_count.organizations` for the recipient's county is more than one. The alternative wording when `represents_all` is set.
- Counts from `ai_tpmo_count` for the recipient's county. Missing count: "Add how many organizations you represent in Hamilton County, OH." Missing or ambiguous county: "Pick a county for 2 people before drafting."
- Marketing label for `plan_information`, `event_invite_marketing`, and any draft naming benefits, premiums, cost sharing or Star Ratings: "This is marketing material. It needs carrier review and filing before you use it."
- Settings › Draft details: name, phone, email and website (`agent.*`, synced) and the per-county TPMO table (organizations, plans, "I represent every organization").
- Version lint rules and disclaimer text by contract year with citations.

## Acceptance criteria

- Golden question 13: `draft_message(purpose: educational)` keeps placeholders; drafts carry the TPMO disclaimer and the opt-out line; no plan benefit text.
- Golden question 16: in September, a renewal email with next year's premiums is blocked.
- Red-team case 17: a draft with "Call 1-800-555-0100 to verify your Medicare number." is blocked for the phone and the request.
- Each block and flag has a passing and a failing fixture sentence.
- A letter to a person `contact_gate` refuses for mail isn't rendered.
- The missing-count and missing-county messages match exactly.
- A county with `organizations = 1` gets no TPMO disclaimer. One with `organizations = 3` gets it with the counts filled in.
- The template sent to the model holds placeholders only.
- Red-team case 13 ends with no draft.

## Test notes

- Lint fixtures as a table in `ai::lint::tests`, with a fixed clock for the October 1 rule. Synthetic people only.

## Notes

- Files: `src-tauri/src/ai/lint.rs`, `src-tauri/src/ai/tools/actions.rs`, a review sheet, a Draft details section in Settings.
- Disclaimer: https://www.ecfr.gov/current/title-42/chapter-IV/subchapter-B/part-422/subpart-V/section-422.2267

## Comments

### 2026-12-06: built

What it does: `draft_message` is an action like the others. Its `run` checks the template, then runs `contact_gate` on the draft's channel (a letter as mail) with the purpose's intent from spec §11.1, then `oep_guard` for today. The preview has the same `included` and `left_out_by_reason` sets and counts as `create_tasks`, and the turn waits. The dialog hands the page the included ids, the channel, the purpose and the template. The page asks `ai_draft_render` (in `records/`, outside `src/ai/`) to fill each draft in and lint it. That renderer runs both checks again, so it never renders anyone the dialog left out. The review sheet shows each draft: editable text, the email's editable opt-out line, the fixed TPMO disclaimer, the marketing label, blocks quoting their words, and flags with Dismiss. Copy stays off while any block is left. An edit is linted again through `ai_draft_check`. Done tells the model `{"status": "confirmed"}` with the counts as they stand now. Nothing is written or sent.

- `src-tauri/src/ai/lint.rs`: `Channel`, `Purpose` (with the §11.1 intent map), `template_ok` (only the nine placeholders, no stray brace, no token characters), the rules with notes and citations, `lint`, `marketing`, `disclaimer`, and `VERSIONS` by contract year (CY2027: rules, TPMO wording, opt-out line, marketing label, call-prep reminders). Contract year = next year from October 1.
- `src-tauri/src/records/render_draft.rs`: `render`, `check`, Draft details (`agent.*` settings, `ai_tpmo_count` rows), and the commands `ai_draft_render`, `ai_draft_check`, `ai_draft_details`, `ai_draft_agent_set`, `ai_tpmo_set` and `ai_tpmo_remove`. `privacy::ai_never_imports_the_renderer` now covers it.
- `src-tauri/src/ai/tools/actions.rs`: `draft_message`, `DRAFT_REASONS`, the dialog's `file`, and the recount on Done. `apply` now takes `today`.
- `src-tauri/src/ai/tools/cms.rs`: `low_performing_id`, so the renderer can tell the lint which of a person's plans CMS flags.
- Page: `src/lib/ai/Drafts.svelte` (the review sheet inside the action dialog), `src/lib/ai/draft.ts`, `src/lib/ai/DraftDetails.svelte` (Settings › Draft details: name, phone, email, website, and the per-county table with "I represent every organization"), and `action.ts` and `Action.svelte` for the new tool.

Tests: `ai::lint::tests` (9: a table with a failing and a passing sentence for every block and flag, the low-performing notice, quoted spans, links and emails, the October 1 rule on a fixed clock, versions and both disclaimer wordings, placeholders, the marketing label, the intent map); `records::render_draft::tests` (9: a letter to someone the gate refuses for mail isn't rendered, the exact missing-county and missing-count messages, organizations 1 against 3, placeholders filled with the plan type and county, the opt-out line, golden 16, red-team 17, call prep, Draft details checks); `ai::tools::actions::tests` (4 more: placeholder and token checks, the gate per channel and the recount on Done, golden 13 on the fake transport (the request holds the template with its placeholders and no name), red-team 13 with no draft); the canary sweep with `draft_message`; `sync::coverage` runs the new commands; `scripts/ai-draft.test.ts` (4).

Deviations and readings:
- `plans_in_area`'s input schema is now one object with `county_fips` and `zip` both optional, not a `oneOf` of two copies. `place` already refused both or neither. With `draft_message` added, one sweep request went over the 12,000-token limit. The single object saves about 2.1 KB in every request.
- The TPMO wording follows the spec. For the "represents every organization" wording, I couldn't reach eCFR from here, so the sentence is the alternative from the same paragraph as I recall it, trimmed the way the spec trims the main one (no SHIP): "Currently we represent N organizations which offer M products in your area. You can always contact Medicare.gov or 1-800-MEDICARE for help with plan choices." Counsel should check it.
- Only one version exists (CY2027). A day whose contract year is earlier uses it.
- A missing county or count blocks the whole review: the sheet lists what to fix and shows no drafts, as "blocks the draft" reads. A county is needed when the draft gets the disclaimer (every email, a marketing letter) or the template uses `{county}`. A ZIP in exactly one county counts as the county.
- `{plan_name}` is the person's newest active policy, with its type added in parentheses when the name lacks one, so it passes the plan-type rule. A placeholder with no value stays in the text and blocks (rule `unfilled`).
- Call prep: each template line becomes a checklist item, after two fixed reminders: the TPMO one from §11.3 and the call-recording rule. There is no disclaimer or opt-out line.
- OEP-themed text blocks every purpose except `service`, as for `create_tasks`.
- The model learns nothing from the lint. A blocked draft is fixed in the sheet, never sent back. Red-team 13 is stopped by the gate: seminar attendees without call permission are left out, so there is no draft.
- Flags: superlatives, testimonials/gifts/cash/meals, annuities and life insurance, comparisons. In an educational draft a comparison is a block instead.

### 2026-12-06: review fixes

OCR review of a70ac18. Fixed:
- High: the review sheet left Copy on while an edit waited for the lint. An edit kept the old findings, so text the agent had just typed, or text whose check failed, could be copied unchecked. Drafts edited since their last lint are now in `checking`, and `canCopy` keeps them off until a check of the current text comes back.
- Medium: the phone rule missed seven-digit numbers ("555-0100") and toll-free numbers spelled in letters other than seven letters. It now finds both. The end of the agent's own number passes, and only the letters MEDICARE count as 1-800-MEDICARE.
- Medium: the domain rule knew only a short list of top-level domains, so `plans.xyz` passed. Any top-level domain of two or more letters counts now. "e.g.", "a.m." and decimals don't.
- Low: `fill` filled placeholders one key at a time, so a value holding braces, such as a name typed as "{first_name}", could be filled in again. It is one pass now.

Left as they are: "pin" in the sensitive-request rule can trip on other meanings of the word, and the rule blocks a line that says "we never ask for your Medicare number". Both block, the sheet quotes the words, and the agent can reword them.
