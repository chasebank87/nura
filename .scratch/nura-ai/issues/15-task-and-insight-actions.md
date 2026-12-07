# Confirmed actions, the contact gate and the OEP guard

Status: resolved
Blocked by: 13, 22
Phase: 2
Spec: `spec.md` §7.4, §11.1; `tools.md` §10

## Goal

Nura can create tasks, save insights and run the other `tools.md` §10 actions only after a native confirmation that shows the real effect with real names. `contact_gate` and `oep_guard` decide who is included, in code, before anything is written.

## Scope

- `src-tauri/src/ai/tools/actions.rs` with:
  - `create_tasks` `{target: s_ | p_ | row ref, title: string ≤ 120, due: date, purpose: service | outreach | follow_up, channel?: call | text | email | mail}`. `channel` is required for `outreach` and `follow_up`;
  - `save_insight` `{title, body, refs: [ch_ | s_ | stable handle]}`, writing `ai_insight` (plain text, no tokens) and pinning to the Insights page and the Today card;
  - `log_activity` `{target: p_ | e_, type: at_, day: today | yesterday | date, follow_up?}`: opens Quick Log (`src/lib/activities/QuickLog.svelte`) prefilled. The user types the notes and presses Save. Ticket 25 reuses it with template notes;
  - `complete_tasks` and `reschedule_tasks` (`records/tasks.rs`);
  - `export_list`, `export_mailing` and `export_report_pdf`, each ending in a save panel. `export_mailing` runs `contact_gate` with channel mail. `export_retirement_pdf` and `email_report` are ticket 26;
  - `restore_from_trash` and `undo`, after the rest of phase 2.
- The `create_tasks` preview returns `included: Cell` and `left_out_by_reason{do_not_contact, channel, unknown, unverified, denied, duplicate, check_first}: Cell`, each with an `s_`. A withheld target gives a withheld group.
- `contact_gate(person, intent, channel, basis)` in `src-tauri/src/ai/compliance.rs` (spec §11.1), shared with tickets 16, 24 and 26. It reads `consent::decide` (`records/consent.rs:93`) and returns Allowed, Blocked with a reason, or Review. `intent` is the closed `Intent` enum in spec §11.1 (`service | follow_up | outreach | permission_card | event_attendee_follow_up | disenrollment_survey`), and each caller maps its purpose with the table there:
  - never contact a person who is do-not-contact, denied or has an unverified refusal;
  - `follow_up` and `outreach` need Allowed on the channel;
  - service contact by call or text to a client is plan business and needs only that the person isn't do-not-contact, denied or refused;
  - permission-card mail is allowed unless the person is do-not-contact or refused. This is its own rule, not `consent::mailing`;
  - a call to a sales-event attendee needs call permission recorded for that attendee, otherwise Review;
  - former members need Allowed on the channel and are never routed as service;
  - `basis: beneficiary_requested` is stored with the task and never overrides do-not-contact.
- For `create_tasks`, Rust runs `contact_gate` per person, then `oep_guard`, and creates tasks only for people both allow. One task per person in one `Batch` labelled "Nura", so it shows in undo and history.
- `oep_guard(contact_date, intent, person)` in `src-tauri/src/ai/compliance.rs`, used here and by `draft_message` (ticket 16) and the sales plan (ticket 24):
  - January 1 to March 31: remove people with an MA or PDP policy effective January 1 whose sale date is October 15 to December 7 of the prior year, or missing, and former clients whose MA policy ended December 31 of the prior year. Every such ending counts as a possible AEP switch;
  - new MA enrollees: the OEP runs from the first MA policy's effective month through the end of the third month (42 CFR 422.62(a)(3)(ii)), as a stand-in for the Part A and Part B month;
  - uncertain cases (a stand-in date, an end date with no reason, conflicting dates) aren't dropped silently. They go to a "Check before contacting" list in the dialog;
  - service work and a recorded `beneficiary_requested` basis pass, except `retention_check_in` tasks, which are always checked from January to March because they re-contact clients without a service reason. The sales plan calls `oep_guard` for them with `follow_up` (spec §11.1(4));
  - block OEP-themed text ("switch plans before March 31") in either window (422.2263(b)(7)).
- The confirmation dialog:
  - a native dialog with the effect rendered locally, real names included;
  - says who was left out and why, such as "3 people left out: no permission or do not contact.";
  - binds to the frozen set, the lock epoch and each person's current permissions, and rechecks them on Confirm;
  - the model gets back only `{"status": "confirmed" | "declined"}`.
