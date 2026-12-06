# Confirmed task and insight actions, with the OEP guard

Status: needs-triage
Blocked by: 13
Phase: 2
Spec: `spec.md` §7.4, §11.1

## Goal

Nura can create tasks and save insights only after a native confirmation that shows the real effect with real names. Consent and the OEP guard decide who is included, in code, before anything is written.

## Scope

- `src-tauri/src/ai/tools/actions.rs` with:
  - `create_tasks` `{target: s_ | p_, title: string ≤ 120, due: date, purpose: service | outreach | follow_up, channel?: call | text | email | mail}`. `channel` is required for `outreach` and `follow_up`;
  - `save_insight` `{title, body, refs: [ch_ | s_]}`, writing `ai_insight` and pinning to the Insights page and the Today card.
- For `create_tasks`, Rust runs `consent::review(ids, channel, service = purpose == service)` (`records/consent.rs:134`), then `oep_guard`, and creates tasks only for people both allow. One task per person in one `Batch` labelled "Nura", so it shows in undo and history.
- `oep_guard(today, person)` in `src-tauri/src/ai/compliance.rs`, used here and by `draft_message` (ticket 16):
  - January 1 to March 31: remove people whose policy was sold during the prior AEP (sale date October 15 to December 7) with an effective date of January 1, and former clients whose MA policy ended December 31 of the prior year. Nura can't see where they went, so every such ending counts as a possible AEP switch;
  - new MA enrollees: the OEP runs from the first MA policy's effective month through the end of the third month (42 CFR 422.62(a)(3)(ii)), as a stand-in for the Part A and Part B month;
  - block OEP-themed text ("switch plans before March 31") in either window (422.2263(b)(7)).
- The confirmation dialog:
  - a native dialog with the effect rendered locally, real names included;
  - says who was left out and why, such as "3 people left out: no permission or do not contact.";
  - binds to the frozen set, the lock epoch and each person's current permissions, and rechecks them on Confirm;
  - the model gets back only `{"status": "confirmed" | "declined"}`.
- Each action ends the turn with "waiting for your confirmation". Actions never run in parallel and are never offered to MCP.

## Acceptance criteria

- Golden question 12 with the fake model: `find_people` then `create_tasks(channel: call)` ends the turn, shows the dialog with the left-out count, and after Confirm writes exactly the tasks shown.
- `create_tasks` with `purpose: outreach` and no `channel` returns the fixed error code.
- A do-not-contact person in the set gets no task.
- On 2027-02-10, a person sold a plan on 2026-11-20 effective 2027-01-01 is left out of an outreach task.
- A new enrollee with a first MA effective month of 2027-04 is left out until the end of June 2027.
- A person whose permission is revoked between the dialog opening and Confirm is left out on Confirm.
- Locking while the dialog is open cancels it and writes nothing.
- Declining writes nothing and the next turn receives `{"status":"declined"}`.
- Undo after a confirmed `create_tasks` removes all its tasks in one step.
- On 2027-02-10, a former client whose MA policy ended 2026-12-31 is left out of an outreach task.
- `save_insight` writes `ai_insight` with copies of its charts, and the item appears on Insights and Today. Deleting the source conversation leaves the insight's charts intact.
- The canary sweep covers the new tools and passes.

## Test notes

- Rust tests with a synthetic vault, a fixed clock and the fake transport. Component tests for the dialog.

## Notes

- Files: `src-tauri/src/ai/tools/actions.rs`, `src-tauri/src/ai/compliance.rs`, `src-tauri/src/records/consent.rs`, `src-tauri/src/records/mod.rs` (`Batch`), Svelte dialog components.
- `show` is a phase 1 read-only tool, in tickets 05 and 13.
- Smart lists are out of scope (§7.4).
- Open question: the model writes `title` in token form, so it may hold `⟦p_x⟧`. The spec doesn't say whether the stored task title gets names rendered in. The dialog should show the title exactly as it will be stored.

## Comments
