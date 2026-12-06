# Draft messages with consent, lint and the TPMO disclaimer

Status: needs-triage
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