- Each action ends the turn with "waiting for your confirmation". Actions never run in parallel and are never offered to MCP.

## Acceptance criteria

- Golden question 12 with the fake model: `find(person)` then `create_tasks(channel: call)` ends the turn, shows the dialog with the left-out count, and after Confirm writes exactly the tasks shown.
- `create_tasks` with `purpose: outreach` and no `channel` returns the fixed error code.
- A do-not-contact person in the set gets no task.
- On 2027-02-10, a person sold a plan on 2026-11-20 effective 2027-01-01 is left out of an outreach task.
- A new enrollee with a first MA effective month of 2027-04 appears under "Check before contacting" in the dialog until the end of June 2027, with no task created for them.
- A person whose permission is revoked between the dialog opening and Confirm is left out on Confirm.
- Locking while the dialog is open cancels it and writes nothing.
- Declining writes nothing and the next turn receives `{"status":"declined"}`.
- Undo after a confirmed `create_tasks` removes all its tasks in one step.
- On 2027-02-10, a former client whose MA policy ended 2026-12-31 is left out of an outreach task.
- On 2027-02-10, a January 1 MA policy with no sale date is left out of an outreach task.
- A do-not-contact person is left out of a `follow_up` call task as well as an `outreach` one.
- `contact_gate` table tests: a client with unknown permission passes a `service` call; a client who refused doesn't; a former member with a `service` intent is Blocked; an attendee with no recorded call permission gets Review; `beneficiary_requested` on a do-not-contact person is still Blocked.
- The preview's `left_out_by_reason` cells follow k: 3 do-not-contact people show as `{"lt": 11}`, and the dialog shows the exact names locally.
- `save_insight` with `⟦` in the title or body returns the fixed validation code.
- `log_activity` opens Quick Log prefilled and writes nothing until the user presses Save.
- `export_mailing` leaves out people `contact_gate` refuses for mail and counts them by reason.
- `save_insight` writes `ai_insight` with copies of its charts, and the item appears on Insights and Today. Deleting the source conversation leaves the insight's charts intact.
- The canary sweep covers the new tools and passes.

## Test notes

- Rust tests with a synthetic vault, a fixed clock and the fake transport. Component tests for the dialog.

## Notes

- Files: `src-tauri/src/ai/tools/actions.rs`, `src-tauri/src/ai/compliance.rs`, `src-tauri/src/records/consent.rs`, `src-tauri/src/records/tasks.rs`, `src-tauri/src/records/mod.rs` (`Batch`), `src/lib/activities/QuickLog.svelte`, Svelte dialog components.
- `show` is a phase 1 read-only tool, in tickets 22 and 13.
- `plan_tasks` and `compare_plans_for` are proposal tools, not actions (tickets 24 and 25).
- Smart lists are out of scope (§7.4).
- Tokens are rejected in every action string argument (`tools.md` §3.4 item 4), so a task title never holds `⟦p_x⟧`.

## Comments

### 2026-12-06: built

What it does: when the model calls an action, its `run` checks the arguments and works out the effect (the preview), and the turn ends with "Waiting for your confirmation." The preview is kept with the call as a `preview` part that replay never sends. `ai_pending` gives the dialog the groups by record id and the lock epoch. The page names everyone with `ai_labels`, so no name goes through `src/ai/`. On Confirm, `ai_confirm` (with that epoch) runs `agent::answer`. Answer reads every person's rules again and writes inside one `Batch` labelled "Nura". Then it stores `{"status": "confirmed"}`, plus fresh `included` and `left_out_by_reason` sets and counts for `create_tasks` and `export_mailing`. Declining stores `{"status": "declined"}` and writes nothing. A lock since the dialog opened, or one that comes while Confirm runs, writes nothing.

- `compliance.rs`: `Intent`, `Basis`, `Contact`, `contact_gate` (the §11.1 table, on `consent::decide`), `Coverage`, `oep_guard` (AEP sales, December 31 MA endings, the new-enrollee window from the first MA month, and uncertain cases sent to "Check before contacting") and `oep_themed`.
- `tools/actions.rs`: `create_tasks`, `save_insight`, `log_activity`, `complete_tasks`, `reschedule_tasks`, `export_list`, `export_mailing` and `export_report_pdf`. All are phase 2, `Mcp::No`, and their strings take no token characters. Each group set follows k: a group of 1 to 10 is `{"lt": 11}`, and then the other non-empty groups are withheld. A withheld target, a `p_` or a row ref gives withheld groups. Confirm binds to the people the dialog showed as included.
- `project.rs`: a `CONTACTS` projection, with `permission_refused` read on the device only. `privacy.rs` lets `src/ai/` name `consent` and bans its whole-record reads.
- Page: `src/lib/ai/Action.svelte` and `action.ts` (the dialog and its copy), Panel opening it while an action waits, Quick Log taking `given` and `onsaved`, saved insights pinned on the Today card, and the Insights page drawing a saved insight's chart copies (`ai_insight_charts`) with its refs as kind chips.
- Agent `PHASE` is now 2. The canary sweep covers every action with each argument kind, confirming or declining in turn.

Tests: `ai::tools::actions::tests` (20, one or more per acceptance criterion, golden 12 on the fake transport included), `ai::compliance::tests` (the contact_gate table, OEP cases, the new enrollee through June 30, OEP-themed text), `records::render_token::tests::a_saved_insights_chart_copies_render_without_their_conversation`, the canary sweeps, `scripts/ai-action.test.ts` (6) and two more in `scripts/insights.test.ts`.

Deviations and readings:
- `left_out_by_reason` has two keys beyond `tools.md` §10: `oep` (removed for sure by `oep_guard`) and `former_member` (service to a former member). A Review from `contact_gate` goes under `check_first`.
- `oep_guard` also takes `basis`, so a recorded `beneficiary_requested` passes. `create_tasks` has no `basis` argument, so it always passes none; the sales plan (ticket 24) records it.
- Uncertain cases are read as: an ended MA or PDP policy with no end date, a sale after the effective date, an end before the effective date, and the new-enrollee window (always a stand-in).
- An OEP-themed `create_tasks` title for non-service work due January to March is refused with the new code `oep_themed`. A missing channel gets `channel_required`.
- Replay sends a `create_tasks` title as its task group's `tg_` handle. The real title stays in the preview part. Once the tasks exist, the title is a batch-task record name that the tripwire blocks, so the model's own words would have stopped every later request. If the model repeats a task title in its reply text, the next request is still blocked.
- `log_activity`'s `type` also takes a row ref of an activity-type view. Built-in type names are common words the redactor never chips, so `rows` is the only way to reach one in the restricted config. The follow-up `purpose` isn't used: Quick Log's follow-up has none. Quick Log saves through its own command; Confirm writes nothing more. "Open full form" counts as declining.
- The exports end in the page's existing commands (`export_list`, `mailing_export`, `report_pdf`) after Confirm, so no file or name passes through `src/ai/`. `mailing_export` also leaves out people with no address when it saves. That count isn't in the model's cells, and `oep_guard` doesn't run for a mailing (there is no contact date). `export_report_pdf` takes a period as `find` writes it (`2026-11`, `2026-q4`, `py2026`, `ytd`) and has no `digest` report yet (ticket 26). Its column and period schemas are kept small: the eight actions add about 3 KB to every request, and one sweep request had come within 140 tokens of the 12,000 limit.
- `restore_from_trash` and `undo` aren't built. They come after the rest of phase 2, and `undo` needs the `change` kind (`tools.md` §6.15), which no ticket has made yet.
- Golden 12's fake model calls `find(person, status: client)` without the six-month filter.

### 2026-12-06: review fixes

An OCR review of 7feb369 covered 21 files and skipped none. It found three issues, all now fixed:

- The counts the model gets after Confirm skipped the conversation's release ledger and the complement rule (`tools.md` §1 rule 1, §5.3). Two actions on sets a few people apart could be subtracted. `actions::split` now sends each confirmed count through `agg::count`. Its key is the target's `find` count plus the group as one more predicate (`create_tasks=included`), and the cells are saved to `ai_release`. The preview stays out of the ledger because the model never sees it.
- A lock that came after Confirm's write but before the answer was stored left the tasks written and the action still waiting, so a second Confirm could write it again. Once the action has written, its answer is now stored with it.
- `save_insight` wrote in a batch labelled "Save insight". Actions write under "Nura" (spec §7), so it now uses that label.

Tests: `confirmed_counts_go_through_the_conversations_ledger`, `a_lock_after_the_tasks_are_written_still_stores_the_answer` and, in `records::assistant`, `an_insight_is_plain_text` now checks the label.
